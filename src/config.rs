//! Persisted settings — Windows only.
//!
//! Stores the master enable flag + mode in `%APPDATA%\RightType\config.toml` so
//! they survive restarts. **Only app settings live here** — nothing typed is ever
//! written, in keeping with the no-on-disk-keystrokes guarantee.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::{hook, learn, safety};
use righttype::capskey::{clamp_hold_ms, CapsMode, HOLD_DEFAULT_MS};
use righttype::i18n::Lang;
use righttype::per_app::{normalize_exe, AppMode};

static PERSIST_TX: OnceLock<SyncSender<()>> = OnceLock::new();

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Master on/off.
    pub enabled: bool,
    /// Current three-state correction mode. `None` only for legacy migration.
    pub mode: Option<ConfigMode>,
    /// Legacy v0.1 field. When present it takes precedence once, then the next
    /// persistence writes `mode` and omits this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    /// Auto-learn new words (off by default — privacy).
    pub learn: bool,
    /// User-added app names to block (layered on top of the fixed defaults).
    pub custom_blacklist: Vec<String>,
    /// First-run onboarding shown? UX: the welcome/hotkeys window appears once.
    #[serde(default)]
    pub onboarded: bool,
    /// Interface language, `"en"` or `"th"`; absent means follow Windows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Per-app modes: executable name → `auto` / `suggest` / `manual` / `off`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub app_modes: BTreeMap<String, String>,
    /// The old switch for the TH/EN tag and hints next to the text cursor:
    /// still read, and kept in step with `feedback_level` (on is Normal or
    /// Detailed, off is Minimal) so an older RightType reads it too.
    pub caret_hints: bool,
    /// How much RightType puts at the text cursor
    /// (`righttype::offer_pill::FeedbackLevel` by name: `minimal`, `normal`,
    /// `detailed`). Empty is Normal, or what `caret_hints` says when that is
    /// off.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub feedback_level: String,
    /// Switch to each field's usual language on focus (opt-in).
    pub predict_layout: bool,
    /// Keep two counts per day for the 7-day view (opt-in).
    pub keep_stats: bool,
    /// Remember the last pill messages in memory (on by default).
    pub keep_notices: bool,
    /// A folder to keep the learned words in (e.g. a OneDrive folder).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub learned_folder: Option<String>,
    /// Hotkeys changed from the defaults: action → `Ctrl + Alt + Space`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hotkeys: BTreeMap<String, String>,
    /// The Thai keyboard last used (`kedmanee` default, `pattachote`,
    /// `manoonchai`). Not a setting: the keyboard in use is detected; this is
    /// only where a session starts, until a Thai keyboard has been seen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thai_layout: Option<String>,
    /// Convert a selection by copying it (Ctrl+C) in apps that do not share
    /// it through UI Automation. Off: the copied text would enter Windows
    /// clipboard history, cloud sync to other devices and every clipboard
    /// monitor. Only settable by editing this file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub selection_via_clipboard: bool,
    /// What CapsLock does: `off` (default, not written), `tap` (a tap
    /// switches Thai/English) or `disabled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caps_mode: Option<String>,
    /// How long CapsLock is held to act as CapsLock, in milliseconds
    /// (300..=1000). Not written when it is the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caps_hold_ms: Option<u32>,
    /// Legacy: read as `tap` / `off` when `caps_mode` is absent, never written.
    #[serde(default, skip_serializing)]
    pub capslock_switches_language: Option<bool>,
    /// The tray icon shows TH / EN.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tray_shows_language: bool,
    /// Keep the settings and snippets in the sync folder too (with the
    /// learned words), so every PC using that folder shares them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sync_settings: bool,
    /// The typist's snippets (trigger → text, and which keyboard).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snippets: Vec<SnippetConfig>,
    /// Wave 1: Liquid-Ink caret morph on corrections. Opt-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enable_liquid_ink: bool,
    /// How Liquid-Ink shows a correction (`righttype::liquid_ink::InkStyle`
    /// by name); empty is the default (`Underline`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub liquid_ink_style: String,
    /// How an offer for Tab looks (`righttype::offer_pill::OfferStyle` by
    /// name); empty is the default, Glow.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub offer_style: String,
    /// Accent colour template (`righttype::theme::AccentTemplate` by name:
    /// `indigo`, `teal`, `forest`, `amber`, `crimson`, `plum`, `system`).
    /// Empty is the default (`indigo`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accent_theme: String,
    /// Wave 1: audio micro-click on corrections/switches. Opt-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enable_audio_click: bool,
    /// A soft tick when an offer is held for the Accept key. Plays only while
    /// `enable_audio_click` is on; on by default.
    pub offer_sound: bool,
    /// Write English prefixes with their hyphen (`re-login`).
    pub fix_hyphens: bool,
    /// Auto shows Thai while the word is being typed. Off: each word is judged
    /// only at its end (see docs/MODES_ANALYSIS.md).
    pub live_typing: bool,
    /// Keep live typing on in code editors too (they start with it off).
    pub live_typing_in_editors: bool,
    /// Ctrl+Backspace deletes one Thai word rather than the whole run.
    pub delete_thai_words: bool,
    /// Hold Enter in chat apps when the message looks typed on the wrong
    /// keyboard.
    pub guard_enter: bool,
    /// More chat apps for that (program file names), besides the built-in
    /// ones (`righttype::per_app::CHAT_APPS`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat_apps: Vec<String>,
    /// TH / CAPS tag at a password field.
    pub password_hint: bool,
    /// The keypad with NumLock off: "off", "warn" or "fix".
    pub numlock: String,
    /// Insert in a text field: "off", "warn" or "fix" (held back).
    pub insert_key: String,
    /// The keyboard each app starts with: "th", "en" or "en-outside-text".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub app_keyboards: BTreeMap<String, String>,
    /// The grave key (`) types its character instead of switching the
    /// language (Windows' Thai keyboard setting).
    pub grave_types: bool,
    /// Web addresses, email addresses and numbers typed with the Thai
    /// keyboard on are put back.
    pub fix_addresses: bool,
    /// Short symbol-only text typed with the Thai keyboard on (`-/`) is read
    /// as a number (32). Off by default.
    pub short_numbers: bool,
    /// A language switch that comes with a shortcut (Ctrl/Alt + Shift + a
    /// key) is undone.
    pub guard_switch: bool,
    /// Offer the rest of a long word, for Tab (on for new installs; an
    /// existing file missing the key keeps it off so upgrades do not flip).
    #[serde(default)]
    pub complete_thai: bool,
    /// Remember lines typed often (10–120 characters, 3 sightings ->
    /// `%APPDATA%\RightType\phrases.txt`) and offer the rest for Tab.
    /// Off by default for everyone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember_lines: bool,
    /// Keys whose bounces (a second press a few ms after the release) are
    /// dropped: scan codes, plus 0x100 for extended keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub debounce_keys: Vec<u16>,
    /// A barcode scanner's burst typed with the Thai keyboard on is put back.
    pub fix_scanners: bool,
    /// Holding a key opens a list of the characters it does not type.
    pub hold_for_accents: bool,
    /// Ctrl and Alt switch to English while held (shortcuts that read the
    /// typed letter).
    pub shortcuts_in_english: bool,
    /// Ctrl held alone for a second opens the app's shortcut list.
    pub ctrl_hold_shortcuts: bool,
    /// Typing practice keeps a score per lesson and day (practice.txt).
    pub practice_keep_scores: bool,
    /// Show shortcuts pressed on screen (2.3 C8; never letters).
    pub show_keys: bool,
    /// Shift tapped twice opens the list at the text cursor (2.4 A).
    pub caret_list: bool,
    /// `->` offers →, `x^2` offers x², for Tab (2.4 C; not in code editors).
    pub ghosts: bool,
    /// Right Alt tapped after a character steps it through its set (2.4).
    pub cycle_characters: bool,
    /// Keys whose set of characters the typist changed: key → characters,
    /// space-separated (the characters chosen, nothing typed).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub char_sets: BTreeMap<String, String>,
    /// Remind to rest after long typing (2.3 C9; counts in memory only).
    pub rest_reminder: bool,
    /// Keys a device types into the Run box faster than any hand are held
    /// back.
    pub guard_fake_keyboards: bool,
    /// Put right common Thai misspellings (opt-in).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fix_spelling: bool,
    /// Start RightType again if it crashes (see instance.rs).
    pub restart_after_crash: bool,
    /// Use Shift+Left selection instead of Backspaces on verified live edits
    /// in Chromium browsers and Claude (kill switch; on by default).
    pub chromium_select_edit: bool,
    /// Disabled built-in vocabulary packs (`"tech"`, `"medical"`, `"chemistry"`).
    /// Empty (default) means all bundled packs are enabled.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_vocab_packs: Vec<String>,
    /// Tap Ctrl twice quickly to open the command palette (off by default).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub palette_double_ctrl: bool,
}

