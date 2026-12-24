//! Settings window — Windows only.
//!
//! An adaptive two-pane window (navigation rail on `bg` + borderless stacked
//! content pane on `surface`) laid out by [`righttype::ui_layout`]. Every
//! change applies and saves immediately, except list additions which use Add /
//! Save actions. Only one Settings window exists at a time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};

use native_windows_gui as nwg;
use righttype::hotkeys::{Action, Hotkeys, Refusal};
use righttype::i18n::{self, tr, trf, Lang, T};
use righttype::liquid_ink::InkStyle;
use righttype::per_app::AppMode;
use righttype::theme::{self, AccentTemplate};
use righttype::ui_layout::{
    self, Band, BandKind, LayoutConfig, RowControl, RowSpec, RuleLine, StackItem,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, PostMessageW, SetForegroundWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_RESTORE,
};
use zeroize::Zeroize;

use crate::ui::{
    self, field, measure_width, pal, px, rect, track, Gfx, MenuItemSpec, Surface, TextStyle,
};
use crate::{config, hook, icons, learn, overlay, safety, startup};

/// The open settings window, if any.
static OPEN: AtomicIsize = AtomicIsize::new(0);
const WM_NAVIGATE_PAGE: u32 = 0x0400 + 70;

#[derive(Clone, Default)]
struct RebuildState {
    rect: Option<RECT>,
    words_tab: usize,
    adv_open: [bool; 8],
    more_open: [bool; MORE_COUNT],
}

thread_local! {
    static REBUILD_STATE: RefCell<Option<RebuildState>> = const { RefCell::new(None) };
}

fn cancel_preview() {
    HERO_STAGE_ANIM.with(|a| *a.borrow_mut() = None);
}

/// Default client dimensions in 96-DPI units (resizable down to 580x560).
const DEFAULT_W: i32 = 840;
const DEFAULT_H: i32 = 700;
const MIN_W: i32 = 580;
const MIN_H: i32 = 560;

/// Rev 3 eight-page hierarchy (1..=8).
const PAGE_FIXING: u8 = 1;
const PAGE_CURSOR: u8 = 2;
const PAGE_KEYBOARD: u8 = 3;
const PAGE_SWITCHING: u8 = 4;
const PAGE_WORDS: u8 = 5;
const PAGE_TOOLS: u8 = 6;
const PAGE_PRIVACY: u8 = 7;
const PAGE_HELP: u8 = 8;
const PAGE_SEARCH: u8 = ui::PAGE_SEARCH;

const WORDS_TAB_LEARNED: usize = 0;
const WORDS_TAB_SNIPPETS: usize = 1;
const WORDS_TAB_APPS: usize = 2;

const SEARCH_MAX_RESULTS: usize = 12;

/// Sidebar entries in top-to-bottom order and their group headings.
const NAV: [(T, u8, char); 8] = [
    (T::NavFixing, PAGE_FIXING, icons::GENERAL),
    (T::NavCursor, PAGE_CURSOR, icons::CURSOR_HINTS),
    (T::NavKeyboardShortcuts, PAGE_KEYBOARD, icons::KEYBOARD),
    (T::NavSwitching, PAGE_SWITCHING, icons::LANGUAGE_SWITCH),
    (T::NavWordsApps, PAGE_WORDS, icons::LEARNED),
    (T::NavTools, PAGE_TOOLS, icons::TOOLS),
    (T::NavAbout, PAGE_PRIVACY, icons::PRIVACY),
    (T::NavHelpMessages, PAGE_HELP, icons::HISTORY),
];

const NAV_GROUPS: [(T, std::ops::Range<usize>); 4] = [
    (T::NavGroupTyping, 0..2),
    (T::NavGroupKeys, 2..4),
    (T::NavGroupWordsApps, 4..6),
    (T::NavGroupAbout, 6..8),
];

/// Figure tags for `BandKind::Figure` (Hero preview stage + Support QR only).
const FIG_PREVIEW: u16 = 6;
const FIG_QR: u16 = 9;

/// Icon tile tags for `BandKind::IconTile`.
const ICON_LIVE: u16 = 1;
const ICON_SPELLING: u16 = 2;
const ICON_ADDRESSES: u16 = 3;
const ICON_LEARN: u16 = 5;
const ICON_REVERSAL: u16 = 6;
const ICON_ENABLED: u16 = 7;
const ICON_STARTUP: u16 = 8;
const ICON_NUMBERS: u16 = 9;
const ICON_PREDICT: u16 = 10;
const ICON_HYPHENS: u16 = 11;
const ICON_ENTER_GUARD: u16 = 12;
const ICON_THAI_DEL: u16 = 13;
const ICON_FB: u16 = 14;
const ICON_AUDIO: u16 = 15;
const ICON_OFFER_SOUND: u16 = 16;
const ICON_ACCENT: u16 = 17;
const ICON_EFFECT: u16 = 18;
const ICON_OFFER_STYLE: u16 = 19;
const ICON_COMPLETE: u16 = 20;
const ICON_REMEMBER: u16 = 21;
const ICON_PW_TAG: u16 = 22;
const ICON_CARET_LIST: u16 = 23;
const ICON_GHOSTS: u16 = 24;
const ICON_CYCLE: u16 = 25;
const ICON_SHOW_KEYS: u16 = 26;
const ICON_REST: u16 = 27;
const ICON_DETECTED_KB: u16 = 28;
const ICON_SC_ENGLISH: u16 = 29;
const ICON_ACCENTS_HOLD: u16 = 30;
const ICON_CTRL_HOLD: u16 = 31;
const ICON_NUMLOCK: u16 = 32;
const ICON_INSERT: u16 = 33;
const ICON_SCANNER: u16 = 34;
const ICON_FAKE_KB: u16 = 35;
const ICON_CAPS_MODE: u16 = 36;
const ICON_CAPS_HOLD: u16 = 37;
const ICON_GUARD_SW: u16 = 38;
const ICON_GRAVE: u16 = 39;
const ICON_WIN_KEY: u16 = 40;
const ICON_SNIP_NOTE: u16 = 41;
const ICON_APPS_NOTE: u16 = 42;
const ICON_TOOL_CLEAN: u16 = 43;
const ICON_TOOL_TEST: u16 = 44;
const ICON_TOOL_MAP: u16 = 45;
const ICON_TOOL_PRACTICE: u16 = 46;
const ICON_TOOL_STATS: u16 = 47;
const ICON_HEALTH_SUMMARY: u16 = 48;
const ICON_PRIV1: u16 = 49;
const ICON_PRIV2: u16 = 50;
const ICON_PRIV3: u16 = 51;
const ICON_ABOUT: u16 = 52;
const ICON_WARN_AC: u16 = 53;
const ICON_SYNC_FOLDER: u16 = 54;
const ICON_SYNC_SETTINGS: u16 = 55;
const ICON_RESTART: u16 = 56;
const ICON_ACTIVITY_KEEP: u16 = 57;
const ICON_TOUR: u16 = 58;
const ICON_HELP_HOTKEYS: u16 = 59;
const ICON_REPORT: u16 = 60;
const ICON_SPONSOR: u16 = 61;
const ICON_QR_NOTE: u16 = 62;
const ICON_VOCAB_MEDICAL: u16 = 63;
const ICON_VOCAB_CHEMISTRY: u16 = 64;
const ICON_VOCAB_TECH: u16 = 65;
const ICON_PALETTE_DBL_CTRL: u16 = 66;
const ICON_HEALTH_BASE: u16 = 100;

/// Status pill badge tags for `BandKind::Badge`.
const BADGE_HEALTH_BASE: u16 = 200;
const BADGE_PRIV_OFFLINE: u16 = 210;
const BADGE_PRIV_ZERO: u16 = 211;

/// Segment track tags.
const TRACK_MODE: u16 = 1;
const TRACK_FEEDBACK: u16 = 2;
const TRACK_OFFER_STYLE: u16 = 3;
const TRACK_CAPS_HOLD: u16 = 4;
const TRACK_NUMLOCK: u16 = 5;
const TRACK_INSERT: u16 = 6;
const TRACK_WORDS_TAB: u16 = 7;
const TRACK_SNIP_SCOPE: u16 = 8;
const TRACK_APPS_MODE: u16 = 9;
const TRACK_TIP_NET: u16 = 10;
const TRACK_APPS_KB: u16 = 12;

/// Indices into `UiState.more_open` for inline "More" expanders.
const MORE_LIVE: usize = 0;
const MORE_SPELLING: usize = 1;
const MORE_ADDRESSES: usize = 2;
const MORE_LEARN: usize = 3;
const MORE_SHORT_NUMBERS: usize = 4;
const MORE_PREDICT: usize = 5;
const MORE_COMPLETE: usize = 6;
const MORE_REMEMBER_LINES: usize = 7;
const MORE_PASSWORD_TAG: usize = 8;
const MORE_CARET_LIST: usize = 9;
const MORE_GHOSTS: usize = 10;
const MORE_CYCLE: usize = 11;
const MORE_SHOW_KEYS: usize = 12;
const MORE_REST: usize = 13;
const MORE_SHORTCUTS: usize = 14;
const MORE_ACCENTS: usize = 15;
const MORE_CTRL_HOLD: usize = 16;
const MORE_SCANNER: usize = 17;
const MORE_FAKE: usize = 18;
const MORE_GUARD: usize = 19;
const MORE_GRAVE: usize = 20;
const MORE_SYNC_SETTINGS: usize = 21;
const MORE_RESTART: usize = 22;
const MORE_COUNT: usize = 23;

/// Full effect catalog shown in the grouped `Effect on the fixed word` dropdown.
const EFFECT_MENU_CHOICES: [Option<InkStyle>; 8] = [
    Some(InkStyle::Underline),
    Some(InkStyle::Highlight),
    Some(InkStyle::Shine),
    None,
    Some(InkStyle::Grain),
    Some(InkStyle::Fade),
    Some(InkStyle::Wipe),
    Some(InkStyle::Chip),
];

pub const BTC_LIGHTNING: &str = "yawninggrass92@walletofsatoshi.com";
pub const BTC_MAINNET: &str = "bc1qdac8h7hl57x3kv8x8xpz6zg0fgw6zvp7uld3a6";

/// What QR_PROMPTPAY encodes; only tools/check_support_qr.py reads it.
#[allow(dead_code)]
pub const PROMPTPAY_PAYLOAD: &str =
    "00020101021129390016A000000677010111031500466600874907353037645802TH6304797A";
pub const PROMPTPAY_ID: &str = "004666008749073";
pub const PROMPTPAY_DISPLAY: &str = "004-666-008749073 (e-Wallet)";

pub const QR_PROMPTPAY: [u64; 33] = [
    0x1fde8427f,
    0x10543e341,
    0x175344e5d,
    0x17417a35d,
    0x175e8585d,
    0x10542e541,
    0x1fd55557f,
    0x001649000,
    0x0aa17afdf,
    0x1cfe85a8b,
    0x05543c377,
    0x14b640e3e,
    0x03017a376,
    0x1cfe85f13,
    0x06135d3e6,
    0x05935c720,
    0x03017a57d,
    0x1cfe87fb8,
    0x059359557,
    0x049641695,
    0x03017a74b,
    0x1cfea5b2b,
    0x0613584e1,
    0x04b2d1b81,
    0x03f17a469,
    0x1d1e85d00,
    0x055a2b37f,
    0x051608841,
    0x1bf17c75d,
    0x051e85d5d,
    0x08f31d35d,
    0x043649541,
    0x0ad975d7f,
];

pub const QR_LIGHTNING: [u64; 33] = [
    0x1fc9b207f,
    0x10452fe41,
    0x1748fa15d,
    0x17571495d,
    0x17504955d,
    0x10457d341,
    0x1fd55557f,
    0x00020c900,
    0x07cd6ec7d,
    0x184b9552f,
    0x0e4348e60,
    0x17961d61d,
    0x09b240041,
    0x144d3ffa5,
    0x0b62c616d,
    0x06cf953ad,
    0x19bce6af6,
    0x1649b3f9d,
    0x0bc43a9ff,
    0x1f30ed594,
    0x191f19afe,
    0x14484fc87,
    0x0f257dec9,
    0x077a4bdb9,
    0x1bf5098f5,
    0x111bd4700,
    0x0d5b5927f,
    0x071f90d41,
    0x0bf24935d,
    0x17871fb5d,
    0x0464c735d,
    0x06e7d2641,
    0x085cb6b7f,
];

pub const QR_BITCOIN: [u64; 33] = [
    0x1fcab727f,
    0x10572e241,
    0x17476b95d,
    0x17451515d,
    0x174a4b75d,
    0x104338b41,
    0x1fd55557f,
    0x000e09500,
    0x07d53ee7d,
    0x18e88599a,
    0x0fa6495e1,
    0x17730c49e,
    0x0b04c144c,
    0x107b3d129,
    0x0950c4be9,
    0x1657d4024,
    0x01a0f194d,
    0x1e4fb4918,
    0x04262afd6,
    0x17d26f0a9,
    0x11a092bec,
    0x166c4e21d,
    0x0b927d165,
    0x144b8a989,
    0x03f43d741,
    0x1d1bc5900,
    0x0b594887f,
    0x071791941,
    0x01f54fb5d,
    0x1da8b915d,
    0x045365b5d,
    0x074a15e41,
    0x09593337f,
];

static TIP_NETWORK: AtomicU8 = AtomicU8::new(0);

/// The label of each hotkey action.
pub fn action_label(action: Action) -> T {
    match action {
        Action::Flip => T::HkFlip,
        Action::Selection => T::HkSelection,
        Action::Cycle => T::HkCycle,
        Action::Undo => T::HkUndo,
        Action::Accept => T::HkAccept,
        Action::Panic => T::HkPanic,
        Action::Palette => T::HkPalette,
        Action::KeyMap => T::HkKeyMap,
    }
}

/// Every hotkey as `(label, keys)`, shared with the Welcome window.
pub fn hotkey_rows() -> Vec<(T, String)> {
    let keys = hook::hotkeys();
    Action::ALL
        .into_iter()
        .map(|a| (action_label(a), keys.format_binding(a, tr(T::HkOff))))
        .collect()
}

/// One toggle / option row paired with optional subline + inline "More" expander.
#[derive(Clone, Copy)]
struct MoreRow {
    title: u16,
    sub: Option<u16>,
    btn: Option<u16>,
    body: Option<u16>,
    ctl: u16,
}

#[derive(Clone, Default)]
struct PaintCache {
    rail_w: i32,
    lang_track: (i32, i32, i32, i32),
    search_frame: Option<(i32, i32, i32, i32)>,
    rules: Vec<RuleLine>,
    bands: Vec<Band>,
    icons: Vec<(u16, char, ui::Tone)>,
    badges: Vec<(u16, String, ui::Tone)>,
    edit_frames: Vec<(i32, i32, i32, i32)>,
    preview_flipped: bool,
}

#[derive(Clone, Copy)]
struct StageAnim {
    style: Option<InkStyle>,
    started: std::time::Instant,
}

thread_local! {
    static HEALTH: RefCell<Vec<crate::health::Check>> = const { RefCell::new(Vec::new()) };
    static PAINT_CACHE: RefCell<PaintCache> = RefCell::new(PaintCache::default());
    /// Active 144 Hz Hero Preview animation state.
    static HERO_STAGE_ANIM: RefCell<Option<StageAnim>> = const { RefCell::new(None) };
}

fn hero_stage_rc96() -> Option<(i32, i32, i32, i32)> {
    PAINT_CACHE.with(|c| {
        c.borrow()
            .bands
            .iter()
            .find(|b| b.kind == BandKind::Figure && b.tag == FIG_PREVIEW)
            .map(|b| b.rc)
    })
}

struct Ids {
    // Sidebar (page = 0)
    brand_title: u16,
    brand_tag: u16,
    search_edit: u16,
    nav_groups: [u16; 4],
    nav: [u16; 8],
    lang_en: u16,
    lang_th: u16,
    version_lbl: u16,

    // Virtual search results (page = PAGE_SEARCH)
    search_title: u16,
    search_state: u16,
    search_empty: u16,
    search_res_title: [u16; SEARCH_MAX_RESULTS],
    search_res_sub: [u16; SEARCH_MAX_RESULTS],
    search_res_btn: [u16; SEARCH_MAX_RESULTS],

    // Page 1: Fixing words
    fixing_title: u16,
    fixing_state: u16,
    mode_auto: u16,
    mode_suggest: u16,
    mode_manual: u16,
    mode_desc: u16,
    sandbox_fixing_title: u16,
    sandbox_fixing_sub: u16,
    sandbox_fixing: u16,
    sec_what_fixes: u16,
    live_typing: MoreRow,
    spelling: MoreRow,
    kb_addresses: MoreRow,
    learn: MoreRow,
    instant_rev_title: u16,
    instant_rev_sub: u16,
    instant_reversal: u16,
    sec_righttype: u16,
    enabled: MoreRow,
    startup: MoreRow,
    adv_fixing: u16,
    kb_short_numbers: MoreRow,
    predict: MoreRow,
    clear_habits: u16,
    hyphens: MoreRow,
    enter_guard: MoreRow,
    thai_word_delete: MoreRow,

    // Page 2: At the cursor
    cursor_title: u16,
    cursor_state: u16,
    sec_how_much: u16,
    fb_title: u16,
    fb_sub: u16,
    fb_segs: [u16; 3],
    audio_click: MoreRow,
    offer_sound: MoreRow,
    sec_look: u16,
    accent_title: u16,
    accent_sub: u16,
    accent_menu: u16,
    effect_title: u16,
    effect_sub: u16,
    effect_menu: u16,
    offer_style_title: u16,
    offer_style_sub: u16,
    offer_solid: u16,
    offer_sheer: u16,
    sandbox_cursor_title: u16,
    sandbox_cursor_sub: u16,
    sandbox_cursor: u16,
    preview_replay: u16,
    preview_hold: u16,
    sec_also_cursor: u16,
    complete_thai: MoreRow,
    remember_lines: MoreRow,
    edit_phrases: u16,
    kb_password_tag: MoreRow,
    adv_cursor: u16,
    kb_caret_list: MoreRow,
    kb_ghosts: MoreRow,
    kb_cycle: MoreRow,
    kb_show_keys: MoreRow,
    kb_rest: MoreRow,

    // Page 3: Keyboard and shortcuts
    keyboard_title: u16,
    kb_detected: u16,
    kb_note: u16,
    sec_shortcuts: u16,
    key_titles: Vec<u16>,
    key_caps: Vec<u16>,
    key_buttons: Vec<u16>,
    key_clear_buttons: Vec<u16>,
    keys_status: u16,
    keys_reset: u16,
    kb_palette_double_ctrl: MoreRow,
    sec_thai_on: u16,
    kb_shortcuts: MoreRow,
    adv_keyboard: u16,
    kb_accents: MoreRow,
    kb_ctrl_hold: MoreRow,
    kb_numlock_title: u16,
    kb_numlock_sub: u16,
    kb_numlock: [u16; 3],
    kb_insert_title: u16,
    kb_insert_sub: u16,
    kb_insert: [u16; 3],
    kb_scanner: MoreRow,
    kb_fake: MoreRow,

    // Page 4: Switching language
    switching_title: u16,
    switching_state: u16,
    sec_caps_key: u16,
    kb_caps_title: u16,
    kb_caps_sub: u16,
    kb_caps_menu: u16,
    kb_caps_hold_title: u16,
    kb_caps_hold_sub: u16,
    kb_caps_hold: [u16; 3],
    sec_stray_switch: u16,
    kb_guard: MoreRow,
    adv_switching: u16,
    kb_grave: MoreRow,
    kb_win_warn_title: u16,
    kb_win_warn_sub: u16,
    kb_win_fix: u16,
    kb_win_key: u16,

    // Page 5: Your words and apps
    words_title: u16,
    words_state: u16,
    words_tabs: [u16; 3],
    words_tab_desc: u16,
    // Tab 0: Learned words + Remembered lines
    learned_table: u16,
    learned_word_lbl: u16,
    learned_word: u16,
    learned_add: u16,
    import_learned: u16,
    export_learned: u16,
    learned_remove: u16,
    clear_learned: u16,
    learned_status: u16,
    sec_phrases: u16,
    phrases_table: u16,
    phrases_status: u16,
    phrases_remove: u16,
    phrases_clear: u16,
    sec_vocab_packs: u16,
    vocab_medical: MoreRow,
    vocab_chemistry: MoreRow,
    vocab_tech: MoreRow,
    // Tab 1: Snippets
    snip_table: u16,
    snip_trigger_lbl: u16,
    snip_trigger: u16,
    snip_text_lbl: u16,
    snip_text: u16,
    snip_scope_lbl: u16,
    snip_scope: [u16; 4],
    snip_new: u16,
    snip_date: u16,
    snip_save: u16,
    snip_remove: u16,
    snip_status: u16,
    snip_note: u16,
    // Tab 2: Apps & rules
    apps_filter_mine: u16,
    apps_filter_all: u16,
    apps_table: u16,
    apps_mode_lbl: u16,
    app_seg: [u16; 5],
    apps_kb_lbl: u16,
    apps_kb_seg: [u16; 3],
    apps_status: u16,
    apps_add: u16,
    apps_browse: u16,
    apps_keep: u16,
    apps_remove: u16,
    apps_blocked_note: u16,

    // Page 6: Tools
    tools_title: u16,
    tools_state: u16,
    sec_your_kb: u16,
    tool_clean_title: u16,
    tool_clean_sub: u16,
    tools_clean: u16,
    tool_test_title: u16,
    tool_test_sub: u16,
    tools_test: u16,
    tool_map_title: u16,
    tool_map_sub: u16,
    tools_map: u16,
    tool_practice_title: u16,
    tool_practice_sub: u16,
    tools_practice: u16,
    sec_health: u16,
    health_summary_title: u16,
    health_summary_sub: u16,
    health_details_btn: u16,
    health_again: u16,
    health_title: [u16; crate::health::COUNT],
    health_status: [u16; crate::health::COUNT],
    health_fix: [u16; crate::health::COUNT],
    sec_stats: u16,
    stats_title: u16,
    stats_sub: u16,
    tools_stats: u16,
    tools_by_app: u16,

    // Page 7: Privacy
    privacy_title: u16,
    privacy_state: u16,
    sec_promises: u16,
    priv1_title: u16,
    priv1_sub: u16,
    priv2_title: u16,
    priv2_sub: u16,
    priv3_title: u16,
    priv3_sub: u16,
    edit_learned: u16,
    sec_about: u16,
    about_ver_title: u16,
    about_license: u16,
    check_updates: u16,
    link_github: u16,
    about_autocorrect: Option<u16>,
    adv_privacy: u16,
    folder_label: u16,
    sync_folder: u16,
    this_pc: u16,
    privacy_status: u16,
    sync_settings: MoreRow,
    restart: MoreRow,

    // Page 8: Help and messages
    help_title: u16,
    help_state: u16,
    sec_activity: u16,
    activity_keep: MoreRow,
    activity_table: u16,
    activity_status: u16,
    activity_clear: u16,
    sec_help: u16,
    tour_title: u16,
    tour_sub: u16,
    help_tour: u16,
    hotkeys_win_title: u16,
    hotkeys_win_sub: u16,
    help_hotkeys: u16,
    report_title: u16,
    report_sub: u16,
    help_report: u16,
    sec_sponsor: u16,
    sponsor_free_title: u16,
    sponsor_free_sub: u16,
    sponsor_github: u16,
    tip_pp: u16,
    tip_ln: u16,
    tip_onchain: u16,
    tip_desc: u16,
    tip_address: u16,
    tip_copy: u16,
    tip_qr_note: u16,
}

impl Ids {
    fn all_more_rows(&self) -> [(usize, MoreRow); MORE_COUNT] {
        [
            (MORE_LIVE, self.live_typing),
            (MORE_SPELLING, self.spelling),
            (MORE_ADDRESSES, self.kb_addresses),
            (MORE_LEARN, self.learn),
            (MORE_SHORT_NUMBERS, self.kb_short_numbers),
            (MORE_PREDICT, self.predict),
            (MORE_COMPLETE, self.complete_thai),
            (MORE_REMEMBER_LINES, self.remember_lines),
            (MORE_PASSWORD_TAG, self.kb_password_tag),
            (MORE_CARET_LIST, self.kb_caret_list),
            (MORE_GHOSTS, self.kb_ghosts),
            (MORE_CYCLE, self.kb_cycle),
            (MORE_SHOW_KEYS, self.kb_show_keys),
            (MORE_REST, self.kb_rest),
            (MORE_SHORTCUTS, self.kb_shortcuts),
            (MORE_ACCENTS, self.kb_accents),
            (MORE_CTRL_HOLD, self.kb_ctrl_hold),
            (MORE_SCANNER, self.kb_scanner),
            (MORE_FAKE, self.kb_fake),
            (MORE_GUARD, self.kb_guard),
            (MORE_GRAVE, self.kb_grave),
            (MORE_SYNC_SETTINGS, self.sync_settings),
            (MORE_RESTART, self.restart),
        ]
    }
}

/// The choices for NumLock and Insert, in button order.
const KEY_GUARDS: [hook::KeyGuard; 3] = [
    hook::KeyGuard::Off,
    hook::KeyGuard::Warn,
    hook::KeyGuard::Fix,
];

/// The modes offered for an app on the Apps tab, in button order.
const APP_MODE_CHOICES: [AppMode; 5] = [
    AppMode::Auto,
    AppMode::Suggest,
    AppMode::Manual,
    AppMode::Code,
    AppMode::Off,
];

/// The feedback levels on the Cursor page, in segment order.
const FEEDBACK_LEVELS: [righttype::offer_pill::FeedbackLevel; 3] = [
    righttype::offer_pill::FeedbackLevel::Minimal,
    righttype::offer_pill::FeedbackLevel::Normal,
    righttype::offer_pill::FeedbackLevel::Detailed,
];

/// Where an Apps-table row's mode comes from.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RowSource {
    ForNow,
    Chosen,
    KeyboardOnly,
    Blocked,
    Default,
    Safety,
}

#[derive(Clone)]
struct AppRow {
    exe: String,
    mode: Option<AppMode>,
    source: RowSource,
}

#[derive(Clone, Copy)]
struct SearchEntry {
    title: T,
    sub: T,
    keywords: &'static str,
    page: u8,
    words_tab: Option<usize>,
    adv: bool,
    target_id: fn(&Ids) -> u16,
}

const SEARCH_INDEX: &[SearchEntry] = &[
    SearchEntry { title: T::NavFixing, sub: T::ModeAuto, keywords: "mode auto suggest manual rewrite โหมด อัตโนมัติ แนะนำ กดแก้เอง", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.mode_auto },
    SearchEntry { title: T::SandboxTryTitle, sub: T::SandboxTryHint, keywords: "sandbox try test live typing ทดลอง พิมพ์ ทดสอบ", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.sandbox_fixing },
    SearchEntry { title: T::RowLiveTyping, sub: T::SubLiveTypingShort, keywords: "live real time immediate แก้ทันที ระหว่างพิมพ์", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.live_typing.ctl },
    SearchEntry { title: T::RowSpelling, sub: T::SubSpellingShort, keywords: "spelling typo thai สะกดคำ คำผิด", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.spelling.ctl },
    SearchEntry { title: T::RowAddresses, sub: T::SubAddressesShort, keywords: "url website address email digits เว็บไซต์ อีเมล ตัวเลข", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.kb_addresses.ctl },
    SearchEntry { title: T::RowLearn, sub: T::SubLearnShort, keywords: "learn dictionary words จำคำ พจนานุกรม", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.learn.ctl },
    SearchEntry { title: T::RowFixSentence, sub: T::SubFixSentence, keywords: "sentence reversal undo flip ctrl alt backspace แก้ทั้งประโยค", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.instant_reversal },
    SearchEntry { title: T::RowEnabled, sub: T::SubEnabled, keywords: "enable disable pause master switch เปิด ปิด", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.enabled.ctl },
    SearchEntry { title: T::RowStartup, sub: T::SubStartup, keywords: "startup windows boot autostart เริ่มต้น เปิดพร้อมวินโดวส์", page: PAGE_FIXING, words_tab: None, adv: false, target_id: |i| i.startup.ctl },
    SearchEntry { title: T::RowShortNumbers, sub: T::SubShortNumbersShort, keywords: "numbers thai digits เลขไทย ตัวเลข", page: PAGE_FIXING, words_tab: None, adv: true, target_id: |i| i.kb_short_numbers.ctl },
    SearchEntry { title: T::RowPredict, sub: T::SubPredictShort, keywords: "predict habits เดา คาดเดา", page: PAGE_FIXING, words_tab: None, adv: true, target_id: |i| i.predict.ctl },
    SearchEntry { title: T::RowHyphens, sub: T::SubHyphens, keywords: "hyphen prefix ขีด", page: PAGE_FIXING, words_tab: None, adv: true, target_id: |i| i.hyphens.ctl },
    SearchEntry { title: T::RowEnterGuard, sub: T::SubEnterGuard, keywords: "enter chat send message แชท ส่งข้อความ", page: PAGE_FIXING, words_tab: None, adv: true, target_id: |i| i.enter_guard.ctl },
    SearchEntry { title: T::RowThaiWordDelete, sub: T::SubThaiWordDelete, keywords: "ctrl backspace delete thai word ลบคำ", page: PAGE_FIXING, words_tab: None, adv: true, target_id: |i| i.thai_word_delete.ctl },
    SearchEntry { title: T::RowEffectOnWord, sub: T::SubEffectOnWord, keywords: "effect ink shine underline highlight chip grain fade wipe เอฟเฟกต์ ขีดเส้นใต้ ไฮไลต์ แสงวิ่ง ชิป", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.effect_menu },
    SearchEntry { title: T::OptAccentTheme, sub: T::SubAccentTheme, keywords: "accent color theme indigo teal crimson plum windows สี ธีม", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.accent_menu },
    SearchEntry { title: T::RowCapsuleStyle, sub: T::SubOfferStyle, keywords: "offer capsule solid sheer glass glow pill ทึบ โปร่ง ข้อเสนอ", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.offer_solid },
    SearchEntry { title: T::RowWhenFixed, sub: T::SubWhenFixed, keywords: "feedback minimal normal detailed cursor badge ป้าย ภาษา เคอร์เซอร์", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.fb_segs[1] },
    SearchEntry { title: T::RowSoftClick, sub: T::SubSoftClick, keywords: "sound click audio chime เสียง คลิก", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.audio_click.ctl },
    SearchEntry { title: T::OptOfferSound, sub: T::SubOfferSound, keywords: "offer sound ding ching เสียงข้อเสนอ", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.offer_sound.ctl },
    SearchEntry { title: T::SandboxEffectTitle, sub: T::SandboxEffectHint, keywords: "sandbox effect test auto ลองเอฟเฟกต์", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.sandbox_cursor },
    SearchEntry { title: T::RowComplete, sub: T::SubCompleteShort, keywords: "complete autocomplete tab long word เติมคำยาว", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.complete_thai.ctl },
    SearchEntry { title: T::RowRememberLines, sub: T::SubRememberLinesShort, keywords: "remember phrase sentence line จำบรรทัด วลี", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.remember_lines.ctl },
    SearchEntry { title: T::RowPasswordTag, sub: T::SubPasswordTagShort, keywords: "password pause lock shield รหัสผ่าน", page: PAGE_CURSOR, words_tab: None, adv: false, target_id: |i| i.kb_password_tag.ctl },
    SearchEntry { title: T::RowCaretList, sub: T::SubCaretListShort, keywords: "shift twice caret list emoji รายการข้างเคอร์เซอร์", page: PAGE_CURSOR, words_tab: None, adv: true, target_id: |i| i.kb_caret_list.ctl },
    SearchEntry { title: T::RowGhosts, sub: T::SubGhostsShort, keywords: "ghost symbol dash arrow ตัวช่วยสัญลักษณ์", page: PAGE_CURSOR, words_tab: None, adv: true, target_id: |i| i.kb_ghosts.ctl },
    SearchEntry { title: T::RowCycleChars, sub: T::SubCycleCharsShort, keywords: "cycle character วนตัวอักษร", page: PAGE_CURSOR, words_tab: None, adv: true, target_id: |i| i.kb_cycle.ctl },
    SearchEntry { title: T::RowShowKeys, sub: T::SubShowKeysShort, keywords: "onscreen overlay keycap แสดงปุ่มบนจอ", page: PAGE_CURSOR, words_tab: None, adv: true, target_id: |i| i.kb_show_keys.ctl },
    SearchEntry { title: T::RowRest, sub: T::SubRestShort, keywords: "rest break reminder พักสายตา", page: PAGE_CURSOR, words_tab: None, adv: true, target_id: |i| i.kb_rest.ctl },
    SearchEntry { title: T::HeadShortcuts, sub: T::NoteHotkeys, keywords: "hotkey shortcut key binding flip undo palette map ปุ่มลัด", page: PAGE_KEYBOARD, words_tab: None, adv: false, target_id: |i| i.keys_reset },
    SearchEntry { title: T::RowPaletteDoubleCtrl, sub: T::SubPaletteDoubleCtrlShort, keywords: "double ctrl palette command แตะ ctrl เมนูคำสั่ง", page: PAGE_KEYBOARD, words_tab: None, adv: false, target_id: |i| i.kb_palette_double_ctrl.ctl },
    SearchEntry { title: T::RowShortcutsEnglish, sub: T::SubShortcutsEnglishShort, keywords: "ctrl c v shortcut in thai คัดลอก วาง ภาษาไทย", page: PAGE_KEYBOARD, words_tab: None, adv: false, target_id: |i| i.kb_shortcuts.ctl },
    SearchEntry { title: T::RowHoldAccents, sub: T::SubHoldAccentsShort, keywords: "accent hold key popup กดค้าง วรรณยุกต์", page: PAGE_KEYBOARD, words_tab: None, adv: true, target_id: |i| i.kb_accents.ctl },
    SearchEntry { title: T::RowCtrlHold, sub: T::SubCtrlHoldShort, keywords: "ctrl hold cheat sheet กด ctrl ค้าง", page: PAGE_KEYBOARD, words_tab: None, adv: true, target_id: |i| i.kb_ctrl_hold.ctl },
    SearchEntry { title: T::RowNumLock, sub: T::SubNumLock, keywords: "numlock keypad นัมล็อก", page: PAGE_KEYBOARD, words_tab: None, adv: true, target_id: |i| i.kb_numlock[0] },
    SearchEntry { title: T::RowInsertKey, sub: T::SubInsertKey, keywords: "insert key overtype อินเสิร์ต", page: PAGE_KEYBOARD, words_tab: None, adv: true, target_id: |i| i.kb_insert[0] },
    SearchEntry { title: T::RowScanner, sub: T::SubScannerShort, keywords: "barcode scanner บาร์โค้ด", page: PAGE_KEYBOARD, words_tab: None, adv: true, target_id: |i| i.kb_scanner.ctl },
    SearchEntry { title: T::RowFakeKeyboard, sub: T::SubFakeKeyboardShort, keywords: "fake macro injected keyboard คีย์บอร์ดจำลอง", page: PAGE_KEYBOARD, words_tab: None, adv: true, target_id: |i| i.kb_fake.ctl },
    SearchEntry { title: T::RowCapsMode, sub: T::SubCapsMode, keywords: "capslock caps key switch tap แคปส์ล็อก สลับภาษา", page: PAGE_SWITCHING, words_tab: None, adv: false, target_id: |i| i.kb_caps_menu },
    SearchEntry { title: T::RowGuardSwitch, sub: T::SubGuardSwitchShort, keywords: "stray switch undo ctrl shift alt เผลอกดสลับภาษา", page: PAGE_SWITCHING, words_tab: None, adv: false, target_id: |i| i.kb_guard.ctl },
    SearchEntry { title: T::RowGrave, sub: T::SubGraveShort, keywords: "grave tilde backtick markdown เปลี่ยนภาษา", page: PAGE_SWITCHING, words_tab: None, adv: true, target_id: |i| i.kb_grave.ctl },
    SearchEntry { title: T::NavLearned, sub: T::LearnedIntro, keywords: "learned words import export dictionary คำที่จำ", page: PAGE_WORDS, words_tab: Some(WORDS_TAB_LEARNED), adv: false, target_id: |i| i.learned_word },
    SearchEntry { title: T::HeadRememberedLines, sub: T::SubRememberLinesShort, keywords: "phrases remembered lines วลี บรรทัด", page: PAGE_WORDS, words_tab: Some(WORDS_TAB_LEARNED), adv: false, target_id: |i| i.phrases_table },
    SearchEntry { title: T::RowVocabMedical, sub: T::SubVocabMedical, keywords: "medicine medical drug pharmacy lab ยา แพทย์ เภสัช คลังคำ", page: PAGE_WORDS, words_tab: Some(WORDS_TAB_LEARNED), adv: false, target_id: |i| i.vocab_medical.ctl },
    SearchEntry { title: T::RowVocabChemistry, sub: T::SubVocabChemistry, keywords: "chemistry chemical formula reagent lab เคมี สารเคมี สูตรเคมี คลังคำ", page: PAGE_WORDS, words_tab: Some(WORDS_TAB_LEARNED), adv: false, target_id: |i| i.vocab_chemistry.ctl },
    SearchEntry { title: T::RowVocabTech, sub: T::SubVocabTech, keywords: "tech programming code ai framework shell ไอที โค้ด โปรแกรม คลังคำ", page: PAGE_WORDS, words_tab: Some(WORDS_TAB_LEARNED), adv: false, target_id: |i| i.vocab_tech.ctl },
    SearchEntry { title: T::NavSnippets, sub: T::SnippetsIntro, keywords: "snippet template trigger date macro ข้อความด่วน คำย่อ", page: PAGE_WORDS, words_tab: Some(WORDS_TAB_SNIPPETS), adv: false, target_id: |i| i.snip_trigger },
    SearchEntry { title: T::TabAppsRules, sub: T::AppsIntro, keywords: "apps rules starting keyboard exe exclude ignore built-in แอป โหมด ภาษาเริ่มต้น", page: PAGE_WORDS, words_tab: Some(WORDS_TAB_APPS), adv: false, target_id: |i| i.apps_table },
    SearchEntry { title: T::RowToolClean, sub: T::SubToolClean, keywords: "clean wipe lock keyboard ทำความสะอาด", page: PAGE_TOOLS, words_tab: None, adv: false, target_id: |i| i.tools_clean },
    SearchEntry { title: T::RowToolTest, sub: T::SubToolTest, keywords: "test keys hardware ทดสอบปุ่ม", page: PAGE_TOOLS, words_tab: None, adv: false, target_id: |i| i.tools_test },
    SearchEntry { title: T::RowToolMap, sub: T::SubToolMap, keywords: "keyboard map reference kedmanee pattachote แผนผังแป้นพิมพ์", page: PAGE_TOOLS, words_tab: None, adv: false, target_id: |i| i.tools_map },
    SearchEntry { title: T::RowToolPractice, sub: T::SubToolPractice, keywords: "typing practice lessons wpm speed game ฝึกพิมพ์", page: PAGE_TOOLS, words_tab: None, adv: false, target_id: |i| i.tools_practice },
    SearchEntry { title: T::HeadHealth, sub: T::HealthAllOkTitle, keywords: "health diagnostics system check ตรวจสุขภาพระบบ", page: PAGE_TOOLS, words_tab: None, adv: false, target_id: |i| i.health_again },
    SearchEntry { title: T::RowToolStats, sub: T::SubToolStats, keywords: "statistics metrics chart by app สถิติ", page: PAGE_TOOLS, words_tab: None, adv: false, target_id: |i| i.tools_stats },
    SearchEntry { title: T::NavAbout, sub: T::StatePrivacy, keywords: "privacy offline zero log local about version update ความเป็นส่วนตัว อัปเดต", page: PAGE_PRIVACY, words_tab: None, adv: false, target_id: |i| i.check_updates },
    SearchEntry { title: T::RowSyncSettings, sub: T::SubSyncSettingsShort, keywords: "sync folder cloud onedrive dropbox โฟลเดอร์ ซิงก์", page: PAGE_PRIVACY, words_tab: None, adv: true, target_id: |i| i.sync_folder },
    SearchEntry { title: T::NavActivity, sub: T::SubKeepMessages, keywords: "activity history log messages กิจกรรม ประวัติ ข้อความ", page: PAGE_HELP, words_tab: None, adv: false, target_id: |i| i.activity_table },
    SearchEntry { title: T::RowHelpTour, sub: T::SubHelpTour, keywords: "tour walkthrough guide แนะนำ ทัวร์", page: PAGE_HELP, words_tab: None, adv: false, target_id: |i| i.help_tour },
    SearchEntry { title: T::RowHelpReport, sub: T::SubHelpReport, keywords: "problem report bug diagnostic zip รายงานปัญหา", page: PAGE_HELP, words_tab: None, adv: false, target_id: |i| i.help_report },
    SearchEntry { title: T::HeadSponsor, sub: T::SponsorFreeSub, keywords: "sponsor tip donate promptpay bitcoin lightning สนับสนุน", page: PAGE_HELP, words_tab: None, adv: false, target_id: |i| i.tip_pp },
];

struct SettingsWindow {
    window: nwg::Window,
    surface: Rc<Surface>,
    ids: Ids,
    active_page: Cell<u8>,
    apps: RefCell<Vec<AppRow>>,
    paths: RefCell<std::collections::HashMap<String, String>>,
    words_tab: Cell<usize>,
    show_all_apps: Cell<bool>,
    health_details_open: Cell<bool>,
    confirm_clear: Cell<Option<(u16, std::time::Instant)>>,
    search_hits: RefCell<Vec<SearchEntry>>,
    more_open: RefCell<[bool; MORE_COUNT]>,
    adv_open: RefCell<[bool; 8]>,
    preview_flipped: Cell<bool>,
    last_switch_warn: Cell<bool>,
    last_swatch_dark: Cell<Option<bool>>,
    last_sys_accent: Cell<Option<ui::Rgb>>,
    last_hc: Cell<bool>,
    last_accent: Cell<AccentTemplate>,
    capturing_idx: Cell<Option<usize>>,
    handler: RefCell<Option<nwg::EventHandler>>,
    raw: RefCell<Option<nwg::RawEventHandler>>,
}

/// Open the settings window, or bring the open one forward.
pub fn open() {
    open_on(PAGE_FIXING, None);
}

/// Handle of the open settings window, if any.
pub fn hwnd() -> Option<HWND> {
    let existing = OPEN.load(Ordering::Acquire);
    (existing != 0).then_some(HWND(existing as *mut _))
}

/// Move an open Settings window to `page` (and optional Words sub-tab `tab`),
/// scroll the target control(s) into view, and return the union screen `RECT`
/// for Guided Tour highlights.
pub fn tour_highlight_rect(page: u8, tab: Option<usize>, slot: u8) -> Option<RECT> {
    let page = page.clamp(PAGE_FIXING, PAGE_HELP);
    let mut existing = OPEN.load(Ordering::Acquire);
    if existing == 0 {
        open_on(page, tab);
        existing = OPEN.load(Ordering::Acquire);
        if existing == 0 {
            return None;
        }
    } else {
        unsafe {
            let hwnd = HWND(existing as *mut _);
            if windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
    let hwnd = HWND(existing as *mut _);
    TOUR_TARGET_RECT.with(|r| r.set(None));
    let tab_enc = tab.map_or(0usize, |t| (t + 1) & 0xF);
    let encoded = 100isize + ((tab_enc as isize) << 8) + slot as isize;
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            hwnd,
            WM_NAVIGATE_PAGE,
            WPARAM(page as usize),
            LPARAM(encoded),
        );
        if let Some(rc) = TOUR_TARGET_RECT.with(|r| r.take()) {
            return Some(rc);
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            return Some(rc);
        }
    }
    None
}

/// Open on a given page (1..=8); debug harness use.
#[cfg(debug_assertions)]
pub fn open_page(page: u8) {
    open_on(page.clamp(PAGE_FIXING, PAGE_HELP), None);
}

/// Open on a given page and sub-tab (for example Words tab 1=Snippets, 2=Apps).
#[cfg(debug_assertions)]
pub fn open_page_tab(page: u8, tab: usize) {
    open_on(page.clamp(PAGE_FIXING, PAGE_HELP), Some(tab.min(WORDS_TAB_APPS)));
}

/// Open on the Help and messages page (a click on a pill).
pub fn open_activity() {
    open_on(PAGE_HELP, None);
}

fn adv_header_label(count: usize) -> String {
    let sub = if count == 1 {
        tr(T::AdvCountOne).to_string()
    } else {
        trf(T::AdvCount, &[("n", &count.to_string())])
    };
    format!("{}\t{sub}", tr(T::AdvHeader))
}

fn accent_label(t: AccentTemplate) -> T {
    match t {
        AccentTemplate::Indigo => T::AccentIndigo,
        AccentTemplate::Teal => T::AccentTeal,
        AccentTemplate::Forest => T::AccentForest,
        AccentTemplate::Amber => T::AccentAmber,
        AccentTemplate::Crimson => T::AccentCrimson,
        AccentTemplate::Plum => T::AccentPlum,
        AccentTemplate::System => T::AccentSystem,
    }
}

fn accent_swatch_for(tmpl: AccentTemplate, dark: bool) -> ui::Rgb {
    let sys = (tmpl == AccentTemplate::System)
        .then(ui::windows_accent_rgb)
        .flatten();
    theme::tokens(tmpl, dark, sys).ink
}

fn build_accent_items(dark: bool) -> Vec<MenuItemSpec> {
    AccentTemplate::ALL
        .iter()
        .map(|&tmpl| MenuItemSpec::new(tr(accent_label(tmpl))).swatch(accent_swatch_for(tmpl, dark)))
        .collect()
}

fn build_effect_items() -> Vec<MenuItemSpec> {
    EFFECT_MENU_CHOICES
        .iter()
        .enumerate()
        .map(|(i, opt)| {
            let label = match opt {
                Some(st) => tr(ink_style_label(*st)),
                None => tr(T::InkStyleNone),
            };
            let mut spec = MenuItemSpec::new(label);
            if i == 0 {
                spec = spec.group_header(tr(T::FxGroupStable));
            } else if i == 4 {
                spec = spec
                    .separator_before(true)
                    .group_header(tr(T::FxGroupLab));
            }
            spec
        })
        .collect()
}

fn effect_menu_index() -> usize {
    if !righttype::feedback::liquid_ink() {
        return EFFECT_MENU_CHOICES
            .iter()
            .position(|x| x.is_none())
            .unwrap_or(0);
    }
    let st = righttype::liquid_ink::style();
    EFFECT_MENU_CHOICES
        .iter()
        .position(|&x| x == Some(st))
        .unwrap_or(0)
}

fn build_caps_items() -> Vec<MenuItemSpec> {
    [T::CapsChoiceOff, T::CapsChoiceTap, T::CapsChoiceDisabled]
        .iter()
        .map(|&t| MenuItemSpec::new(tr(t)))
        .collect()
}

fn build_more_row(
    s: &Surface,
    title: T,
    short_sub: Option<T>,
    long_sub: Option<T>,
    ctl: u16,
    page: u8,
) -> MoreRow {
    let bg = pal().surface;
    let title_id = s.label(tr(title), TextStyle::Body, (0, 0, 200, 22), bg, page);
    let sub_id = short_sub.map(|k| s.label(tr(k), TextStyle::Small, (0, 0, 200, 20), bg, page));
    let (btn, body) = match long_sub {
        Some(k) => (
            Some(s.link(tr(T::BtnMore), (0, 0, 60, 24), bg, page)),
            Some(s.label(tr(k), TextStyle::MoreBody, (0, 0, 200, 24), bg, page)),
        ),
        None => (None, None),
    };
    MoreRow {
        title: title_id,
        sub: sub_id,
        btn,
        body,
        ctl,
    }
}

fn build_switch_row(
    s: &Surface,
    title: T,
    short_sub: T,
    long_sub: Option<T>,
    page: u8,
) -> MoreRow {
    let sw = s.switch(
        tr(title),
        tr(T::FigOn),
        tr(T::FigOff),
        (0, 0, 90, 24),
        pal().surface,
        page,
    );
    build_more_row(s, title, Some(short_sub), long_sub, sw, page)
}