/// One snippet as saved.
#[derive(Serialize, Deserialize, Clone)]
pub struct SnippetConfig {
    pub trigger: String,
    pub text: String,
    /// `thai`, `english` or `either`.
    pub scope: String,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum ConfigMode {
    Manual,
    Auto,
    Suggest,
}

impl From<ConfigMode> for hook::Mode {
    fn from(value: ConfigMode) -> Self {
        match value {
            ConfigMode::Manual => hook::Mode::Manual,
            ConfigMode::Auto => hook::Mode::Auto,
            ConfigMode::Suggest => hook::Mode::Suggest,
        }
    }
}

impl From<hook::Mode> for ConfigMode {
    fn from(value: hook::Mode) -> Self {
        match value {
            hook::Mode::Manual => ConfigMode::Manual,
            // Code is a per-app mode only.
            hook::Mode::Auto | hook::Mode::Code => ConfigMode::Auto,
            hook::Mode::Suggest => ConfigMode::Suggest,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: Some(ConfigMode::Manual),
            auto: None,
            learn: false,
            custom_blacklist: Vec::new(),
            onboarded: false,
            language: None,
            app_modes: BTreeMap::new(),
            caret_hints: true,
            feedback_level: String::new(),
            predict_layout: false,
            keep_stats: false,
            keep_notices: true,
            learned_folder: None,
            hotkeys: BTreeMap::new(),
            thai_layout: None,
            selection_via_clipboard: false,
            caps_mode: None,
            caps_hold_ms: None,
            capslock_switches_language: None,
            tray_shows_language: false,
            restart_after_crash: true,
            fix_spelling: false,
            fix_hyphens: true,
            live_typing: true,
            live_typing_in_editors: false,
            delete_thai_words: true,
            guard_enter: true,
            chat_apps: Vec::new(),
            password_hint: true,
            numlock: "warn".into(),
            insert_key: "warn".into(),
            app_keyboards: BTreeMap::new(),
            grave_types: false,
            fix_addresses: true,
            short_numbers: false,
            guard_switch: false,
            complete_thai: true,
            remember_lines: false,
            debounce_keys: Vec::new(),
            fix_scanners: true,
            hold_for_accents: false,
            shortcuts_in_english: false,
            ctrl_hold_shortcuts: false,
            practice_keep_scores: false,
            show_keys: false,
            caret_list: true,
            ghosts: true,
            cycle_characters: true,
            char_sets: BTreeMap::new(),
            rest_reminder: false,
            guard_fake_keyboards: true,
            snippets: Vec::new(),
            enable_liquid_ink: false,
            liquid_ink_style: String::new(),
            offer_style: String::new(),
            accent_theme: String::new(),
            enable_audio_click: false,
            offer_sound: true,
            sync_settings: false,
            chromium_select_edit: true,
            disabled_vocab_packs: Vec::new(),
            palette_double_ctrl: false,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let mut p = crate::data_dir::righttype_dir()?;
    p.push("config.toml");
    Some(p)
}

impl Config {
    /// The CapsLock mode: `caps_mode` wins; else the legacy boolean
    /// (true = tap, false = off); an unknown name is `Off`.
    pub fn caps_mode_effective(&self) -> CapsMode {
        match (&self.caps_mode, self.capslock_switches_language) {
            (Some(name), _) => CapsMode::from_name(name).unwrap_or(CapsMode::Off),
            (None, Some(true)) => CapsMode::TapSwitches,
            _ => CapsMode::Off,
        }
    }

    /// The CapsLock hold time, clamped; 500 ms when unset.
    pub fn caps_hold_ms_effective(&self) -> u32 {
        clamp_hold_ms(self.caps_hold_ms.unwrap_or(HOLD_DEFAULT_MS))
    }
}

/// Load saved settings, or defaults if the file is missing or unreadable.
pub fn load() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}

/// Apply loaded settings to the running hook. Call once at startup.
pub fn apply(cfg: &Config) {
    hook::set_enabled(cfg.enabled);
    let mode = cfg
        .auto
        .map(|auto| {
            if auto {
                hook::Mode::Auto
            } else {
                hook::Mode::Manual
            }
        })
        .or_else(|| cfg.mode.map(Into::into))
        .unwrap_or(hook::Mode::Manual);
    hook::set_mode(mode);
    learn::set_enabled(cfg.learn);
    safety::set_custom_list(cfg.custom_blacklist.clone());
    set_language(cfg.language.as_deref().and_then(Lang::from_code));
    crate::caret::set_level(righttype::offer_pill::FeedbackLevel::resolve(
        &cfg.feedback_level,
        cfg.caret_hints,
    ));
    crate::manual::set_clipboard_fallback(cfg.selection_via_clipboard);
    hook::set_caps_mode(cfg.caps_mode_effective());
    hook::set_caps_hold_ms(cfg.caps_hold_ms_effective());
    crate::tray::set_shows_language(cfg.tray_shows_language);
    SYNC_SETTINGS.store(cfg.sync_settings, std::sync::atomic::Ordering::Relaxed);
    hook::set_fixes_spelling(cfg.fix_spelling);
    hook::set_fixes_hyphens(cfg.fix_hyphens);
    hook::set_live_typing(cfg.live_typing);
    hook::set_live_typing_in_editors(cfg.live_typing_in_editors);
    hook::set_wave1_feedback(cfg.enable_liquid_ink, cfg.enable_audio_click);
    righttype::feedback::set_offer_sound(cfg.offer_sound);
    righttype::liquid_ink::set_style(righttype::liquid_ink::InkStyle::parse(
        &cfg.liquid_ink_style,
    ));
    crate::overlay::set_offer_style(crate::overlay::OfferStyle::parse(&cfg.offer_style));
    crate::ui::set_accent_template(righttype::theme::AccentTemplate::parse(&cfg.accent_theme));
    hook::set_deletes_thai_words(cfg.delete_thai_words);
    hook::set_guards_enter(cfg.guard_enter);
    hook::set_chat_apps(cfg.chat_apps.clone());
    crate::pwhint::set_enabled(cfg.password_hint);
    hook::set_numlock_mode(hook::KeyGuard::parse(&cfg.numlock));
    hook::set_insert_mode(hook::KeyGuard::parse(&cfg.insert_key));
    crate::apps::set_all_keyboards(
        cfg.app_keyboards
            .iter()
            .filter_map(|(exe, k)| {
                righttype::per_app::AppKeyboard::parse(k).map(|k| (exe.to_lowercase(), k))
            })
            .collect(),
    );
    hook::set_grave_types(cfg.grave_types);
    righttype::policy::set_fixes_addresses(cfg.fix_addresses);
    righttype::policy::set_reads_short_numbers(cfg.short_numbers);
    hook::set_guards_switch(cfg.guard_switch);
    hook::set_completes_thai(cfg.complete_thai);
    hook::set_remembers_lines(cfg.remember_lines);
    hook::set_fixes_scanners(cfg.fix_scanners);
    hook::set_holds_for_accents(cfg.hold_for_accents);
    hook::set_shortcuts_in_english(cfg.shortcuts_in_english);
    hook::set_ctrl_hold_opens_sheet(cfg.ctrl_hold_shortcuts);
    hook::set_practice_keeps_scores(cfg.practice_keep_scores);
    crate::onscreen::set_enabled(cfg.show_keys);
    crate::caretlist::set_enabled(cfg.caret_list);
    hook::set_ghosts(cfg.ghosts);
    hook::set_cycles_characters(cfg.cycle_characters);
    hook::set_char_sets(righttype::charsets::Sets::from_config(&cfg.char_sets));
    crate::rest::set_enabled(cfg.rest_reminder);
    hook::set_guards_fake_keyboards(cfg.guard_fake_keyboards);
    hook::set_debounce_keys(
        cfg.debounce_keys
            .iter()
            .map(|k| (k & 0xFF, k & 0x100 != 0))
            .collect(),
    );
    hook::set_snippets(
        cfg.snippets
            .iter()
            .filter_map(|s| {
                let scope = righttype::snippets::Scope::parse(&s.scope)?;
                righttype::snippets::check(&s.trigger, &s.text, scope).ok()
            })
            .take(righttype::snippets::MAX_SNIPPETS)
            .collect(),
    );
    RESTART_AFTER_CRASH.store(
        cfg.restart_after_crash,
        std::sync::atomic::Ordering::Relaxed,
    );
    crate::inject::set_chromium_select_edit(cfg.chromium_select_edit);
    righttype::dict::set_active_packs(righttype::dict::packs_from_disabled(
        cfg.disabled_vocab_packs.iter().map(String::as_str),
    ));
    hook::set_palette_double_ctrl(cfg.palette_double_ctrl);
    crate::habits::set_enabled(cfg.predict_layout);
    righttype::layout::set_thai_variant(match cfg.thai_layout.as_deref() {
        Some("pattachote") => righttype::layout::ThaiVariant::Pattachote,
        Some("manoonchai") => righttype::layout::ThaiVariant::Manoonchai,
        _ => righttype::layout::ThaiVariant::Kedmanee,
    });
    hook::set_hotkeys(righttype::hotkeys::Hotkeys::from_config(
        cfg.hotkeys.iter().map(|(k, v)| (k.as_str(), v.as_str())),
    ));
    if let Some(folder) = cfg.learned_folder.as_deref() {
        learn::start_with_folder(Some(folder.into()));
    }
    righttype::notice::set_keeping(cfg.keep_notices);
    if cfg.keep_stats != crate::stats::keeps_daily() {
        crate::stats::set_keep_daily(cfg.keep_stats);
    }
    crate::apps::set_all(
        cfg.app_modes
            .iter()
            .filter_map(|(exe, mode)| Some((normalize_exe(exe)?, AppMode::parse(mode)?)))
            .collect(),
    );
}

// ------------------------------------------------------------ sync folder

/// Settings → Learned words → "Sync settings and snippets too".
pub static SYNC_SETTINGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The shared file's time when we last wrote or read it.
static SHARED_SEEN: std::sync::Mutex<Option<std::time::SystemTime>> = std::sync::Mutex::new(None);
static SHARED_TICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const SHARED_FILE: &str = "RightType settings.toml";

/// What PCs sharing a sync folder share: how RightType behaves, never where
/// this PC keeps things (the folder itself, first-run state, statistics).
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Shared {
    mode: Option<ConfigMode>,
    custom_blacklist: Vec<String>,
    app_modes: BTreeMap<String, String>,
    hotkeys: BTreeMap<String, String>,
    snippets: Vec<SnippetConfig>,
    caret_hints: bool,
    feedback_level: String,
    fix_spelling: bool,
    caps_mode: Option<String>,
    caps_hold_ms: Option<u32>,
    #[serde(skip_serializing)]
    capslock_switches_language: Option<bool>,
    language: Option<String>,
    thai_layout: Option<String>,
    #[serde(default)]
    app_keyboards: BTreeMap<String, String>,
    #[serde(default)]
    disabled_vocab_packs: Vec<String>,
    #[serde(default)]
    palette_double_ctrl: bool,
}

impl Shared {
    fn of(cfg: &Config) -> Shared {
        Shared {
            mode: cfg.mode,
            custom_blacklist: cfg.custom_blacklist.clone(),
            app_modes: cfg.app_modes.clone(),
            hotkeys: cfg.hotkeys.clone(),
            snippets: cfg.snippets.clone(),
            caret_hints: cfg.caret_hints,
            feedback_level: cfg.feedback_level.clone(),
            fix_spelling: cfg.fix_spelling,
            caps_mode: cfg.caps_mode.clone(),
            caps_hold_ms: cfg.caps_hold_ms,
            capslock_switches_language: cfg.capslock_switches_language,
            language: cfg.language.clone(),
            thai_layout: cfg.thai_layout.clone(),
            app_keyboards: cfg.app_keyboards.clone(),
            disabled_vocab_packs: cfg.disabled_vocab_packs.clone(),
            palette_double_ctrl: cfg.palette_double_ctrl,
        }
    }