fn open_on(page: u8, tab: Option<usize>) {
    let existing = OPEN.load(Ordering::Acquire);
    if existing != 0 {
        unsafe {
            let hwnd = HWND(existing as *mut _);
            let _ = PostMessageW(
                hwnd,
                WM_NAVIGATE_PAGE,
                WPARAM(page as usize),
                LPARAM(tab.map_or(0, |t| (t + 1) as isize)),
            );
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    let started = std::time::Instant::now();
    ui::refresh();

    let mut window = nwg::Window::default();
    let _ = nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW)
        .size((DEFAULT_W, DEFAULT_H))
        .title(tr(T::SettingsTitle))
        .build(&mut window);

    let surface = Surface::attach(&window, 0x5254_0010, Box::new(paint));
    surface.enable_resize(MIN_W, MIN_H);
    surface.enable_scroll_pane();
    let s = &surface;
    let p = pal();
    let pane_bg = p.surface;

    // --- Sidebar (page = 0) ------------------------------------------------
    let brand_title = s.label("RightType", TextStyle::Subtitle, (20, 18, 180, 26), p.bg, 0);
    let brand_tag = s.label(
        tr(T::BrandTagline),
        TextStyle::Small,
        (20, 44, 180, 20),
        p.bg,
        0,
    );
    let search_edit = s.line_edit("", (16, 70, 184, 24), 0);
    let nav_groups = [
        s.label(tr(T::NavGroupTyping), TextStyle::NavGroup, (20, 74, 180, 18), p.bg, 0),
        s.label(tr(T::NavGroupKeys), TextStyle::NavGroup, (20, 160, 180, 18), p.bg, 0),
        s.label(
            tr(T::NavGroupWordsApps),
            TextStyle::NavGroup,
            (20, 246, 180, 18),
            p.bg,
            0,
        ),
        s.label(tr(T::NavGroupAbout), TextStyle::NavGroup, (20, 332, 180, 18), p.bg, 0),
    ];
    let mut nav = [0u16; 8];
    for (i, (label, p_id, icon)) in NAV.iter().enumerate() {
        nav[i] = s.nav(tr(*label), *icon, i == 0, (12, 96 + i as i32 * 34, 192, 32));
        s.set_checked(nav[i], *p_id == page);
    }
    let lang_en = s.segment("English", true, (14, DEFAULT_H - 68, 92, 28), p.inset, 0);
    let lang_th = s.segment("ไทย", false, (108, DEFAULT_H - 68, 92, 28), p.inset, 0);
    let ver_str = trf(T::VersionLabel, &[("v", env!("CARGO_PKG_VERSION"))]);
    let version_lbl = s.label(
        &ver_str,
        TextStyle::Dim,
        (16, DEFAULT_H - 34, 180, 20),
        p.bg,
        0,
    );

    // --- Page 1: Fixing words ----------------------------------------------
    let g = PAGE_FIXING;
    let fixing_title = s.label(tr(T::NavFixing), TextStyle::Title, (0, 0, 400, 36), pane_bg, g);
    let fixing_state = s.label("", TextStyle::State, (0, 0, 400, 24), pane_bg, g);
    let mode_auto = s.segment_icon(
        tr(T::ModeAuto),
        icons::MODE_AUTO,
        true,
        (0, 0, 140, 36),
        p.inset,
        g,
    );
    let mode_suggest = s.segment_icon(
        tr(T::ModeSuggest),
        icons::MODE_SUGGEST,
        false,
        (0, 0, 140, 36),
        p.inset,
        g,
    );
    let mode_manual = s.segment_icon(
        tr(T::ModeManual),
        icons::MODE_MANUAL,
        false,
        (0, 0, 140, 36),
        p.inset,
        g,
    );
    let mode_desc = s.label("", TextStyle::Dim, (0, 0, 500, 40), pane_bg, g);
    let sandbox_fixing_title = s.label(tr(T::SandboxTryTitle), TextStyle::Body, (0, 0, 300, 22), pane_bg, g);
    let sandbox_fixing_sub = s.label(tr(T::SandboxTryHint), TextStyle::Small, (0, 0, 400, 20), pane_bg, g);
    let sandbox_fixing = s.line_edit("", (0, 0, 360, 26), g);

    let sec_what_fixes = s.label(tr(T::HeadWhatFixes), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, g);
    let live_typing = build_switch_row(
        s,
        T::RowLiveTyping,
        T::SubLiveTypingShort,
        Some(T::SubLiveTyping),
        g,
    );
    let spelling = build_switch_row(
        s,
        T::RowSpelling,
        T::SubSpellingShort,
        Some(T::SubSpelling),
        g,
    );
    let kb_addresses = build_switch_row(
        s,
        T::RowAddresses,
        T::SubAddressesShort,
        Some(T::SubAddresses),
        g,
    );
    let learn = build_switch_row(s, T::RowLearn, T::SubLearnShort, Some(T::SubLearn), g);
    let instant_rev_title = s.label(
        tr(T::RowFixSentence),
        TextStyle::Body,
        (0, 0, 300, 22),
        pane_bg,
        g,
    );
    let instant_rev_sub = s.label(
        tr(T::SubFixSentence),
        TextStyle::Small,
        (0, 0, 300, 22),
        pane_bg,
        g,
    );
    let instant_reversal = s.label(
        "Ctrl + Alt + Backspace",
        TextStyle::Keys,
        (0, 0, 220, 26),
        pane_bg,
        g,
    );

    let sec_righttype = s.label(tr(T::HeadRightType), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, g);
    let enabled = build_switch_row(s, T::RowEnabled, T::SubEnabled, None, g);
    let startup = build_switch_row(s, T::RowStartup, T::SubStartup, None, g);

    let adv_fixing = s.fold_header(&adv_header_label(5), false, (0, 0, 400, 44), pane_bg, g);
    let kb_short_numbers = build_switch_row(
        s,
        T::RowShortNumbers,
        T::SubShortNumbersShort,
        Some(T::SubShortNumbers),
        g,
    );
    let predict_sw = s.switch(
        tr(T::RowPredict),
        tr(T::FigOn),
        tr(T::FigOff),
        (0, 0, 90, 24),
        pane_bg,
        g,
    );
    let clear_habits = s.button(tr(T::BtnClearHabits), false, (0, 0, 88, 30), pane_bg, g);
    let predict = build_more_row(
        s,
        T::RowPredict,
        Some(T::SubPredictShort),
        Some(T::SubPredict),
        predict_sw,
        g,
    );
    let hyphens = build_switch_row(s, T::RowHyphens, T::SubHyphens, None, g);
    let enter_guard = build_switch_row(s, T::RowEnterGuard, T::SubEnterGuard, None, g);
    let thai_word_delete = build_switch_row(s, T::RowThaiWordDelete, T::SubThaiWordDelete, None, g);

    // --- Page 2: At the cursor ---------------------------------------------
    let c = PAGE_CURSOR;
    let cursor_title = s.label(tr(T::NavCursor), TextStyle::Title, (0, 0, 400, 36), pane_bg, c);
    let cursor_state = s.label("", TextStyle::State, (0, 0, 400, 24), pane_bg, c);
    let sec_how_much = s.label(tr(T::HeadHowMuch), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, c);
    let fb_title = s.label(tr(T::RowWhenFixed), TextStyle::Body, (0, 0, 300, 22), pane_bg, c);
    let fb_sub = s.label(tr(T::SubWhenFixed), TextStyle::Small, (0, 0, 300, 20), pane_bg, c);
    let fb_segs = [
        s.segment(tr(T::FeedbackLevelMinimal), true, (0, 0, 76, 28), p.inset, c),
        s.segment(tr(T::FeedbackLevelNormal), false, (0, 0, 76, 28), p.inset, c),
        s.segment(tr(T::FeedbackLevelDetailed), false, (0, 0, 76, 28), p.inset, c),
    ];
    let audio_click = build_switch_row(s, T::RowSoftClick, T::SubSoftClick, None, c);
    let offer_sound = build_switch_row(s, T::OptOfferSound, T::SubOfferSound, None, c);

    let sec_look = s.label(tr(T::HeadLook), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, c);
    let accent_title = s.label(tr(T::OptAccentTheme), TextStyle::Body, (0, 0, 300, 22), pane_bg, c);
    let accent_sub = s.label(tr(T::SubAccentTheme), TextStyle::Small, (0, 0, 300, 22), pane_bg, c);
    let initial_dark = ui::is_dark();
    let initial_accent = ui::accent_template();
    let accent_idx = AccentTemplate::ALL
        .iter()
        .position(|&t| t == initial_accent)
        .unwrap_or(0);
    let accent_menu = s.menu_button(
        build_accent_items(initial_dark),
        accent_idx,
        (0, 0, 190, 30),
        pane_bg,
        c,
    );
    let effect_title = s.label(tr(T::RowEffectOnWord), TextStyle::Body, (0, 0, 300, 22), pane_bg, c);
    let effect_sub = s.label(tr(T::SubEffectOnWord), TextStyle::Small, (0, 0, 300, 20), pane_bg, c);
    let effect_menu = s.menu_button(
        build_effect_items(),
        effect_menu_index(),
        (0, 0, 190, 30),
        pane_bg,
        c,
    );
    let offer_style_title = s.label(tr(T::RowCapsuleStyle), TextStyle::Body, (0, 0, 300, 22), pane_bg, c);
    let offer_style_sub = s.label(tr(T::SubOfferStyle), TextStyle::Small, (0, 0, 300, 22), pane_bg, c);
    let offer_solid = s.segment(tr(T::OfferStyleGlow), true, (0, 0, 88, 28), p.inset, c);
    let offer_sheer = s.segment(tr(T::OfferStyleGlass), false, (0, 0, 88, 28), p.inset, c);
    let sandbox_cursor_title = s.label(tr(T::SandboxEffectTitle), TextStyle::Body, (0, 0, 300, 22), pane_bg, c);
    let sandbox_cursor_sub = s.label(tr(T::SandboxEffectHint), TextStyle::Small, (0, 0, 400, 20), pane_bg, c);
    let sandbox_cursor = s.line_edit("", (0, 0, 360, 26), c);
    let preview_replay = s.link(tr(T::BtnPlayAgain), (0, 0, 100, 24), pane_bg, c);
    let hold_lbl = tr(if initial_dark {
        T::BtnHoldLight
    } else {
        T::BtnHoldDark
    });
    let preview_hold = s.hold_button(hold_lbl, (0, 0, 180, 26), pane_bg, c);

    let sec_also_cursor = s.label(tr(T::HeadAlsoCursor), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, c);
    let complete_thai = build_switch_row(s, T::RowComplete, T::SubCompleteShort, Some(T::SubComplete), c);
    let remember_sw = s.switch(
        tr(T::RowRememberLines),
        tr(T::FigOn),
        tr(T::FigOff),
        (0, 0, 90, 24),
        pane_bg,
        c,
    );
    let edit_phrases = s.button(tr(T::BtnViewRememberedLines), false, (0, 0, 110, 30), pane_bg, c);
    let remember_lines = build_more_row(
        s,
        T::RowRememberLines,
        Some(T::SubRememberLinesShort),
        Some(T::SubRememberLines),
        remember_sw,
        c,
    );
    let kb_password_tag = build_switch_row(
        s,
        T::RowPasswordTag,
        T::SubPasswordTagShort,
        Some(T::SubPasswordTag),
        c,
    );

    let adv_cursor = s.fold_header(&adv_header_label(5), false, (0, 0, 400, 44), pane_bg, c);
    let kb_caret_list = build_switch_row(s, T::RowCaretList, T::SubCaretListShort, Some(T::SubCaretList), c);
    let kb_ghosts = build_switch_row(s, T::RowGhosts, T::SubGhostsShort, Some(T::SubGhosts), c);
    let kb_cycle = build_switch_row(s, T::RowCycleChars, T::SubCycleCharsShort, Some(T::SubCycleChars), c);
    let kb_show_keys = build_switch_row(s, T::RowShowKeys, T::SubShowKeysShort, Some(T::SubShowKeys), c);
    let kb_rest = build_switch_row(s, T::RowRest, T::SubRestShort, Some(T::SubRest), c);

    // --- Page 3: Keyboard and shortcuts ------------------------------------
    let k = PAGE_KEYBOARD;
    let keyboard_title = s.label(
        tr(T::NavKeyboardShortcuts),
        TextStyle::Title,
        (0, 0, 400, 36),
        pane_bg,
        k,
    );
    let kb_detected = s.label(&detected_keyboards_line(), TextStyle::BodyStrong, (0, 0, 400, 24), p.bg, k);
    let kb_note = s.label(tr(T::NoteKeyboards), TextStyle::Small, (0, 0, 500, 36), p.bg, k);
    let sec_shortcuts = s.label(tr(T::HeadShortcuts), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, k);
    let mut key_titles = Vec::new();
    let mut key_caps = Vec::new();
    let mut key_buttons = Vec::new();
    let mut key_clear_buttons = Vec::new();
    for (label, keys) in hotkey_rows() {
        key_titles.push(s.label(tr(label), TextStyle::Body, (0, 0, 260, 22), pane_bg, k));
        key_caps.push(s.label(&keys, TextStyle::Keys, (0, 0, 200, 26), pane_bg, k));
        key_buttons.push(s.button(tr(T::BtnChange), false, (0, 0, 82, 30), pane_bg, k));
        key_clear_buttons.push(s.button(tr(T::BtnClearKey), false, (0, 0, 56, 30), pane_bg, k));
    }
    let keys_status = s.label(tr(T::NoteHotkeys), TextStyle::Small, (0, 0, 400, 24), pane_bg, k);
    let keys_reset = s.button(tr(T::BtnResetKeys), false, (0, 0, 120, 30), pane_bg, k);
    let kb_palette_double_ctrl = build_switch_row(
        s,
        T::RowPaletteDoubleCtrl,
        T::SubPaletteDoubleCtrlShort,
        None,
        k,
    );
    let sec_thai_on = s.label(tr(T::HeadThaiOn), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, k);
    let kb_shortcuts = build_switch_row(
        s,
        T::RowShortcutsEnglish,
        T::SubShortcutsEnglishShort,
        Some(T::SubShortcutsEnglish),
        k,
    );

    let adv_keyboard = s.fold_header(&adv_header_label(6), false, (0, 0, 400, 44), pane_bg, k);
    let kb_accents = build_switch_row(s, T::RowHoldAccents, T::SubHoldAccentsShort, Some(T::SubHoldAccents), k);
    let kb_ctrl_hold = build_switch_row(s, T::RowCtrlHold, T::SubCtrlHoldShort, Some(T::SubCtrlHold), k);
    let kb_numlock_title = s.label(tr(T::RowNumLock), TextStyle::Body, (0, 0, 300, 22), pane_bg, k);
    let kb_numlock_sub = s.label(tr(T::SubNumLock), TextStyle::Small, (0, 0, 300, 20), pane_bg, k);
    let kb_numlock = [
        s.segment(tr(T::GuardOff), true, (0, 0, 68, 28), p.inset, k),
        s.segment(tr(T::GuardWarn), false, (0, 0, 68, 28), p.inset, k),
        s.segment(tr(T::GuardFix), false, (0, 0, 68, 28), p.inset, k),
    ];
    let kb_insert_title = s.label(tr(T::RowInsertKey), TextStyle::Body, (0, 0, 300, 22), pane_bg, k);
    let kb_insert_sub = s.label(tr(T::SubInsertKey), TextStyle::Small, (0, 0, 300, 20), pane_bg, k);
    let kb_insert = [
        s.segment(tr(T::GuardOff), true, (0, 0, 68, 28), p.inset, k),
        s.segment(tr(T::GuardWarn), false, (0, 0, 68, 28), p.inset, k),
        s.segment(tr(T::GuardBlock), false, (0, 0, 68, 28), p.inset, k),
    ];
    let kb_scanner = build_switch_row(s, T::RowScanner, T::SubScannerShort, Some(T::SubScanner), k);
    let kb_fake = build_switch_row(s, T::RowFakeKeyboard, T::SubFakeKeyboardShort, Some(T::SubFakeKeyboard), k);

    // --- Page 4: Switching language ----------------------------------------
    let swp = PAGE_SWITCHING;
    let switching_title = s.label(tr(T::NavSwitching), TextStyle::Title, (0, 0, 400, 36), pane_bg, swp);
    let switching_state = s.label("", TextStyle::State, (0, 0, 400, 24), pane_bg, swp);
    let sec_caps_key = s.label(tr(T::HeadCapsKey), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, swp);
    let kb_caps_title = s.label(tr(T::RowCapsMode), TextStyle::Body, (0, 0, 300, 22), pane_bg, swp);
    let kb_caps_sub = s.label(tr(T::SubCapsMode), TextStyle::Small, (0, 0, 300, 20), pane_bg, swp);
    let caps_mode_idx = CAPS_MODES
        .iter()
        .position(|&m| m == hook::caps_mode())
        .unwrap_or(0);
    let kb_caps_menu = s.menu_button(build_caps_items(), caps_mode_idx, (0, 0, 200, 30), pane_bg, swp);
    let kb_caps_hold_title = s.label(tr(T::RowCapsHold), TextStyle::Body, (0, 0, 300, 22), pane_bg, swp);
    let kb_caps_hold_sub = s.label(tr(T::SubCapsHold), TextStyle::Small, (0, 0, 300, 20), pane_bg, swp);
    let kb_caps_hold = [
        s.segment(tr(T::HoldShort), true, (0, 0, 68, 28), p.inset, swp),
        s.segment(tr(T::HoldMedium), false, (0, 0, 68, 28), p.inset, swp),
        s.segment(tr(T::HoldLong), false, (0, 0, 68, 28), p.inset, swp),
    ];
    let sec_stray_switch = s.label(
        tr(T::HeadStraySwitch),
        TextStyle::BodyStrong,
        (0, 0, 300, 22),
        pane_bg,
        swp,
    );
    let kb_guard = build_switch_row(
        s,
        T::RowGuardSwitch,
        T::SubGuardSwitchShort,
        Some(T::SubGuardSwitch),
        swp,
    );
    let initial_warn = show_switch_warning(crate::health::windows_switch_key(), hook::grave_types());
    let adv_switching = s.fold_header(&adv_header_label(2), initial_warn, (0, 0, 400, 44), pane_bg, swp);
    let kb_grave = build_switch_row(s, T::RowGrave, T::SubGraveShort, Some(T::SubGrave), swp);
    let kb_win_warn_title = s.label(
        tr(T::RowSwitchWarningTitle),
        TextStyle::WarningTitle,
        (0, 0, 300, 22),
        p.attention_fill,
        swp,
    );
    let kb_win_warn_sub = s.label(
        tr(T::RowSwitchWarningSub),
        TextStyle::WarningBody,
        (0, 0, 300, 22),
        p.attention_fill,
        swp,
    );
    let kb_win_fix = s.button(tr(T::BtnUseAltShift), false, (0, 0, 140, 30), p.attention_fill, swp);
    let kb_win_key = s.label("", TextStyle::Dim, (0, 0, 400, 22), p.bg, swp);

    // --- Page 5: Your words and apps ---------------------------------------
    let wp = PAGE_WORDS;
    let words_title = s.label(tr(T::NavWordsApps), TextStyle::Title, (0, 0, 400, 36), pane_bg, wp);
    let words_state = s.label("", TextStyle::State, (0, 0, 400, 24), pane_bg, wp);
    let words_tabs = [
        s.segment(tr(T::NavLearned), true, (0, 0, 150, 34), p.inset, wp),
        s.segment(tr(T::NavSnippets), false, (0, 0, 150, 34), p.inset, wp),
        s.segment(tr(T::TabAppsRules), false, (0, 0, 150, 34), p.inset, wp),
    ];
    let words_tab_desc = s.label(tr(T::LearnedIntro), TextStyle::Small, (0, 0, 500, 36), pane_bg, wp);

    // Tab 0: Learned words + Remembered lines
    let learned_table = s.table(&[(tr(T::ColWord), 340), (tr(T::ColKeyboard), 150)], (0, 0, 500, 196), wp);
    let learned_word_lbl = s.label(tr(T::ColWord), TextStyle::Small, (0, 0, 150, 18), pane_bg, wp);
    let learned_word = s.line_edit("", (0, 0, 240, 24), wp);
    let learned_add = s.button_icon(tr(T::BtnAddWord), icons::ADD, true, (0, 0, 92, 30), pane_bg, wp);
    let import_learned = s.button_icon(tr(T::BtnImport), icons::IMPORT, false, (0, 0, 98, 30), pane_bg, wp);
    let export_learned = s.button_icon(tr(T::BtnExport), icons::EXPORT, false, (0, 0, 98, 30), pane_bg, wp);
    let learned_remove = s.button_icon(tr(T::BtnRemoveApp), icons::REMOVE, false, (0, 0, 96, 30), pane_bg, wp);
    let clear_learned = s.button_icon(tr(T::BtnClearAll), icons::REMOVE, false, (0, 0, 114, 30), pane_bg, wp);
    let learned_status = s.label("", TextStyle::Small, (0, 0, 400, 22), pane_bg, wp);
    let sec_phrases = s.label(tr(T::HeadRememberedLines), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, wp);
    let phrases_table = s.table(&[(tr(T::ColLine), 500)], (0, 0, 500, 168), wp);
    let phrases_status = s.label("", TextStyle::Small, (0, 0, 400, 22), pane_bg, wp);
    let phrases_remove = s.button_icon(tr(T::BtnRemoveApp), icons::REMOVE, false, (0, 0, 100, 30), pane_bg, wp);
    let phrases_clear = s.button_icon(tr(T::BtnClearAll), icons::REMOVE, false, (0, 0, 116, 30), pane_bg, wp);
    let sec_vocab_packs = s.label(tr(T::HeadVocabPacks), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, wp);
    let vocab_medical = build_switch_row(s, T::RowVocabMedical, T::SubVocabMedical, None, wp);
    let vocab_chemistry = build_switch_row(s, T::RowVocabChemistry, T::SubVocabChemistry, None, wp);
    let vocab_tech = build_switch_row(s, T::RowVocabTech, T::SubVocabTech, None, wp);

    // Tab 1: Snippets
    let snip_table = s.table(
        &[
            (tr(T::ColTrigger), 110),
            (tr(T::ColText), 270),
            (tr(T::ColKeyboard), 110),
        ],
        (0, 0, 500, 196),
        wp,
    );
    let snip_trigger_lbl = s.label(tr(T::ColTrigger), TextStyle::Small, (0, 0, 150, 18), pane_bg, wp);
    let snip_trigger = s.line_edit("", (0, 0, 200, 24), wp);
    let snip_text_lbl = s.label(tr(T::ColText), TextStyle::Small, (0, 0, 150, 18), pane_bg, wp);
    let snip_text = s.edit("", (0, 0, 400, 60), wp);
    let snip_scope_lbl = s.label(tr(T::ColKeyboard), TextStyle::Body, (0, 0, 160, 22), pane_bg, wp);
    let snip_scope = [
        s.segment(tr(T::ScopeThai), true, (0, 0, 74, 28), p.inset, wp),
        s.segment(tr(T::ScopeEnglish), false, (0, 0, 88, 28), p.inset, wp),
        s.segment(tr(T::ScopeEither), false, (0, 0, 64, 28), p.inset, wp),
        s.segment(tr(T::ScopeTypo), false, (0, 0, 74, 28), p.inset, wp),
    ];
    let snip_new = s.button_icon(tr(T::BtnNewSnippet), icons::ADD, false, (0, 0, 96, 30), pane_bg, wp);
    let snip_date = s.button_icon(tr(T::BtnInsertDate), icons::CALENDAR, false, (0, 0, 120, 30), pane_bg, wp);
    let snip_save = s.button_icon(tr(T::BtnSaveSnippet), icons::SAVE, true, (0, 0, 112, 30), pane_bg, wp);
    let snip_remove = s.button_icon(tr(T::BtnRemoveApp), icons::REMOVE, false, (0, 0, 100, 30), pane_bg, wp);
    let snip_status = s.label("", TextStyle::Small, (0, 0, 400, 22), pane_bg, wp);
    let snip_note = s.label(tr(T::SnippetsNote), TextStyle::Small, (0, 0, 500, 44), p.bg, wp);

    // Tab 2: Apps & rules
    let apps_filter_mine = s.segment(tr(T::AppsFilterMine), true, (0, 0, 140, 30), p.inset, wp);
    let apps_filter_all = s.segment(tr(T::AppsFilterAll), false, (0, 0, 140, 30), p.inset, wp);
    let apps_table = s.table(
        &[
            (tr(T::ColApp), 124),
            (tr(T::ColMode), 90),
            (tr(T::ColKeyboard), 100),
            (tr(T::ColSetBy), 134),
            (tr(T::ColWhere), 152),
        ],
        (0, 0, 500, 200),
        wp,
    );
    let apps_mode_lbl = s.label(tr(T::AppsModeHeading), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, wp);
    let app_seg = [
        s.segment_icon(tr(crate::tray::app_mode_name(APP_MODE_CHOICES[0])), icons::MODE_AUTO, true, (0, 0, 96, 34), p.inset, wp),
        s.segment_icon(tr(crate::tray::app_mode_name(APP_MODE_CHOICES[1])), icons::MODE_SUGGEST, false, (0, 0, 96, 34), p.inset, wp),
        s.segment_icon(tr(crate::tray::app_mode_name(APP_MODE_CHOICES[2])), icons::MODE_MANUAL, false, (0, 0, 96, 34), p.inset, wp),
        s.segment_icon(tr(crate::tray::app_mode_name(APP_MODE_CHOICES[3])), icons::MODE_CODE, false, (0, 0, 96, 34), p.inset, wp),
        s.segment_icon(tr(crate::tray::app_mode_name(APP_MODE_CHOICES[4])), icons::MODE_OFF, false, (0, 0, 96, 34), p.inset, wp),
    ];
    let apps_kb_lbl = s.label(tr(T::AppsStartKbHeading), TextStyle::Body, (0, 0, 220, 22), pane_bg, wp);
    let apps_kb_seg = [
        s.segment(tr(T::KbDefault), true, (0, 0, 108, 28), p.inset, wp),
        s.segment(tr(T::KbEnglish), false, (0, 0, 86, 28), p.inset, wp),
        s.segment(tr(T::KbThai), false, (0, 0, 82, 28), p.inset, wp),
    ];
    let apps_status = s.label("", TextStyle::Small, (0, 0, 500, 22), pane_bg, wp);
    let apps_add = s.button_icon(tr(T::BtnAddApp), icons::ADD, false, (0, 0, 176, 30), pane_bg, wp);
    let apps_browse = s.button_icon(tr(T::BtnBrowseExe), icons::FOLDER, false, (0, 0, 134, 30), pane_bg, wp);
    let apps_keep = s.button_icon(tr(T::BtnKeepMode), icons::PIN, false, (0, 0, 132, 30), pane_bg, wp);
    let apps_remove = s.button_icon(tr(T::BtnRemoveApp), icons::REMOVE, false, (0, 0, 108, 30), pane_bg, wp);
    let apps_blocked_note = s.label(tr(T::BlockedAlways), TextStyle::Small, (0, 0, 500, 36), p.bg, wp);

    // --- Page 6: Tools -----------------------------------------------------
    let tp = PAGE_TOOLS;
    let tools_title = s.label(tr(T::NavTools), TextStyle::Title, (0, 0, 400, 36), pane_bg, tp);
    let tools_state = s.label("", TextStyle::State, (0, 0, 400, 24), pane_bg, tp);
    let sec_your_kb = s.label(tr(T::HeadYourKeyboard), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, tp);
    let tool_clean_title = s.label(tr(T::RowToolClean), TextStyle::Body, (0, 0, 240, 22), pane_bg, tp);
    let tool_clean_sub = s.label(tr(T::SubToolClean), TextStyle::Small, (0, 0, 240, 20), pane_bg, tp);
    let tools_clean = s.button(tr(T::BtnLockKeys), false, (0, 0, 108, 30), pane_bg, tp);
    let tool_test_title = s.label(tr(T::RowToolTest), TextStyle::Body, (0, 0, 240, 22), pane_bg, tp);
    let tool_test_sub = s.label(tr(T::SubToolTest), TextStyle::Small, (0, 0, 240, 20), pane_bg, tp);
    let tools_test = s.button(tr(T::BtnOpen), false, (0, 0, 92, 30), pane_bg, tp);
    let tool_map_title = s.label(tr(T::RowToolMap), TextStyle::Body, (0, 0, 240, 22), pane_bg, tp);
    let tool_map_sub = s.label(tr(T::SubToolMap), TextStyle::Small, (0, 0, 240, 20), pane_bg, tp);
    let tools_map = s.button(tr(T::BtnOpen), false, (0, 0, 92, 30), pane_bg, tp);
    let tool_practice_title = s.label(tr(T::RowToolPractice), TextStyle::Body, (0, 0, 240, 22), pane_bg, tp);
    let tool_practice_sub = s.label(tr(T::SubToolPractice), TextStyle::Small, (0, 0, 240, 20), pane_bg, tp);
    let tools_practice = s.button(tr(T::BtnOpen), false, (0, 0, 92, 30), pane_bg, tp);

    let sec_health = s.label(tr(T::HeadHealth), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, tp);
    let health_summary_title = s.label(tr(T::HealthAllOkTitle), TextStyle::BodyStrong, (0, 0, 300, 22), p.bg, tp);
    let health_summary_sub = s.label("", TextStyle::Small, (0, 0, 300, 20), p.bg, tp);
    let health_details_btn = s.button(tr(T::HealthShowDetails), false, (0, 0, 112, 30), p.bg, tp);
    let health_again = s.button_icon(tr(T::BtnCheckAgain), icons::REFRESH, false, (0, 0, 136, 30), p.bg, tp);
    let init_checks = crate::health::run();
    let mut health_title = [0u16; crate::health::COUNT];
    let mut health_status = [0u16; crate::health::COUNT];
    let mut health_fix = [0u16; crate::health::COUNT];
    for (i, check) in init_checks.iter().enumerate().take(crate::health::COUNT) {
        let style = if check.ok { TextStyle::Body } else { TextStyle::WarningTitle };
        health_title[i] = s.label(tr(check.title), style, (0, 0, 300, 22), pane_bg, tp);
        health_status[i] = s.label(&check.status, TextStyle::Small, (0, 0, 300, 22), pane_bg, tp);
        let fix_lbl = check.fix.as_ref().map(|(l, _)| tr(*l)).unwrap_or("");
        health_fix[i] = s.button(fix_lbl, false, (0, 0, 128, 30), pane_bg, tp);
    }

    let sec_stats = s.label(tr(T::TrayStats).trim_end_matches('…'), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, tp);
    let stats_title = s.label(tr(T::RowToolStats), TextStyle::Body, (0, 0, 260, 22), pane_bg, tp);
    let stats_sub = s.label(tr(T::SubToolStats), TextStyle::Small, (0, 0, 260, 22), pane_bg, tp);
    let tools_stats = s.button(tr(T::BtnOpen), false, (0, 0, 88, 30), pane_bg, tp);
    let tools_by_app = s.button(tr(T::ByAppButton), false, (0, 0, 96, 30), pane_bg, tp);

    // --- Page 7: Privacy ---------------------------------------------------
    let pr = PAGE_PRIVACY;
    let privacy_title = s.label(tr(T::NavAbout), TextStyle::Title, (0, 0, 400, 36), pane_bg, pr);
    let privacy_state = s.label(tr(T::StatePrivacy), TextStyle::State, (0, 0, 400, 24), pane_bg, pr);
    let sec_promises = s.label(tr(T::HeadPromises), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, pr);
    let priv1_title = s.label(tr(T::Privacy1), TextStyle::Body, (0, 0, 300, 22), pane_bg, pr);
    let priv1_sub = s.label(tr(T::SubPrivacy1), TextStyle::Small, (0, 0, 300, 22), pane_bg, pr);
    let priv2_title = s.label(tr(T::Privacy2), TextStyle::Body, (0, 0, 300, 22), pane_bg, pr);
    let priv2_sub = s.label(tr(T::SubPrivacy2), TextStyle::Small, (0, 0, 300, 22), pane_bg, pr);
    let priv3_title = s.label(tr(T::Privacy3), TextStyle::Body, (0, 0, 300, 22), pane_bg, pr);
    let priv3_sub = s.label(tr(T::SubPrivacy3), TextStyle::Small, (0, 0, 300, 22), pane_bg, pr);
    let edit_learned = s.button(tr(T::BtnEditLearned), false, (0, 0, 100, 30), pane_bg, pr);

    let sec_about = s.label(tr(T::HeadAbout), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, pr);
    let about_ver_text = trf(T::AboutVersion, &[("v", env!("CARGO_PKG_VERSION"))]);
    let about_ver_title = s.label(&about_ver_text, TextStyle::BodyStrong, (0, 0, 240, 22), p.bg, pr);
    let about_license = s.label(tr(T::PrivacyLicense), TextStyle::Small, (0, 0, 260, 22), p.bg, pr);
    let check_updates = s.button_icon(tr(T::BtnCheckUpdates), icons::REFRESH, false, (0, 0, 150, 30), p.bg, pr);
    let link_github = s.button_icon(tr(T::BtnGitHub), icons::OPEN_LINK, false, (0, 0, 96, 30), p.bg, pr);
    let about_autocorrect = ui::windows_autocorrects().then(|| {
        s.label(
            tr(T::AboutWindowsAutocorrect),
            TextStyle::WarningBody,
            (0, 0, 500, 36),
            p.attention_fill,
            pr,
        )
    });

    let adv_privacy = s.fold_header(&adv_header_label(3), false, (0, 0, 400, 44), pane_bg, pr);
    let folder_label = s.label("", TextStyle::Small, (0, 0, 260, 24), pane_bg, pr);
    let sync_folder = s.button_icon(tr(T::BtnSyncFolder), icons::FOLDER, false, (0, 0, 130, 30), pane_bg, pr);
    let this_pc = s.button(tr(T::BtnThisPc), false, (0, 0, 104, 30), pane_bg, pr);
    let privacy_status = s.label("", TextStyle::Small, (0, 0, 400, 22), pane_bg, pr);
    let sync_settings = build_switch_row(
        s,
        T::RowSyncSettings,
        T::SubSyncSettingsShort,
        Some(T::SubSyncSettings),
        pr,
    );
    let restart = build_switch_row(s, T::RowRestart, T::SubRestartShort, Some(T::SubRestart), pr);

    // --- Page 8: Help and messages -----------------------------------------
    let hp = PAGE_HELP;
    let help_title = s.label(tr(T::NavHelpMessages), TextStyle::Title, (0, 0, 400, 36), pane_bg, hp);
    let help_state = s.label("", TextStyle::State, (0, 0, 400, 24), pane_bg, hp);
    let sec_activity = s.label(tr(T::NavActivity), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, hp);
    let activity_keep = build_switch_row(s, T::RowKeepMessages, T::SubKeepMessages, None, hp);
    let activity_table = s.table(
        &[
            (tr(T::ColWhen), 64),
            (tr(T::ColKind), 88),
            (tr(T::ColMessage), 340),
        ],
        (0, 0, 500, 210),
        hp,
    );
    let activity_status = s.label("", TextStyle::Small, (0, 0, 300, 22), pane_bg, hp);
    let activity_clear = s.button_icon(tr(T::BtnClearAll), icons::REMOVE, false, (0, 0, 116, 30), pane_bg, hp);

    let sec_help = s.label(tr(T::HeadHelp), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, hp);
    let tour_title = s.label(tr(T::RowHelpTour), TextStyle::Body, (0, 0, 280, 22), pane_bg, hp);
    let tour_sub = s.label(tr(T::SubHelpTour), TextStyle::Small, (0, 0, 280, 22), pane_bg, hp);
    let help_tour = s.button(tr(T::BtnStartTour), false, (0, 0, 88, 30), pane_bg, hp);
    let hotkeys_win_title = s.label(tr(T::RowHelpHotkeys), TextStyle::Body, (0, 0, 280, 22), pane_bg, hp);
    let hotkeys_win_sub = s.label(tr(T::SubHelpHotkeys), TextStyle::Small, (0, 0, 280, 22), pane_bg, hp);
    let help_hotkeys = s.button(tr(T::BtnOpen), false, (0, 0, 88, 30), pane_bg, hp);
    let report_title = s.label(tr(T::RowHelpReport), TextStyle::Body, (0, 0, 280, 22), pane_bg, hp);
    let report_sub = s.label(tr(T::SubHelpReport), TextStyle::Small, (0, 0, 280, 22), pane_bg, hp);
    let help_report = s.button(tr(T::BtnSaveReport), false, (0, 0, 88, 30), pane_bg, hp);

    let sec_sponsor = s.label(tr(T::HeadSponsor), TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, hp);
    let sponsor_free_title = s.label(tr(T::SponsorFreeHead), TextStyle::BodyStrong, (0, 0, 280, 22), p.bg, hp);
    let sponsor_free_sub = s.label(tr(T::SponsorFreeSub), TextStyle::Small, (0, 0, 280, 24), p.bg, hp);
    let sponsor_github = s.button_icon(tr(T::BtnGitHub), icons::OPEN_LINK, false, (0, 0, 96, 30), p.bg, hp);
    let tip_pp = s.segment("PromptPay", true, (0, 0, 100, 32), p.inset, hp);
    let tip_ln = s.segment("Lightning", false, (0, 0, 100, 32), p.inset, hp);
    let tip_onchain = s.segment("Bitcoin", false, (0, 0, 100, 32), p.inset, hp);
    let tip_desc = s.label(tr(T::SponsorPpDesc), TextStyle::Small, (0, 0, 400, 22), pane_bg, hp);
    let tip_address = s.label(
        PROMPTPAY_DISPLAY,
        TextStyle::SmallMiddle,
        (0, 0, 320, 36),
        p.inset,
        hp,
    );
    let tip_copy = s.button_icon(tr(T::BtnCopy), icons::COPY, false, (0, 0, 92, 30), pane_bg, hp);
    let tip_qr_note = s.label(tr(T::SponsorQrNote), TextStyle::Small, (0, 0, 480, 30), p.bg, hp);

    // --- Virtual Search Results Page (PAGE_SEARCH) ------------------------
    let sp = PAGE_SEARCH;
    let search_title = s.label(tr(T::SearchHeading), TextStyle::Title, (0, 0, 400, 36), pane_bg, sp);
    let search_state = s.label("", TextStyle::State, (0, 0, 400, 24), pane_bg, sp);
    let search_empty = s.label(tr(T::SearchEmpty), TextStyle::Dim, (0, 0, 480, 36), pane_bg, sp);
    let mut search_res_title = [0u16; SEARCH_MAX_RESULTS];
    let mut search_res_sub = [0u16; SEARCH_MAX_RESULTS];
    let mut search_res_btn = [0u16; SEARCH_MAX_RESULTS];
    for idx in 0..SEARCH_MAX_RESULTS {
        search_res_title[idx] = s.label("", TextStyle::BodyStrong, (0, 0, 300, 22), pane_bg, sp);
        search_res_sub[idx] = s.label("", TextStyle::Small, (0, 0, 320, 20), pane_bg, sp);
        search_res_btn[idx] = s.button(tr(T::BtnOpen), false, (0, 0, 140, 30), pane_bg, sp);
    }

    let ids = Ids {
        brand_title,
        brand_tag,
        search_edit,
        nav_groups,
        nav,
        lang_en,
        lang_th,
        version_lbl,
        search_title,
        search_state,
        search_empty,
        search_res_title,
        search_res_sub,
        search_res_btn,
        fixing_title,
        fixing_state,
        mode_auto,
        mode_suggest,
        mode_manual,
        mode_desc,
        sandbox_fixing_title,
        sandbox_fixing_sub,
        sandbox_fixing,
        sec_what_fixes,
        live_typing,
        spelling,
        kb_addresses,
        learn,
        instant_rev_title,
        instant_rev_sub,
        instant_reversal,
        sec_righttype,
        enabled,
        startup,
        adv_fixing,
        kb_short_numbers,
        predict,
        clear_habits,
        hyphens,
        enter_guard,
        thai_word_delete,
        cursor_title,
        cursor_state,
        sec_how_much,
        fb_title,
        fb_sub,
        fb_segs,
        audio_click,
        offer_sound,
        sec_look,
        accent_title,
        accent_sub,
        accent_menu,
        effect_title,
        effect_sub,
        effect_menu,
        offer_style_title,
        offer_style_sub,
        offer_solid,
        offer_sheer,
        sandbox_cursor_title,
        sandbox_cursor_sub,
        sandbox_cursor,
        preview_replay,
        preview_hold,
        sec_also_cursor,
        complete_thai,
        remember_lines,
        edit_phrases,
        kb_password_tag,
        adv_cursor,
        kb_caret_list,
        kb_ghosts,
        kb_cycle,
        kb_show_keys,
        kb_rest,
        keyboard_title,
        kb_detected,
        kb_note,
        sec_shortcuts,
        key_titles,
        key_caps,
        key_buttons,
        key_clear_buttons,
        keys_status,
        keys_reset,
        kb_palette_double_ctrl,
        sec_thai_on,
        kb_shortcuts,
        adv_keyboard,
        kb_accents,
        kb_ctrl_hold,
        kb_numlock_title,
        kb_numlock_sub,
        kb_numlock,
        kb_insert_title,
        kb_insert_sub,
        kb_insert,
        kb_scanner,
        kb_fake,
        switching_title,
        switching_state,
        sec_caps_key,
        kb_caps_title,
        kb_caps_sub,
        kb_caps_menu,
        kb_caps_hold_title,
        kb_caps_hold_sub,
        kb_caps_hold,
        sec_stray_switch,
        kb_guard,
        adv_switching,
        kb_grave,
        kb_win_warn_title,
        kb_win_warn_sub,
        kb_win_fix,
        kb_win_key,
        words_title,
        words_state,
        words_tabs,
        words_tab_desc,
        learned_table,
        learned_word_lbl,
        learned_word,
        learned_add,
        import_learned,
        export_learned,
        learned_remove,
        clear_learned,
        learned_status,
        sec_phrases,
        phrases_table,
        phrases_status,
        phrases_remove,
        phrases_clear,
        sec_vocab_packs,
        vocab_medical,
        vocab_chemistry,
        vocab_tech,
        snip_table,
        snip_trigger_lbl,
        snip_trigger,
        snip_text_lbl,
        snip_text,
        snip_scope_lbl,
        snip_scope,
        snip_new,
        snip_date,
        snip_save,
        snip_remove,
        snip_status,
        snip_note,
        apps_filter_mine,
        apps_filter_all,
        apps_table,
        apps_mode_lbl,
        app_seg,
        apps_kb_lbl,
        apps_kb_seg,
        apps_status,
        apps_add,
        apps_browse,
        apps_keep,
        apps_remove,
        apps_blocked_note,
        tools_title,
        tools_state,
        sec_your_kb,
        tool_clean_title,
        tool_clean_sub,
        tools_clean,
        tool_test_title,
        tool_test_sub,
        tools_test,
        tool_map_title,
        tool_map_sub,
        tools_map,
        tool_practice_title,
        tool_practice_sub,
        tools_practice,
        sec_health,
        health_summary_title,
        health_summary_sub,
        health_details_btn,
        health_again,
        health_title,
        health_status,
        health_fix,
        sec_stats,
        stats_title,
        stats_sub,
        tools_stats,
        tools_by_app,
        privacy_title,
        privacy_state,
        sec_promises,
        priv1_title,
        priv1_sub,
        priv2_title,
        priv2_sub,
        priv3_title,
        priv3_sub,
        edit_learned,
        sec_about,
        about_ver_title,
        about_license,
        check_updates,
        link_github,
        about_autocorrect,
        adv_privacy,
        folder_label,
        sync_folder,
        this_pc,
        privacy_status,
        sync_settings,
        restart,
        help_title,
        help_state,
        sec_activity,
        activity_keep,
        activity_table,
        activity_status,
        activity_clear,
        sec_help,
        tour_title,
        tour_sub,
        help_tour,
        hotkeys_win_title,
        hotkeys_win_sub,
        help_hotkeys,
        report_title,
        report_sub,
        help_report,
        sec_sponsor,
        sponsor_free_title,
        sponsor_free_sub,
        sponsor_github,
        tip_pp,
        tip_ln,
        tip_onchain,
        tip_desc,
        tip_address,
        tip_copy,
        tip_qr_note,
    };

    ui::size_and_center(surface.hwnd, DEFAULT_W, DEFAULT_H);
    let hwnd_isize = surface.hwnd.0 as isize;
    let init_sys_accent = (initial_accent == AccentTemplate::System)
        .then(ui::windows_accent_rgb)
        .flatten();
    let init_hc = ui::is_high_contrast();
    let saved_rebuild = REBUILD_STATE.with(|r| r.borrow_mut().take());
    if let Some(ref saved) = saved_rebuild {
        if let Some(rc) = saved.rect {
            unsafe {
                let _ = SetWindowPos(
                    surface.hwnd,
                    None,
                    rc.left,
                    rc.top,
                    (rc.right - rc.left).max(ui::px(MIN_W)),
                    (rc.bottom - rc.top).max(ui::px(MIN_H)),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
    let mut adv_init = [false; 8];
    adv_init[(PAGE_SWITCHING - 1) as usize] = initial_warn;
    let mut more_init = [false; MORE_COUNT];
    let mut init_words_tab = WORDS_TAB_LEARNED;
    if let Some(ref saved) = saved_rebuild {
        adv_init = saved.adv_open;
        more_init = saved.more_open;
        init_words_tab = saved.words_tab.min(WORDS_TAB_APPS);
    }
    if let Some(t) = tab {
        init_words_tab = t.min(WORDS_TAB_APPS);
    }
    HEALTH.with(|h| *h.borrow_mut() = init_checks);

    let win = Rc::new(SettingsWindow {
        window,
        surface,
        ids,
        active_page: Cell::new(page),
        apps: RefCell::new(Vec::new()),
        paths: RefCell::new(crate::apps::running().into_iter().collect()),
        words_tab: Cell::new(init_words_tab),
        show_all_apps: Cell::new(false),
        health_details_open: Cell::new(false),
        confirm_clear: Cell::new(None),
        search_hits: RefCell::new(Vec::new()),
        more_open: RefCell::new(more_init),
        adv_open: RefCell::new(adv_init),
        preview_flipped: Cell::new(false),
        last_switch_warn: Cell::new(initial_warn),
        last_swatch_dark: Cell::new(Some(initial_dark)),
        last_sys_accent: Cell::new(init_sys_accent),
        last_hc: Cell::new(init_hc),
        last_accent: Cell::new(initial_accent),
        capturing_idx: Cell::new(None),
        handler: RefCell::new(None),
        raw: RefCell::new(None),
    });

    for (idx, open) in adv_init.iter().enumerate() {
        if *open {
            let btn = match idx + 1 {
                x if x == PAGE_FIXING as usize => Some(win.ids.adv_fixing),
                x if x == PAGE_CURSOR as usize => Some(win.ids.adv_cursor),
                x if x == PAGE_KEYBOARD as usize => Some(win.ids.adv_keyboard),
                x if x == PAGE_SWITCHING as usize => Some(win.ids.adv_switching),
                x if x == PAGE_PRIVACY as usize => Some(win.ids.adv_privacy),
                _ => None,
            };
            if let Some(b) = btn {
                win.surface.set_fold_open(b, true);
            }
        }
    }
    for (idx, row) in win.ids.all_more_rows() {
        if more_init[idx] {
            if let Some(btn) = row.btn {
                win.surface.set_text(btn, tr(T::BtnLess));
            }
        }
    }

    win.surface.set_placeholder(win.ids.search_edit, tr(T::SearchPlaceholder));
    win.surface.set_placeholder(win.ids.sandbox_fixing, tr(T::SandboxTryHint));
    win.surface.set_placeholder(win.ids.sandbox_cursor, tr(T::SandboxEffectHint));
    win.surface.set_placeholder(win.ids.learned_word, tr(T::PlaceholderWord));
    win.surface.set_placeholder(win.ids.snip_trigger, tr(T::PlaceholderTrigger));

    hook::set_passthrough_hwnds(&[
        win.surface.hwnd_of(win.ids.search_edit).0 as isize,
        win.surface.hwnd_of(win.ids.learned_word).0 as isize,
        win.surface.hwnd_of(win.ids.snip_trigger).0 as isize,
    ]);
    hook::set_sandbox_hwnds(&[
        (
            win.surface.hwnd_of(win.ids.sandbox_fixing).0 as isize,
            hook::SandboxMode::FollowSelected,
        ),
        (
            win.surface.hwnd_of(win.ids.sandbox_cursor).0 as isize,
            hook::SandboxMode::AlwaysAuto,
        ),
    ]);
    win.surface.set_table_empty_state(
        win.ids.learned_table,
        icons::LEARNED,
        tr(T::EmptyLearnedTitle),
        tr(T::EmptyLearnedSub),
    );
    win.surface.set_table_empty_state(
        win.ids.phrases_table,
        icons::SHIELD,
        tr(T::EmptyPhrasesTitle),
        tr(T::EmptyPhrasesSub),
    );
    win.surface.set_table_empty_state(
        win.ids.snip_table,
        icons::SNIPPETS,
        tr(T::EmptySnippetsTitle),
        tr(T::EmptySnippetsSub),
    );
    win.surface.set_table_empty_state(
        win.ids.activity_table,
        icons::HISTORY,
        tr(T::EmptyActivityTitle),
        tr(T::EmptyActivitySub),
    );
    win.surface.set_table_kind_col(win.ids.activity_table, 1);

    refresh_health(&win);
    fill_apps(&win, None);
    fill_snippets(&win, None);
    fill_learned(&win, None);
    fill_phrases(&win);
    fill_activity(&win);
    win.surface.set_checked(win.ids.snip_scope[2], true);
    sync(&win);
    if let Some(i) = NAV.iter().position(|(_, p_id, _)| *p_id == page) {
        win.surface.set_checked(win.ids.nav[i], true);
    }
    let weak = Rc::downgrade(&win);
    win.surface.on_relayout(move |w96, h96| {
        if let Some(win) = weak.upgrade() {
            layout_at(&win, w96, h96);
        }
    });

    win.surface.prepare_page(page);
    relayout(&win);

    let weak = Rc::downgrade(&win);
    win.surface.on_click(move |id| {
        if let Some(win) = weak.upgrade() {
            clicked(&win, id);
        }
    });

    let weak = Rc::downgrade(&win);
    win.surface.on_hold(move |id, active| {
        if let Some(win) = weak.upgrade() {
            if id == win.ids.preview_hold {
                win.preview_flipped.set(active);
                PAINT_CACHE.with(|c| {
                    c.borrow_mut().preview_flipped = active;
                });
                if let Some(rc96) = hero_stage_rc96() {
                    win.surface.repaint_canvas_band_96(rc96);
                } else {
                    ui::redraw_all(win.surface.hwnd);
                }
            }
        }
    });

    let weak = Rc::downgrade(&win);
    win.surface.on_change(move |id| {
        if let Some(win) = weak.upgrade() {
            if id == win.ids.search_edit {
                apply_search_query(&win);
            }
        }
    });

    let weak = Rc::downgrade(&win);
    win.surface.on_shortcut(move |vk, ctrl| {
        let Some(win) = weak.upgrade() else {
            return false;
        };
        if ctrl && vk == b'F' as u16 {
            let h = win.surface.hwnd_of(win.ids.search_edit);
            unsafe {
                const EM_SETSEL: u32 = 0x00B1;
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(h);
                let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                    h,
                    EM_SETSEL,
                    WPARAM(0),
                    LPARAM(-1),
                );
            }
            return true;
        }
        if vk == 0x1B && win.capturing_idx.get().is_none() {
            let has_query = !win.surface.text_of(win.ids.search_edit).trim().is_empty();
            if win.surface.page() == PAGE_SEARCH || has_query {
                win.surface.set_text(win.ids.search_edit, "");
                let back = win.active_page.get().clamp(PAGE_FIXING, PAGE_HELP);
                if win.surface.page() == PAGE_SEARCH {
                    go_to(&win, back);
                }
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(win.surface.hwnd);
                }
                return true;
            }
        }
        false
    });

    let weak = Rc::downgrade(&win);
    win.surface.on_vsync_frame(move || {
        use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
        let Some(win) = weak.upgrade() else {
            return false;
        };
        if win.surface.page() != PAGE_CURSOR {
            return false;
        }
        let hidden_or_min = unsafe {
            !IsWindowVisible(win.surface.hwnd).as_bool()
                || IsIconic(win.surface.hwnd).as_bool()
        };
        if hidden_or_min {
            return false;
        }
        let still = HERO_STAGE_ANIM.with(|a| {
            a.borrow().is_some_and(|anim| {
                anim.style.is_some() && crate::overlay::client_animation_on()
            })
        });
        if let Some(rc96) = hero_stage_rc96() {
            win.surface.repaint_canvas_band_96(rc96);
        }
        still
    });

    let weak = Rc::downgrade(&win);
    win.surface.on_menu_pick(move |id, chosen| {
        if let Some(win) = weak.upgrade() {
            menu_picked(&win, id, chosen);
        }
    });

    let weak = Rc::downgrade(&win);
    win.surface.on_table(move |id, event| {
        if let Some(win) = weak.upgrade() {
            if id == win.ids.snip_table {
                snippet_table_event(&win, event);
            } else if id == win.ids.learned_table {
                learned_table_event(&win, event);
            } else if id == win.ids.phrases_table {
                phrases_table_event(&win, event);
            } else if id == win.ids.apps_table {
                app_table_event(&win, event);
            }
        }
    });

    if let Some(h) = win.window.handle.hwnd() {
        crate::ui::present(HWND(h as _), "settings", started);
    } else {
        win.window.set_visible(true);
    }
    OPEN.store(hwnd_isize, Ordering::Release);

    let win_h = win.clone();
    let handler = nwg::full_bind_event_handler(&win.window.handle, move |evt, _data, handle| {
        if matches!(evt, nwg::Event::OnWindowClose) && handle == win_h.window.handle {
            finish(&win_h);
        }
    });
    *win.handler.borrow_mut() = Some(handler);
    let weak = Rc::downgrade(&win);
    let raw =
        nwg::bind_raw_event_handler(&win.window.handle, 0x5254_0016, move |_h, msg, w, l| {
            if msg == hook::WM_HOTKEY_CAPTURED {
                if let Some(win) = weak.upgrade() {
                    captured(&win);
                }
                return Some(0);
            } else if msg == WM_NAVIGATE_PAGE {
                if let Some(win) = weak.upgrade() {
                    let target = (w as u8).clamp(PAGE_FIXING, PAGE_HELP);
                    if !win.surface.text_of(win.ids.search_edit).trim().is_empty() {
                        win.surface.set_text(win.ids.search_edit, "");
                    }
                    let tab_sel = if l >= 100 {
                        let enc = (l - 100) as usize;
                        let tab_raw = (enc >> 8) & 0xF;
                        (tab_raw > 0).then(|| (tab_raw - 1).min(WORDS_TAB_APPS))
                    } else if l > 0 {
                        Some(((l - 1) as usize).min(WORDS_TAB_APPS))
                    } else {
                        None
                    };
                    if target == PAGE_WORDS {
                        if let Some(t) = tab_sel {
                            win.words_tab.set(t);
                        }
                    }
                    go_to(&win, target);
                    if l >= 100 {
                        win.surface.settle_page_enter();
                        let slot = ((l - 100) & 0xFF) as u8;
                        let targets = tour_target_controls(&win.ids, target, tab_sel, slot);
                        win.surface.scroll_controls_into_view(&targets);
                        unsafe {
                            let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                                win.surface.hwnd,
                                None,
                                None,
                                windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                                    | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN
                                    | windows::Win32::Graphics::Gdi::RDW_UPDATENOW,
                            );
                        }
                        let mut union_rc: Option<RECT> = None;
                        for cid in targets {
                            if !win.surface.is_control_visible(cid) {
                                continue;
                            }
                            let h = win.surface.hwnd_of(cid);
                            let mut rc = RECT::default();
                            if unsafe { GetWindowRect(h, &mut rc).is_ok() }
                                && rc.right > rc.left
                                && rc.bottom > rc.top
                            {
                                union_rc = Some(match union_rc {
                                    None => rc,
                                    Some(u) => RECT {
                                        left: u.left.min(rc.left),
                                        top: u.top.min(rc.top),
                                        right: u.right.max(rc.right),
                                        bottom: u.bottom.max(rc.bottom),
                                    },
                                });
                            }
                        }
                        let clipped = union_rc.and_then(|rc| {
                            if let Some(vp) = win.surface.scroll_viewport_screen_rect() {
                                ui_layout::clip_ltrb(
                                    (rc.left, rc.top, rc.right, rc.bottom),
                                    (vp.left, vp.top, vp.right, vp.bottom),
                                )
                                .map(|(left, top, right, bottom)| RECT {
                                    left,
                                    top,
                                    right,
                                    bottom,
                                })
                            } else {
                                Some(rc)
                            }
                        });
                        if let Some(rc) = clipped {
                            TOUR_TARGET_RECT.with(|r| r.set(Some(rc)));
                        }
                    }
                }
                return Some(0);
            }
            None
        })
        .ok();
    *win.raw.borrow_mut() = raw;
    if page == PAGE_CURSOR {
        start_hero_stage_anim(&win);
    }
}

thread_local! {
    static TOUR_TARGET_RECT: Cell<Option<RECT>> = const { Cell::new(None) };
}

fn tour_target_controls(ids: &Ids, page: u8, tab: Option<usize>, slot: u8) -> Vec<u16> {
    match (page, tab, slot) {
        (PAGE_FIXING, _, 0) => vec![
            ids.mode_auto,
            ids.mode_suggest,
            ids.mode_manual,
            ids.mode_desc,
        ],
        (PAGE_FIXING, _, 1) => {
            let mut v = vec![ids.enabled.title, ids.enabled.ctl];
            if let Some(sub) = ids.enabled.sub {
                v.push(sub);
            }
            v
        }
        (PAGE_KEYBOARD, _, 0) => {
            let mut v = Vec::new();
            if let (Some(&t), Some(&c), Some(&b)) = (
                ids.key_titles.first(),
                ids.key_caps.first(),
                ids.key_buttons.first(),
            ) {
                v.extend_from_slice(&[t, c, b]);
            }
            v
        }
        (PAGE_WORDS, Some(WORDS_TAB_SNIPPETS), _) => vec![
            ids.snip_trigger_lbl,
            ids.snip_trigger,
            ids.snip_text_lbl,
            ids.snip_text,
            ids.snip_new,
            ids.snip_save,
            ids.snip_date,
            ids.snip_remove,
        ],
        (PAGE_WORDS, Some(WORDS_TAB_APPS), _) => vec![
            ids.apps_mode_lbl,
            ids.app_seg[0],
            ids.app_seg[4],
            ids.apps_add,
            ids.apps_browse,
            ids.apps_remove,
        ],
        (PAGE_WORDS, _, _) => vec![
            ids.learned_word_lbl,
            ids.learned_word,
            ids.learned_add,
            ids.import_learned,
            ids.export_learned,
            ids.learned_remove,
            ids.clear_learned,
        ],
        (PAGE_TOOLS, _, 0) => vec![
            ids.tool_clean_title,
            ids.tool_clean_sub,
            ids.tools_clean,
            ids.tool_test_title,
            ids.tools_test,
            ids.tool_map_title,
            ids.tools_map,
            ids.tool_practice_title,
            ids.tool_practice_sub,
            ids.tools_practice,
        ],
        (PAGE_TOOLS, _, _) => vec![
            ids.health_summary_title,
            ids.health_summary_sub,
            ids.health_details_btn,
            ids.health_again,
        ],
        (PAGE_PRIVACY, _, 0) => vec![
            ids.priv1_title,
            ids.priv1_sub,
            ids.priv2_title,
            ids.priv2_sub,
            ids.priv3_title,
            ids.priv3_sub,
            ids.edit_learned,
        ],
        (PAGE_PRIVACY, _, _) => vec![
            ids.about_ver_title,
            ids.about_license,
            ids.check_updates,
            ids.link_github,
        ],
        (PAGE_CURSOR, _, _) => vec![ids.effect_menu],
        _ => vec![ids.fixing_title],
    }
}

// --------------------------------------------------------- Layout & figures

fn relayout(win: &SettingsWindow) {
    win.surface.trigger_relayout();
    ui::redraw_all(win.surface.hwnd);
}

fn layout_at(win: &SettingsWindow, w96: i32, h96: i32) {
    let s = &win.surface;
    let ids = &win.ids;
    let ts = ui::text_scale_pct();

    let now_dark = ui::is_dark();
    let now_hc = ui::is_high_contrast();
    let now_sys_accent = (ui::accent_template() == AccentTemplate::System)
        .then(ui::windows_accent_rgb)
        .flatten();
    if now_hc && !win.last_hc.get() {
        win.preview_flipped.set(false);
        s.set_hold_active(ids.preview_hold, false);
    }
    win.last_hc.set(now_hc);
    if win.last_swatch_dark.get() != Some(now_dark) || win.last_sys_accent.get() != now_sys_accent
    {
        let accent_idx = AccentTemplate::ALL
            .iter()
            .position(|&t| t == ui::accent_template())
            .unwrap_or(0);
        s.set_menu_items(ids.accent_menu, build_accent_items(now_dark), accent_idx);
        s.set_text(
            ids.preview_hold,
            tr(if now_dark { T::BtnHoldLight } else { T::BtnHoldDark }),
        );
        win.preview_flipped.set(false);
        s.set_hold_active(ids.preview_hold, false);
        win.last_swatch_dark.set(Some(now_dark));
        win.last_sys_accent.set(now_sys_accent);
    }

    // 1. Dynamic left navigation rail (216..=300 in 96-DPI units).
    let widest_nav_w = ids
        .nav
        .iter()
        .map(|&nid| {
            let (mw, _) = s.measure_control(nid, 300);
            // `measure_control` for Kind::Nav includes 46 px icon+padding; keep
            // a slightly wider buffer so bold selected nav labels never elide.
            (mw - 30).max(40)
        })
        .max()
        .unwrap_or(140);
    let rail_w = ui_layout::rail_width(widest_nav_w);
    let inner_w = (rail_w - 32).max(120);
    let mut sb_moves: Vec<(u16, (i32, i32, i32, i32))> = Vec::with_capacity(20);

    let brand_h = s.measure_control(ids.brand_title, inner_w).1.max(24);
    let tag_h = s.measure_control(ids.brand_tag, inner_w).1.max(18);
    let gh_heights: Vec<i32> = ids
        .nav_groups
        .iter()
        .map(|&gid| s.measure_control(gid, inner_w).1.max(16))
        .collect();
    let gh_sum: i32 = gh_heights.iter().sum();

    let seg_h = ui_layout::scale_text(28, ts).max(24);
    let track_h = seg_h + 4;
    let ver_h = s.measure_control(ids.version_lbl, inner_w).1.max(18);
    let footer_h = track_h + 8 + ver_h + 12;
    let search_h = ui_layout::scale_text(30, ts).max(28);
    let mut search_gap = 8;

    let mut brand_top = 14;
    let mut tag_gap = 2;
    let mut nav_start_gap = 10;
    let mut group_gap = 10;
    let mut gh_gap = 3;
    let mut item_gap = 2;
    let mut nav_h = ui_layout::scale_text(32, ts).max(26);
    let nav_count = ids.nav.len() as i32;
    let natural_total = brand_top
        + brand_h
        + tag_gap
        + tag_h
        + search_gap
        + search_h
        + nav_start_gap
        + gh_sum
        + 3 * group_gap
        + 4 * gh_gap
        + nav_count * nav_h
        + 7 * item_gap
        + 8
        + footer_h;
    if natural_total > h96 {
        brand_top = 8;
        tag_gap = 1;
        search_gap = 4;
        nav_start_gap = 6;
        group_gap = 4;
        gh_gap = 1;
        item_gap = 1;
        let fixed_h = brand_top
            + brand_h
            + tag_gap
            + tag_h
            + search_gap
            + search_h
            + nav_start_gap
            + gh_sum
            + 3 * group_gap
            + 4 * gh_gap
            + 7 * item_gap
            + 6
            + footer_h;
        nav_h = ((h96 - fixed_h) / nav_count).clamp(18, nav_h);
    }

    sb_moves.push((ids.brand_title, (20, brand_top, inner_w, brand_h)));
    let tag_y = brand_top + brand_h + tag_gap;
    sb_moves.push((ids.brand_tag, (20, tag_y, inner_w, tag_h)));
    let search_y = tag_y + tag_h + search_gap;
    let search_frame = (12, search_y, rail_w - 24, search_h);
    sb_moves.push((
        ids.search_edit,
        (
            search_frame.0 + 8,
            search_frame.1 + 4,
            (search_frame.2 - 16).max(60),
            (search_frame.3 - 8).max(18),
        ),
    ));

    let mut ny = search_y + search_h + nav_start_gap;
    for (g_idx, (_, range)) in NAV_GROUPS.iter().enumerate() {
        if g_idx > 0 {
            ny += group_gap;
        }
        let gid = ids.nav_groups[g_idx];
        let gh = gh_heights[g_idx];
        sb_moves.push((gid, (20, ny, inner_w, gh)));
        ny += gh + gh_gap;
        for idx in range.clone() {
            sb_moves.push((ids.nav[idx], (12, ny, rail_w - 24, nav_h)));
            ny += nav_h + item_gap;
        }
    }

    let footer_y = (h96 - footer_h).clamp(ny + 6, (h96 - footer_h).max(ny + 6));
    let lang_track = (12, footer_y, rail_w - 24, track_h);
    let half = (rail_w - 28) / 2;
    sb_moves.push((ids.lang_en, (14, footer_y + 2, half, seg_h)));
    sb_moves.push((ids.lang_th, (14 + half, footer_y + 2, rail_w - 28 - half, seg_h)));
    sb_moves.push((ids.version_lbl, (16, footer_y + track_h + 8, rail_w - 28, ver_h)));
    s.move_controls(&sb_moves);

    // 2. Right pane stack layout.
    let page = s.page();
    let pane_x = rail_w + 1;
    s.set_scroll_pane_x(rail_w + 2);
    let pane_w = (w96 - pane_x).max(240);
    let cfg = LayoutConfig::for_pane(pane_x, pane_w, ts);

    let (items, mut extra_hidden, icons, badges) = build_page_stack(win, page, ts);
    let mut res = ui_layout::layout(&items, &cfg, &|id, avail| s.measure_control(id, avail));

    // Adjust Edit/Address control rects inside `field()` frames and collect edit frames.
    let mut edit_frames = Vec::new();
    for pl in &mut res.placed {
        if pl.id == ids.sandbox_fixing || pl.id == ids.sandbox_cursor {
            let frame = pl.rc;
            edit_frames.push(frame);
            pl.rc = (
                frame.0 + 8,
                frame.1 + 4,
                (frame.2 - 16).max(60),
                (frame.3 - 8).max(18),
            );
        } else if pl.id == ids.learned_word {
            let fw = pl.rc.2.clamp(160, 300);
            let frame = (pl.rc.0, pl.rc.1, fw, pl.rc.3);
            edit_frames.push(frame);
            pl.rc = (
                frame.0 + 4,
                frame.1 + 4,
                (frame.2 - 8).max(40),
                (frame.3 - 8).max(18),
            );
        } else if pl.id == ids.snip_trigger {
            let fw = pl.rc.2.clamp(140, 260);
            let frame = (pl.rc.0, pl.rc.1, fw, pl.rc.3);
            edit_frames.push(frame);
            pl.rc = (
                frame.0 + 4,
                frame.1 + 4,
                (frame.2 - 8).max(40),
                (frame.3 - 8).max(18),
            );
        } else if pl.id == ids.snip_text {
            let frame = pl.rc;
            edit_frames.push(frame);
            pl.rc = (
                frame.0 + 4,
                frame.1 + 4,
                (frame.2 - 8).max(60),
                (frame.3 - 8).max(36),
            );
        } else if pl.id == ids.tip_address {
            let frame = pl.rc;
            edit_frames.push(frame);
            pl.rc = (
                frame.0 + 8,
                frame.1 + 3,
                (frame.2 - 16).max(60),
                (frame.3 - 6).max(20),
            );
        }
    }

    for hid in extra_hidden.drain(..) {
        if !res.hidden.contains(&hid) && !res.placed.iter().any(|p| p.id == hid) {
            res.hidden.push(hid);
        }
    }

    // Resize table columns proportionally to `res.content_w`.
    match page {
        PAGE_WORDS => match win.words_tab.get() {
            WORDS_TAB_LEARNED => {
                let c0 = (res.content_w - 150 - 20).max(160);
                s.set_table_col_widths(ids.learned_table, &[c0, 150]);
                s.set_table_col_widths(ids.phrases_table, &[(res.content_w - 20).max(200)]);
            }
            WORDS_TAB_SNIPPETS => {
                let c1 = (res.content_w - 110 - 110 - 20).max(120);
                s.set_table_col_widths(ids.snip_table, &[110, c1, 110]);
            }
            _ => {
                let avail = (res.content_w - 20).max(200);
                let min_c = (avail / 8).max(30);
                let w0 = (avail * 20 / 100).max(min_c);
                let w1 = (avail * 13 / 100).max(min_c);
                let w2 = (avail * 24 / 100).max(min_c);
                let w3 = (avail * 27 / 100).max(min_c);
                let w4 = (avail - w0 - w1 - w2 - w3).max(min_c);
                s.set_table_col_widths(ids.apps_table, &[w0, w1, w2, w3, w4]);
            }
        },
        PAGE_HELP => {
            let c2 = (res.content_w - 64 - 88 - 20).max(160);
            s.set_table_col_widths(ids.activity_table, &[64, 88, c2]);
        }
        _ => {}
    }

    s.apply_layout(&res, page);

    PAINT_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        cache.rail_w = rail_w;
        cache.lang_track = lang_track;
        cache.search_frame = Some(search_frame);
        cache.rules = res.rules;
        cache.bands = res.bands;
        cache.icons = icons;
        cache.badges = badges;
        cache.edit_frames = edit_frames;
        cache.preview_flipped = win.preview_flipped.get();
    });
}

fn push_more_row(
    items: &mut Vec<StackItem>,
    row: MoreRow,
    more_open: &[bool],
    more_idx: usize,
    ctl_override: Option<RowControl>,
    icon: Option<u16>,
) {
    let mut spec = RowSpec::new(row.title);
    if let Some(s) = row.sub {
        spec = spec.sub(s);
    }
    if let Some(it) = icon {
        spec = spec.icon(it);
    }
    if let (Some(btn), Some(body)) = (row.btn, row.body) {
        spec = spec.more(btn, body, more_open[more_idx]);
    }
    spec = spec.control(ctl_override.unwrap_or(RowControl::Single(row.ctl)));
    items.push(StackItem::Row(spec));
}

#[allow(clippy::type_complexity)]
fn build_page_stack(
    win: &SettingsWindow,
    page: u8,
    ts: u32,
) -> (
    Vec<StackItem>,
    Vec<u16>,
    Vec<(u16, char, ui::Tone)>,
    Vec<(u16, String, ui::Tone)>,
) {
    let ids = &win.ids;
    let more = *win.more_open.borrow();
    let adv_open = win.adv_open.borrow()[(page.saturating_sub(1) as usize).min(7)];
    let mut items = Vec::new();
    let mut extra_hidden = Vec::new();
    let mut tile_icons: Vec<(u16, char, ui::Tone)> = Vec::new();
    let mut badges: Vec<(u16, String, ui::Tone)> = Vec::new();
    let mut push_icon = |tag: u16, ch: char, tone: ui::Tone| {
        tile_icons.push((tag, ch, tone));
    };

    match page {
        PAGE_FIXING => {
            items.push(StackItem::Title(ids.fixing_title));
            items.push(StackItem::State(ids.fixing_state));
            items.push(StackItem::ModeBox {
                seg_ids: vec![ids.mode_auto, ids.mode_suggest, ids.mode_manual],
                min_h: 36,
                track_tag: TRACK_MODE,
                desc_id: ids.mode_desc,
            });
            items.push(StackItem::Gap(8));
            items.push(StackItem::Custom {
                id: ids.sandbox_fixing_title,
                height: 0,
                gap_after: 2,
            });
            items.push(StackItem::Custom {
                id: ids.sandbox_fixing_sub,
                height: 0,
                gap_after: 6,
            });
            let sb_h = ui_layout::scale_text(32, ts).max(32);
            items.push(StackItem::Custom {
                id: ids.sandbox_fixing,
                height: sb_h,
                gap_after: 8,
            });

            items.push(StackItem::Section(ids.sec_what_fixes));
            push_icon(ICON_LIVE, icons::MODE_AUTO, ui::Tone::Accent);
            push_more_row(&mut items, ids.live_typing, &more, MORE_LIVE, None, Some(ICON_LIVE));

            push_icon(ICON_SPELLING, icons::SPELLING, ui::Tone::Accent);
            push_more_row(&mut items, ids.spelling, &more, MORE_SPELLING, None, Some(ICON_SPELLING));

            push_icon(ICON_ADDRESSES, icons::WEB_ADDRESSES, ui::Tone::Accent);
            push_more_row(&mut items, ids.kb_addresses, &more, MORE_ADDRESSES, None, Some(ICON_ADDRESSES));

            push_icon(ICON_LEARN, icons::LEARNED, ui::Tone::Accent);
            push_more_row(&mut items, ids.learn, &more, MORE_LEARN, None, Some(ICON_LEARN));

            push_icon(ICON_REVERSAL, icons::UNDO, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.instant_rev_title)
                    .sub(ids.instant_rev_sub)
                    .icon(ICON_REVERSAL)
                    .control(RowControl::Single(ids.instant_reversal)),
            ));

            items.push(StackItem::Section(ids.sec_righttype));
            push_icon(ICON_ENABLED, icons::POWER, ui::Tone::Accent);
            push_more_row(&mut items, ids.enabled, &more, 0, None, Some(ICON_ENABLED));
            push_icon(ICON_STARTUP, icons::START_WITH_WINDOWS, ui::Tone::Neutral);
            push_more_row(&mut items, ids.startup, &more, 0, None, Some(ICON_STARTUP));

            let mut adv_children = Vec::new();
            push_icon(ICON_NUMBERS, icons::MATH, ui::Tone::Neutral);
            push_more_row(
                &mut adv_children,
                ids.kb_short_numbers,
                &more,
                MORE_SHORT_NUMBERS,
                None,
                Some(ICON_NUMBERS),
            );
            push_icon(ICON_PREDICT, icons::GUESS, ui::Tone::Accent);
            push_more_row(
                &mut adv_children,
                ids.predict,
                &more,
                MORE_PREDICT,
                Some(RowControl::InlineGroup {
                    ids: vec![ids.clear_habits, ids.predict.ctl],
                    gap: 10,
                }),
                Some(ICON_PREDICT),
            );
            push_icon(ICON_HYPHENS, icons::EDIT, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.hyphens, &more, 0, None, Some(ICON_HYPHENS));
            push_icon(ICON_ENTER_GUARD, icons::SHIELD, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.enter_guard, &more, 0, None, Some(ICON_ENTER_GUARD));
            push_icon(ICON_THAI_DEL, icons::KEYBOARD, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.thai_word_delete, &more, 0, None, Some(ICON_THAI_DEL));
            items.push(StackItem::Advanced {
                header_btn: ids.adv_fixing,
                open: adv_open,
                children: adv_children,
            });
        }

        PAGE_CURSOR => {
            items.push(StackItem::Title(ids.cursor_title));
            items.push(StackItem::State(ids.cursor_state));

            // 144 Hz Direct2D Hero Stage at top of Cursor page (above the fold).
            let prev_h = ui_layout::scale_text(154, ts).max(154);
            items.push(StackItem::Figure(ui_layout::FigureSlot {
                tag: FIG_PREVIEW,
                height: prev_h,
                control_id: None,
            }));
            if ui::is_high_contrast() {
                extra_hidden.push(ids.preview_hold);
                items.push(StackItem::InlineActions {
                    ids: vec![ids.preview_replay],
                    gap: 12,
                    min_h: 26,
                    gap_after: 8,
                });
            } else {
                items.push(StackItem::InlineActions {
                    ids: vec![ids.preview_replay, ids.preview_hold],
                    gap: 12,
                    min_h: 26,
                    gap_after: 8,
                });
            }

            items.push(StackItem::Section(ids.sec_look));
            push_icon(ICON_EFFECT, icons::MODE_AUTO, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.effect_title)
                    .sub(ids.effect_sub)
                    .icon(ICON_EFFECT)
                    .control(RowControl::Single(ids.effect_menu)),
            ));
            items.push(StackItem::Gap(8));
            items.push(StackItem::Custom {
                id: ids.sandbox_cursor_title,
                height: 0,
                gap_after: 2,
            });
            items.push(StackItem::Custom {
                id: ids.sandbox_cursor_sub,
                height: 0,
                gap_after: 6,
            });
            let sb_h = ui_layout::scale_text(32, ts).max(32);
            items.push(StackItem::Custom {
                id: ids.sandbox_cursor,
                height: sb_h,
                gap_after: 10,
            });

            push_icon(ICON_OFFER_STYLE, icons::CURSOR_HINTS, ui::Tone::Neutral);
            items.push(StackItem::Row(
                RowSpec::new(ids.offer_style_title)
                    .sub(ids.offer_style_sub)
                    .icon(ICON_OFFER_STYLE)
                    .control(RowControl::Segment {
                        ids: vec![ids.offer_solid, ids.offer_sheer],
                        min_h: 28,
                        track_tag: TRACK_OFFER_STYLE,
                    }),
            ));
            push_icon(ICON_ACCENT, icons::MODE_SUGGEST, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.accent_title)
                    .sub(ids.accent_sub)
                    .icon(ICON_ACCENT)
                    .control(RowControl::Single(ids.accent_menu)),
            ));

            items.push(StackItem::Section(ids.sec_how_much));
            push_icon(ICON_FB, icons::CURSOR_HINTS, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.fb_title)
                    .sub(ids.fb_sub)
                    .icon(ICON_FB)
                    .control(RowControl::Segment {
                        ids: ids.fb_segs.to_vec(),
                        min_h: 28,
                        track_tag: TRACK_FEEDBACK,
                    }),
            ));
            push_icon(ICON_AUDIO, icons::SOUND, ui::Tone::Neutral);
            push_more_row(&mut items, ids.audio_click, &more, 0, None, Some(ICON_AUDIO));
            push_icon(ICON_OFFER_SOUND, icons::SOUND, ui::Tone::Neutral);
            push_more_row(&mut items, ids.offer_sound, &more, 0, None, Some(ICON_OFFER_SOUND));

            items.push(StackItem::Section(ids.sec_also_cursor));
            push_icon(ICON_COMPLETE, icons::TAB_COMPLETE, ui::Tone::Accent);
            push_more_row(&mut items, ids.complete_thai, &more, MORE_COMPLETE, None, Some(ICON_COMPLETE));
            push_icon(ICON_REMEMBER, icons::LEARNED, ui::Tone::Neutral);
            push_more_row(
                &mut items,
                ids.remember_lines,
                &more,
                MORE_REMEMBER_LINES,
                Some(RowControl::InlineGroup {
                    ids: vec![ids.edit_phrases, ids.remember_lines.ctl],
                    gap: 10,
                }),
                Some(ICON_REMEMBER),
            );
            push_icon(ICON_PW_TAG, icons::PRIVACY, ui::Tone::Neutral);
            push_more_row(
                &mut items,
                ids.kb_password_tag,
                &more,
                MORE_PASSWORD_TAG,
                None,
                Some(ICON_PW_TAG),
            );

            let mut adv_children = Vec::new();
            push_icon(ICON_CARET_LIST, icons::CURSOR_HINTS, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_caret_list, &more, MORE_CARET_LIST, None, Some(ICON_CARET_LIST));
            push_icon(ICON_GHOSTS, icons::MODE_SUGGEST, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_ghosts, &more, MORE_GHOSTS, None, Some(ICON_GHOSTS));
            push_icon(ICON_CYCLE, icons::LANGUAGE_SWITCH, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_cycle, &more, MORE_CYCLE, None, Some(ICON_CYCLE));
            push_icon(ICON_SHOW_KEYS, icons::ON_SCREEN, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_show_keys, &more, MORE_SHOW_KEYS, None, Some(ICON_SHOW_KEYS));
            push_icon(ICON_REST, icons::REST, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_rest, &more, MORE_REST, None, Some(ICON_REST));
            items.push(StackItem::Advanced {
                header_btn: ids.adv_cursor,
                open: adv_open,
                children: adv_children,
            });
        }

        PAGE_KEYBOARD => {
            items.push(StackItem::Title(ids.keyboard_title));
            push_icon(ICON_DETECTED_KB, icons::KEYBOARD, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.kb_detected)
                    .sub(ids.kb_note)
                    .icon(ICON_DETECTED_KB)
                    .card(true),
            ));

            items.push(StackItem::Section(ids.sec_shortcuts));
            let key_rcol = ui_layout::scale_text(380, ts).max(380);
            for (((&title_id, &cap_id), &btn), &clear_btn) in ids
                .key_titles
                .iter()
                .zip(&ids.key_caps)
                .zip(&ids.key_buttons)
                .zip(&ids.key_clear_buttons)
            {
                items.push(StackItem::Row(
                    RowSpec::new(title_id)
                        .right_col(key_rcol)
                        .control(RowControl::InlineGroup {
                            ids: vec![cap_id, btn, clear_btn],
                            gap: 8,
                        }),
                ));
            }
            items.push(StackItem::Row(
                RowSpec::new(ids.keys_status)
                    .control(RowControl::Single(ids.keys_reset))
                    .divider(false),
            ));
            push_icon(ICON_PALETTE_DBL_CTRL, icons::SHORTCUTS, ui::Tone::Neutral);
            let mut dbl_row = RowSpec::new(ids.kb_palette_double_ctrl.title)
                .icon(ICON_PALETTE_DBL_CTRL)
                .control(RowControl::Single(ids.kb_palette_double_ctrl.ctl));
            if let Some(sub) = ids.kb_palette_double_ctrl.sub {
                dbl_row = dbl_row.sub(sub);
            }
            items.push(StackItem::Row(dbl_row));

            items.push(StackItem::Section(ids.sec_thai_on));
            push_icon(ICON_SC_ENGLISH, icons::SHORTCUTS, ui::Tone::Accent);
            push_more_row(&mut items, ids.kb_shortcuts, &more, MORE_SHORTCUTS, None, Some(ICON_SC_ENGLISH));

            let mut adv_children = Vec::new();
            push_icon(ICON_ACCENTS_HOLD, icons::HOLD_KEY, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_accents, &more, MORE_ACCENTS, None, Some(ICON_ACCENTS_HOLD));
            push_icon(ICON_CTRL_HOLD, icons::SHORTCUTS, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_ctrl_hold, &more, MORE_CTRL_HOLD, None, Some(ICON_CTRL_HOLD));
            push_icon(ICON_NUMLOCK, icons::NUMPAD, ui::Tone::Neutral);
            adv_children.push(StackItem::Row(
                RowSpec::new(ids.kb_numlock_title)
                    .sub(ids.kb_numlock_sub)
                    .icon(ICON_NUMLOCK)
                    .control(RowControl::Segment {
                        ids: ids.kb_numlock.to_vec(),
                        min_h: 28,
                        track_tag: TRACK_NUMLOCK,
                    }),
            ));
            push_icon(ICON_INSERT, icons::INSERT_KEY, ui::Tone::Neutral);
            adv_children.push(StackItem::Row(
                RowSpec::new(ids.kb_insert_title)
                    .sub(ids.kb_insert_sub)
                    .icon(ICON_INSERT)
                    .control(RowControl::Segment {
                        ids: ids.kb_insert.to_vec(),
                        min_h: 28,
                        track_tag: TRACK_INSERT,
                    }),
            ));
            push_icon(ICON_SCANNER, icons::SCANNER, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_scanner, &more, MORE_SCANNER, None, Some(ICON_SCANNER));
            push_icon(ICON_FAKE_KB, icons::SHIELD, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_fake, &more, MORE_FAKE, None, Some(ICON_FAKE_KB));
            items.push(StackItem::Advanced {
                header_btn: ids.adv_keyboard,
                open: adv_open,
                children: adv_children,
            });
        }

        PAGE_SWITCHING => {
            items.push(StackItem::Title(ids.switching_title));
            items.push(StackItem::State(ids.switching_state));

            items.push(StackItem::Section(ids.sec_caps_key));
            push_icon(ICON_CAPS_MODE, icons::LANGUAGE_SWITCH, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.kb_caps_title)
                    .sub(ids.kb_caps_sub)
                    .icon(ICON_CAPS_MODE)
                    .control(RowControl::Single(ids.kb_caps_menu)),
            ));
            if hook::caps_mode() == righttype::capskey::CapsMode::Off {
                extra_hidden.push(ids.kb_caps_hold_title);
                extra_hidden.push(ids.kb_caps_hold_sub);
                extra_hidden.extend_from_slice(&ids.kb_caps_hold);
            } else {
                push_icon(ICON_CAPS_HOLD, icons::HOLD_KEY, ui::Tone::Accent);
                items.push(StackItem::Row(
                    RowSpec::new(ids.kb_caps_hold_title)
                        .sub(ids.kb_caps_hold_sub)
                        .icon(ICON_CAPS_HOLD)
                        .control(RowControl::Segment {
                            ids: ids.kb_caps_hold.to_vec(),
                            min_h: 28,
                            track_tag: TRACK_CAPS_HOLD,
                        }),
                ));
            }

            items.push(StackItem::Section(ids.sec_stray_switch));
            push_icon(ICON_GUARD_SW, icons::LANGUAGE_SWITCH, ui::Tone::Accent);
            push_more_row(&mut items, ids.kb_guard, &more, MORE_GUARD, None, Some(ICON_GUARD_SW));

            let warn = show_switch_warning(crate::health::windows_switch_key(), hook::grave_types());
            let mut adv_children = Vec::new();
            push_icon(ICON_GRAVE, icons::KEYBOARD, ui::Tone::Neutral);
            push_more_row(&mut adv_children, ids.kb_grave, &more, MORE_GRAVE, None, Some(ICON_GRAVE));
            if warn {
                adv_children.push(StackItem::Row(
                    RowSpec::new(ids.kb_win_warn_title)
                        .sub(ids.kb_win_warn_sub)
                        .control(RowControl::Single(ids.kb_win_fix))
                        .warning(true),
                ));
            } else {
                extra_hidden.push(ids.kb_win_warn_title);
                extra_hidden.push(ids.kb_win_warn_sub);
                extra_hidden.push(ids.kb_win_fix);
            }
            push_icon(ICON_WIN_KEY, icons::INFO, ui::Tone::Neutral);
            adv_children.push(StackItem::Row(
                RowSpec::new(ids.kb_win_key).icon(ICON_WIN_KEY).card(true),
            ));
            items.push(StackItem::Advanced {
                header_btn: ids.adv_switching,
                open: adv_open,
                children: adv_children,
            });
        }

        PAGE_WORDS => {
            items.push(StackItem::Title(ids.words_title));
            items.push(StackItem::State(ids.words_state));
            items.push(StackItem::ModeBox {
                seg_ids: ids.words_tabs.to_vec(),
                min_h: 34,
                track_tag: TRACK_WORDS_TAB,
                desc_id: ids.words_tab_desc,
            });
            items.push(StackItem::Gap(8));

            let mut learned_ids = vec![
                ids.learned_table,
                ids.learned_word_lbl,
                ids.learned_word,
                ids.learned_add,
                ids.import_learned,
                ids.export_learned,
                ids.learned_remove,
                ids.clear_learned,
                ids.learned_status,
                ids.sec_phrases,
                ids.phrases_table,
                ids.phrases_status,
                ids.phrases_remove,
                ids.phrases_clear,
                ids.sec_vocab_packs,
            ];
            for row in [ids.vocab_medical, ids.vocab_chemistry, ids.vocab_tech] {
                learned_ids.push(row.title);
                if let Some(sub) = row.sub {
                    learned_ids.push(sub);
                }
                learned_ids.push(row.ctl);
            }
            let snip_ids = [
                ids.snip_table,
                ids.snip_trigger_lbl,
                ids.snip_trigger,
                ids.snip_text_lbl,
                ids.snip_text,
                ids.snip_scope_lbl,
                ids.snip_scope[0],
                ids.snip_scope[1],
                ids.snip_scope[2],
                ids.snip_scope[3],
                ids.snip_new,
                ids.snip_date,
                ids.snip_save,
                ids.snip_remove,
                ids.snip_status,
                ids.snip_note,
            ];
            let apps_ids = [
                ids.apps_filter_mine,
                ids.apps_filter_all,
                ids.apps_table,
                ids.apps_mode_lbl,
                ids.app_seg[0],
                ids.app_seg[1],
                ids.app_seg[2],
                ids.app_seg[3],
                ids.app_seg[4],
                ids.apps_kb_lbl,
                ids.apps_kb_seg[0],
                ids.apps_kb_seg[1],
                ids.apps_kb_seg[2],
                ids.apps_status,
                ids.apps_add,
                ids.apps_browse,
                ids.apps_keep,
                ids.apps_remove,
                ids.apps_blocked_note,
            ];

            match win.words_tab.get() {
                WORDS_TAB_LEARNED => {
                    extra_hidden.extend_from_slice(&snip_ids);
                    extra_hidden.extend_from_slice(&apps_ids);
                    let edit_h = ui_layout::scale_text(32, ts).max(32);
                    items.push(StackItem::Custom {
                        id: ids.learned_table,
                        height: 196,
                        gap_after: 12,
                    });
                    items.push(StackItem::Custom {
                        id: ids.learned_word_lbl,
                        height: 0,
                        gap_after: 4,
                    });
                    items.push(StackItem::Custom {
                        id: ids.learned_word,
                        height: edit_h,
                        gap_after: 10,
                    });
                    items.push(StackItem::InlineActions {
                        ids: vec![
                            ids.learned_add,
                            ids.import_learned,
                            ids.export_learned,
                            ids.learned_remove,
                            ids.clear_learned,
                        ],
                        gap: 8,
                        min_h: 30,
                        gap_after: 8,
                    });
                    items.push(StackItem::Custom {
                        id: ids.learned_status,
                        height: 0,
                        gap_after: 8,
                    });
                    items.push(StackItem::Section(ids.sec_phrases));
                    items.push(StackItem::Gap(8));
                    items.push(StackItem::Custom {
                        id: ids.phrases_table,
                        height: 168,
                        gap_after: 8,
                    });
                    items.push(StackItem::Custom {
                        id: ids.phrases_status,
                        height: 0,
                        gap_after: 6,
                    });
                    items.push(StackItem::InlineActions {
                        ids: vec![ids.phrases_remove, ids.phrases_clear],
                        gap: 8,
                        min_h: 30,
                        gap_after: 12,
                    });
                    items.push(StackItem::Section(ids.sec_vocab_packs));
                    push_icon(ICON_VOCAB_MEDICAL, icons::HEALTH, ui::Tone::Accent);
                    push_more_row(
                        &mut items,
                        ids.vocab_medical,
                        &more,
                        0,
                        None,
                        Some(ICON_VOCAB_MEDICAL),
                    );
                    push_icon(ICON_VOCAB_CHEMISTRY, icons::MATH, ui::Tone::Accent);
                    push_more_row(
                        &mut items,
                        ids.vocab_chemistry,
                        &more,
                        0,
                        None,
                        Some(ICON_VOCAB_CHEMISTRY),
                    );
                    push_icon(ICON_VOCAB_TECH, icons::MODE_CODE, ui::Tone::Accent);
                    push_more_row(
                        &mut items,
                        ids.vocab_tech,
                        &more,
                        0,
                        None,
                        Some(ICON_VOCAB_TECH),
                    );
                }
                WORDS_TAB_SNIPPETS => {
                    extra_hidden.extend_from_slice(&learned_ids);
                    extra_hidden.extend_from_slice(&apps_ids);
                    let trig_h = ui_layout::scale_text(30, ts).max(30);
                    let text_h = ui_layout::scale_text(48, ts).max(48);
                    items.push(StackItem::Custom {
                        id: ids.snip_table,
                        height: 136,
                        gap_after: 8,
                    });
                    items.push(StackItem::Custom {
                        id: ids.snip_trigger_lbl,
                        height: 0,
                        gap_after: 3,
                    });
                    items.push(StackItem::Custom {
                        id: ids.snip_trigger,
                        height: trig_h,
                        gap_after: 8,
                    });
                    items.push(StackItem::Custom {
                        id: ids.snip_text_lbl,
                        height: 0,
                        gap_after: 3,
                    });
                    items.push(StackItem::Custom {
                        id: ids.snip_text,
                        height: text_h,
                        gap_after: 8,
                    });
                    items.push(StackItem::Row(
                        RowSpec::new(ids.snip_scope_lbl)
                            .stack_control(true)
                            .control(RowControl::Segment {
                                ids: ids.snip_scope.to_vec(),
                                min_h: 28,
                                track_tag: TRACK_SNIP_SCOPE,
                            })
                            .divider(false),
                    ));
                    items.push(StackItem::InlineActions {
                        ids: vec![ids.snip_new, ids.snip_save, ids.snip_date, ids.snip_remove],
                        gap: 8,
                        min_h: 30,
                        gap_after: 6,
                    });
                    items.push(StackItem::Custom {
                        id: ids.snip_status,
                        height: 0,
                        gap_after: 6,
                    });
                    push_icon(ICON_SNIP_NOTE, icons::INFO, ui::Tone::Neutral);
                    items.push(StackItem::Row(
                        RowSpec::new(ids.snip_note).icon(ICON_SNIP_NOTE).card(true),
                    ));
                }
                _ => {
                    extra_hidden.extend_from_slice(&learned_ids);
                    extra_hidden.extend_from_slice(&snip_ids);
                    items.push(StackItem::InlineActions {
                        ids: vec![ids.apps_filter_mine, ids.apps_filter_all],
                        gap: 8,
                        min_h: 28,
                        gap_after: 8,
                    });
                    items.push(StackItem::Custom {
                        id: ids.apps_table,
                        height: 196,
                        gap_after: 16,
                    });
                    items.push(StackItem::Custom {
                        id: ids.apps_mode_lbl,
                        height: 0,
                        gap_after: 4,
                    });
                    items.push(StackItem::ModeBox {
                        seg_ids: ids.app_seg.to_vec(),
                        min_h: 34,
                        track_tag: TRACK_APPS_MODE,
                        desc_id: ids.apps_status,
                    });
                    items.push(StackItem::Row(
                        RowSpec::new(ids.apps_kb_lbl)
                            .stack_control(true)
                            .control(RowControl::Segment {
                                ids: ids.apps_kb_seg.to_vec(),
                                min_h: 28,
                                track_tag: TRACK_APPS_KB,
                            })
                            .divider(false),
                    ));
                    items.push(StackItem::Gap(4));
                    let can_keep = selected_app(win).is_some_and(|r| r.source == RowSource::ForNow);
                    let mut app_actions = vec![ids.apps_add, ids.apps_browse];
                    if can_keep {
                        app_actions.push(ids.apps_keep);
                    } else {
                        extra_hidden.push(ids.apps_keep);
                    }
                    app_actions.push(ids.apps_remove);
                    items.push(StackItem::InlineActions {
                        ids: app_actions,
                        gap: 8,
                        min_h: 30,
                        gap_after: 10,
                    });
                    push_icon(ICON_APPS_NOTE, icons::SHIELD, ui::Tone::Neutral);
                    items.push(StackItem::Row(
                        RowSpec::new(ids.apps_blocked_note).icon(ICON_APPS_NOTE).card(true),
                    ));
                }
            }
        }

        PAGE_TOOLS => {
            items.push(StackItem::Title(ids.tools_title));
            items.push(StackItem::State(ids.tools_state));

            items.push(StackItem::Section(ids.sec_your_kb));
            push_icon(ICON_TOOL_CLEAN, icons::TOOL_CLEAN, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.tool_clean_title)
                    .sub(ids.tool_clean_sub)
                    .icon(ICON_TOOL_CLEAN)
                    .control(RowControl::Single(ids.tools_clean)),
            ));
            push_icon(ICON_TOOL_TEST, icons::TOOL_TEST, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.tool_test_title)
                    .sub(ids.tool_test_sub)
                    .icon(ICON_TOOL_TEST)
                    .control(RowControl::Single(ids.tools_test)),
            ));
            push_icon(ICON_TOOL_MAP, icons::TOOL_MAP, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.tool_map_title)
                    .sub(ids.tool_map_sub)
                    .icon(ICON_TOOL_MAP)
                    .control(RowControl::Single(ids.tools_map)),
            ));
            push_icon(ICON_TOOL_PRACTICE, icons::TOOL_PRACTICE, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.tool_practice_title)
                    .sub(ids.tool_practice_sub)
                    .icon(ICON_TOOL_PRACTICE)
                    .control(RowControl::Single(ids.tools_practice)),
            ));

            items.push(StackItem::Section(ids.sec_health));
            items.push(StackItem::Gap(4));
            HEALTH.with(|h| {
                let checks = h.borrow();
                let bad = checks.iter().filter(|c| !c.ok).count();
                push_icon(
                    ICON_HEALTH_SUMMARY,
                    if bad == 0 { icons::CHECK } else { icons::WARNING },
                    if bad == 0 { ui::Tone::Success } else { ui::Tone::Attention },
                );
                let health_rcol = ui_layout::scale_text(276, ts).max(276);
                let show_rows = bad > 0 || win.health_details_open.get();
                if bad == 0 {
                    items.push(StackItem::Row(
                        RowSpec::new(ids.health_summary_title)
                            .sub(ids.health_summary_sub)
                            .icon(ICON_HEALTH_SUMMARY)
                            .right_col(health_rcol)
                            .control(RowControl::InlineGroup {
                                ids: vec![ids.health_details_btn, ids.health_again],
                                gap: 8,
                            })
                            .card(true),
                    ));
                } else {
                    extra_hidden.push(ids.health_details_btn);
                    items.push(StackItem::Row(
                        RowSpec::new(ids.health_summary_title)
                            .sub(ids.health_summary_sub)
                            .icon(ICON_HEALTH_SUMMARY)
                            .control(RowControl::Single(ids.health_again))
                            .card(true),
                    ));
                }
                for i in 0..crate::health::COUNT {
                    if !show_rows {
                        extra_hidden.push(ids.health_title[i]);
                        extra_hidden.push(ids.health_status[i]);
                        extra_hidden.push(ids.health_fix[i]);
                        continue;
                    }
                    let check = checks.get(i);
                    let ok = check.is_some_and(|c| c.ok);
                    let has_fix = check.is_some_and(|c| c.fix.is_some());
                    let itag = ICON_HEALTH_BASE + i as u16;
                    push_icon(
                        itag,
                        if ok { icons::CHECK } else { icons::WARNING },
                        if ok { ui::Tone::Success } else { ui::Tone::Attention },
                    );
                    let mut row = RowSpec::new(ids.health_title[i])
                        .sub(ids.health_status[i])
                        .icon(itag);
                    if has_fix {
                        row = row.control(RowControl::Single(ids.health_fix[i]));
                    } else {
                        extra_hidden.push(ids.health_fix[i]);
                        if ok {
                            let btag = BADGE_HEALTH_BASE + i as u16;
                            badges.push((btag, tr(T::BadgeOk).to_string(), ui::Tone::Success));
                            row = row.badge(btag, ui_layout::scale_text(88, ts).max(88));
                        }
                    }
                    items.push(StackItem::Row(row));
                }
            });

            items.push(StackItem::Section(ids.sec_stats));
            push_icon(ICON_TOOL_STATS, icons::SCORE, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.stats_title)
                    .sub(ids.stats_sub)
                    .icon(ICON_TOOL_STATS)
                    .right_col(ui_layout::scale_text(212, ts).max(212))
                    .control(RowControl::InlineGroup {
                        ids: vec![ids.tools_stats, ids.tools_by_app],
                        gap: 8,
                    })
                    .divider(false),
            ));
        }

        PAGE_PRIVACY => {
            items.push(StackItem::Title(ids.privacy_title));
            items.push(StackItem::State(ids.privacy_state));

            items.push(StackItem::Section(ids.sec_promises));
            push_icon(ICON_PRIV1, icons::SHIELD, ui::Tone::Success);
            badges.push((BADGE_PRIV_OFFLINE, tr(T::BadgeOffline).to_string(), ui::Tone::Success));
            items.push(StackItem::Row(
                RowSpec::new(ids.priv1_title)
                    .sub(ids.priv1_sub)
                    .icon(ICON_PRIV1)
                    .badge(BADGE_PRIV_OFFLINE, ui_layout::scale_text(92, ts).max(92)),
            ));
            push_icon(ICON_PRIV2, icons::PRIVACY, ui::Tone::Success);
            badges.push((BADGE_PRIV_ZERO, tr(T::BadgeZeroLog).to_string(), ui::Tone::Success));
            items.push(StackItem::Row(
                RowSpec::new(ids.priv2_title)
                    .sub(ids.priv2_sub)
                    .icon(ICON_PRIV2)
                    .badge(BADGE_PRIV_ZERO, ui_layout::scale_text(114, ts).max(114)),
            ));
            push_icon(ICON_PRIV3, icons::LEARNED, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.priv3_title)
                    .sub(ids.priv3_sub)
                    .icon(ICON_PRIV3)
                    .control(RowControl::Single(ids.edit_learned)),
            ));

            items.push(StackItem::Section(ids.sec_about));
            push_icon(ICON_ABOUT, icons::INFO, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.about_ver_title)
                    .sub(ids.about_license)
                    .icon(ICON_ABOUT)
                    .right_col(ui_layout::scale_text(290, ts).max(290))
                    .control(RowControl::InlineGroup {
                        ids: vec![ids.check_updates, ids.link_github],
                        gap: 8,
                    })
                    .card(true),
            ));
            if let Some(ac) = ids.about_autocorrect {
                push_icon(ICON_WARN_AC, icons::WARNING, ui::Tone::Attention);
                items.push(StackItem::Row(
                    RowSpec::new(ac).icon(ICON_WARN_AC).warning(true),
                ));
            }

            let mut adv_children = Vec::new();
            push_icon(ICON_SYNC_FOLDER, icons::FOLDER, ui::Tone::Neutral);
            adv_children.push(StackItem::Row(
                RowSpec::new(ids.folder_label)
                    .icon(ICON_SYNC_FOLDER)
                    .control(RowControl::InlineGroup {
                        ids: vec![ids.sync_folder, ids.this_pc],
                        gap: 8,
                    })
                    .divider(false),
            ));
            adv_children.push(StackItem::Custom {
                id: ids.privacy_status,
                height: 0,
                gap_after: 4,
            });
            push_icon(ICON_SYNC_SETTINGS, icons::REFRESH, ui::Tone::Accent);
            push_more_row(
                &mut adv_children,
                ids.sync_settings,
                &more,
                MORE_SYNC_SETTINGS,
                None,
                Some(ICON_SYNC_SETTINGS),
            );
            push_icon(ICON_RESTART, icons::RESTART, ui::Tone::Neutral);
            push_more_row(
                &mut adv_children,
                ids.restart,
                &more,
                MORE_RESTART,
                None,
                Some(ICON_RESTART),
            );
            items.push(StackItem::Advanced {
                header_btn: ids.adv_privacy,
                open: adv_open,
                children: adv_children,
            });
        }

        PAGE_HELP => {
            items.push(StackItem::Title(ids.help_title));
            items.push(StackItem::State(ids.help_state));

            items.push(StackItem::Section(ids.sec_activity));
            push_icon(ICON_ACTIVITY_KEEP, icons::HISTORY, ui::Tone::Accent);
            push_more_row(
                &mut items,
                ids.activity_keep,
                &more,
                0,
                None,
                Some(ICON_ACTIVITY_KEEP),
            );
            items.push(StackItem::Gap(8));
            let act_h = if righttype::notice::recent().is_empty() {
                92
            } else {
                210
            };
            items.push(StackItem::Custom {
                id: ids.activity_table,
                height: act_h,
                gap_after: 4,
            });
            items.push(StackItem::Row(
                RowSpec::new(ids.activity_status)
                    .control(RowControl::Single(ids.activity_clear))
                    .divider(false),
            ));

            items.push(StackItem::Section(ids.sec_help));
            push_icon(ICON_TOUR, icons::MODE_SUGGEST, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.tour_title)
                    .sub(ids.tour_sub)
                    .icon(ICON_TOUR)
                    .control(RowControl::Single(ids.help_tour)),
            ));
            push_icon(ICON_HELP_HOTKEYS, icons::HOTKEYS, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.hotkeys_win_title)
                    .sub(ids.hotkeys_win_sub)
                    .icon(ICON_HELP_HOTKEYS)
                    .control(RowControl::Single(ids.help_hotkeys)),
            ));
            push_icon(ICON_REPORT, icons::INFO, ui::Tone::Neutral);
            items.push(StackItem::Row(
                RowSpec::new(ids.report_title)
                    .sub(ids.report_sub)
                    .icon(ICON_REPORT)
                    .control(RowControl::Single(ids.help_report)),
            ));

            items.push(StackItem::Section(ids.sec_sponsor));
            push_icon(ICON_SPONSOR, icons::SUPPORT, ui::Tone::Accent);
            items.push(StackItem::Row(
                RowSpec::new(ids.sponsor_free_title)
                    .sub(ids.sponsor_free_sub)
                    .icon(ICON_SPONSOR)
                    .control(RowControl::Single(ids.sponsor_github))
                    .card(true),
            ));
            items.push(StackItem::ModeBox {
                seg_ids: vec![ids.tip_pp, ids.tip_ln, ids.tip_onchain],
                min_h: 32,
                track_tag: TRACK_TIP_NET,
                desc_id: ids.tip_desc,
            });
            items.push(StackItem::Figure(ui_layout::FigureSlot {
                tag: FIG_QR,
                height: 152,
                control_id: None,
            }));
            let addr_h = ui_layout::scale_text(42, ts).max(40);
            items.push(StackItem::Custom {
                id: ids.tip_address,
                height: addr_h,
                gap_after: 8,
            });
            items.push(StackItem::InlineActions {
                ids: vec![ids.tip_copy],
                gap: 8,
                min_h: 30,
                gap_after: 12,
            });
            push_icon(ICON_QR_NOTE, icons::INFO, ui::Tone::Neutral);
            items.push(StackItem::Row(
                RowSpec::new(ids.tip_qr_note).icon(ICON_QR_NOTE).card(true),
            ));
        }

        PAGE_SEARCH => {
            items.push(StackItem::Title(ids.search_title));
            items.push(StackItem::State(ids.search_state));
            let hits_len = win.search_hits.borrow().len().min(SEARCH_MAX_RESULTS);
            if hits_len == 0 {
                items.push(StackItem::Custom {
                    id: ids.search_empty,
                    height: 0,
                    gap_after: 12,
                });
                for idx in 0..SEARCH_MAX_RESULTS {
                    extra_hidden.push(ids.search_res_title[idx]);
                    extra_hidden.push(ids.search_res_sub[idx]);
                    extra_hidden.push(ids.search_res_btn[idx]);
                }
            } else {
                extra_hidden.push(ids.search_empty);
                for idx in 0..hits_len {
                    items.push(StackItem::Row(
                        RowSpec::new(ids.search_res_title[idx])
                            .sub(ids.search_res_sub[idx])
                            .control(RowControl::Single(ids.search_res_btn[idx])),
                    ));
                }
                for idx in hits_len..SEARCH_MAX_RESULTS {
                    extra_hidden.push(ids.search_res_title[idx]);
                    extra_hidden.push(ids.search_res_sub[idx]);
                    extra_hidden.push(ids.search_res_btn[idx]);
                }
            }
        }

        _ => {}
    }

    (items, extra_hidden, tile_icons, badges)
}