    fn put_into(self, cfg: &mut Config) {
        cfg.mode = self.mode.or(cfg.mode);
        cfg.custom_blacklist = self.custom_blacklist;
        cfg.app_modes = self.app_modes;
        cfg.hotkeys = self.hotkeys;
        cfg.snippets = self.snippets;
        cfg.caret_hints = self.caret_hints;
        cfg.feedback_level = self.feedback_level;
        cfg.fix_spelling = self.fix_spelling;
        cfg.caps_mode = self.caps_mode;
        cfg.caps_hold_ms = self.caps_hold_ms;
        cfg.capslock_switches_language = self.capslock_switches_language;
        cfg.language = self.language;
        cfg.thai_layout = self.thai_layout;
        cfg.app_keyboards = self.app_keyboards;
        cfg.disabled_vocab_packs = self.disabled_vocab_packs;
        cfg.palette_double_ctrl = self.palette_double_ctrl;
    }
}

fn shared_path() -> Option<PathBuf> {
    Some(learn::folder()?.join(SHARED_FILE))
}

fn shared_modified() -> Option<std::time::SystemTime> {
    shared_path()
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
}

/// Write the shared settings to the sync folder, unless they are already
/// what is there (so two PCs never bounce the file back and forth).
fn write_shared(cfg: &Config) {
    let Some(p) = shared_path() else {
        return;
    };
    let Ok(text) = toml::to_string_pretty(&Shared::of(cfg)) else {
        return;
    };
    if std::fs::read_to_string(&p).ok().as_deref() == Some(text.as_str()) {
        return;
    }
    if std::fs::write(&p, text).is_ok() {
        *SHARED_SEEN.lock().unwrap() = shared_modified();
    }
}

/// Session timer tick (1.5 s): every few seconds, take on settings another
/// PC wrote to the sync folder. Returns whether anything was taken on.
pub fn tick_shared() -> bool {
    if SHARED_TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 4 != 0
        || !SYNC_SETTINGS.load(std::sync::atomic::Ordering::Relaxed)
    {
        return false;
    }
    let modified = shared_modified();
    if modified.is_none() || modified == *SHARED_SEEN.lock().unwrap() {
        return false;
    }
    *SHARED_SEEN.lock().unwrap() = modified;
    let Some(shared) = shared_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| toml::from_str::<Shared>(&t).ok())
    else {
        return false;
    };
    let mut cfg = snapshot();
    shared.put_into(&mut cfg);
    apply(&cfg);
    write_local(&cfg);
    true
}

/// Sync settings too (or stop): writes them to the folder now when on.
pub fn set_sync_settings(on: bool) {
    SYNC_SETTINGS.store(on, std::sync::atomic::Ordering::Relaxed);
    if on {
        // What the folder already has wins (another PC set it up first).
        *SHARED_SEEN.lock().unwrap() = None;
        if shared_modified().is_none() || !tick_now() {
            persist();
        }
    } else {
        persist();
    }
}

/// [`tick_shared`] without waiting for the timer.
fn tick_now() -> bool {
    SHARED_TICKS.store(0, std::sync::atomic::Ordering::Relaxed);
    tick_shared()
}

/// Settings → restart after a crash. Takes effect at the next start.
pub static RESTART_AFTER_CRASH: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// The language the user picked, or `None` to follow Windows.
static LANGUAGE: std::sync::Mutex<Option<Lang>> = std::sync::Mutex::new(None);

/// The user's language choice (`None` = follow Windows).
pub fn language_choice() -> Option<Lang> {
    *LANGUAGE.lock().unwrap()
}

/// Record the language choice and switch the interface to it.
pub fn set_language(choice: Option<Lang>) {
    *LANGUAGE.lock().unwrap() = choice;
    let lang = choice.unwrap_or_else(|| {
        let langid = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        Lang::from_windows_langid(langid)
    });
    righttype::i18n::set_lang(lang);
}

/// Has the first-run onboarding been shown/completed?
pub fn onboarded() -> bool {
    load().onboarded
}

/// Mark onboarding done and persist (best-effort, async-safe).
pub fn mark_onboarded() {
    let mut cfg = load();
    cfg.onboarded = true;
    let Some(p) = config_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(s) = toml::to_string_pretty(&cfg) {
        let _ = std::fs::write(p, s);
    }
}

/// Save a config to disk (and to the sync folder, when settings are synced).
pub fn save(cfg: &Config) {
    write_local(cfg);
    if cfg.sync_settings {
        write_shared(cfg);
    }
}

/// Snapshot the current runtime state and write it to disk (and to the sync
/// folder, when settings are synced). Best-effort.
pub fn persist() {
    let cfg = snapshot();
    save(&cfg);
}

/// The running state as a config.
pub fn snapshot() -> Config {
    Config {
        // A pause is temporary: it must not be saved as "off".
        enabled: hook::is_enabled() || crate::session::is_paused(),
        mode: Some(hook::mode().into()),
        auto: None,
        learn: learn::is_enabled(),
        custom_blacklist: safety::custom_list(),
        onboarded: onboarded(),
        language: language_choice().map(|lang| lang.code().to_string()),
        app_modes: crate::apps::all()
            .into_iter()
            .map(|(exe, mode)| (exe, mode.name().to_string()))
            .collect(),
        caret_hints: crate::caret::level() != righttype::offer_pill::FeedbackLevel::Minimal,
        feedback_level: match crate::caret::level() {
            righttype::offer_pill::FeedbackLevel::Normal => String::new(),
            other => other.name().to_string(),
        },
        selection_via_clipboard: crate::manual::clipboard_fallback(),
        caps_mode: match hook::caps_mode() {
            CapsMode::Off => None,
            m => Some(m.name().to_string()),
        },
        caps_hold_ms: Some(hook::caps_hold_ms()).filter(|ms| *ms != HOLD_DEFAULT_MS),
        capslock_switches_language: None,
        tray_shows_language: crate::tray::shows_language(),
        fix_spelling: hook::fixes_spelling(),
        fix_hyphens: hook::fixes_hyphens(),
        live_typing: hook::live_typing(),
        live_typing_in_editors: hook::live_typing_in_editors(),
        enable_liquid_ink: righttype::feedback::liquid_ink(),
        liquid_ink_style: match righttype::liquid_ink::style() {
            righttype::liquid_ink::InkStyle::Underline => String::new(),
            other => other.name().to_string(),
        },
        offer_style: match crate::overlay::offer_style() {
            crate::overlay::OfferStyle::Glow => String::new(),
            other => other.name().to_string(),
        },
        accent_theme: match crate::ui::accent_template() {
            righttype::theme::AccentTemplate::Indigo => String::new(),
            other => other.name().to_string(),
        },
        enable_audio_click: righttype::feedback::audio_click(),
        offer_sound: righttype::feedback::offer_sound(),
        delete_thai_words: hook::deletes_thai_words(),
        guard_enter: hook::guards_enter(),
        chat_apps: hook::chat_apps(),
        password_hint: crate::pwhint::is_enabled(),
        numlock: hook::numlock_mode().name().into(),
        insert_key: hook::insert_mode().name().into(),
        app_keyboards: crate::apps::all_keyboards()
            .into_iter()
            .map(|(exe, k)| (exe, k.name().to_string()))
            .collect(),
        grave_types: hook::grave_types(),
        fix_addresses: righttype::policy::fixes_addresses(),
        short_numbers: righttype::policy::reads_short_numbers(),
        guard_switch: hook::guards_switch(),
        complete_thai: hook::completes_thai(),
        remember_lines: hook::remembers_lines(),
        fix_scanners: hook::fixes_scanners(),
        hold_for_accents: hook::holds_for_accents(),
        shortcuts_in_english: hook::shortcuts_in_english(),
        ctrl_hold_shortcuts: hook::ctrl_hold_opens_sheet(),
        practice_keep_scores: hook::practice_keeps_scores(),
        show_keys: crate::onscreen::enabled(),
        caret_list: crate::caretlist::enabled(),
        palette_double_ctrl: hook::palette_double_ctrl(),
        ghosts: hook::ghosts(),
        cycle_characters: hook::cycles_characters(),
        char_sets: hook::char_sets().to_config(),
        rest_reminder: crate::rest::enabled(),
        guard_fake_keyboards: hook::guards_fake_keyboards(),
        debounce_keys: hook::debounce_keys()
            .iter()
            .map(|(scan, ext)| scan | if *ext { 0x100 } else { 0 })
            .collect(),
        sync_settings: SYNC_SETTINGS.load(std::sync::atomic::Ordering::Relaxed),
        disabled_vocab_packs: righttype::dict::disabled_pack_names(righttype::dict::active_packs()),
        snippets: hook::snippets()
            .into_iter()
            .map(|s| SnippetConfig {
                trigger: s.trigger,
                text: s.text,
                scope: s.scope.name().to_string(),
            })
            .collect(),
        restart_after_crash: RESTART_AFTER_CRASH.load(std::sync::atomic::Ordering::Relaxed),
        predict_layout: crate::habits::is_enabled(),
        keep_stats: crate::stats::keeps_daily(),
        keep_notices: righttype::notice::keeping(),
        learned_folder: learn::folder().map(|p| p.to_string_lossy().into_owned()),
        hotkeys: hook::hotkeys()
            .to_config()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        thai_layout: match righttype::layout::thai_variant() {
            righttype::layout::ThaiVariant::Kedmanee => None,
            righttype::layout::ThaiVariant::Pattachote => Some("pattachote".to_string()),
            righttype::layout::ThaiVariant::Manoonchai => Some("manoonchai".to_string()),
        },
        chromium_select_edit: crate::inject::chromium_select_edit(),
    }
}

fn write_local(cfg: &Config) {
    let Some(p) = config_path() else {
        return;
    };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(s) = toml::to_string_pretty(&cfg) {
        let _ = std::fs::write(p, s);
    }
}

/// Coalesce a persistence request onto a worker so the low-level keyboard hook
/// never performs directory creation or file I/O.
pub fn persist_async() {
    let tx = PERSIST_TX.get_or_init(|| {
        let (tx, rx) = sync_channel(1);
        let _ = std::thread::Builder::new()
            .name("righttype-config".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    persist();
                }
            });
        tx
    });
    let _ = tx.try_send(());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Config {
        toml::from_str(s).unwrap()
    }

    #[test]
    fn legacy_capslock_true_loads_as_tap() {
        let cfg = parse(
            "capslock_switches_language = true
",
        );
        assert_eq!(cfg.caps_mode_effective(), CapsMode::TapSwitches);
    }

    #[test]
    fn legacy_capslock_false_loads_as_off() {
        let cfg = parse(
            "capslock_switches_language = false
",
        );
        assert_eq!(cfg.caps_mode_effective(), CapsMode::Off);
    }

    #[test]
    fn new_caps_mode_wins_over_legacy() {
        let cfg = parse(
            "capslock_switches_language = true
caps_mode = \"off\"
",
        );
        assert_eq!(cfg.caps_mode_effective(), CapsMode::Off);
    }

    #[test]
    fn unknown_caps_mode_name_falls_back_to_off() {
        let cfg = parse(
            "caps_mode = \"banana\"
",
        );
        assert_eq!(cfg.caps_mode_effective(), CapsMode::Off);
    }

    #[test]
    fn caps_hold_ms_is_clamped() {
        assert_eq!(
            parse(
                "caps_hold_ms = 5
"
            )
            .caps_hold_ms_effective(),
            300
        );
        assert_eq!(
            parse(
                "caps_hold_ms = 99999
"
            )
            .caps_hold_ms_effective(),
            1000
        );
        assert_eq!(parse("").caps_hold_ms_effective(), 500);
    }

    #[test]
    fn defaults_do_not_write_caps_keys() {
        let out = toml::to_string(&Config::default()).unwrap();
        assert!(!out.contains("caps_mode"));
        assert!(!out.contains("caps_hold_ms"));
        assert!(!out.contains("capslock_switches_language"));
    }

    #[test]
    fn caps_mode_round_trips_through_shared_sync() {
        let cfg = Config {
            caps_mode: Some("tap".into()),
            caps_hold_ms: Some(800),
            ..Config::default()
        };
        let encoded = toml::to_string(&Shared::of(&cfg)).unwrap();
        let shared: Shared = toml::from_str(&encoded).unwrap();
        let mut other = Config::default();
        shared.put_into(&mut other);
        assert_eq!(other.caps_mode_effective(), CapsMode::TapSwitches);
        assert_eq!(other.caps_hold_ms_effective(), 800);
        let legacy: Shared = toml::from_str(
            "capslock_switches_language = true
",
        )
        .unwrap();
        let mut old = Config::default();
        legacy.put_into(&mut old);
        assert_eq!(old.caps_mode_effective(), CapsMode::TapSwitches);
    }

    #[test]
    fn last_used_thai_keyboard_round_trips() {
        let cfg: Config = toml::from_str(
            "enabled = true
thai_layout = \"pattachote\"
",
        )
        .unwrap();
        assert_eq!(cfg.thai_layout.as_deref(), Some("pattachote"));
        assert!(toml::to_string(&cfg).unwrap().contains("pattachote"));
    }

    #[test]
    fn legacy_auto_field_migrates_without_changing_behavior() {
        let cfg: Config = toml::from_str("enabled = true\nauto = true\n").unwrap();
        assert_eq!(cfg.auto, Some(true));
        let resolved = cfg
            .auto
            .map(|auto| {
                if auto {
                    hook::Mode::Auto
                } else {
                    hook::Mode::Manual
                }
            })
            .or_else(|| cfg.mode.map(Into::into))
            .unwrap();
        assert_eq!(resolved, hook::Mode::Auto);
    }

    #[test]
    fn suggest_round_trips_without_legacy_field() {
        let cfg = Config {
            mode: Some(ConfigMode::Suggest),
            ..Config::default()
        };
        let encoded = toml::to_string(&cfg).unwrap();
        assert!(encoded.contains("mode = \"suggest\""));
        assert!(!encoded.contains("auto ="));
        let decoded: Config = toml::from_str(&encoded).unwrap();
        assert!(matches!(decoded.mode, Some(ConfigMode::Suggest)));
    }

    #[test]
    fn legacy_auto_bracket_key_is_ignored_safely() {
        let decoded: Config = toml::from_str("auto_bracket = true\n").unwrap();
        let encoded = toml::to_string(&decoded).unwrap();
        assert!(!encoded.contains("auto_bracket"));
    }

    #[test]
    fn wave1_flags_default_false_and_round_trip() {
        let cfg = Config::default();
        assert!(!cfg.enable_liquid_ink && !cfg.enable_audio_click);
        let on = Config {
            enable_liquid_ink: true,
            enable_audio_click: true,
            ..Config::default()
        };
        let encoded = toml::to_string(&on).unwrap();
        assert!(encoded.contains("enable_liquid_ink = true"));
        assert!(encoded.contains("enable_audio_click = true"));
        let decoded: Config = toml::from_str(&encoded).unwrap();
        assert!(decoded.enable_liquid_ink && decoded.enable_audio_click);
    }

    fn level_of(cfg: &Config) -> righttype::offer_pill::FeedbackLevel {
        righttype::offer_pill::FeedbackLevel::resolve(&cfg.feedback_level, cfg.caret_hints)
    }

    #[test]
    fn feedback_level_absent_comes_from_the_old_hints_switch() {
        use righttype::offer_pill::FeedbackLevel::*;
        assert_eq!(level_of(&parse("")), Normal);
        assert_eq!(level_of(&parse("caret_hints = true
")), Normal);
        assert_eq!(level_of(&parse("caret_hints = false
")), Minimal);
    }

    #[test]
    fn a_named_feedback_level_wins_over_the_old_switch() {
        use righttype::offer_pill::FeedbackLevel::*;
        let cfg = parse("caret_hints = false
feedback_level = \"detailed\"
");
        assert_eq!(level_of(&cfg), Detailed);
        let cfg = parse("caret_hints = true
feedback_level = \"minimal\"
");
        assert_eq!(level_of(&cfg), Minimal);
        // A name nobody knows falls back to the switch.
        let cfg = parse("caret_hints = false
feedback_level = \"loud\"
");
        assert_eq!(level_of(&cfg), Minimal);
    }

    #[test]
    fn the_feedback_level_is_written_back_with_both_keys_in_step() {
        use righttype::offer_pill::FeedbackLevel;
        for level in FeedbackLevel::ALL {
            crate::caret::set_level(level);
            let cfg = snapshot();
            assert_eq!(
                cfg.caret_hints,
                level != FeedbackLevel::Minimal,
                "{level:?}: the old switch stays in step"
            );
            let text = toml::to_string_pretty(&cfg).unwrap();
            let back: Config = toml::from_str(&text).unwrap();
            assert_eq!(level_of(&back), level, "{level:?} survives the round trip");
            assert_eq!(back.caret_hints, cfg.caret_hints);
        }
        crate::caret::set_level(FeedbackLevel::Normal);
    }

    #[test]
    fn chromium_select_edit_defaults_true_and_loads_false() {
        assert!(Config::default().chromium_select_edit);
        assert!(parse("").chromium_select_edit);
        assert!(!parse("chromium_select_edit = false\n").chromium_select_edit);
    }

    #[test]
    fn complete_thai_is_on_for_new_installs_and_kept_for_existing_configs() {
        assert!(Config::default().complete_thai);
        assert!(!parse("enabled = true\n").complete_thai);
        assert!(!parse("complete_thai = false\n").complete_thai);
        assert!(parse("complete_thai = true\n").complete_thai);
    }

    #[test]
    fn remember_lines_defaults_off_and_round_trips() {
        let def = Config::default();
        assert!(!def.remember_lines);
        assert!(!parse("enabled = true\n").remember_lines);
        let encoded_default = toml::to_string(&def).unwrap();
        assert!(!encoded_default.contains("remember_lines"));

        let on = Config {
            remember_lines: true,
            ..Config::default()
        };
        let encoded_on = toml::to_string(&on).unwrap();
        assert!(encoded_on.contains("remember_lines = true"));
        assert!(parse(&encoded_on).remember_lines);
        assert!(!parse("remember_lines = false\n").remember_lines);
    }

    #[test]
    fn offer_style_and_offer_sound_default_and_round_trip() {
        use righttype::offer_pill::OfferStyle;

        let def = Config::default();
        assert_eq!(OfferStyle::parse(&def.offer_style), OfferStyle::Glow);
        assert!(def.offer_sound);
        assert_eq!(OfferStyle::parse(&parse("").offer_style), OfferStyle::Glow);
        assert!(parse("").offer_sound);

        let custom = Config {
            offer_style: OfferStyle::Glass.name().to_string(),
            offer_sound: false,
            ..Config::default()
        };
        let encoded = toml::to_string_pretty(&custom).unwrap();
        let decoded = parse(&encoded);
        assert_eq!(OfferStyle::parse(&decoded.offer_style), OfferStyle::Glass);
        assert!(!decoded.offer_sound);
    }

    #[test]
    fn accent_theme_default_and_round_trip() {
        use righttype::theme::AccentTemplate;

        let def = Config::default();
        assert_eq!(
            AccentTemplate::parse(&def.accent_theme),
            AccentTemplate::Indigo
        );
        assert_eq!(
            AccentTemplate::parse(&parse("").accent_theme),
            AccentTemplate::Indigo
        );
        assert_eq!(AccentTemplate::parse("unknown"), AccentTemplate::Indigo);

        for tmpl in AccentTemplate::ALL {
            let custom = Config {
                accent_theme: tmpl.name().to_string(),
                ..Config::default()
            };
            let encoded = toml::to_string_pretty(&custom).unwrap();
            let decoded = parse(&encoded);
            assert_eq!(AccentTemplate::parse(&decoded.accent_theme), tmpl);
        }
    }

    #[test]
    fn liquid_ink_style_defaults_to_underline_and_preserves_shine() {
        use righttype::liquid_ink::InkStyle;

        let def = Config::default();
        assert_eq!(InkStyle::parse(&def.liquid_ink_style), InkStyle::Underline);
        assert_eq!(InkStyle::parse(&parse("").liquid_ink_style), InkStyle::Underline);

        let shine = Config {
            liquid_ink_style: InkStyle::Shine.name().to_string(),
            ..Config::default()
        };
        let encoded = toml::to_string_pretty(&shine).unwrap();
        let decoded = parse(&encoded);
        assert_eq!(InkStyle::parse(&decoded.liquid_ink_style), InkStyle::Shine);
    }
}