fn page_nav_title(page: u8) -> T {
    NAV.iter()
        .find(|(_, p, _)| *p == page)
        .map_or(T::NavFixing, |&(t, _, _)| t)
}

fn rank_search_matches(raw_query: &str) -> Vec<SearchEntry> {
    let q = raw_query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let mut variants = Vec::with_capacity(4);
    let low = q.to_lowercase();
    if !low.is_empty() {
        variants.push(low);
    }
    for cand in [
        righttype::layout::auto_convert(q),
        righttype::layout::en_to_th(q),
        righttype::layout::th_to_en(q),
    ] {
        let c = cand.trim().to_lowercase();
        if !c.is_empty() && !variants.contains(&c) {
            variants.push(c);
        }
    }
    let mut scored: Vec<(u8, usize, SearchEntry)> = Vec::new();
    for (idx, &entry) in SEARCH_INDEX.iter().enumerate() {
        let t_en = entry.title.get(Lang::En).to_lowercase();
        let t_th = entry.title.get(Lang::Th).to_lowercase();
        let s_en = entry.sub.get(Lang::En).to_lowercase();
        let s_th = entry.sub.get(Lang::Th).to_lowercase();
        let kw = entry.keywords.to_lowercase();

        let mut best: Option<u8> = None;
        for v in &variants {
            let rank = if t_en.starts_with(v) || t_th.starts_with(v) {
                Some(0)
            } else if t_en.contains(v) || t_th.contains(v) {
                Some(1)
            } else if s_en.contains(v) || s_th.contains(v) || kw.contains(v) {
                Some(2)
            } else {
                None
            };
            if let Some(r) = rank {
                best = Some(best.map_or(r, |cur| cur.min(r)));
            }
        }
        if let Some(r) = best {
            scored.push((r, idx, entry));
        }
    }
    scored.sort_by_key(|(r, idx, _)| (*r, *idx));
    scored
        .into_iter()
        .take(SEARCH_MAX_RESULTS)
        .map(|(_, _, e)| e)
        .collect()
}

fn apply_search_query(win: &SettingsWindow) {
    let s = &win.surface;
    let ids = &win.ids;
    let raw = s.text_of(ids.search_edit);
    let q = raw.trim();
    if q.is_empty() {
        win.search_hits.borrow_mut().clear();
        if s.page() == PAGE_SEARCH {
            let back = win.active_page.get().clamp(PAGE_FIXING, PAGE_HELP);
            go_to(win, back);
        }
        return;
    }
    let hits = rank_search_matches(q);
    for (i, entry) in hits.iter().enumerate() {
        s.set_text(ids.search_res_title[i], tr(entry.title));
        s.set_text(ids.search_res_sub[i], tr(entry.sub));
        let dest = format!("{}  ›", tr(page_nav_title(entry.page)));
        s.set_text(ids.search_res_btn[i], &dest);
    }
    if hits.is_empty() {
        s.set_text(ids.search_state, &trf(T::SearchEmptyTitle, &[("q", q)]));
        s.set_text_style(ids.search_state, TextStyle::StateOff);
    } else {
        s.set_text(
            ids.search_state,
            &trf(T::SearchMatchCount, &[("n", &hits.len().to_string())]),
        );
        s.set_text_style(ids.search_state, TextStyle::State);
    }
    *win.search_hits.borrow_mut() = hits;
    if s.page() != PAGE_SEARCH {
        cancel_preview();
        s.prepare_page(PAGE_SEARCH);
    }
    relayout(win);
}

fn jump_to_search_hit(win: &SettingsWindow, idx: usize) {
    let Some(entry) = win.search_hits.borrow().get(idx).copied() else {
        return;
    };
    win.surface.set_text(win.ids.search_edit, "");
    win.search_hits.borrow_mut().clear();
    if entry.adv {
        win.adv_open.borrow_mut()[(entry.page - 1) as usize] = true;
        let adv_btn = match entry.page {
            PAGE_FIXING => Some(win.ids.adv_fixing),
            PAGE_CURSOR => Some(win.ids.adv_cursor),
            PAGE_KEYBOARD => Some(win.ids.adv_keyboard),
            PAGE_SWITCHING => Some(win.ids.adv_switching),
            PAGE_PRIVACY => Some(win.ids.adv_privacy),
            _ => None,
        };
        if let Some(btn) = adv_btn {
            win.surface.set_fold_open(btn, true);
        }
    }
    if let Some(tab) = entry.words_tab {
        win.words_tab.set(tab);
    }
    if entry.page == PAGE_TOOLS {
        let tid = (entry.target_id)(&win.ids);
        if tid == win.ids.health_again {
            win.health_details_open.set(true);
        }
    }
    go_to(win, entry.page);
    let target_hwnd = win.surface.hwnd_of((entry.target_id)(&win.ids));
    win.surface.scroll_into_view(target_hwnd);
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(target_hwnd);
    }
}

fn reset_clear_confirm(win: &SettingsWindow) {
    if let Some((armed_id, _)) = win.confirm_clear.replace(None) {
        win.surface.set_text(armed_id, tr(T::BtnClearAll));
    }
}

fn arm_or_confirm_clear(win: &SettingsWindow, id: u16) -> bool {
    if let Some((armed_id, at)) = win.confirm_clear.get() {
        if armed_id == id && at.elapsed() < std::time::Duration::from_secs(4) {
            win.confirm_clear.set(None);
            win.surface.set_text(id, tr(T::BtnClearAll));
            return true;
        }
        win.surface.set_text(armed_id, tr(T::BtnClearAll));
    }
    win.confirm_clear.set(Some((id, std::time::Instant::now())));
    win.surface.set_text(id, tr(T::BtnClearConfirm));
    relayout(win);
    false
}

fn start_hero_stage_with(win: &SettingsWindow, style: Option<InkStyle>) {
    HERO_STAGE_ANIM.with(|a| {
        *a.borrow_mut() = Some(StageAnim {
            style,
            started: std::time::Instant::now(),
        });
    });
    if let Some(rc96) = hero_stage_rc96() {
        win.surface.repaint_canvas_band_96(rc96);
    }
    if style.is_some() && crate::overlay::client_animation_on() {
        win.surface.request_vsync();
    }
}

fn start_hero_stage_anim(win: &SettingsWindow) {
    let style = righttype::feedback::liquid_ink().then(righttype::liquid_ink::style);
    start_hero_stage_with(win, style);
}

// --------------------------------------------------------- Sync state -> UI

fn detected_keyboards_line() -> String {
    use righttype::layout::{english_variant, thai_variant, EnglishVariant, ThaiVariant};
    let thai = match thai_variant() {
        ThaiVariant::Kedmanee => T::KbKedmanee,
        ThaiVariant::Pattachote => T::KbPattachote,
        ThaiVariant::Manoonchai => T::KbManoonchai,
    };
    let english = match english_variant() {
        EnglishVariant::Us => T::KbUs,
        EnglishVariant::Uk => T::KbUk,
        EnglishVariant::Dvorak => T::KbDvorak,
        EnglishVariant::Colemak => T::KbColemak,
    };
    trf(
        T::KbDetected,
        &[("thai", tr(thai)), ("english", tr(english))],
    )
}

fn sync(win: &SettingsWindow) {
    let s = &win.surface;
    let ids = &win.ids;

    let mode = hook::mode();
    let is_on = hook::is_enabled();
    s.set_checked(ids.mode_auto, mode == hook::Mode::Auto);
    s.set_checked(ids.mode_suggest, mode == hook::Mode::Suggest);
    s.set_checked(ids.mode_manual, mode == hook::Mode::Manual || mode == hook::Mode::Code);
    s.set_text(
        ids.mode_desc,
        tr(match mode {
            hook::Mode::Auto => T::DescAuto,
            hook::Mode::Suggest => T::DescSuggest,
            hook::Mode::Manual | hook::Mode::Code => T::DescManual,
        }),
    );
    s.set_text(
        ids.fixing_state,
        tr(if !is_on {
            T::StateFixingOff
        } else {
            match mode {
                hook::Mode::Auto => T::StateFixingAuto,
                hook::Mode::Suggest => T::StateFixingSuggest,
                hook::Mode::Manual | hook::Mode::Code => T::StateFixingManual,
            }
        }),
    );
    s.set_text_style(
        ids.fixing_state,
        if is_on { TextStyle::State } else { TextStyle::StateOff },
    );

    s.set_checked(ids.live_typing.ctl, hook::live_typing());
    s.set_enabled(ids.live_typing.ctl, is_on && mode != hook::Mode::Manual);
    s.set_checked(ids.spelling.ctl, hook::fixes_spelling());
    s.set_checked(ids.kb_addresses.ctl, righttype::policy::fixes_addresses());
    s.set_checked(ids.learn.ctl, learn::is_enabled());
    s.set_checked(ids.enabled.ctl, is_on);
    s.set_checked(ids.startup.ctl, startup::is_enabled());
    s.set_checked(
        ids.kb_short_numbers.ctl,
        righttype::policy::reads_short_numbers(),
    );
    s.set_checked(ids.predict.ctl, crate::habits::is_enabled());
    s.set_checked(ids.hyphens.ctl, hook::fixes_hyphens());
    s.set_checked(ids.enter_guard.ctl, hook::guards_enter());
    s.set_checked(ids.thai_word_delete.ctl, hook::deletes_thai_words());

    // Page 2: At the cursor
    let level = crate::caret::level();
    for (j, &id) in ids.fb_segs.iter().enumerate() {
        s.set_checked(id, FEEDBACK_LEVELS[j] == level);
    }
    s.set_text(
        ids.cursor_state,
        tr(match level {
            righttype::offer_pill::FeedbackLevel::Minimal => T::StateCursorMinimal,
            righttype::offer_pill::FeedbackLevel::Normal => T::StateCursorNormal,
            righttype::offer_pill::FeedbackLevel::Detailed => T::StateCursorDetailed,
        }),
    );
    s.set_checked(ids.audio_click.ctl, righttype::feedback::audio_click());
    s.set_checked(ids.offer_sound.ctl, righttype::feedback::offer_sound());

    let now_dark = ui::is_dark();
    let now_accent = ui::accent_template();
    let now_sys_accent = (now_accent == AccentTemplate::System)
        .then(ui::windows_accent_rgb)
        .flatten();
    let accent_idx = AccentTemplate::ALL
        .iter()
        .position(|&t| t == now_accent)
        .unwrap_or(0);
    if win.last_swatch_dark.get() != Some(now_dark)
        || win.last_accent.get() != now_accent
        || win.last_sys_accent.get() != now_sys_accent
    {
        s.set_menu_items(ids.accent_menu, build_accent_items(now_dark), accent_idx);
        win.last_swatch_dark.set(Some(now_dark));
        win.last_sys_accent.set(now_sys_accent);
        win.last_accent.set(now_accent);
    } else {
        s.set_menu_selected(ids.accent_menu, accent_idx);
    }
    s.set_menu_selected(ids.effect_menu, effect_menu_index());
    s.set_enabled(ids.preview_replay, righttype::feedback::liquid_ink());
    let ostyle = overlay::offer_style();
    s.set_checked(ids.offer_solid, ostyle == overlay::OfferStyle::Glow);
    s.set_checked(ids.offer_sheer, ostyle == overlay::OfferStyle::Glass);
    s.set_text(
        ids.preview_hold,
        tr(if now_dark { T::BtnHoldLight } else { T::BtnHoldDark }),
    );
    s.set_checked(ids.complete_thai.ctl, hook::completes_thai());
    s.set_checked(ids.remember_lines.ctl, hook::remembers_lines());
    s.set_checked(ids.kb_password_tag.ctl, crate::pwhint::is_enabled());
    s.set_checked(ids.kb_caret_list.ctl, crate::caretlist::enabled());
    s.set_checked(ids.kb_ghosts.ctl, hook::ghosts());
    s.set_checked(ids.kb_cycle.ctl, hook::cycles_characters());
    s.set_checked(ids.kb_show_keys.ctl, crate::onscreen::enabled());
    s.set_checked(ids.kb_rest.ctl, crate::rest::enabled());

    // Page 3: Keyboard and shortcuts
    s.set_text(ids.kb_detected, &detected_keyboards_line());
    s.set_checked(ids.kb_shortcuts.ctl, hook::shortcuts_in_english());
    s.set_checked(ids.kb_palette_double_ctrl.ctl, hook::palette_double_ctrl());
    s.set_checked(ids.kb_accents.ctl, hook::holds_for_accents());
    s.set_checked(ids.kb_ctrl_hold.ctl, hook::ctrl_hold_opens_sheet());
    for (j, &id) in ids.kb_numlock.iter().enumerate() {
        s.set_checked(id, KEY_GUARDS[j] == hook::numlock_mode());
    }
    for (j, &id) in ids.kb_insert.iter().enumerate() {
        s.set_checked(id, KEY_GUARDS[j] == hook::insert_mode());
    }
    s.set_checked(ids.kb_scanner.ctl, hook::fixes_scanners());
    s.set_checked(ids.kb_fake.ctl, hook::guards_fake_keyboards());

    // Page 4: Switching language
    s.set_checked(ids.kb_guard.ctl, hook::guards_switch());
    s.set_checked(ids.kb_grave.ctl, hook::grave_types());
    sync_switch(win);

    // Page 5: Your words and apps
    let tab = win.words_tab.get();
    for (i, &tid) in ids.words_tabs.iter().enumerate() {
        s.set_checked(tid, i == tab);
    }
    s.set_text(
        ids.words_tab_desc,
        tr(match tab {
            WORDS_TAB_LEARNED => T::LearnedIntro,
            WORDS_TAB_SNIPPETS => T::SnippetsIntro,
            _ => T::AppsIntro,
        }),
    );
    s.set_checked(ids.apps_filter_mine, !win.show_all_apps.get());
    s.set_checked(ids.apps_filter_all, win.show_all_apps.get());
    s.set_checked(
        ids.vocab_medical.ctl,
        righttype::dict::pack_enabled(righttype::dict::PACK_MEDICAL),
    );
    s.set_checked(
        ids.vocab_chemistry.ctl,
        righttype::dict::pack_enabled(righttype::dict::PACK_CHEMISTRY),
    );
    s.set_checked(
        ids.vocab_tech.ctl,
        righttype::dict::pack_enabled(righttype::dict::PACK_TECH),
    );
    sync_words_summary(win);
    sync_app_choice(win);

    // Page 6: Tools
    sync_tools_state(win);
    s.set_text(
        ids.health_details_btn,
        tr(if win.health_details_open.get() {
            T::HealthHideDetails
        } else {
            T::HealthShowDetails
        }),
    );

    // Page 7: Privacy
    s.set_text(
        ids.folder_label,
        &match learn::folder() {
            Some(folder) => trf(T::LearnedInFolder, &[("v", &folder.to_string_lossy())]),
            None => tr(T::LearnedHere).to_string(),
        },
    );
    s.set_checked(ids.sync_settings.ctl, config::SYNC_SETTINGS.load(Ordering::Relaxed));
    s.set_checked(
        ids.restart.ctl,
        config::RESTART_AFTER_CRASH.load(Ordering::Relaxed),
    );

    // Page 8: Help and messages
    s.set_checked(ids.activity_keep.ctl, righttype::notice::keeping());
    let net = TIP_NETWORK.load(Ordering::Relaxed);
    s.set_checked(ids.tip_pp, net == 0);
    s.set_checked(ids.tip_ln, net == 1);
    s.set_checked(ids.tip_onchain, net == 2);
    match net {
        0 => {
            s.set_text(ids.tip_address, PROMPTPAY_DISPLAY);
            s.set_text(ids.tip_desc, tr(T::SponsorPpDesc));
        }
        1 => {
            s.set_text(ids.tip_address, BTC_LIGHTNING);
            s.set_text(ids.tip_desc, tr(T::SponsorLnDesc));
        }
        _ => {
            s.set_text(ids.tip_address, BTC_MAINNET);
            s.set_text(ids.tip_desc, tr(T::SponsorBtcDesc));
        }
    }

    // Sidebar language selector
    let lang = i18n::lang();
    s.set_checked(ids.lang_en, lang == Lang::En);
    s.set_checked(ids.lang_th, lang == Lang::Th);
}

fn sync_words_summary(win: &SettingsWindow) {
    let words = learn::count().to_string();
    let snips = hook::snippets().len().to_string();
    let apps = win.apps.borrow().len().to_string();
    win.surface.set_text(
        win.ids.words_state,
        &trf(
            T::StateWordsSummary,
            &[("n", &words), ("k", &snips), ("m", &apps)],
        ),
    );
}

fn sync_tools_state(win: &SettingsWindow) {
    let bad = HEALTH.with(|h| h.borrow().iter().filter(|c| !c.ok).count());
    let s = &win.surface;
    if bad == 0 {
        s.set_text(win.ids.tools_state, tr(T::StateToolsOk));
        s.set_text_style(win.ids.tools_state, TextStyle::State);
        s.set_text(win.ids.health_summary_title, tr(T::HealthAllOkTitle));
        s.set_text_style(win.ids.health_summary_title, TextStyle::BodyStrong);
        s.set_text(win.ids.health_summary_sub, tr(T::StateToolsOk));
    } else {
        let bad_str = bad.to_string();
        let attention = trf(T::StateToolsAttention, &[("n", &bad_str)]);
        s.set_text(win.ids.tools_state, &attention);
        s.set_text_style(win.ids.tools_state, TextStyle::WarningTitle);
        s.set_text(
            win.ids.health_summary_title,
            &trf(T::HealthIssuesTitle, &[("n", &bad_str)]),
        );
        s.set_text_style(win.ids.health_summary_title, TextStyle::WarningTitle);
        s.set_text(win.ids.health_summary_sub, &attention);
    }
}

fn refresh_health(win: &SettingsWindow) {
    let s = &win.surface;
    let checks = crate::health::run();
    for (i, check) in checks.iter().enumerate().take(crate::health::COUNT) {
        s.set_text_style(
            win.ids.health_title[i],
            if check.ok { TextStyle::Body } else { TextStyle::WarningTitle },
        );
        s.set_text(win.ids.health_status[i], &check.status);
        let label = check.fix.as_ref().map(|(l, _)| tr(*l)).unwrap_or("");
        s.set_text(win.ids.health_fix[i], label);
    }
    HEALTH.with(|h| *h.borrow_mut() = checks);
    sync_tools_state(win);
}

fn fill_health(win: &SettingsWindow) {
    refresh_health(win);
    if win.surface.page() == PAGE_TOOLS {
        relayout(win);
    }
}

// --------------------------------------------------------- Click & Menu events

fn menu_picked(win: &SettingsWindow, id: u16, chosen: usize) {
    let ids = &win.ids;
    if id == ids.accent_menu {
    if let Some(&tmpl) = AccentTemplate::ALL.get(chosen) {
        ui::set_accent_template(tmpl);
        config::persist();
        ui::refresh_all_surfaces();
        sync(win);
        relayout(win);
        if win.surface.page() == PAGE_CURSOR {
            start_hero_stage_anim(win);
        }
    }
    } else if id == ids.effect_menu {
        if let Some(&opt) = EFFECT_MENU_CHOICES.get(chosen) {
            let audio = righttype::feedback::audio_click();
            match opt {
                Some(st) => {
                    righttype::liquid_ink::set_style(st);
                    hook::set_wave1_feedback(true, audio);
                    config::persist();
                    sync(win);
                    relayout(win);
                    preview_ink_in_stage(win, st);
                }
                None => {
                    cancel_preview();
                    hook::set_wave1_feedback(false, audio);
                    config::persist();
                    sync(win);
                    relayout(win);
                    start_hero_stage_anim(win);
                }
            }
        }
    } else if id == ids.kb_caps_menu {
        if let Some(&mode) = CAPS_MODES.get(chosen) {
            hook::set_caps_mode(mode);
            config::persist();
            sync(win);
            relayout(win);
        }
    }
}

fn clicked(win: &Rc<SettingsWindow>, id: u16) {
    let ids = &win.ids;
    let s = &win.surface;

    if let Some(res_idx) = ids.search_res_btn.iter().position(|&b| b == id) {
        jump_to_search_hit(win, res_idx);
        return;
    }

    // Navigation rail
    if let Some(i) = ids.nav.iter().position(|&n| n == id) {
        let target = NAV[i].1;
        if !s.text_of(ids.search_edit).trim().is_empty() {
            s.set_text(ids.search_edit, "");
            win.search_hits.borrow_mut().clear();
        }
        go_to(win, target);
        return;
    }

    // Inline "More" expanders
    for (more_idx, row) in ids.all_more_rows() {
        if row.btn == Some(id) {
            let open = {
                let mut arr = win.more_open.borrow_mut();
                arr[more_idx] = !arr[more_idx];
                arr[more_idx]
            };
            s.set_text(id, tr(if open { T::BtnLess } else { T::BtnMore }));
            relayout(win);
            return;
        }
    }

    // Collapsible "Advanced" folds
    let adv_buttons = [
        (PAGE_FIXING, ids.adv_fixing),
        (PAGE_CURSOR, ids.adv_cursor),
        (PAGE_KEYBOARD, ids.adv_keyboard),
        (PAGE_SWITCHING, ids.adv_switching),
        (PAGE_PRIVACY, ids.adv_privacy),
    ];
    for (p_id, btn_id) in adv_buttons {
        if id == btn_id {
            let idx = (p_id - 1) as usize;
            let open = {
                let mut arr = win.adv_open.borrow_mut();
                arr[idx] = !arr[idx];
                arr[idx]
            };
            s.set_fold_open(btn_id, open);
            relayout(win);
            return;
        }
    }

    // Language switch
    if id == ids.lang_en || id == ids.lang_th {
        let lang = if id == ids.lang_th { Lang::Th } else { Lang::En };
        if lang != i18n::lang() {
            config::set_language(Some(lang));
            config::persist();
            let page = win.active_page.get().clamp(PAGE_FIXING, PAGE_HELP);
            let mut rc = RECT::default();
            let has_rc = unsafe { GetWindowRect(s.hwnd, &mut rc).is_ok() };
            REBUILD_STATE.with(|st| {
                *st.borrow_mut() = Some(RebuildState {
                    rect: has_rc.then_some(rc),
                    words_tab: win.words_tab.get(),
                    adv_open: *win.adv_open.borrow(),
                    more_open: *win.more_open.borrow(),
                });
            });
            finish(win);
            open_on(page, None);
        }
        return;
    }

    // Page 1: Fixing words
    if id == ids.mode_auto || id == ids.mode_suggest || id == ids.mode_manual {
        let mode = if id == ids.mode_auto {
            hook::Mode::Auto
        } else if id == ids.mode_suggest {
            hook::Mode::Suggest
        } else {
            hook::Mode::Manual
        };
        hook::set_mode(mode);
        config::persist();
        sync(win);
        relayout(win);
        return;
    }
    if id == ids.live_typing.ctl {
        hook::set_live_typing(s.checked(id));
        config::persist();
        sync(win);
        relayout(win);
        return;
    }
    if id == ids.spelling.ctl {
        hook::set_fixes_spelling(s.checked(id));
        config::persist();
        sync(win);
        relayout(win);
        return;
    } else if id == ids.kb_addresses.ctl {
        righttype::policy::set_fixes_addresses(s.checked(id));
        config::persist();
        sync(win);
        relayout(win);
        return;
    } else if id == ids.learn.ctl {
        learn::set_enabled(s.checked(id));
        config::persist();
    } else if id == ids.enabled.ctl {
        hook::set_enabled(s.checked(id));
        config::persist();
    } else if id == ids.startup.ctl {
        startup::set_enabled(s.checked(id));
    } else if id == ids.kb_short_numbers.ctl {
        righttype::policy::set_reads_short_numbers(s.checked(id));
        config::persist();
    } else if id == ids.predict.ctl {
        crate::habits::set_enabled(s.checked(id));
        config::persist();
    } else if id == ids.clear_habits {
        crate::habits::clear();
        overlay::show(tr(T::ToastHabitsCleared));
    } else if id == ids.hyphens.ctl {
        hook::set_fixes_hyphens(s.checked(id));
        config::persist();
    } else if id == ids.enter_guard.ctl {
        hook::set_guards_enter(s.checked(id));
        config::persist();
    } else if id == ids.thai_word_delete.ctl {
        hook::set_deletes_thai_words(s.checked(id));
        config::persist();
    }
    // Page 2: At the cursor
    else if let Some(j) = ids.fb_segs.iter().position(|&b| b == id) {
        crate::caret::set_level(FEEDBACK_LEVELS[j]);
        config::persist();
        sync(win);
        start_hero_stage_anim(win);
        relayout(win);
        return;
    } else if id == ids.audio_click.ctl {
        hook::set_wave1_feedback(righttype::feedback::liquid_ink(), s.checked(id));
        config::persist();
    } else if id == ids.offer_sound.ctl {
        righttype::feedback::set_offer_sound(s.checked(id));
        config::persist();
    } else if id == ids.offer_solid || id == ids.offer_sheer {
        let style = if id == ids.offer_sheer {
            overlay::OfferStyle::Glass
        } else {
            overlay::OfferStyle::Glow
        };
        overlay::set_offer_style(style);
        config::persist();
        sync(win);
        start_hero_stage_anim(win);
        ui::redraw_all(s.hwnd);
        return;
    } else if id == ids.preview_replay {
        if righttype::feedback::liquid_ink() {
            preview_ink_in_stage(win, righttype::liquid_ink::style());
        } else {
            start_hero_stage_anim(win);
        }
        return;
    } else if id == ids.complete_thai.ctl {
        hook::set_completes_thai(s.checked(id));
        config::persist();
        sync(win);
        relayout(win);
        return;
    } else if id == ids.remember_lines.ctl {
        hook::set_remembers_lines(s.checked(id));
        config::persist();
    } else if id == ids.edit_phrases {
        win.words_tab.set(WORDS_TAB_LEARNED);
        fill_learned(win, None);
        fill_phrases(win);
        go_to(win, PAGE_WORDS);
        s.scroll_into_view(s.hwnd_of(ids.phrases_clear));
        return;
    } else if id == ids.kb_password_tag.ctl {
        crate::pwhint::set_enabled(s.checked(id));
        config::persist();
        sync(win);
        relayout(win);
        return;
    } else if id == ids.kb_caret_list.ctl {
        crate::caretlist::set_enabled(s.checked(id));
        config::persist();
    } else if id == ids.kb_ghosts.ctl {
        hook::set_ghosts(s.checked(id));
        config::persist();
    } else if id == ids.kb_cycle.ctl {
        hook::set_cycles_characters(s.checked(id));
        config::persist();
    } else if id == ids.kb_show_keys.ctl {
        crate::onscreen::set_enabled(s.checked(id));
        config::persist();
    } else if id == ids.kb_rest.ctl {
        crate::rest::set_enabled(s.checked(id));
        config::persist();
    }
    // Page 3: Keyboard and shortcuts
    else if let Some(i) = ids.key_buttons.iter().position(|&b| b == id) {
        clear_capturing_btn(win);
        win.capturing_idx.set(Some(i));
        s.set_text(id, tr(T::BtnListening));
        let action = Action::ALL[i];
        hook::begin_capture(action, s.hwnd.0 as isize);
        s.set_text(
            ids.keys_status,
            &trf(T::HkPress, &[("v", tr(action_label(action)))]),
        );
        relayout(win);
        return;
    } else if let Some(i) = ids.key_clear_buttons.iter().position(|&b| b == id) {
        hook::cancel_capture();
        clear_capturing_btn(win);
        let action = Action::ALL[i];
        let mut keys = hook::hotkeys();
        keys.clear(action);
        hook::set_hotkeys(keys);
        config::persist();
        show_hotkeys(win);
        s.set_text(
            ids.keys_status,
            &trf(T::HkCleared, &[("v", tr(action_label(action)))]),
        );
        relayout(win);
        return;
    } else if id == ids.keys_reset {
        hook::cancel_capture();
        clear_capturing_btn(win);
        hook::set_hotkeys(Hotkeys::default());
        config::persist();
        show_hotkeys(win);
        s.set_text(ids.keys_status, tr(T::HkReset));
        relayout(win);
        return;
    } else if id == ids.kb_palette_double_ctrl.ctl {
        hook::set_palette_double_ctrl(s.checked(id));
        config::persist();
        sync(win);
        return;
    } else if id == ids.kb_shortcuts.ctl {
        hook::set_shortcuts_in_english(s.checked(id));
        config::persist();
        sync(win);
        relayout(win);
        return;
    } else if id == ids.kb_accents.ctl {
        hook::set_holds_for_accents(s.checked(id));
        config::persist();
    } else if id == ids.kb_ctrl_hold.ctl {
        hook::set_ctrl_hold_opens_sheet(s.checked(id));
        config::persist();
    } else if let Some(j) = ids.kb_numlock.iter().position(|&b| b == id) {
        hook::set_numlock_mode(KEY_GUARDS[j]);
        config::persist();
    } else if let Some(j) = ids.kb_insert.iter().position(|&b| b == id) {
        hook::set_insert_mode(KEY_GUARDS[j]);
        config::persist();
    } else if id == ids.kb_scanner.ctl {
        hook::set_fixes_scanners(s.checked(id));
        config::persist();
    } else if id == ids.kb_fake.ctl {
        hook::set_guards_fake_keyboards(s.checked(id));
        config::persist();
    }
    // Page 4: Switching language
    else if id == ids.kb_guard.ctl {
        hook::set_guards_switch(s.checked(id));
        config::persist();
        sync(win);
        relayout(win);
        return;
    } else if let Some(j) = ids.kb_caps_hold.iter().position(|&b| b == id) {
        hook::set_caps_hold_ms(HOLD_PRESETS_MS[j]);
        config::persist();
        sync(win);
        relayout(win);
        return;
    } else if id == ids.kb_grave.ctl {
        hook::set_grave_types(s.checked(id));
        config::persist();
        sync(win);
        let warn = show_switch_warning(crate::health::windows_switch_key(), hook::grave_types());
        if warn {
            win.adv_open.borrow_mut()[(PAGE_SWITCHING - 1) as usize] = true;
            s.set_fold_open(ids.adv_switching, true);
        }
        relayout(win);
        return;
    } else if id == ids.kb_win_fix {
        if confirm_switch_key(win) {
            crate::health::apply(&crate::health::Fix::AltShift);
        }
        sync(win);
        relayout(win);
        return;
    }
    // Page 5: Your words and apps
    else if let Some(tab) = ids.words_tabs.iter().position(|&b| b == id) {
        if win.words_tab.get() != tab {
            win.words_tab.set(tab);
            sync(win);
            relayout(win);
        }
        return;
    } else if id == ids.learned_add {
        add_learned(win);
    } else if id == ids.learned_remove {
        remove_learned(win);
    } else if id == ids.clear_learned {
        if arm_or_confirm_clear(win, id) {
            learn::clear();
            fill_learned(win, None);
            s.set_text(ids.learned_status, "");
            overlay::show(tr(T::ToastLearnedCleared));
            sync(win);
            relayout(win);
        }
        return;
    } else if id == ids.import_learned {
        import_learned(win);
    } else if id == ids.export_learned {
        export_learned(win);
    } else if id == ids.phrases_remove {
        remove_phrase(win);
    } else if id == ids.phrases_clear {
        if arm_or_confirm_clear(win, id) {
            hook::phrases_clear();
            fill_phrases(win);
            s.set_text(ids.phrases_status, "");
            overlay::show(tr(T::ToastPhrasesCleared));
            sync(win);
            relayout(win);
        }
        return;
    } else if id == ids.vocab_medical.ctl
        || id == ids.vocab_chemistry.ctl
        || id == ids.vocab_tech.ctl
    {
        let pack = if id == ids.vocab_medical.ctl {
            righttype::dict::PACK_MEDICAL
        } else if id == ids.vocab_chemistry.ctl {
            righttype::dict::PACK_CHEMISTRY
        } else {
            righttype::dict::PACK_TECH
        };
        let on = s.checked(id);
        righttype::dict::set_pack_enabled(pack, on);
        if on {
            righttype::english::warm();
        }
        config::persist();
        sync(win);
        return;
    } else if id == ids.snip_new {
        s.set_text(ids.snip_trigger, "");
        s.set_text(ids.snip_text, "");
        s.set_text(ids.snip_status, "");
        for (k, &sc) in ids.snip_scope.iter().enumerate() {
            s.set_checked(sc, k == 2);
        }
        fill_snippets(win, None);
        let trig_hwnd = s.hwnd_of(ids.snip_trigger);
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(trig_hwnd);
        }
        relayout(win);
        return;
    } else if id == ids.snip_date {
        insert_date_field(win);
        return;
    } else if id == ids.snip_save {
        save_snippet(win);
    } else if id == ids.snip_remove {
        remove_snippet(win);
    } else if id == ids.apps_filter_mine || id == ids.apps_filter_all {
        let want_all = id == ids.apps_filter_all;
        if win.show_all_apps.get() != want_all {
            win.show_all_apps.set(want_all);
            fill_apps(win, None);
            sync(win);
            relayout(win);
        }
        return;
    } else if let Some(i) = ids.app_seg.iter().position(|&b| b == id) {
        set_app_mode(win, APP_MODE_CHOICES[i]);
    } else if let Some(j) = ids.apps_kb_seg.iter().position(|&b| b == id) {
        let kb = match j {
            1 => Some(righttype::per_app::AppKeyboard::English),
            2 => Some(righttype::per_app::AppKeyboard::Thai),
            _ => None,
        };
        set_app_keyboard(win, kb);
    } else if id == ids.apps_add {
        add_app(win);
    } else if id == ids.apps_browse {
        browse_exe(win);
    } else if id == ids.apps_keep {
        keep_app(win);
    } else if id == ids.apps_remove {
        remove_app(win);
    }
    // Page 6: Tools
    else if id == ids.health_details_btn {
        win.health_details_open.set(!win.health_details_open.get());
        sync(win);
        relayout(win);
        return;
    } else if id == ids.tools_clean {
        crate::clean::request_open(crate::clean::Mode::Clean);
        return;
    } else if id == ids.tools_test {
        crate::clean::request_open(crate::clean::Mode::Test);
        return;
    } else if id == ids.tools_map {
        crate::keymap::request_toggle();
        return;
    } else if id == ids.tools_practice {
        crate::practice::request_open();
        return;
    } else if id == ids.tools_stats {
        crate::stats::open();
        return;
    } else if id == ids.tools_by_app {
        crate::by_app::open();
        return;
    } else if id == ids.health_again {
        fill_health(win);
        return;
    } else if let Some(i) = ids.health_fix.iter().position(|&b| b == id) {
        let fix = HEALTH.with(|h| h.borrow().get(i).and_then(|c| c.fix.clone()));
        if let Some((_, fix)) = fix {
            crate::health::apply(&fix);
            fill_health(win);
        }
        return;
    }
    // Page 7: Privacy
    else if id == ids.edit_learned {
        win.words_tab.set(WORDS_TAB_LEARNED);
        fill_learned(win, None);
        fill_phrases(win);
        go_to(win, PAGE_WORDS);
        return;
    } else if id == ids.check_updates {
        check_for_updates();
        return;
    } else if id == ids.link_github || id == ids.sponsor_github {
        open_repo_page();
        return;
    } else if id == ids.sync_folder || id == ids.this_pc {
        let folder = if id == ids.sync_folder {
            match pick_folder(win) {
                Some(folder) => Some(folder),
                None => return,
            }
        } else {
            None
        };
        match learn::set_folder(folder) {
            Some(n) => {
                config::persist();
                fill_learned(win, None);
                s.set_text(
                    ids.privacy_status,
                    &trf(T::LearnedMoved, &[("n", &n.to_string())]),
                );
            }
            None => s.set_text(ids.privacy_status, tr(T::ErrFile)),
        }
        sync(win);
        relayout(win);
        return;
    } else if id == ids.sync_settings.ctl {
        let on = s.checked(id);
        if on && learn::folder().is_none() {
            s.set_checked(id, false);
            s.set_text(ids.privacy_status, tr(T::SyncNeedsFolder));
            relayout(win);
            return;
        }
        config::set_sync_settings(on);
        fill_apps(win, None);
        fill_snippets(win, None);
        fill_learned(win, None);
    } else if id == ids.restart.ctl {
        config::RESTART_AFTER_CRASH.store(s.checked(id), Ordering::Relaxed);
        config::persist();
    }
    // Page 8: Help and messages
    else if id == ids.activity_clear {
        if arm_or_confirm_clear(win, id) {
            righttype::notice::clear();
            fill_activity(win);
            s.set_text(ids.activity_status, tr(T::ActivityCleared));
            sync(win);
            relayout(win);
        }
        return;
    } else if id == ids.activity_keep.ctl {
        righttype::notice::set_keeping(s.checked(id));
        config::persist();
        fill_activity(win);
        sync(win);
        relayout(win);
        return;
    } else if id == ids.help_tour {
        crate::tour::start(crate::tour::Chapter::ALL[0]);
        return;
    } else if id == ids.help_hotkeys {
        crate::onboard::show(false);
        return;
    } else if id == ids.help_report {
        crate::report::save();
        return;
    } else if [ids.tip_pp, ids.tip_ln, ids.tip_onchain].contains(&id) {
        let net = if id == ids.tip_pp {
            0
        } else if id == ids.tip_ln {
            1
        } else {
            2
        };
        TIP_NETWORK.store(net, Ordering::Relaxed);
        sync(win);
        relayout(win);
        return;
    } else if id == ids.tip_copy || id == ids.tip_address {
        let addr = match TIP_NETWORK.load(Ordering::Relaxed) {
            0 => PROMPTPAY_ID,
            1 => BTC_LIGHTNING,
            _ => BTC_MAINNET,
        };
        unsafe {
            let _ = crate::clipboard::set_text(addr);
        }
        overlay::show(tr(T::ToastCopied));
        return;
    }

    sync(win);
}

// --------------------------------------------------------- Snippets page

const SCOPES: [righttype::snippets::Scope; 4] = [
    righttype::snippets::Scope::Thai,
    righttype::snippets::Scope::English,
    righttype::snippets::Scope::Either,
    righttype::snippets::Scope::Typo,
];

fn fill_snippets(win: &SettingsWindow, trigger: Option<&str>) {
    let list = hook::snippets();
    let cells: Vec<Vec<String>> = list
        .iter()
        .map(|sn| {
            let text: String = sn.text.replace('\n', " \\n ");
            let scope = tr(match sn.scope {
                righttype::snippets::Scope::Thai => T::ScopeThai,
                righttype::snippets::Scope::English => T::ScopeEnglish,
                righttype::snippets::Scope::Either => T::ScopeEither,
                righttype::snippets::Scope::Typo => T::ScopeTypo,
            });
            vec![sn.trigger.clone(), text, scope.to_string()]
        })
        .collect();
    let select = trigger.and_then(|t| list.iter().position(|sn| sn.trigger == t));
    win.surface.set_rows(win.ids.snip_table, &cells, select);
    sync_words_summary(win);
}

fn snippet_table_event(win: &Rc<SettingsWindow>, event: ui::TableEvent) {
    match event {
        ui::TableEvent::Delete => remove_snippet(win),
        ui::TableEvent::Selected | ui::TableEvent::Activated | ui::TableEvent::Menu { .. } => {
            let Some(i) = win.surface.selected_row(win.ids.snip_table) else {
                return;
            };
            let Some(sn) = hook::snippets().into_iter().nth(i) else {
                return;
            };
            let s = &win.surface;
            s.set_text(win.ids.snip_trigger, &sn.trigger);
            s.set_text(win.ids.snip_text, &sn.text.replace('\n', "\r\n"));
            for (k, scope) in SCOPES.iter().enumerate() {
                s.set_checked(win.ids.snip_scope[k], *scope == sn.scope);
            }
        }
    }
}

fn save_snippet(win: &SettingsWindow) {
    use righttype::snippets::{check, Problem, MAX_SNIPPETS};
    let s = &win.surface;
    let scope = (0..SCOPES.len())
        .find(|&k| s.checked(win.ids.snip_scope[k]))
        .map_or(righttype::snippets::Scope::Either, |k| SCOPES[k]);
    let mut text = s.text_of(win.ids.snip_text);
    let checked = check(&s.text_of(win.ids.snip_trigger), &text, scope);
    text.zeroize();
    let snippet = match checked {
        Ok(sn) => sn,
        Err(problem) => {
            s.set_text(
                win.ids.snip_status,
                tr(match problem {
                    Problem::TriggerLength => T::SnipTriggerLength,
                    Problem::TriggerSpace => T::SnipTriggerSpace,
                    Problem::TextEmpty => T::SnipTextEmpty,
                    Problem::TextLong => T::SnipTextLong,
                    Problem::MacroStep => T::SnipMacroStep,
                }),
            );
            relayout(win);
            return;
        }
    };
    let mut list = hook::snippets();
    let trigger = snippet.trigger.clone();
    match list.iter().position(|sn| sn.trigger == trigger) {
        Some(i) => list[i] = snippet,
        None if list.len() >= MAX_SNIPPETS => {
            s.set_text(win.ids.snip_status, tr(T::SnipTooMany));
            relayout(win);
            return;
        }
        None => list.push(snippet),
    }
    hook::set_snippets(list);
    config::persist();
    fill_snippets(win, Some(&trigger));
    s.set_text(win.ids.snip_status, tr(T::AppsSaved));
    relayout(win);
}

fn remove_snippet(win: &SettingsWindow) {
    let s = &win.surface;
    let Some(i) = s.selected_row(win.ids.snip_table) else {
        s.set_text(win.ids.snip_status, tr(T::AppsPickFirst));
        relayout(win);
        return;
    };
    let mut list = hook::snippets();
    if i < list.len() {
        list.remove(i);
    }
    hook::set_snippets(list);
    config::persist();
    fill_snippets(win, None);
    s.set_text(win.ids.snip_trigger, "");
    s.set_text(win.ids.snip_text, "");
    s.set_text(win.ids.snip_status, tr(T::SnipRemoved));
    relayout(win);
}

// ------------------------------------------------- Recent messages / Help

fn local_offset_minutes() -> i32 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let local = t.wHour as i32 * 60 + t.wMinute as i32;
    let utc = ((std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        / 60)
        % 1440) as i32;
    let mut offset = local - utc;
    if offset > 14 * 60 {
        offset -= 24 * 60;
    } else if offset < -12 * 60 {
        offset += 24 * 60;
    }
    offset
}

fn fill_activity(win: &SettingsWindow) {
    use righttype::notice::{self, Kind};
    let offset = local_offset_minutes();
    let cells: Vec<Vec<String>> = notice::recent()
        .iter()
        .map(|n| {
            let kind = tr(match n.kind {
                Kind::Done => T::KindDone,
                Kind::Undo => T::KindUndo,
                Kind::Info => T::KindInfo,
                Kind::Attention => T::KindAttention,
                Kind::Problem => T::KindProblem,
            });
            vec![notice::clock(n.at, offset), kind.to_string(), n.line()]
        })
        .collect();
    win.surface.set_text(
        win.ids.help_state,
        &if cells.len() == 1 {
            tr(T::StateHelpMessageOne).to_string()
        } else {
            trf(T::StateHelpMessages, &[("n", &cells.len().to_string())])
        },
    );
    win.surface.set_rows(win.ids.activity_table, &cells, None);
    win.surface.set_text(
        win.ids.activity_status,
        if cells.is_empty() {
            tr(T::ActivityEmpty)
        } else {
            ""
        },
    );
}

// ---------------------------------------------------- Learned words

fn fill_learned(win: &SettingsWindow, word: Option<&str>) {
    let words = learn::list();
    let cells: Vec<Vec<String>> = words
        .iter()
        .map(|w| {
            let thai = w.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
            let kind = tr(if thai { T::ScopeThai } else { T::ScopeEnglish });
            vec![w.clone(), kind.to_string()]
        })
        .collect();
    let select = word.and_then(|x| words.iter().position(|w| w == x));
    win.surface.set_rows(win.ids.learned_table, &cells, select);
    sync_words_summary(win);
}

fn learned_table_event(win: &Rc<SettingsWindow>, event: ui::TableEvent) {
    if matches!(event, ui::TableEvent::Delete) {
        remove_learned(win);
    }
}

fn add_learned(win: &SettingsWindow) {
    let s = &win.surface;
    match learn::add_explicit(&s.text_of(win.ids.learned_word)) {
        Ok(word) => {
            fill_learned(win, Some(&word));
            s.set_text(win.ids.learned_word, "");
            s.set_text(
                win.ids.learned_status,
                &trf(T::ToastWordLearned, &[("word", &word)]),
            );
        }
        Err(_) => s.set_text(win.ids.learned_status, tr(T::ToastWordInvalid)),
    }
    relayout(win);
}

fn remove_learned(win: &SettingsWindow) {
    let s = &win.surface;
    let mut words = learn::list();
    let Some(i) = s
        .selected_row(win.ids.learned_table)
        .filter(|&i| i < words.len())
    else {
        s.set_text(win.ids.learned_status, tr(T::LearnedPickFirst));
        relayout(win);
        return;
    };
    words.remove(i);
    learn::replace(&words);
    fill_learned(win, None);
    s.set_text(win.ids.learned_status, tr(T::SnipRemoved));
    relayout(win);
}

fn fill_phrases(win: &SettingsWindow) {
    let lines = hook::phrases_list();
    let cells: Vec<Vec<String>> = lines.into_iter().map(|line| vec![line]).collect();
    win.surface.set_rows(win.ids.phrases_table, &cells, None);
}

fn phrases_table_event(win: &Rc<SettingsWindow>, event: ui::TableEvent) {
    if matches!(event, ui::TableEvent::Delete) {
        remove_phrase(win);
    }
}

fn remove_phrase(win: &SettingsWindow) {
    let s = &win.surface;
    let lines = hook::phrases_list();
    let Some(i) = s
        .selected_row(win.ids.phrases_table)
        .filter(|&i| i < lines.len())
    else {
        s.set_text(win.ids.phrases_status, tr(T::PhrasesPickFirst));
        relayout(win);
        return;
    };
    hook::phrases_remove(i);
    fill_phrases(win);
    s.set_text(win.ids.phrases_status, tr(T::SnipRemoved));
    relayout(win);
}

// ------------------------------------------------------------- Apps tab

fn app_rows() -> Vec<AppRow> {
    use crate::apps::Source;
    let mut rows: Vec<AppRow> = crate::apps::rows()
        .into_iter()
        .map(|(exe, mode, source)| AppRow {
            exe,
            mode: Some(mode),
            source: match source {
                Source::ForNow => RowSource::ForNow,
                Source::Chosen => RowSource::Chosen,
                Source::Default => RowSource::Default,
            },
        })
        .collect();
    for exe in crate::apps::all_keyboards().into_keys() {
        if !rows.iter().any(|r| r.exe == exe) {
            rows.push(AppRow {
                exe,
                mode: Some(hook::mode().into()),
                source: RowSource::KeyboardOnly,
            });
        }
    }
    for exe in safety::custom_list() {
        rows.retain(|r| r.exe != exe);
        rows.push(AppRow {
            exe,
            mode: None,
            source: RowSource::Blocked,
        });
    }
    for exe in safety::BLACKLIST {
        rows.retain(|r| r.exe != *exe);
        rows.push(AppRow {
            exe: exe.to_string(),
            mode: None,
            source: RowSource::Safety,
        });
    }
    rows.sort_by(|a, b| (a.source, &a.exe).cmp(&(b.source, &b.exe)));
    rows
}

fn fill_apps(win: &SettingsWindow, exe: Option<&str>) {
    let s = &win.surface;
    let keep = s.selected_row(win.ids.apps_table);
    let mut rows = app_rows();
    if !win.show_all_apps.get() {
        rows.retain(|r| {
            matches!(
                r.source,
                RowSource::ForNow | RowSource::Chosen | RowSource::KeyboardOnly | RowSource::Blocked
            )
        });
        s.set_table_empty_state(
            win.ids.apps_table,
            icons::LEARNED,
            tr(T::AppsEmptyMineTitle),
            tr(T::AppsEmptyMineSub),
        );
    } else {
        s.set_table_empty_state(
            win.ids.apps_table,
            icons::LEARNED,
            tr(T::AppsEmptyMineTitle),
            tr(T::AppsEmptyMineSub),
        );
    }
    let paths = win.paths.borrow();
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let mode = match (r.mode, r.source) {
                (_, RowSource::Safety) => tr(T::ModeAlwaysOff).to_string(),
                (_, RowSource::KeyboardOnly) => "—".to_string(),
                (None, _) => tr(T::ModeBlocked).to_string(),
                (Some(m), _) => tr(crate::tray::app_mode_name(m)).to_string(),
            };
            let by = tr(match r.source {
                RowSource::ForNow => T::SetByForNow,
                RowSource::Chosen | RowSource::KeyboardOnly => T::SetByYou,
                RowSource::Blocked => T::SetByYouBlocked,
                RowSource::Default => T::SetByDefault,
                RowSource::Safety => T::SetBySafety,
            });
            let place = paths.get(&r.exe).cloned().unwrap_or_else(|| "—".into());
            let keyboard = match crate::apps::keyboard(&r.exe) {
                None => tr(T::KbDefault).to_string(),
                k => tr(crate::palette::keyboard_name(k)).to_string(),
            };
            vec![r.exe.clone(), mode, keyboard, by.to_string(), place]
        })
        .collect();
    drop(paths);
    let select = exe
        .and_then(|e| rows.iter().position(|r| r.exe == e))
        .or(keep);
    *win.apps.borrow_mut() = rows;
    s.set_rows(win.ids.apps_table, &cells, select);
    sync_app_choice(win);
    sync_words_summary(win);
}

fn selected_app(win: &SettingsWindow) -> Option<AppRow> {
    let i = win.surface.selected_row(win.ids.apps_table)?;
    win.apps.borrow().get(i).cloned()
}

const CAPS_MODES: [righttype::capskey::CapsMode; 3] = [
    righttype::capskey::CapsMode::Off,
    righttype::capskey::CapsMode::TapSwitches,
    righttype::capskey::CapsMode::CapsDisabled,
];
const HOLD_PRESETS_MS: [u32; 3] = [300, 500, 800];

fn hold_preset(ms: u32) -> usize {
    (0..HOLD_PRESETS_MS.len())
        .min_by_key(|&i| HOLD_PRESETS_MS[i].abs_diff(ms))
        .unwrap_or(1)
}

fn show_switch_warning(key: crate::health::WindowsSwitchKey, grave_types: bool) -> bool {
    key == crate::health::WindowsSwitchKey::Grave && grave_types
}

fn switch_key_name(key: crate::health::WindowsSwitchKey) -> &'static str {
    use crate::health::WindowsSwitchKey as K;
    match key {
        K::AltShift => "Alt+Shift",
        K::CtrlShift => "Ctrl+Shift",
        K::None => tr(T::SwitchKeyNone),
        K::Grave => tr(T::SwitchKeyGrave),
    }
}

fn sync_switch(win: &SettingsWindow) {
    let s = &win.surface;
    let ids = &win.ids;
    let mode = hook::caps_mode();
    let mode_idx = CAPS_MODES.iter().position(|&m| m == mode).unwrap_or(0);
    s.set_menu_selected(ids.kb_caps_menu, mode_idx);
    s.set_text(
        ids.switching_state,
        tr(match mode {
            righttype::capskey::CapsMode::Off => T::StateCapsOff,
            righttype::capskey::CapsMode::TapSwitches => T::StateCapsTap,
            righttype::capskey::CapsMode::CapsDisabled => T::StateCapsDisabled,
        }),
    );
    let hold = hold_preset(hook::caps_hold_ms());
    for (j, &id) in ids.kb_caps_hold.iter().enumerate() {
        s.set_checked(id, j == hold);
        s.set_enabled(id, mode != righttype::capskey::CapsMode::Off);
    }
    let key = crate::health::windows_switch_key();
    s.set_text(
        ids.kb_win_key,
        &trf(T::RowWindowsSwitch, &[("key", switch_key_name(key))]),
    );
    let warn = show_switch_warning(key, hook::grave_types());
    let prev = win.last_switch_warn.replace(warn);
    if warn != prev {
        if warn {
            win.adv_open.borrow_mut()[(PAGE_SWITCHING - 1) as usize] = true;
            s.set_fold_open(ids.adv_switching, true);
        }
        if s.page() == PAGE_SWITCHING {
            relayout(win);
        }
    }
}

fn confirm_switch_key(win: &SettingsWindow) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO,
    };
    let text: Vec<u16> = format!("{}\0", tr(T::ConfirmSwitchKey))
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "RightType\0".encode_utf16().collect();
    let r = unsafe {
        MessageBoxW(
            win.surface.hwnd,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    };
    r == IDYES
}

fn sync_app_choice(win: &SettingsWindow) {
    let row = selected_app(win);
    for (i, id) in win.ids.app_seg.iter().enumerate() {
        let on = row.as_ref().is_some_and(|r| match r.mode {
            Some(m) => m == APP_MODE_CHOICES[i],
            None => APP_MODE_CHOICES[i] == AppMode::Off,
        });
        win.surface.set_checked(*id, on);
    }
    let kb_idx = match row.as_ref().and_then(|r| crate::apps::keyboard(&r.exe)) {
        Some(
            righttype::per_app::AppKeyboard::English
            | righttype::per_app::AppKeyboard::EnglishOutsideText,
        ) => 1,
        Some(righttype::per_app::AppKeyboard::Thai) => 2,
        None => 0,
    };
    for (i, &id) in win.ids.apps_kb_seg.iter().enumerate() {
        win.surface.set_checked(id, row.is_some() && i == kb_idx);
    }
    let can_edit = row.as_ref().is_some_and(|r| r.source != RowSource::Safety);
    for &id in &win.ids.app_seg {
        win.surface.set_enabled(id, can_edit);
    }
    for &id in &win.ids.apps_kb_seg {
        win.surface.set_enabled(id, can_edit);
    }
}

fn app_table_event(win: &Rc<SettingsWindow>, event: ui::TableEvent) {
    match event {
        ui::TableEvent::Selected | ui::TableEvent::Activated => {
            sync_app_choice(win);
            relayout(win);
        }
        ui::TableEvent::Delete => remove_app(win),
        ui::TableEvent::Menu { x, y } => app_menu(win, x, y),
    }
}

fn set_app_keyboard(win: &SettingsWindow, kb: Option<righttype::per_app::AppKeyboard>) {
    let Some(row) = selected_app(win) else {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsPickFirst));
        sync_app_choice(win);
        relayout(win);
        return;
    };
    if row.source == RowSource::Safety {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsBuiltIn));
        sync_app_choice(win);
        relayout(win);
        return;
    }
    crate::apps::set_keyboard(&row.exe, kb);
    config::persist();
    fill_apps(win, Some(&row.exe));
    win.surface.set_text(
        win.ids.apps_status,
        &format!(
            "{} · {}",
            row.exe,
            match kb {
                None => tr(T::KbDefault),
                k => tr(crate::palette::keyboard_name(k)),
            }
        ),
    );
    relayout(win);
}

fn browse_exe(win: &SettingsWindow) {
    let mut dialog = nwg::FileDialog::default();
    let filters = format!("{}|{}", tr(T::ExePickerFilter), tr(T::ExePickerAll));
    if nwg::FileDialog::builder()
        .action(nwg::FileDialogAction::Open)
        .filters(filters.as_str())
        .build(&mut dialog)
        .is_err()
    {
        return;
    }
    if !dialog.run(Some(&win.window)) {
        return;
    }
    let Ok(selected) = dialog.get_selected_item() else {
        return;
    };
    let path = std::path::PathBuf::from(&selected);
    let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let exe = fname.to_ascii_lowercase();
    if !exe.ends_with(".exe") {
        return;
    }
    win.paths
        .borrow_mut()
        .insert(exe.clone(), path.to_string_lossy().into_owned());
    win.show_all_apps.set(false);
    crate::apps::set(&exe, Some(hook::mode().into()));
    config::persist();
    fill_apps(win, Some(&exe));
    win.surface
        .set_text(win.ids.apps_status, &trf(T::AppsAdded, &[("app", &exe)]));
    sync(win);
    relayout(win);
}

fn set_app_mode(win: &SettingsWindow, mode: AppMode) {
    let Some(row) = selected_app(win) else {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsPickFirst));
        sync_app_choice(win);
        relayout(win);
        return;
    };
    if row.source == RowSource::Safety {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsBuiltIn));
        sync_app_choice(win);
        relayout(win);
        return;
    }
    if row.source == RowSource::Blocked {
        let rest: Vec<String> = safety::custom_list()
            .into_iter()
            .filter(|e| *e != row.exe)
            .collect();
        safety::set_custom_list(rest);
    }
    crate::apps::set(&row.exe, Some(mode));
    config::persist();
    fill_apps(win, Some(&row.exe));
    win.surface.set_text(
        win.ids.apps_status,
        &trf(
            T::ToastAppMode,
            &[
                ("mode", tr(crate::tray::app_mode_name(mode))),
                ("app", &row.exe),
            ],
        ),
    );
    relayout(win);
}

fn remove_app(win: &SettingsWindow) {
    let Some(row) = selected_app(win) else {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsPickFirst));
        relayout(win);
        return;
    };
    match row.source {
        RowSource::Safety | RowSource::Default => {
            win.surface
                .set_text(win.ids.apps_status, tr(T::AppsBuiltIn));
            relayout(win);
            return;
        }
        RowSource::ForNow => crate::apps::clear_for_now(&row.exe),
        RowSource::Chosen => crate::apps::set(&row.exe, None),
        RowSource::KeyboardOnly => {}
        RowSource::Blocked => {
            let rest: Vec<String> = safety::custom_list()
                .into_iter()
                .filter(|e| *e != row.exe)
                .collect();
            safety::set_custom_list(rest);
        }
    }
    crate::apps::set_keyboard(&row.exe, None);
    config::persist();
    fill_apps(win, None);
    win.surface.set_text(
        win.ids.apps_status,
        &trf(T::AppsRemoved, &[("app", &row.exe)]),
    );
    relayout(win);
}

fn keep_app(win: &SettingsWindow) {
    let Some(row) = selected_app(win).filter(|r| r.source == RowSource::ForNow) else {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsKeepWhat));
        relayout(win);
        return;
    };
    crate::apps::keep(&row.exe);
    config::persist();
    fill_apps(win, Some(&row.exe));
    win.surface.set_text(win.ids.apps_status, tr(T::AppsSaved));
    relayout(win);
}

fn add_app(win: &SettingsWindow) {
    let have: Vec<String> = win.apps.borrow().iter().map(|r| r.exe.clone()).collect();
    let running: Vec<(String, String)> = crate::apps::running()
        .into_iter()
        .filter(|(exe, _)| !have.contains(exe))
        .collect();
    {
        let mut paths = win.paths.borrow_mut();
        for (exe, path) in &running {
            paths.insert(exe.clone(), path.clone());
        }
    }
    if running.is_empty() {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsNoneRunning));
        relayout(win);
        return;
    }
    let labels: Vec<String> = running.iter().map(|(exe, _)| exe.clone()).collect();
    let rc = unsafe {
        let mut rc = RECT::default();
        let _ = GetWindowRect(win.surface.hwnd_of(win.ids.apps_add), &mut rc);
        rc
    };
    let Some(i) = popup(win, &labels, rc, ui::px(180)) else {
        return;
    };
    let exe = &running[i].0;
    crate::apps::set(exe, Some(hook::mode().into()));
    config::persist();
    fill_apps(win, Some(exe));
    win.surface
        .set_text(win.ids.apps_status, &trf(T::AppsAdded, &[("app", exe)]));
    relayout(win);
}

fn app_menu(win: &Rc<SettingsWindow>, x: i32, y: i32) {
    let Some(row) = selected_app(win) else {
        return;
    };
    if row.source == RowSource::Safety {
        win.surface
            .set_text(win.ids.apps_status, tr(T::AppsBuiltIn));
        return;
    }
    let mut labels: Vec<String> = APP_MODE_CHOICES
        .iter()
        .map(|m| tr(crate::tray::app_mode_name(*m)).to_string())
        .collect();
    let can_keep = row.source == RowSource::ForNow;
    let removable = !matches!(row.source, RowSource::Safety | RowSource::Default);
    let path = win.paths.borrow().get(&row.exe).cloned();
    if can_keep {
        labels.push(tr(T::BtnKeepMode).to_string());
    }
    if removable {
        labels.push(tr(T::BtnRemoveApp).to_string());
    }
    if path.is_some() {
        labels.push(tr(T::BtnShowFile).to_string());
    }
    let anchor = RECT {
        left: x,
        top: y,
        right: x,
        bottom: y,
    };
    let Some(choice) = popup(win, &labels, anchor, ui::px(180)) else {
        return;
    };
    if let Some(&mode) = APP_MODE_CHOICES.get(choice) {
        set_app_mode(win, mode);
        return;
    }
    let mut rest = choice - APP_MODE_CHOICES.len();
    if can_keep {
        if rest == 0 {
            keep_app(win);
            return;
        }
        rest -= 1;
    }
    if removable {
        if rest == 0 {
            remove_app(win);
            return;
        }
        rest -= 1;
    }
    if rest == 0 {
        if let Some(path) = path {
            show_in_folder(&path);
        }
    }
}

fn insert_date_field(win: &SettingsWindow) {
    use righttype::snippets::{fill, FIELDS};
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let now = crate::hook::snippet_now();
    let labels: Vec<String> = FIELDS
        .iter()
        .map(|(name, _, _)| format!("{name}\t{}", fill(name, &now)))
        .collect();
    let mut rc = RECT::default();
    unsafe {
        let _ = GetWindowRect(win.surface.hwnd_of(win.ids.snip_date), &mut rc);
    }
    let Some(i) = popup(win, &labels, rc, ui::px(220)) else {
        return;
    };
    let field: Vec<u16> = format!("{}\0", FIELDS[i].0).encode_utf16().collect();
    let edit = win.surface.hwnd_of(win.ids.snip_text);
    unsafe {
        const EM_REPLACESEL: u32 = 0x00C2;
        let _ = SendMessageW(
            edit,
            EM_REPLACESEL,
            windows::Win32::Foundation::WPARAM(1),
            windows::Win32::Foundation::LPARAM(field.as_ptr() as isize),
        );
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(edit);
    }
}

fn popup(win: &SettingsWindow, labels: &[String], anchor: RECT, min_w_dev: i32) -> Option<usize> {
    let specs: Vec<ui::MenuItemSpec> = labels
        .iter()
        .map(|l| match l.split_once('\t') {
            Some((label, note)) => ui::MenuItemSpec::new(label).note(note),
            None => ui::MenuItemSpec::new(l.as_str()),
        })
        .collect();
    ui::show_popup_menu(win.surface.hwnd, anchor, min_w_dev, &specs, None)
}

fn show_in_folder(path: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let exe: Vec<u16> = "explorer.exe\0".encode_utf16().collect();
    let args: Vec<u16> = format!("/select,\"{path}\"\0").encode_utf16().collect();
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

const REPO_URL: &str = "https://github.com/k-affan-th/RightType";
const RELEASES_URL: &str = "https://github.com/k-affan-th/RightType/releases/latest";
const WINGET_ID: &str = "k-affan-th.RightType";
const STORE_URI: &str = "ms-windows-store://pdp/?ProductId=9P0XS6XQLMNC";
const STORE_WEB_URL: &str = "https://apps.microsoft.com/detail/9P0XS6XQLMNC";
const INNO_UNINSTALL_SUBKEYS: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{8C6B9A2E-52C1-4E63-9B7A-7C1F4A2B9D33}_is1",
    r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\{8C6B9A2E-52C1-4E63-9B7A-7C1F4A2B9D33}_is1",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateChannel {
    MicrosoftStore,
    Winget,
    ReleasesPage,
}

fn resolve_update_channel(
    is_packaged: bool,
    is_inno_install: bool,
    has_winget: bool,
) -> UpdateChannel {
    if is_packaged {
        UpdateChannel::MicrosoftStore
    } else if is_inno_install && has_winget {
        UpdateChannel::Winget
    } else {
        UpdateChannel::ReleasesPage
    }
}

fn paths_same_dir(a: &std::path::Path, b: &std::path::Path) -> bool {
    let norm = |p: &std::path::Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let na = norm(a);
    let nb = norm(b);
    !na.is_empty() && na == nb
}

fn winget_upgrade_cmd_args(id: &str) -> String {
    format!("/k title RightType Update & winget upgrade --id {id} --exact")
}

fn read_reg_sz(hkey: windows::Win32::System::Registry::HKEY, name: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegQueryValueExW, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE};

    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut kind = REG_VALUE_TYPE::default();
    let mut size: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    if rc != ERROR_SUCCESS || (kind != REG_SZ && kind != REG_EXPAND_SZ) || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let mut buf_bytes = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut buf_bytes),
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn is_inno_installed_here() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    };

    let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    else {
        return false;
    };
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for subkey in INNO_UNINSTALL_SUBKEYS {
            let wide: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
            let mut hkey = HKEY::default();
            let rc = unsafe {
                RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), 0, KEY_READ, &mut hkey)
            };
            if rc != ERROR_SUCCESS {
                continue;
            }
            let loc = read_reg_sz(hkey, "InstallLocation");
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            if let Some(loc) = loc {
                let trimmed = loc.trim();
                if !trimmed.is_empty()
                    && paths_same_dir(&exe_dir, std::path::Path::new(trimmed))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn has_winget() -> bool {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let candidate = std::path::PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("WindowsApps")
            .join("winget.exe");
        if std::fs::symlink_metadata(&candidate).is_ok() {
            return true;
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if std::fs::symlink_metadata(dir.join("winget.exe")).is_ok() {
                return true;
            }
        }
    }
    false
}

fn launch_winget_upgrade() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let exe: Vec<u16> = "cmd.exe\0".encode_utf16().collect();
    let args: Vec<u16> = format!("{}\0", winget_upgrade_cmd_args(WINGET_ID))
        .encode_utf16()
        .collect();
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

fn open_url(url: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let wide: Vec<u16> = format!("{url}\0").encode_utf16().collect();
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

fn open_store_page() {
    if !open_url(STORE_URI) {
        let _ = open_url(STORE_WEB_URL);
    }
}

fn check_for_updates() {
    match resolve_update_channel(
        crate::startup::is_packaged(),
        is_inno_installed_here(),
        has_winget(),
    ) {
        UpdateChannel::MicrosoftStore => open_store_page(),
        UpdateChannel::Winget => {
            if !launch_winget_upgrade() {
                open_releases_page();
            }
        }
        UpdateChannel::ReleasesPage => open_releases_page(),
    }
}

fn open_repo_page() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let url: Vec<u16> = format!("{REPO_URL}\0").encode_utf16().collect();
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn open_releases_page() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let url: Vec<u16> = format!("{RELEASES_URL}\0").encode_utf16().collect();
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn draw_qr(g: &Gfx, x0: i32, y0: i32, size: i32, matrix: &[u64; 33]) {
    let cell = ((size * 78) / 100) / 33;
    let cell = cell.max(1);
    let qr_w = cell * 33;
    let pad = (size - qr_w) / 2;
    for (r, &row) in matrix.iter().enumerate() {
        let ry = y0 + pad + r as i32 * cell;
        let mut c = 0;
        while c < 33 {
            if (row & (1u64 << c)) == 0 {
                c += 1;
                continue;
            }
            let start = c;
            while c < 33 && (row & (1u64 << c)) != 0 {
                c += 1;
            }
            g.fill_rect(
                RECT {
                    left: x0 + pad + start * cell,
                    top: ry,
                    right: x0 + pad + c * cell,
                    bottom: ry + cell,
                },
                0x0000_0000,
            );
        }
    }
}

const MAX_IMPORT_BYTES: u64 = 1 << 20;

fn pick_file(win: &SettingsWindow, save: bool) -> Option<std::path::PathBuf> {
    let mut dialog = nwg::FileDialog::default();
    let filters = format!("{}|All files (*.*)", tr(T::FileFilter));
    nwg::FileDialog::builder()
        .action(if save {
            nwg::FileDialogAction::Save
        } else {
            nwg::FileDialogAction::Open
        })
        .filters(filters.as_str())
        .build(&mut dialog)
        .ok()?;
    if !dialog.run(Some(&win.window)) {
        return None;
    }
    let mut path = std::path::PathBuf::from(dialog.get_selected_item().ok()?);
    if save && path.extension().is_none() {
        path.set_extension("txt");
    }
    Some(path)
}

fn pick_folder(win: &SettingsWindow) -> Option<std::path::PathBuf> {
    let mut dialog = nwg::FileDialog::default();
    nwg::FileDialog::builder()
        .action(nwg::FileDialogAction::OpenDirectory)
        .build(&mut dialog)
        .ok()?;
    if !dialog.run(Some(&win.window)) {
        return None;
    }
    Some(std::path::PathBuf::from(dialog.get_selected_item().ok()?))
}

fn import_learned(win: &SettingsWindow) {
    let Some(path) = pick_file(win, false) else {
        return;
    };
    let text = std::fs::metadata(&path)
        .ok()
        .filter(|m| m.len() <= MAX_IMPORT_BYTES)
        .and_then(|_| std::fs::read_to_string(&path).ok());
    let s = &win.surface;
    let Some(mut text) = text else {
        s.set_text(win.ids.learned_status, tr(T::ErrFile));
        relayout(win);
        return;
    };
    let before = learn::count();
    let mut lines = learn::list();
    lines.extend(text.lines().map(str::to_string));
    text.zeroize();
    let result = learn::replace(&lines);
    let added = result.kept.saturating_sub(before);
    fill_learned(win, None);
    let n = added.to_string();
    s.set_text(
        win.ids.learned_status,
        &if result.skipped == 0 {
            trf(T::LearnedImported, &[("n", &n)])
        } else {
            trf(
                T::LearnedImportSkipped,
                &[("n", &n), ("k", &result.skipped.to_string())],
            )
        },
    );
    overlay::show(tr(T::ToastSaved));
    relayout(win);
}

fn export_learned(win: &SettingsWindow) {
    let Some(path) = pick_file(win, true) else {
        return;
    };
    let words = learn::list();
    let mut text = words.join("\r\n");
    text.push_str("\r\n");
    let ok = std::fs::write(&path, &text).is_ok();
    text.zeroize();
    win.surface.set_text(
        win.ids.learned_status,
        &if ok {
            trf(T::LearnedExported, &[("n", &words.len().to_string())])
        } else {
            tr(T::ErrFile).to_string()
        },
    );
    relayout(win);
}

fn clear_capturing_btn(win: &SettingsWindow) {
    if let Some(prev) = win.capturing_idx.take() {
        if let Some(&btn) = win.ids.key_buttons.get(prev) {
            win.surface.set_text(btn, tr(T::BtnChange));
        }
    }
}

fn show_hotkeys(win: &SettingsWindow) {
    for ((_, keys), cap) in hotkey_rows().iter().zip(&win.ids.key_caps) {
        win.surface.set_text(*cap, keys);
    }
}

fn captured(win: &SettingsWindow) {
    let Some((action, result)) = hook::take_captured() else {
        return;
    };
    clear_capturing_btn(win);
    let status = win.ids.keys_status;
    let chord = match result {
        hook::CaptureResult::Cancelled => {
            win.surface.set_text(status, tr(T::NoteHotkeys));
            relayout(win);
            return;
        }
        hook::CaptureResult::Cleared => {
            let mut keys = hook::hotkeys();
            keys.clear(action);
            hook::set_hotkeys(keys);
            config::persist();
            show_hotkeys(win);
            win.surface.set_text(
                status,
                &trf(T::HkCleared, &[("v", tr(action_label(action)))]),
            );
            relayout(win);
            return;
        }
        hook::CaptureResult::Bound(c) => c,
    };
    let mut keys = hook::hotkeys();
    match keys.set(action, chord) {
        Ok(()) => {
            hook::set_hotkeys(keys);
            config::persist();
            show_hotkeys(win);
            let note = if let Some(what) = righttype::hotkeys::common_use(chord) {
                trf(T::HkSavedCommon, &[("v", tr(what))])
            } else if registered_elsewhere(chord) {
                tr(T::HkSavedElsewhere).to_string()
            } else {
                tr(T::ToastSaved).to_string()
            };
            win.surface.set_text(status, &note);
        }
        Err(Refusal::Unusable) => win.surface.set_text(status, tr(T::HkUnusable)),
        Err(Refusal::Taken(other)) => win
            .surface
            .set_text(status, &trf(T::HkTaken, &[("v", tr(action_label(other)))])),
    }
    relayout(win);
}

fn registered_elsewhere(chord: righttype::hotkeys::Chord) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
        MOD_SHIFT,
    };
    const PROBE: i32 = 0xBF00;
    let mut mods = MOD_NOREPEAT;
    for (on, m) in [
        (chord.ctrl, MOD_CONTROL),
        (chord.shift, MOD_SHIFT),
        (chord.alt, MOD_ALT),
    ] {
        if on {
            mods = HOT_KEY_MODIFIERS(mods.0 | m.0);
        }
    }
    unsafe {
        if RegisterHotKey(None, PROBE, mods, chord.key as u32).is_ok() {
            let _ = UnregisterHotKey(None, PROBE);
            false
        } else {
            true
        }
    }
}

fn go_to(win: &SettingsWindow, page: u8) {
    cancel_preview();
    reset_clear_confirm(win);
    if win.surface.page() == PAGE_KEYBOARD && page != PAGE_KEYBOARD {
        hook::cancel_capture();
        clear_capturing_btn(win);
        win.surface.set_text(win.ids.keys_status, tr(T::NoteHotkeys));
    }
    if page != PAGE_SEARCH {
        win.active_page.set(page);
    }
    let active = win.active_page.get();
    for (i, nav) in win.ids.nav.iter().enumerate() {
        win.surface.set_checked(*nav, NAV[i].1 == active);
    }
    if page != PAGE_CURSOR {
        cancel_preview();
    }
    win.surface.prepare_page(page);
    if page == PAGE_TOOLS {
        refresh_health(win);
    } else if page == PAGE_WORDS {
        fill_learned(win, None);
        fill_phrases(win);
        fill_snippets(win, None);
        fill_apps(win, None);
    } else if page == PAGE_HELP {
        fill_activity(win);
    }
    sync(win);
    relayout(win);
    if page == PAGE_CURSOR {
        start_hero_stage_anim(win);
    }
}

fn finish(win: &Rc<SettingsWindow>) {
    let my = win.surface.hwnd.0 as isize;
    let _ = OPEN.compare_exchange(my, 0, Ordering::AcqRel, Ordering::Acquire);
    cancel_preview();
    hook::cancel_capture();
    hook::set_passthrough_hwnds(&[]);
    hook::set_sandbox_hwnds(&[]);
    PAINT_CACHE.with(|c| *c.borrow_mut() = PaintCache::default());
    TOUR_TARGET_RECT.with(|c| c.set(None));
    win.surface.detach();
    if let Some(h) = win.handler.borrow_mut().take() {
        nwg::unbind_event_handler(&h);
    }
    if let Some(h) = win.raw.borrow_mut().take() {
        let _ = nwg::unbind_raw_event_handler(&h);
    }
    win.window.close();
}

// --------------------------------------------------------- Custom Painting

fn paint(g: &Gfx, hdc: HDC, client: RECT, _page: u8) {
    PAINT_CACHE.with(|c| {
        let cache = c.borrow();
        let p = pal();
        let rail_dev = px(cache.rail_w);
        let rule_w = px(1).max(1);

        // Split window background: rail (`bg`), 1 px hairline divider, pane (`surface`).
        ui::fill(
            hdc,
            RECT {
                left: 0,
                top: 0,
                right: rail_dev.min(client.right),
                bottom: client.bottom,
            },
            p.bg,
        );
        ui::fill(
            hdc,
            RECT {
                left: rail_dev,
                top: 0,
                right: client.right,
                bottom: client.bottom,
            },
            p.surface,
        );
        ui::fill(
            hdc,
            RECT {
                left: rail_dev,
                top: 0,
                right: (rail_dev + rule_w).min(client.right),
                bottom: client.bottom,
            },
            p.hairline,
        );

        let clip = ui::paint_clip();
        let has_clip = clip.right > clip.left && clip.bottom > clip.top;
        let visible_in_clip = |r: RECT| {
            !has_clip
                || (r.bottom > clip.top
                    && r.top < clip.bottom
                    && r.right > clip.left
                    && r.left < clip.right)
        };

        if let Some((sx, sy, sw, sh)) = cache.search_frame {
            let src = rect(sx, sy, sw, sh);
            if visible_in_clip(src) {
                field(g, src);
            }
        }

        if cache.lang_track.2 > 0 && cache.lang_track.3 > 0 {
            let trc = rect(
                cache.lang_track.0,
                cache.lang_track.1,
                cache.lang_track.2,
                cache.lang_track.3,
            );
            if visible_in_clip(trc) {
                track(g, trc);
            }
        }

        let scroll_dev = ui::page_scroll_dev();
        ui::paint_layout_bands(g, hdc, &cache.bands, &cache.rules, scroll_dev);

        for &(fx, fy, fw, fh) in &cache.edit_frames {
            let rc = ui::rect_scrolled(fx, fy, fw, fh, scroll_dev);
            if visible_in_clip(rc) {
                field(g, rc);
            }
        }

        ui::with_active_fonts(|fonts| {
            for band in &cache.bands {
                if !matches!(
                    band.kind,
                    BandKind::Figure | BandKind::IconTile | BandKind::Badge
                ) {
                    continue;
                }
                let rc = ui::rect_scrolled(band.rc.0, band.rc.1, band.rc.2, band.rc.3, scroll_dev);
                if !visible_in_clip(rc) {
                    continue;
                }
                match band.kind {
                    BandKind::IconTile => {
                        if let Some(&(_, ch, tone)) = cache.icons.iter().find(|(tag, _, _)| *tag == band.tag) {
                            ui::paint_icon_tile(g, hdc, rc, ch, tone, fonts);
                        }
                    }
                    BandKind::Badge => {
                        if let Some((_, label, tone)) = cache.badges.iter().find(|(tag, _, _)| *tag == band.tag) {
                            ui::paint_badge(g, hdc, rc, label, *tone, fonts);
                        }
                    }
                    BandKind::Figure => {
                        if band.tag == FIG_PREVIEW {
                            paint_preview_stage(g, hdc, rc, client, cache.preview_flipped);
                        } else if band.tag == FIG_QR {
                            let sz = px(136)
                                .min((rc.right - rc.left) - px(16))
                                .min((rc.bottom - rc.top) - px(12));
                            if sz > 16 {
                                let qx = rc.left + ((rc.right - rc.left) - sz) / 2;
                                let qy = rc.top + ((rc.bottom - rc.top) - sz) / 2;
                                let qr_box = RECT {
                                    left: qx,
                                    top: qy,
                                    right: qx + sz,
                                    bottom: qy + sz,
                                };
                                g.fill_round(
                                    qr_box,
                                    ui::pxf(theme::radii::SURFACE as f32),
                                    0x00FF_FFFF,
                                );
                                let qr_matrix = match TIP_NETWORK.load(Ordering::Relaxed) {
                                    0 => &QR_PROMPTPAY,
                                    1 => &QR_LIGHTNING,
                                    _ => &QR_BITCOIN,
                                };
                                draw_qr(g, qx, qy, sz, qr_matrix);
                            }
                        }
                    }
                    _ => {}
                }
            }
        });
    });
}

fn paint_preview_stage(g: &Gfx, hdc: HDC, rc: RECT, _client: RECT, flipped: bool) {
    use windows::Win32::Graphics::Gdi::{
        DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    };
    let hc = ui::is_high_contrast();
    let host_p = pal();
    let stage_dark = if hc { ui::is_dark() } else { ui::is_dark() ^ flipped };
    let tmpl = ui::accent_template();
    let sys = (tmpl == AccentTemplate::System)
        .then(ui::windows_accent_rgb)
        .flatten();
    let tok = theme::tokens(tmpl, stage_dark, sys);

    let (stage_surf, stage_edge, stage_text, stage_text2, stage_ink, stage_offer_edge) = if hc {
        (
            host_p.surface,
            host_p.border,
            host_p.text,
            host_p.text_dim,
            host_p.accent,
            host_p.text,
        )
    } else {
        (
            tok.surface,
            tok.hairline,
            tok.text,
            tok.text2,
            tok.ink,
            tok.offer_edge,
        )
    };

    let caption = tr(if hc {
        T::PreviewOnHc
    } else if stage_dark {
        T::PreviewOnDark
    } else {
        T::PreviewOnLight
    });
    let fb_level = crate::caret::level();
    let fb_name = tr(match fb_level {
        righttype::offer_pill::FeedbackLevel::Minimal => T::FeedbackLevelMinimal,
        righttype::offer_pill::FeedbackLevel::Normal => T::FeedbackLevelNormal,
        righttype::offer_pill::FeedbackLevel::Detailed => T::FeedbackLevelDetailed,
    });

    ui::with_active_fonts(|fonts| {
        let pad_x = px(12);
        let pad_top = px(8);
        let avail_w = (rc.right - rc.left - pad_x * 2).max(60);
        let cap_h = ui::measure(hdc, caption, avail_w, fonts.micro).max(px(16));
        let fb_w = measure_width(hdc, fb_name, fonts.micro) + px(6);
        ui::text(
            hdc,
            caption,
            RECT {
                left: rc.left + pad_x,
                top: rc.top + pad_top,
                right: (rc.right - pad_x - fb_w - px(8)).max(rc.left + pad_x + px(40)),
                bottom: rc.top + pad_top + cap_h,
            },
            fonts.micro,
            host_p.text_dim,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        ui::text(
            hdc,
            fb_name,
            RECT {
                left: (rc.right - pad_x - fb_w).max(rc.left + pad_x),
                top: rc.top + pad_top,
                right: rc.right - pad_x,
                bottom: rc.top + pad_top + cap_h,
            },
            fonts.micro,
            host_p.accent,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let app_rc = RECT {
            left: rc.left + pad_x,
            top: rc.top + pad_top + cap_h + px(6),
            right: rc.right - pad_x,
            bottom: (rc.bottom - px(10)).max(rc.top + pad_top + cap_h + px(44)),
        };
        let surf_r = ui::pxf(theme::radii::SURFACE as f32);
        g.fill_and_stroke_round(app_rc, surf_r, stage_surf, stage_edge, ui::pxf(1.0).max(1.0));

        let inner_x = app_rc.left + px(14);
        let inner_r = app_rc.right - px(14);
        let half_h = ((app_rc.bottom - app_rc.top) - px(12)) / 2;
        let row1 = RECT {
            left: inner_x,
            top: app_rc.top + px(6),
            right: inner_r,
            bottom: app_rc.top + px(6) + half_h,
        };
        let row2 = RECT {
            left: inner_x,
            top: row1.bottom,
            right: inner_r,
            bottom: app_rc.bottom - px(6),
        };

        // --- Row 1: 144 Hz Direct2D Hero Stage effect + language tag --------
        let tag_reserved = if fb_level != righttype::offer_pill::FeedbackLevel::Minimal {
            let tw = measure_width(hdc, "ไทย", fonts.small);
            tw + px(22)
        } else {
            0
        };
        let (fx_style_opt, elapsed_ms) = HERO_STAGE_ANIM.with(|a| {
            if let Some(anim) = *a.borrow() {
                (anim.style, anim.started.elapsed().as_millis() as u64)
            } else {
                let st = righttype::feedback::liquid_ink().then(righttype::liquid_ink::style);
                let idle_ms = match st {
                    Some(InkStyle::Wipe) => 600,
                    Some(InkStyle::Grain) => 420,
                    Some(InkStyle::Fade) => 440,
                    _ => 320,
                };
                (st, idle_ms)
            }
        });

        let stage_x = row1.left as f32;
        let stage_y = row1.top as f32;
        let stage_w = ((row1.right - tag_reserved - row1.left).max(120)) as f32;
        let stage_h = (row1.bottom - row1.top).max(20) as f32;
        let font_px = ui::text_px(16).max(14) as f32;
        g.with_d2d(|canvas| {
            righttype::liquid_ink::paint_stage_effect(
                canvas,
                fx_style_opt,
                stage_x,
                stage_y,
                stage_w,
                stage_h,
                font_px,
                elapsed_ms,
                stage_ink,
                stage_dark,
                "l;ylfu",
                "สวัสดี",
                stage_surf,
                stage_text,
                stage_text2,
            );
        });

        if fb_level != righttype::offer_pill::FeedbackLevel::Minimal {
            let tag_text = "ไทย";
            let tw = measure_width(hdc, tag_text, fonts.small);
            let tag_h = ui::measure(hdc, tag_text, tw.max(20), fonts.small).max(px(22));
            let tag_w = tw + px(14);
            let tag_x = (row1.right - tag_w).max(row1.left);
            let tag_y = row1.top + ((row1.bottom - row1.top) - tag_h) / 2;
            let tag_rc = RECT {
                left: tag_x,
                top: tag_y,
                right: tag_x + tag_w,
                bottom: tag_y + tag_h,
            };
            let tag_r = ui::pxf(theme::radii::TAG as f32);
            let tag_sheer = overlay::offer_style() == overlay::OfferStyle::Glass;
            let tag_fill = if hc {
                host_p.accent
            } else if tag_sheer {
                ui::blend(stage_surf, 0x5C_5B63, 86)
            } else {
                0x5C_5B63
            };
            let tag_border = if hc {
                host_p.text
            } else if tag_sheer {
                0xB0_B0B5
            } else {
                0x8B_8A91
            };
            let tag_fg = if hc { host_p.on_accent } else { 0xFF_FFFF };
            g.fill_and_stroke_round(tag_rc, tag_r, tag_fill, tag_border, ui::pxf(1.0).max(1.0));
            ui::text(
                hdc,
                tag_text,
                tag_rc,
                fonts.small,
                tag_fg,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // --- Row 2: Offer capsule (neutral charcoal + concentric 10/5 px) --
        let lbl2 = tr(T::PreviewOfferLabel);
        let lbl2_w = measure_width(hdc, lbl2, fonts.small);
        ui::text(
            hdc,
            lbl2,
            RECT {
                right: (row2.left + lbl2_w + px(4)).min(row2.right),
                ..row2
            },
            fonts.small,
            stage_text2,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        let typed = "กรุงเ";
        let tx = row2.left + lbl2_w + px(6);
        let tw2 = measure_width(hdc, typed, fonts.body);
        ui::text(
            hdc,
            typed,
            RECT {
                left: tx,
                right: (tx + tw2 + px(4)).min(row2.right),
                ..row2
            },
            fonts.body,
            stage_text,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let offer_word = "กรุงเทพฯ";
        let key_text = "Tab";
        let ow = measure_width(hdc, offer_word, fonts.body_strong);
        let kw = measure_width(hdc, key_text, fonts.micro) + px(12);
        let oh = ui::measure(hdc, offer_word, ow.max(40), fonts.body_strong);
        let cap_pad_x = px(10);
        let cap_pad_y = px(5);
        let cap_h = (oh + cap_pad_y * 2).max(px(28));
        let cap_w = cap_pad_x + ow + px(8) + kw + px(5);
        let cap_x = tx + tw2 + px(10);
        let cap_y = row2.top + ((row2.bottom - row2.top) - cap_h) / 2;
        if cap_x + cap_w <= row2.right {
            let cap_rc = RECT {
                left: cap_x,
                top: cap_y,
                right: cap_x + cap_w,
                bottom: cap_y + cap_h,
            };
            let outer_r = ui::pxf(theme::radii::CAPSULE as f32);
            let inner_r = ui::pxf(theme::radii::CAPSULE_KEYCAP as f32);
            let sheer = overlay::offer_style() == overlay::OfferStyle::Glass;
            let cap_fill = if hc {
                host_p.accent
            } else if sheer {
                ui::blend(stage_surf, 0x5C_5B63, 84)
            } else {
                ui::blend(stage_surf, 0x5C_5B63, 95)
            };
            let cap_border = if hc { host_p.text } else { stage_offer_edge };
            let cap_fg = if hc { host_p.on_accent } else { 0xFF_FFFF };
            g.fill_and_stroke_round(
                cap_rc,
                outer_r,
                cap_fill,
                cap_border,
                ui::pxf(if hc { 2.0 } else { 1.0 }).max(1.0),
            );
            ui::text(
                hdc,
                offer_word,
                RECT {
                    left: cap_rc.left + cap_pad_x,
                    top: cap_rc.top,
                    right: cap_rc.left + cap_pad_x + ow + px(2),
                    bottom: cap_rc.bottom,
                },
                fonts.body_strong,
                cap_fg,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            let k_rc = RECT {
                left: cap_rc.right - px(5) - kw,
                top: cap_rc.top + px(5),
                right: cap_rc.right - px(5),
                bottom: cap_rc.bottom - px(5),
            };
            let key_fill = if hc { host_p.surface } else { 0x45_444C };
            let key_fg = if hc { host_p.text } else { 0xFF_FFFF };
            g.fill_and_stroke_round(k_rc, inner_r, key_fill, cap_border, ui::pxf(1.0).max(1.0));
            ui::text(
                hdc,
                key_text,
                k_rc,
                fonts.micro,
                key_fg,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            if fb_level == righttype::offer_pill::FeedbackLevel::Detailed {
                let extra = "· l;ylfu → สวัสดี";
                let ex_x = cap_rc.right + px(10);
                if ex_x + px(40) < row2.right {
                    ui::text(
                        hdc,
                        extra,
                        RECT {
                            left: ex_x,
                            top: row2.top,
                            right: row2.right,
                            bottom: row2.bottom,
                        },
                        fonts.micro,
                        stage_text2,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
            }
        }
    });
}

fn ink_style_label(style: InkStyle) -> T {
    match style {
        InkStyle::Shine => T::InkStyleShine,
        InkStyle::Fade => T::InkStyleFade,
        InkStyle::Wipe => T::InkStyleWipe,
        InkStyle::Underline => T::InkStyleUnderline,
        InkStyle::Highlight => T::InkStyleHighlight,
        InkStyle::Grain => T::InkStyleGrain,
        InkStyle::Chip => T::InkStyleChip,
    }
}

#[cfg(test)]
fn offer_style_label(style: overlay::OfferStyle) -> T {
    match style {
        overlay::OfferStyle::Glow => T::OfferStyleGlow,
        overlay::OfferStyle::Glass => T::OfferStyleGlass,
    }
}

#[cfg(test)]
fn next_offer_style(style: overlay::OfferStyle) -> overlay::OfferStyle {
    match style {
        overlay::OfferStyle::Glow => overlay::OfferStyle::Glass,
        overlay::OfferStyle::Glass => overlay::OfferStyle::Glow,
    }
}

/// Replay `style` inside the embedded 144 Hz Direct2D Hero Preview stage.
fn preview_ink_in_stage(win: &SettingsWindow, style: InkStyle) {
    start_hero_stage_with(win, Some(style));
}

// --------------------------------------------------------- Unit Tests

#[cfg(test)]
mod switch_card_tests {
    use super::*;
    use crate::health::WindowsSwitchKey as K;

    #[test]
    fn warning_only_for_grave_that_this_app_types() {
        assert!(show_switch_warning(K::Grave, true));
        assert!(!show_switch_warning(K::Grave, false));
        for k in [K::AltShift, K::CtrlShift, K::None] {
            assert!(!show_switch_warning(k, true));
        }
    }

    #[test]
    fn hold_time_rounds_to_the_nearest_preset() {
        assert_eq!(hold_preset(300), 0);
        assert_eq!(hold_preset(380), 0);
        assert_eq!(hold_preset(500), 1);
        assert_eq!(hold_preset(640), 1);
        assert_eq!(hold_preset(700), 2);
        assert_eq!(hold_preset(800), 2);
        assert_eq!(hold_preset(1000), 2);
    }

    #[test]
    fn page_constants_and_nav_wiring() {
        assert_eq!(NAV.len(), 8);
        assert_eq!(NAV_GROUPS.len(), 4);
    }

    #[test]
    fn finish_long_words_label_and_setting_wiring() {
        let _lock = hook::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        assert_eq!(T::RowComplete.get(Lang::En), "Finish long words");
        assert_eq!(T::RowComplete.get(Lang::Th), "เติมคำยาว");
        assert_eq!(T::PaletteCompleteThai.get(Lang::En), "Finish long words");
        assert_eq!(T::PaletteCompleteThai.get(Lang::Th), "เติมคำยาว");
        let prev = hook::completes_thai();
        hook::set_completes_thai(true);
        assert!(hook::completes_thai());
        assert!(config::snapshot().complete_thai);
        hook::set_completes_thai(false);
        assert!(!hook::completes_thai());
        assert!(!config::snapshot().complete_thai);
        hook::set_completes_thai(prev);
    }

    #[test]
    fn remember_lines_labels_and_setting_wiring() {
        let _lock = hook::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        assert_eq!(T::RowRememberLines.get(Lang::En), "Remember lines I type often");
        assert_eq!(T::RowRememberLines.get(Lang::Th), "จำบรรทัดที่พิมพ์บ่อย");
        assert_eq!(T::HeadRememberedLines.get(Lang::En), "Remembered lines");
        assert_eq!(T::HeadRememberedLines.get(Lang::Th), "บรรทัดที่จำไว้");
        assert_eq!(T::ColLine.get(Lang::En), "Line");
        assert_eq!(T::ColLine.get(Lang::Th), "บรรทัด");
        assert!(!T::PhrasesPickFirst.get(Lang::Th).is_empty());
        assert!(!T::ToastPhrasesCleared.get(Lang::Th).is_empty());

        let prev = hook::remembers_lines();
        hook::set_remembers_lines(false);
        assert!(!hook::remembers_lines());
        assert!(!config::snapshot().remember_lines);
        hook::set_remembers_lines(true);
        assert!(hook::remembers_lines());
        assert!(config::snapshot().remember_lines);
        hook::set_remembers_lines(prev);
    }

    #[test]
    fn offers_card_settings_wiring() {
        let _lock = hook::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        assert_eq!(AccentTemplate::ALL.len(), 7);
        assert_eq!(InkStyle::STABLE.len() + InkStyle::LAB.len(), InkStyle::ALL.len());
        assert_eq!(build_effect_items().len(), 8);
        let prev_ink_on = righttype::feedback::liquid_ink();
        let prev_ink_style = righttype::liquid_ink::style();
        righttype::feedback::set_liquid_ink(false);
        assert_eq!(effect_menu_index(), 3);
        righttype::feedback::set_liquid_ink(true);
        righttype::liquid_ink::set_style(InkStyle::Underline);
        assert_eq!(effect_menu_index(), 0);
        righttype::liquid_ink::set_style(InkStyle::Grain);
        assert_eq!(effect_menu_index(), 4);
        righttype::liquid_ink::set_style(InkStyle::Chip);
        assert_eq!(effect_menu_index(), 7);
        righttype::liquid_ink::set_style(prev_ink_style);
        righttype::feedback::set_liquid_ink(prev_ink_on);
        assert_eq!(build_accent_items(false).len(), 7);

        assert_eq!(offer_style_label(overlay::OfferStyle::Glow), T::OfferStyleGlow);
        assert_eq!(
            offer_style_label(overlay::OfferStyle::Glass),
            T::OfferStyleGlass
        );
        assert_eq!(
            next_offer_style(overlay::OfferStyle::Glow),
            overlay::OfferStyle::Glass
        );
        assert_eq!(
            next_offer_style(overlay::OfferStyle::Glass),
            overlay::OfferStyle::Glow
        );

        let prev_style = overlay::offer_style();
        overlay::set_offer_style(overlay::OfferStyle::Glass);
        assert_eq!(overlay::offer_style(), overlay::OfferStyle::Glass);
        assert_eq!(config::snapshot().offer_style, "glass");
        overlay::set_offer_style(overlay::OfferStyle::Glow);
        assert_eq!(overlay::offer_style(), overlay::OfferStyle::Glow);
        assert_eq!(config::snapshot().offer_style, "");
        overlay::set_offer_style(prev_style);

        let prev_sound = righttype::feedback::offer_sound();
        righttype::feedback::set_offer_sound(false);
        assert!(!righttype::feedback::offer_sound());
        assert!(!config::snapshot().offer_sound);
        righttype::feedback::set_offer_sound(true);
        assert!(righttype::feedback::offer_sound());
        assert!(config::snapshot().offer_sound);
        righttype::feedback::set_offer_sound(prev_sound);
    }

    #[test]
    fn search_ranking_handles_english_thai_and_wrong_layout_queries() {
        assert!(rank_search_matches("").is_empty());

        let en = rank_search_matches("capslock");
        assert!(en.iter().any(|e| e.page == PAGE_SWITCHING));

        let th = rank_search_matches("เอฟเฟกต์");
        assert!(th.iter().any(|e| e.page == PAGE_CURSOR));

        // Typing English letters on Thai keyboard ("ฟยย" -> "app" via layout conversion)
        let wrong_kb = rank_search_matches("ฟยย");
        assert!(wrong_kb.iter().any(|e| e.page == PAGE_WORDS));

        assert!(rank_search_matches("zzzznotarealsettingxyz").is_empty());
    }

    #[test]
    fn update_channel_gates_msix_portable_and_missing_winget() {
        assert_eq!(
            resolve_update_channel(true, true, true),
            UpdateChannel::MicrosoftStore
        );
        assert_eq!(
            resolve_update_channel(true, false, false),
            UpdateChannel::MicrosoftStore
        );
        assert_eq!(
            resolve_update_channel(false, true, true),
            UpdateChannel::Winget
        );
        assert_eq!(
            resolve_update_channel(false, false, true),
            UpdateChannel::ReleasesPage
        );
        assert_eq!(
            resolve_update_channel(false, true, false),
            UpdateChannel::ReleasesPage
        );
        assert!(STORE_URI.contains("9P0XS6XQLMNC"));
    }

    #[test]
    fn paths_same_dir_ignores_case_and_trailing_slashes() {
        use std::path::Path;
        assert!(paths_same_dir(
            Path::new(r"C:\Users\Me\AppData\Local\Programs\RightType\"),
            Path::new(r"c:/users/me/appdata/local/programs/righttype"),
        ));
        assert!(!paths_same_dir(
            Path::new(r"C:\Users\Me\AppData\Local\Programs\RightType"),
            Path::new(r"D:\Portable\RightType"),
        ));
    }

    #[test]
    fn winget_upgrade_cmd_args_targets_exact_righttype_id() {
        let args = winget_upgrade_cmd_args(WINGET_ID);
        assert!(args.starts_with("/k "));
        assert!(args.contains("winget upgrade"));
        assert!(args.contains("--id k-affan-th.RightType"));
        assert!(args.contains("--exact"));
        assert!(!args.contains("--silent"));
    }
}
