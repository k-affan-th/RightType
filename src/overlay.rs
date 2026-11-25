//! The overlay: a small floating pill for status and hints — Windows only.
//!
//! It rises a few pixels into place while fading in, holds, then fades out
//! (see [`righttype::motion`]; each frame comes from the time elapsed, so a
//! late timer tick skips a frame instead of stretching the animation). [`show`] puts it in the **bottom-right
//! corner of the monitor you are working on** (the one holding the foreground
//! window), for rare, deliberate state changes — mode, on/off, errors — and the
//! Suggest hint. [`show_at`] puts it next to a rectangle instead (the text
//! cursor, for the caret HUD). It does NOT announce auto layout switches (too
//! frequent — Windows' own language indicator already shows those) nor
//! individual corrections (you see the word change).
//!
//! Custom-painted (GDI), borderless, never takes focus, and sized for the DPI
//! of the monitor it appears on. What it shows is wiped from memory when it
//! hides: a Suggest hint is typed content.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use native_windows_gui as nwg;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC, DeleteObject,
    DrawTextW, EndPaint, FillRect, GdiFlush, GetDC, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, HBITMAP, HDC, HGDIOBJ, HMONITOR, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::Graphics::Gdi::{
    MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, KillTimer, PostMessageW, SetTimer, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_HIDE, ULW_ALPHA,
};
use zeroize::Zeroize;

use crate::icons;
use crate::ui::{px, px_at};
use righttype::d2d::{self, Align, D2dCanvas, FontFace, VAlign};
use righttype::motion;
use righttype::notice::{self, Kind};
pub use righttype::offer_pill::OfferStyle;
use righttype::offer_pill::{
    self, Area, CapsuleSize, Contrast, Geometry, OverlayKind, Palette, PillKind,
};
use righttype::offers::OfferKind;

const ANIM_TIMER_ID: usize = 9;
const SHOW_MS_BASE: u32 = 900;
/// One animation frame: Windows' timer resolution, about 60 frames a second.
const FRAME_MS: u32 = 15;
// Sizes in 96-DPI units; scaled for the target monitor when shown.
const W: i32 = 116;
const H: i32 = 34;
const RICH_MIN_W: i32 = 180;
const MARGIN: i32 = 12;
/// Gap between an anchor rectangle (the caret) and the pill.
const GAP: i32 = 6;
const FONT_SIZE: i32 = 14;
const FONT_WEIGHT: i32 = 600;
/// The detail line under a title.
const DETAIL_SIZE: i32 = 13;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_SHOW_TOAST: u32 = 0x8000 + 0x525;
const WM_HIDE_TOAST: u32 = 0x8000 + 0x526;

/// Bumped when something is taken down: an ask for a place at the cursor
/// made before then is dropped when it is found.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Bumped when the preview in particular is taken down.
static PREVIEW_GENERATION: AtomicU64 = AtomicU64::new(0);
/// Bumped when the field-review list is replaced or taken down.
static REVIEW_GENERATION: AtomicU64 = AtomicU64::new(0);

type PendingToast = (String, Option<String>, Anchor, Style, Stamp);

static TOAST_HWND: AtomicIsize = AtomicIsize::new(0);
static UI_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static PENDING: Mutex<Option<PendingToast>> = Mutex::new(None);

/// Bumped by every key and every full dismissal: a preview asked for
/// before is out of date (see [`offer_pill::is_stale`]).
static SOFT_GEN: AtomicU64 = AtomicU64::new(0);
static VSYNC_PENDING: OnceLock<Arc<AtomicBool>> = OnceLock::new();

fn vsync_pending() -> &'static Arc<AtomicBool> {
    VSYNC_PENDING.get_or_init(|| Arc::new(AtomicBool::new(false)))
}

unsafe fn set_anim_pacing(hwnd: HWND, phase: motion::Phase, fast_hold: bool) {
    if phase == motion::Phase::Hold {
        crate::ui::vsync_unsubscribe_external(hwnd);
        let interval = if fast_hold { FRAME_MS } else { 120 };
        SetTimer(hwnd, ANIM_TIMER_ID, interval, None);
    } else {
        let _ = KillTimer(hwnd, ANIM_TIMER_ID);
        crate::ui::vsync_subscribe_external(hwnd, vsync_pending());
    }
}
/// Monotonic sequence incremented whenever an overlay capsule/toast is shown.
static SHOW_SEQ: AtomicU64 = AtomicU64::new(0);

/// Current overlay show sequence number; callers can verify whether a newer
/// capsule or toast appeared since an earlier point.
pub fn show_seq() -> u64 {
    SHOW_SEQ.load(Ordering::Acquire)
}

/// A key of the typist's went down: previews asked for earlier and not yet
/// drawn are out of date, and a visible language tag switches to the shorter
/// typing timeout (`600 ms`).
#[inline]
pub fn note_key() {
    SOFT_GEN.fetch_add(1, Ordering::AcqRel);
}

/// What a preview or review-list request was asked at: dropped by the UI
/// thread when older than the current generations. Language tags, offers,
/// notices and messages carry none so fast typing never drops a language tag.
#[derive(Clone, Copy, Debug, Default)]
struct Stamp {
    soft: Option<u64>,
    preview: Option<u64>,
    review: Option<u64>,
}

impl Stamp {
    /// The stamp for a request of `style` asked now.
    fn now(style: Style) -> Stamp {
        match style {
            Style::Preview => Stamp {
                soft: Some(SOFT_GEN.load(Ordering::Acquire)),
                preview: Some(PREVIEW_GENERATION.load(Ordering::Acquire)),
                review: None,
            },
            Style::ReviewList => Stamp {
                soft: None,
                preview: None,
                review: Some(REVIEW_GENERATION.load(Ordering::Acquire)),
            },
            _ => Stamp::default(),
        }
    }

    /// Out of date now.
    fn stale(self) -> bool {
        self.soft
            .is_some_and(|g| offer_pill::is_stale(g, SOFT_GEN.load(Ordering::Acquire)))
            || self
                .preview
                .is_some_and(|g| offer_pill::is_stale(g, PREVIEW_GENERATION.load(Ordering::Acquire)))
            || self
                .review
                .is_some_and(|g| offer_pill::is_stale(g, REVIEW_GENERATION.load(Ordering::Acquire)))
    }
}
/// Whether the pill shows a tag (TH / EN / CAPS), for its colour.
static STYLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The DPI of the monitor the pill is on, for painting.
static DPI: AtomicU32 = AtomicU32::new(96);
/// Whether the text is wrapped onto several lines (it did not fit one).
static WRAPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether the overlay is currently showing the field-review fallback list.
static REVIEW_LIST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Which look offers wear (an [`OfferStyle`], by its position in `ALL`).
static OFFER_STYLE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Choose the look offers wear.
pub fn set_offer_style(style: OfferStyle) {
    let at = OfferStyle::ALL
        .iter()
        .position(|s| *s == style)
        .unwrap_or(0);
    OFFER_STYLE.store(at as u8, Ordering::Relaxed);
}

/// The look offers wear.
pub fn offer_style() -> OfferStyle {
    OfferStyle::ALL[OFFER_STYLE.load(Ordering::Relaxed) as usize % OfferStyle::ALL.len()]
}

/// Top-left of an offer pill `pill` (w, h) whose word starts at `word_left`,
/// with the line's top at `caret_top`: see [`offer_pill::offer_origin`].
#[allow(dead_code)] // the layout in `offer_layout` uses the line's real bottom
pub fn offer_origin(word_left: i32, caret_top: i32, pill: (i32, i32), work: RECT) -> (i32, i32) {
    offer_pill::offer_origin(word_left, caret_top, pill, area(work))
}

fn area(rc: RECT) -> Area {
    Area {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    }
}

/// How the pill looks and how long it stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    /// A message: `180..=340` wide, held per Spec 6.4.
    Pill,
    /// A short tag (`ไทย` / `EN`) at the caret: the small capsule (`13 px`),
    /// `600 ms` while typing continues / `1200 ms` on pause, never dropped.
    Badge,
    /// A short notice that a state changed what the keys do (`CAPS`, `NUM`).
    Notice,
    /// The preview of the word being typed: normal capsule without key cap.
    Preview,
    /// Something Tab takes: neutral capsule with ink edge and `Tab` key cap.
    Offer,
    /// An offer only the Accept hotkey takes: ink edge without `Tab` cap.
    OfferHotkey,
    /// Moment 02 first-fix tip (`Undo` / `ย้อนคำ` + `[Shift+Backspace]`).
    UndoTip,
    /// Moment 08 password / guarded-field status with leading lock icon.
    GuardedBadge,
    /// Multi-line review fallback (`typed → fixed`, up to 8 + `+N`) at the
    /// caret when the app does not share word rectangles. Never logged in
    /// notice history.
    ReviewList,
}

/// Widest the corner message pill gets before wrapping (Spec 6.4: 180..=340 px).
const MAX_W: i32 = 340;
/// Side and top/bottom padding of a corner message pill (Spec 6.4: 9 / 14).
const PAD_X: i32 = 14;
const PAD_Y: i32 = 9;
/// Most lines a wrapped pill shows; the rest is cut with an ellipsis.
const MAX_LINES: i32 = 4;
/// Corner diameter for surface radius `8 px` (`round_corners` takes diameter).
const WRAP_CORNER: i32 = righttype::theme::radii::SURFACE * 2;
const BADGE_MIN_W: i32 = 44;
const BADGE_MS: u32 = righttype::offer_pill::TAG_PAUSE_MS;
const UNDO_TIP_MS: u32 = 2400;
const GUARDED_MS: u32 = 1800;
/// How long an offer for Tab is shown, and can be taken.
pub const OFFER_MS: u32 = 2000;
/// How long the field-review list stays visible without another move.
const REVIEW_MS: u32 = 6000;

/// Where the pill appears.
#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    /// Bottom-right corner of the work area of the monitor holding the
    /// foreground window.
    Corner,
    /// Just below `rect` (screen pixels; e.g. the text cursor), or just above
    /// it when there is no room below; kept inside that monitor's work area.
    Near(RECT),
    /// For an offer: the rectangle of the word it is about. The pill's left
    /// edge is at `rect.left`, above the line, below it when there is no room,
    /// and always inside the work area.
    #[allow(dead_code)] // first used by held offers
    WordStart(RECT),
    /// Near the text cursor, looked up when the pill is shown (always after
    /// the caller returns — the lookup can be slow). No cursor: a message
    /// goes to the corner, a badge is not shown.
    Caret,
}

/// `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` — float above everything,
/// stay off the taskbar, and (crucially) never take focus from what's being typed.
const EX_FLAGS: u32 = 0x0000_0008 | 0x0000_0080 | 0x0800_0000 | 0x0008_0000;

struct Toast {
    _window: nwg::Window,
    _raw: Option<nwg::RawEventHandler>,
}

thread_local! {
    static TOAST: RefCell<Option<Toast>> = const { RefCell::new(None) };
    static TEXT: RefCell<String> = const { RefCell::new(String::new()) };
    static CAP_TEXT: RefCell<String> = const { RefCell::new(String::new()) };
    static RICH: RefCell<Option<Rich>> = const { RefCell::new(None) };
    static SURFACE: RefCell<Option<Surface>> = const { RefCell::new(None) };
    static ANIM: std::cell::Cell<Option<Anim>> = const { std::cell::Cell::new(None) };
    static OFFER: std::cell::Cell<Option<OfferLayout>> = const { std::cell::Cell::new(None) };
}

/// Where the text, optional lock glyph, and key cap of a capsule sit in the bitmap.
#[derive(Clone, Copy)]
struct OfferLayout {
    geometry: Geometry,
    palette: Palette,
    text_rc: RECT,
    icon_rc: RECT,
    cap_rc: RECT,
    /// The text's type size.
    font: i32,
}

/// The pill's animation, on the UI thread.
#[derive(Clone, Copy)]
struct Anim {
    phase: motion::Phase,
    since: std::time::Instant,
    hold_ms: u32,
    /// Resting top-left, screen pixels.
    x: i32,
    y: i32,
    dpi: u32,
    /// Slides in from the right (a corner pill) rather than rising.
    slide: bool,
    /// Which capsule this is (a message is none), for the order they replace
    /// one another in.
    kind: Option<PillKind>,
    /// Windows has animation turned off: instant show/hide.
    calm: bool,
    enter_ms: u32,
    exit_ms: u32,
    /// Vertical offset direction during Enter (`-1` under, `+1` above, `0` beside/corner).
    enter_dir: i32,
    /// Typing generation when this capsule appeared (for LanguageTag 600 vs 1200 ms).
    shown_soft_gen: u64,
    /// Screen rectangle of the capsule itself for cursor-approach fast exit.
    pill_screen_rc: Option<offer_pill::Rect>,
    /// Initial caret rect when shown so we only exit when the caret moves toward it.
    anchor_caret: Option<RECT>,
}

/// Record the calling thread as the one that owns the overlay window. Call once
/// from the UI thread at startup: [`show`] creates the window lazily only on
/// this thread, and posts to it from any other.
pub fn register_ui_thread() {
    UI_THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
}

/// Create the toast window lazily on the UI thread. Returns true when the
/// window exists. Deliberately NOT called at startup: creating a layered,
/// region-shaped window while an exclusive-fullscreen game owns the display
/// can raise a fatal DWM user callback — so under fullscreen we simply run
/// toast-less for the session instead of crashing.
fn ensure_created() -> bool {
    if TOAST_HWND.load(Ordering::Acquire) != 0 {
        return true;
    }
    let mut window = nwg::Window::default();
    if nwg::Window::builder()
        .flags(nwg::WindowFlags::POPUP)
        .ex_flags(EX_FLAGS)
        .size((px(W), px(H)))
        .position((-4000, -4000))
        .title("")
        .build(&mut window)
        .is_err()
    {
        return false;
    }

    if let Some(h) = window.handle.hwnd() {
        TOAST_HWND.store(h as isize, Ordering::Release);
        UI_THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
        unsafe {
            // Not in screen sharing, recordings or screenshots (Windows 10
            // 2004 and later): a Suggest hint or preview is typed content,
            // and the tags are noise on someone else's screen. The typist
            // still sees them.
            // (Debug builds: RIGHTTYPE_CAPTURE_OVERLAY lets documentation
            // screenshots include it.)
            let capture =
                cfg!(debug_assertions) && std::env::var_os("RIGHTTYPE_CAPTURE_OVERLAY").is_some();
            if !capture {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(
                    HWND(h as _),
                    windows::Win32::UI::WindowsAndMessaging::WDA_EXCLUDEFROMCAPTURE,
                );
            }
        }
    }

    // We custom-paint the window (dark pill + white text) and hide on the timer.
    let raw = nwg::bind_raw_event_handler(&window.handle, 0x5254_0002, move |hwnd, msg, w, _l| {
        let hwnd = HWND(hwnd as _);
        match msg {
            WM_ERASEBKGND => Some(1), // painted fully in WM_PAINT; skip default erase
            WM_PAINT => {
                unsafe { paint(hwnd) };
                Some(0)
            }
            WM_TIMER if w == ANIM_TIMER_ID => {
                unsafe { tick(hwnd) };
                Some(0)
            }
            m if m == crate::ui::WM_APP_VSYNC => {
                vsync_pending().store(false, Ordering::Release);
                unsafe { tick(hwnd) };
                Some(0)
            }
            WM_LBUTTONUP => {
                // A click on a message opens the list of recent ones.
                if RICH.with(|r| r.borrow().is_some()) {
                    unsafe { dismiss_on_ui(hwnd) };
                    crate::settings::open_activity();
                }
                Some(0)
            }
            WM_HIDE_TOAST => {
                // wparam 1: only if it is the preview that is showing.
                // wparam 2: only if it is the review list that is showing.
                let ok = match w {
                    1 => showing_kind() == Some(PillKind::Preview),
                    2 => REVIEW_LIST.load(Ordering::Relaxed),
                    _ => true,
                };
                if ok {
                    unsafe { dismiss_on_ui(hwnd) };
                }
                Some(0)
            }
            WM_SHOW_TOAST => {
                if let Some((mut text, mut cap, anchor, style, stamp)) =
                    PENDING.lock().unwrap().take()
                {
                    if stamp.stale() {
                        crate::hook::e2e_trace(format!("overlay request dropped stale: {style:?}"));
                    } else {
                        unsafe { show_on_ui(hwnd, &text, cap.as_deref(), anchor, style) };
                    }
                    text.zeroize();
                    if let Some(mut c) = cap.take() {
                        c.zeroize();
                    }
                }
                Some(0)
            }
            _ => None,
        }
    })
    .ok();

    let hwnd_isz = window.handle.hwnd().map(|h| h as isize).unwrap_or(0);
    TOAST.with(|t| {
        *t.borrow_mut() = Some(Toast {
            _window: window,
            _raw: raw,
        });
    });
    TOAST_HWND.store(hwnd_isz, Ordering::Release);
    UI_THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    true
}

/// Flash `text` briefly in the bottom-right corner of the monitor in use.
/// Calls from workers are posted back to the UI thread that owns the window.
pub fn show(text: &str) {
    show_at(text, Anchor::Corner);
}

/// Flash `text` briefly at `anchor`.
pub fn show_at(text: &str, anchor: Anchor) {
    show_styled(text, anchor, Style::Pill, false);
}

/// Show an offer Tab takes at `anchor`, for [`OFFER_MS`].
pub fn offer_at(text: &str, anchor: Anchor) {
    show_styled(text, anchor, Style::Offer, false);
}

/// Show an offer that only the Accept hotkey takes (no `Tab` key cap).
pub fn offer_hotkey_at(text: &str, anchor: Anchor) {
    show_styled(text, anchor, Style::OfferHotkey, false);
}

/// Flash a short tag (`TH` / `EN`) by `caret` (the small capsule). Always
/// shown after the caller returns — the keyboard hook calls this, and must
/// not wait for the window to move and repaint.
#[cfg(debug_assertions)]
pub fn badge_at(text: &str, caret: RECT) {
    show_styled(text, Anchor::Near(caret), Style::Badge, true);
}

/// Say at the text cursor that a state changed what the keys do (`CAPS`,
/// `NUM`): shown at every feedback level and never held back for a pause in
/// typing; found on a worker like [`badge_at_caret`].
pub fn notice_at_caret(text: &str) {
    show_styled(text, Anchor::Caret, Style::Notice, true);
}

/// Flash a short tag at the text cursor, wherever it turns out to be: found
/// on a worker, shown without 150 ms quiet-drop, and not at all where there
/// is no cursor.
pub fn badge_at_caret(text: &str) {
    show_styled_with_cap(text, None, Anchor::Caret, Style::Badge, true);
}

/// Moment 02 first-fix tip (`label` + concentric `[keys]` cap) at the cursor.
pub fn undo_tip_at_caret(label: &str, keys: &str) {
    show_styled_with_cap(label, Some(keys), Anchor::Caret, Style::UndoTip, true);
}

/// Moment 08 guarded-field status with leading lock glyph at `anchor`.
pub fn guarded_badge_at(text: &str, anchor: RECT) {
    show_styled_with_cap(text, None, Anchor::Near(anchor), Style::GuardedBadge, true);
}

/// Moment 08 guarded-field status with leading lock glyph at the text cursor.
pub fn guarded_notice_at_caret(text: &str) {
    if let Some(field) = crate::focus::password_box() {
        let at = RECT {
            left: field.right - 4,
            top: field.top,
            right: field.right - 2,
            bottom: field.bottom,
        };
        guarded_badge_at(text, at);
    } else {
        show_styled_with_cap(text, None, Anchor::Caret, Style::GuardedBadge, true);
    }
}

/// Show the preview of the word being typed at the text cursor (the normal
/// capsule; found on a worker and shown after a pause in typing).
pub fn preview_at_caret(text: &str) {
    show_styled_with_cap(text, None, Anchor::Caret, Style::Preview, true);
}

/// Show the "Fix this field" review list (`typed → fixed`, at most 8 + `+N`)
/// at the caret when the app does not share word rectangles. Never logged in
/// notice history; wiped on hide.
pub fn show_review_list(lines: &[String], marked: Option<usize>) {
    if lines.is_empty() {
        dismiss_review();
        return;
    }
    let marked_line = marked.map(|m| m.min(lines.len() - 1));
    let mut text = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            text.push('\n');
        }
        if let Some(m) = marked_line {
            text.push_str(if i == m { "▸ " } else { "  " });
        }
        text.push_str(line);
    }
    REVIEW_GENERATION.fetch_add(1, Ordering::AcqRel);
    show_styled(&text, Anchor::Caret, Style::ReviewList, true);
    text.zeroize();
}

fn still_wanted(generation: u64) -> bool {
    GENERATION.load(Ordering::Acquire) == generation
}

fn show_styled(text: &str, anchor: Anchor, style: Style, defer: bool) {
    show_styled_with_cap(text, None, anchor, style, defer);
}

fn show_styled_with_cap(
    text: &str,
    cap: Option<&str>,
    anchor: Anchor,
    style: Style,
    defer: bool,
) {
    let defer = defer || matches!(anchor, Anchor::Caret);
    if TOAST_HWND.load(Ordering::Acquire) == 0 {
        if unsafe { GetCurrentThreadId() } != UI_THREAD_ID.load(Ordering::Acquire) {
            return; // worker thread + no window yet (e.g. fullscreen) — skip
        }
        if !ensure_created() {
            return;
        }
    }
    let raw = TOAST_HWND.load(Ordering::Acquire);
    SHOW_SEQ.fetch_add(1, Ordering::AcqRel);
    if matches!(anchor, Anchor::Caret) {
        // The cursor is looked up on a worker (UI Automation can take a
        // while, and this may be the keyboard hook), then shown.
        let owned = zeroize::Zeroizing::new(text.to_string());
        let owned_cap = cap.map(|c| zeroize::Zeroizing::new(c.to_string()));
        let generation = GENERATION.load(Ordering::Acquire);
        let preview_generation = PREVIEW_GENERATION.load(Ordering::Acquire);
        let review_generation = REVIEW_GENERATION.load(Ordering::Acquire);
        let stamp = Stamp::now(style);
        let soft = match style {
            Style::Badge => Some(OverlayKind::LanguageTag),
            Style::Notice => Some(OverlayKind::Notice),
            Style::Preview => Some(OverlayKind::Preview),
            _ => None,
        };
        crate::caret::ask(crate::caret::Ask {
            generation,
            current: Box::new(move |g| {
                still_wanted(g)
                    && (style != Style::Preview
                        || PREVIEW_GENERATION.load(Ordering::Acquire) == preview_generation)
                    && (style != Style::ReviewList
                        || REVIEW_GENERATION.load(Ordering::Acquire) == review_generation)
            }),
            soft,
            key_ms: crate::caret::last_key_ms(),
            show: Box::new(move |at| {
                let anchor = match at {
                    Some(rc) => Anchor::Near(rc),
                    // Nothing that belongs at the cursor goes to a corner.
                    None if soft.is_some()
                        || matches!(style, Style::UndoTip | Style::GuardedBadge) =>
                    {
                        return
                    }
                    None => Anchor::Corner,
                };
                dispatch(
                    raw,
                    &owned,
                    owned_cap.as_deref().map(|s| s.as_str()),
                    anchor,
                    style,
                    true,
                    stamp,
                );
            }),
        });
        return;
    }
    // A request with an anchor already in hand is not a soft one: shown even
    // if a key came since.
    dispatch(raw, text, cap, anchor, style, defer, Stamp::default());
}

/// Show now when on the UI thread (and not told to wait), else post the
/// request to it.
fn dispatch(
    raw: isize,
    text: &str,
    cap: Option<&str>,
    anchor: Anchor,
    style: Style,
    defer: bool,
    stamp: Stamp,
) {
    let hwnd = HWND(raw as *mut c_void);
    if !defer && unsafe { GetCurrentThreadId() } == UI_THREAD_ID.load(Ordering::Acquire) {
        unsafe { show_on_ui(hwnd, text, cap, anchor, style) };
    } else {
        let mut guard = PENDING.lock().unwrap();
        if let Some((_, _, _, old_style, old_stamp)) = guard.as_ref() {
            if !old_stamp.stale() {
                if let (Some(old_k), Some(new_k)) = (pill_kind(*old_style), pill_kind(style)) {
                    if old_k != new_k
                        && righttype::offer_pill::overlay_priority(&[old_k, new_k]) == Some(0)
                    {
                        return;
                    }
                }
            }
        }
        let pending = (text.to_string(), cap.map(str::to_string), anchor, style, stamp);
        if let Some((mut old, mut old_cap, _, _, _)) = guard.replace(pending) {
            old.zeroize();
            if let Some(mut c) = old_cap.take() {
                c.zeroize();
            }
        }
        drop(guard);
        unsafe {
            let _ = PostMessageW(hwnd, WM_SHOW_TOAST, WPARAM(0), LPARAM(0));
        }
    }
}

/// Have a screen reader say `text` without showing anything (a word fixed
/// with no message on screen). UI thread, or after the window exists.
pub fn announce(text: &str) {
    if TOAST_HWND.load(Ordering::Acquire) == 0
        && (unsafe { GetCurrentThreadId() } != UI_THREAD_ID.load(Ordering::Acquire)
            || !ensure_created())
    {
        return;
    }
    crate::announce::say(TOAST_HWND.load(Ordering::Acquire), text);
}

/// Hide the toast now and wipe its text — used when what it shows may be
/// sensitive (a Suggest hint made just before a seed phrase was recognised).
pub fn dismiss() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    SOFT_GEN.fetch_add(1, Ordering::AcqRel);
    if let Some((mut text, mut cap, _, _, _)) = PENDING.lock().unwrap().take() {
        text.zeroize();
        if let Some(mut c) = cap.take() {
            c.zeroize();
        }
    }
    let raw = TOAST_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut c_void);
    unsafe {
        if GetCurrentThreadId() == UI_THREAD_ID.load(Ordering::Acquire) {
            dismiss_on_ui(hwnd);
        } else {
            let _ = PostMessageW(hwnd, WM_HIDE_TOAST, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe fn dismiss_on_ui(hwnd: HWND) {
    hide(hwnd);
}

/// Take the preview down — and only the preview: an offer or a tag that
/// came since stays. Also cancels a preview still waiting for its cursor.
pub fn dismiss_preview() {
    PREVIEW_GENERATION.fetch_add(1, Ordering::AcqRel);
    let raw = TOAST_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut c_void);
    unsafe {
        if GetCurrentThreadId() == UI_THREAD_ID.load(Ordering::Acquire) {
            if showing_kind() == Some(PillKind::Preview) {
                hide(hwnd);
            }
        } else {
            let _ = PostMessageW(hwnd, WM_HIDE_TOAST, WPARAM(1), LPARAM(0));
        }
    }
}

/// Take the review list down — and only the review list. Also cancels a
/// review list still waiting for its cursor.
pub fn dismiss_review() {
    REVIEW_GENERATION.fetch_add(1, Ordering::AcqRel);
    let raw = TOAST_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut c_void);
    unsafe {
        if GetCurrentThreadId() == UI_THREAD_ID.load(Ordering::Acquire) {
            if REVIEW_LIST.load(Ordering::Relaxed) {
                hide(hwnd);
            }
        } else {
            let _ = PostMessageW(hwnd, WM_HIDE_TOAST, WPARAM(2), LPARAM(0));
        }
    }
}

/// The capsule on screen now (and not on its way out), if it is one.
fn showing_kind() -> Option<PillKind> {
    ANIM.with(|c| c.get())
        .filter(|a| a.phase != motion::Phase::Exit)
        .and_then(|a| a.kind)
}

/// The capsule a style is, for the order they replace one another in.
fn pill_kind(style: Style) -> Option<PillKind> {
    match style {
        Style::Pill | Style::ReviewList => None,
        Style::Badge => Some(PillKind::LanguageTag),
        Style::Notice | Style::GuardedBadge => Some(PillKind::Notice),
        Style::Preview => Some(PillKind::Preview),
        // Which offer it is does not matter here: all of them outrank a
        // tag and a preview, and the newest of two offers wins.
        Style::Offer | Style::OfferHotkey | Style::UndoTip => {
            Some(PillKind::Offer(OfferKind::WrongLayout))
        }
    }
}

/// Whether Windows plays client-area animation (off under "Show animations"
/// switched off, or in remote sessions).
pub fn client_animation_on() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut on: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_err() || on != 0
}

/// Whether the mouse pointer is over the pill.
unsafe fn pointer_on(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
    let (mut p, mut r) = (POINT::default(), RECT::default());
    GetCursorPos(&mut p).is_ok()
        && GetWindowRect(hwnd, &mut r).is_ok()
        && p.x >= r.left
        && p.x < r.right
        && p.y >= r.top
        && p.y < r.bottom
}

/// One animation frame.
unsafe fn tick(hwnd: HWND) {
    let Some(mut a) = ANIM.with(|c| c.get()) else {
        let _ = KillTimer(hwnd, ANIM_TIMER_ID);
        return;
    };
    let elapsed = a.since.elapsed().as_millis().min(u32::MAX as u128) as u32;
    // Pointer hover keeps corner messages legible; cursor capsules step aside.
    if a.kind.is_none() && a.phase != motion::Phase::Enter && pointer_on(hwnd) {
        if a.phase == motion::Phase::Exit {
            present(hwnd, a.x, a.y, 255);
        }
        a.phase = motion::Phase::Hold;
        a.since = std::time::Instant::now();
        ANIM.with(|c| c.set(Some(a)));
        return;
    }
    if a.phase == motion::Phase::Hold {
        // Language tag switches from 1200 ms pause timeout to 600 ms once typing continues.
        if a.kind == Some(PillKind::LanguageTag)
            && SOFT_GEN.load(Ordering::Acquire) > a.shown_soft_gen
            && a.hold_ms > offer_pill::TAG_TYPING_MS
        {
            a.hold_ms = offer_pill::TAG_TYPING_MS;
            ANIM.with(|c| c.set(Some(a)));
        }
        // If the text cursor moves onto or within 8 px of a cursor capsule, leave in 83 ms.
        if let (Some(pill_rc), Some(init_c)) = (a.pill_screen_rc, a.anchor_caret) {
            if a.kind.is_some() {
                if let Some(c) = crate::caret::caret_rect() {
                    if c != init_c
                        && offer_pill::cursor_approaches_from(pill_rc, area(init_c), area(c), a.dpi)
                    {
                        a.phase = motion::Phase::Exit;
                        a.since = std::time::Instant::now();
                        a.exit_ms = motion::DUR_INSTANT_MS;
                        ANIM.with(|c| c.set(Some(a)));
                        set_anim_pacing(hwnd, motion::Phase::Exit, true);
                        return;
                    }
                }
            }
        }
        if elapsed >= a.hold_ms {
            a.phase = motion::Phase::Exit;
            a.since = std::time::Instant::now();
            ANIM.with(|c| c.set(Some(a)));
            set_anim_pacing(hwnd, motion::Phase::Exit, false);
        }
        return;
    }
    let f = motion::frame_with_durations(a.phase, elapsed, a.enter_ms, a.exit_ms, a.calm);
    let drop = a.enter_dir * (f.drop_px * a.dpi as f32 / 96.0).round() as i32;
    let slide = if a.slide {
        (f.slide_px * a.dpi as f32 / 96.0).round() as i32
    } else {
        0
    };
    present(hwnd, a.x + slide, a.y + drop, f.alpha);
    if f.done {
        match a.phase {
            motion::Phase::Enter => {
                a.phase = motion::Phase::Hold;
                a.since = std::time::Instant::now();
                ANIM.with(|c| c.set(Some(a)));
                let fast = a.kind.is_some();
                set_anim_pacing(hwnd, motion::Phase::Hold, fast);
            }
            _ => hide(hwnd),
        }
    }
}

unsafe fn show_on_ui(
    hwnd: HWND,
    text: &str,
    cap: Option<&str>,
    anchor: Anchor,
    style: Style,
) {
    // The cursor of a `Caret` anchor is found on a worker before this runs
    // (see `show_styled`); one that gets here unresolved goes to the corner.
    let anchor = match anchor {
        Anchor::Caret => Anchor::Corner,
        other => other,
    };
    // One capsule at a time, in the order of the spec: a tag or a preview
    // never takes the place of an offer, nor a preview of a tag.
    let kind = pill_kind(style);
    if let (Some(new), Some(shown)) = (kind, showing_kind()) {
        if new != shown && righttype::offer_pill::overlay_priority(&[shown, new]) == Some(0) {
            return;
        }
    }
    // An offer draws its own `Tab` key cap: drop the words "· Tab" a hint
    // may still carry at its end.
    let announce_raw = text;
    let text = if style == Style::Offer {
        offer_label(text)
    } else {
        text
    };
    TEXT.with(|t| {
        let mut t = t.borrow_mut();
        t.zeroize();
        *t = text.to_string();
    });
    CAP_TEXT.with(|c| {
        let mut c = c.borrow_mut();
        c.zeroize();
        *c = cap.unwrap_or(CAP_LABEL).to_string();
    });
    let monitor = match anchor {
        Anchor::Corner | Anchor::Caret => {
            MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY)
        }
        Anchor::Near(rc) | Anchor::WordStart(rc) => MonitorFromPoint(
            POINT {
                x: rc.left,
                y: rc.bottom,
            },
            MONITOR_DEFAULTTONEAREST,
        ),
    };
    let dpi = crate::ui::monitor_dpi(monitor);
    DPI.store(dpi, Ordering::Relaxed);
    let min_w = px_at(
        match style {
            Style::Badge | Style::Notice => BADGE_MIN_W,
            Style::Pill => RICH_MIN_W,
            _ => W,
        },
        dpi,
    );
    let wa = crate::ui::work_area(monitor);
    let max_w = px_at(MAX_W, dpi).min((wa.right - wa.left - 2 * px_at(MARGIN, dpi)).max(min_w));
    let one_line =
        crate::ui::text_width_at(text, FONT_SIZE, FONT_WEIGHT, dpi) + px_at(2 * PAD_X, dpi);
    let rich = (style == Style::Pill).then(|| {
        let n = notice::compose(text);
        notice::record(&n);
        n
    });
    let capsule = matches!(
        style,
        Style::Offer
            | Style::OfferHotkey
            | Style::UndoTip
            | Style::Badge
            | Style::Notice
            | Style::Preview
            | Style::GuardedBadge
    );
    let offer = capsule.then(|| offer_layout(text, cap, style, anchor, wa, dpi));
    OFFER.with(|o| o.set(offer.map(|(layout, _, _, _)| layout)));
    let (w, h, corner, wrapped) = if let Some((layout, _, _, _)) = &offer {
        RICH.with(|r| *r.borrow_mut() = None);
        (
            layout.geometry.w,
            layout.geometry.h,
            layout.geometry.h,
            false,
        )
    } else if let Some(n) = &rich {
        let (w, h, corner, layout) = rich_layout(n, min_w, max_w, dpi);
        RICH.with(|r| *r.borrow_mut() = Some(layout));
        (w, h, corner, false)
    } else if style == Style::ReviewList {
        RICH.with(|r| *r.borrow_mut() = None);
        let content_w = text
            .lines()
            .map(|l| crate::ui::text_width_at(l, DETAIL_SIZE, FONT_WEIGHT, dpi))
            .max()
            .unwrap_or(0);
        let w = (content_w + px_at(2 * PAD_X, dpi)).clamp(min_w, max_w);
        let inner = (w - px_at(2 * PAD_X, dpi)).max(1);
        let (_, line_h) = wrapped_height("Ag", inner, DETAIL_SIZE, FONT_WEIGHT, dpi);
        let count = (text.lines().count() as i32).clamp(1, 9);
        let h = (count * line_h + px_at(2 * PAD_Y, dpi)).max(px_at(H, dpi));
        (w, h, px_at(WRAP_CORNER, dpi).min(h), true)
    } else {
        RICH.with(|r| *r.borrow_mut() = None);
        if one_line <= max_w {
            let h = px_at(H, dpi);
            (one_line.max(min_w), h, h, false)
        } else {
            let inner = max_w - px_at(2 * PAD_X, dpi);
            let (text_h, line_h) = wrapped_height(text, inner, FONT_SIZE, FONT_WEIGHT, dpi);
            let text_h = text_h.min(line_h * MAX_LINES);
            let h = (text_h + px_at(2 * PAD_Y, dpi)).max(px_at(H, dpi));
            (max_w, h, px_at(WRAP_CORNER, dpi).min(h), true)
        }
    };
    WRAPPED.store(wrapped, Ordering::Relaxed);
    REVIEW_LIST.store(style == Style::ReviewList, Ordering::Relaxed);
    let ((x, y), pill_screen_rc, enter_dir) = match &offer {
        Some((_, at, pill_rc, dir)) => (*at, *pill_rc, *dir),
        None => (place(monitor, anchor, w, h, dpi), None, 0),
    };
    let anchor_caret = match anchor {
        Anchor::Near(rc) | Anchor::WordStart(rc) => Some(rc),
        _ => None,
    };
    // For the real-app capture: what was shown, where, and by which cursor.
    crate::hook::e2e_trace(format!(
        "overlay shown kind={style:?} window=({x},{y},{w},{h}) dpi={dpi} cursor={}",
        match anchor {
            Anchor::Near(rc) | Anchor::WordStart(rc) =>
                format!("({},{},{},{})", rc.left, rc.top, rc.right, rc.bottom),
            _ => "none".into(),
        }
    ));
    let hold = match style {
        Style::Pill => rich.as_ref().map_or(SHOW_MS_BASE, notice::hold_ms),
        Style::Badge | Style::Notice => BADGE_MS,
        Style::UndoTip => UNDO_TIP_MS,
        Style::GuardedBadge => GUARDED_MS,
        Style::Preview | Style::Offer | Style::OfferHotkey => OFFER_MS,
        Style::ReviewList => REVIEW_MS,
    };
    STYLE.store(false, Ordering::Relaxed);
    let enter_ms = if style == Style::Pill && matches!(anchor, Anchor::Corner) {
        motion::DUR_GENTLE_MS
    } else {
        motion::ENTER_MS
    };
    let showing = ANIM
        .with(|c| c.get())
        .is_some_and(|a| a.phase != motion::Phase::Exit);
    let anim = Anim {
        phase: if showing {
            motion::Phase::Hold
        } else {
            motion::Phase::Enter
        },
        since: std::time::Instant::now(),
        hold_ms: hold,
        x,
        y,
        dpi,
        slide: matches!(anchor, Anchor::Corner) && style == Style::Pill,
        kind,
        calm: !client_animation_on(),
        enter_ms,
        exit_ms: motion::EXIT_MS,
        enter_dir,
        shown_soft_gen: SOFT_GEN.load(Ordering::Acquire),
        pill_screen_rc,
        anchor_caret,
    };
    let first = motion::frame_with_durations(anim.phase, 0, anim.enter_ms, anim.exit_ms, anim.calm);
    let drop = anim.enter_dir * (first.drop_px * dpi as f32 / 96.0).round() as i32;
    let slide = if anim.slide {
        (first.slide_px * dpi as f32 / 96.0).round() as i32
    } else {
        0
    };
    let Some(surface) = build_surface(w, h, corner) else {
        return;
    };
    if !matches!(style, Style::Preview | Style::ReviewList | Style::Badge) {
        if style == Style::UndoTip {
            if let Some(c) = cap {
                let msg = format!("{announce_raw} ({c})");
                crate::announce::say(hwnd.0 as isize, &msg);
            } else {
                crate::announce::say(hwnd.0 as isize, announce_raw);
            }
        } else {
            crate::announce::say(hwnd.0 as isize, announce_raw);
        }
    }
    SURFACE.with(|s| {
        if let Some(old) = s.borrow_mut().take() {
            old.free();
        }
        *s.borrow_mut() = Some(surface);
    });
    present(hwnd, x + slide, y + drop, first.alpha);
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
    );
    ANIM.with(|c| c.set(Some(anim)));
    let fast_hold = anim.kind.is_some();
    set_anim_pacing(hwnd, anim.phase, fast_hold);
}

/// Where everything sits in a message pill (device pixels, relative to the
/// pill's top-left), and what to draw there.
struct Rich {
    kind: Kind,
    title: String,
    detail: Option<String>,
    icon: RECT,
    title_rc: RECT,
    detail_rc: RECT,
}

impl Rich {
    fn wipe(&mut self) {
        self.title.zeroize();
        if let Some(d) = self.detail.as_mut() {
            d.zeroize();
        }
    }
}

/// Lay out a corner message: 16 px icon glyph coloured by kind, Title 14/600,
/// optional Detail 13/400, radius `8 px`, width `180..=340`, padding `9 / 14`.
unsafe fn rich_layout(
    n: &notice::Notice,
    min_w: i32,
    max_w: i32,
    dpi: u32,
) -> (i32, i32, i32, Rich) {
    let pad_l = px_at(PAD_X, dpi);
    let pad_y = px_at(PAD_Y, dpi);
    let icon_d = px_at(16, dpi);
    let gap = px_at(10, dpi);
    let pad_r = px_at(PAD_X, dpi);
    let line_gap = px_at(2, dpi);
    let min_h = px_at(H, dpi);
    let text_max = (max_w - pad_l - icon_d - gap - pad_r).max(px_at(80, dpi));
    let title_w = crate::ui::text_width_at(&n.title, FONT_SIZE, FONT_WEIGHT, dpi);
    let detail_w = n
        .detail
        .as_deref()
        .map_or(0, |d| crate::ui::text_width_at(d, DETAIL_SIZE, 400, dpi));
    let text_w = title_w.max(detail_w).min(text_max);
    let w = (pad_l + icon_d + gap + text_w + pad_r).clamp(min_w, max_w);

    let (title_all, title_line) = wrapped_height(&n.title, text_w, FONT_SIZE, FONT_WEIGHT, dpi);
    let title_h = title_all.min(title_line * 2);
    let title_lines = ((title_h + title_line - 1) / title_line.max(1)).clamp(1, 2);
    let rem_lines = (3 - title_lines).max(1);
    let detail_h = n.detail.as_deref().map_or(0, |d| {
        let (all, line) = wrapped_height(d, text_w, DETAIL_SIZE, 400, dpi);
        all.min(line * rem_lines)
    });
    let single = detail_h == 0 && title_h <= title_line;
    let block = title_h + if detail_h > 0 { line_gap + detail_h } else { 0 };
    let h = (block + 2 * pad_y).max(min_h);
    let corner = px_at(WRAP_CORNER, dpi).min(h);
    let text_left = pad_l + icon_d + gap;
    let title_top = if single { (h - title_h) / 2 } else { pad_y };
    let icon_top = title_top + ((title_line - icon_d) / 2).max(0);
    let rect = |l: i32, t: i32, r: i32, b: i32| RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    let rich = Rich {
        kind: n.kind,
        title: n.title.clone(),
        detail: n.detail.clone(),
        icon: rect(pad_l, icon_top, pad_l + icon_d, icon_top + icon_d),
        title_rc: rect(
            text_left,
            title_top,
            text_left + text_w,
            title_top + title_h,
        ),
        detail_rc: rect(
            text_left,
            title_top + title_h + line_gap,
            text_left + text_w,
            title_top + title_h + line_gap + detail_h,
        ),
    };
    (w, h, corner, rich)
}

/// Height `text` takes wrapped to `inner` device pixels, and one line's height.
unsafe fn wrapped_height(text: &str, inner: i32, size: i32, weight: i32, dpi: u32) -> (i32, i32) {
    let font = crate::ui::make_font_at(size, weight, dpi);
    let hdc = GetDC(None);
    let all = crate::ui::measure(hdc, text, inner, font);
    let one = crate::ui::measure(hdc, "A", inner, font).max(1);
    ReleaseDC(None, hdc);
    let _ = DeleteObject(HGDIOBJ(font.0));
    (all, one)
}

/// Top-left of a `w`×`h` pill for `anchor`, inside `monitor`'s work area (so
/// it never sits under the taskbar, wherever that is).
fn place(monitor: HMONITOR, anchor: Anchor, w: i32, h: i32, dpi: u32) -> (i32, i32) {
    let wa = crate::ui::work_area(monitor);
    let margin = px_at(MARGIN, dpi);
    let (x, y) = match anchor {
        Anchor::Corner | Anchor::Caret => (wa.right - w - margin, wa.bottom - h - margin),
        Anchor::Near(rc) | Anchor::WordStart(rc) => {
            let gap = px_at(GAP, dpi);
            let below = rc.bottom + gap;
            let y = if below + h <= wa.bottom {
                below
            } else {
                rc.top - gap - h
            };
            (rc.left, y)
        }
    };
    (
        x.clamp(wa.left, (wa.right - w).max(wa.left)),
        y.clamp(wa.top, (wa.bottom - h).max(wa.top)),
    )
}

/// The widest an offer's text gets before it is cut with an ellipsis.
const OFFER_MAX_W: i32 = 480;
const OFFER_FONT: i32 = 14;
/// The language tag's type, in the small capsule (`13 px` Thai floor).
const TAG_FONT: i32 = 13;
const CAP_FONT: i32 = 12;
const CAP_LABEL: &str = "Tab";

/// `text` without a trailing "· Tab" (the key cap says it).
fn offer_label(text: &str) -> &str {
    let rest = text.trim_end().strip_suffix("Tab").map(str::trim_end);
    match rest.and_then(|r| r.strip_suffix('·')) {
        Some(label) => label.trim_end(),
        None => text,
    }
}

/// Lay out a capsule: optional lock glyph, `text`, and optional key cap.
/// Returns the bitmap layout, screen top-left of the bitmap, capsule screen
/// rectangle (for cursor approach), and enter-travel sign.
unsafe fn offer_layout(
    text: &str,
    cap: Option<&str>,
    style: Style,
    anchor: Anchor,
    wa: RECT,
    dpi: u32,
) -> (OfferLayout, (i32, i32), Option<offer_pill::Rect>, i32) {
    let (size, font, with_cap, with_lock) = match style {
        Style::Badge | Style::Notice => (CapsuleSize::Small, TAG_FONT, false, false),
        Style::GuardedBadge => (CapsuleSize::Normal, OFFER_FONT, false, true),
        Style::Preview | Style::OfferHotkey => (CapsuleSize::Normal, OFFER_FONT, false, false),
        Style::Offer | Style::UndoTip => (CapsuleSize::Normal, OFFER_FONT, true, false),
        Style::Pill | Style::ReviewList => (CapsuleSize::Normal, OFFER_FONT, false, false),
    };
    let cap_str = cap.unwrap_or(CAP_LABEL);
    let cap_w =
        with_cap.then(|| crate::ui::text_width_at(cap_str, CAP_FONT, FONT_WEIGHT, dpi) + px_at(14, dpi));
    let lock_glyph_ok = with_lock && d2d::icon_font_face().is_some();
    let (icon_w, icon_gap) = if lock_glyph_ok {
        (px_at(13, dpi), px_at(8, dpi))
    } else {
        (0, 0)
    };
    let probe = offer_pill::capsule_layout(icon_w + icon_gap, cap_w, size, dpi);
    let max_w = px_at(OFFER_MAX_W, dpi).min((wa.right - wa.left - 2 * px_at(MARGIN, dpi)).max(0));
    let text_max = (max_w - (probe.geometry.pill.right - probe.geometry.pill.left)).max(px_at(40, dpi));
    let text_w = crate::ui::text_width_at(text, font, FONT_WEIGHT, dpi).min(text_max);
    let capsule = offer_pill::capsule_layout(icon_w + icon_gap + text_w, cap_w, size, dpi);
    let geometry = capsule.geometry;
    let (pill_w, pill_h) = (
        geometry.pill.right - geometry.pill.left,
        geometry.pill.bottom - geometry.pill.top,
    );

    let actionable = matches!(style, Style::Offer | Style::OfferHotkey | Style::UndoTip);
    let offer_edge = righttype::theme::rgb_bytes(crate::ui::pal().offer_edge);
    let contrast = crate::ui::high_contrast().then(|| {
        use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_WINDOW, COLOR_WINDOWTEXT};
        let rgb = |c: u32| {
            (
                (c & 0xFF) as u8,
                ((c >> 8) & 0xFF) as u8,
                ((c >> 16) & 0xFF) as u8,
            )
        };
        Contrast {
            window: rgb(GetSysColor(COLOR_WINDOW)),
            text: rgb(GetSysColor(COLOR_WINDOWTEXT)),
        }
    });
    let palette = offer_pill::palette_for(offer_style(), actionable, offer_edge, contrast);

    let rc = |a: Area| RECT {
        left: a.left,
        top: a.top,
        right: a.right,
        bottom: a.bottom,
    };
    let icon_rc = if icon_w > 0 {
        RECT {
            left: capsule.text.left,
            top: capsule.text.top,
            right: capsule.text.left + icon_w,
            bottom: capsule.text.bottom,
        }
    } else {
        RECT::default()
    };
    let text_rc = RECT {
        left: capsule.text.left + icon_w + icon_gap,
        ..rc(capsule.text)
    };
    let layout = OfferLayout {
        geometry,
        palette,
        text_rc,
        icon_rc,
        cap_rc: rc(geometry.cap),
        font,
    };

    let work = area(wa);
    let (pill_screen, enter_dir) = match anchor {
        Anchor::WordStart(r) => {
            let field = crate::caret::field_rect(r).map(area);
            let p = offer_pill::place_pill_in(r.left, area(r), (pill_w, pill_h), work, dpi, field);
            (Some(p), offer_pill::enter_direction_sign(p, area(r)))
        }
        Anchor::Near(r) => {
            let field = crate::caret::field_rect(r).map(area);
            let word_x = if style == Style::GuardedBadge {
                (r.left - pill_w).max(work.left)
            } else {
                r.left
            };
            let p = offer_pill::place_pill_in(word_x, area(r), (pill_w, pill_h), work, dpi, field);
            (Some(p), offer_pill::enter_direction_sign(p, area(r)))
        }
        Anchor::Corner | Anchor::Caret => {
            let m = px_at(MARGIN, dpi);
            let left = (wa.right - pill_w - m).max(wa.left);
            let top = (wa.bottom - pill_h - m).max(wa.top);
            let p = Area {
                left,
                top,
                right: left + pill_w,
                bottom: top + pill_h,
            };
            (Some(p), 0)
        }
    };
    let at = match pill_screen {
        Some(p) => (p.left - geometry.pill.left, p.top - geometry.pill.top),
        None => (0, 0),
    };
    (layout, at, pill_screen, enter_dir)
}

/// Paint an offer into the bitmap at `bits`: GDI draws the glyphs white on
/// black, and [`offer_pill::compose`] turns that into the capsule's pixels.
unsafe fn render_offer(hdc: HDC, layout: &OfferLayout, bits: *mut u8) {
    let (w, h) = (layout.geometry.w, layout.geometry.h);
    let dpi = DPI.load(Ordering::Relaxed);
    let px = std::slice::from_raw_parts_mut(bits, (w * h * 4) as usize);
    px.fill(0);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00FF_FFFF));
    if layout.icon_rc.right > layout.icon_rc.left {
        if let Some(icon_font) = crate::ui::make_icon_font_at(13, dpi) {
            let old = SelectObject(hdc, HGDIOBJ(icon_font.0));
            let mut units: Vec<u16> = icons::PRIVACY.to_string().encode_utf16().collect();
            let mut rc = layout.icon_rc;
            DrawTextW(
                hdc,
                &mut units,
                &mut rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(hdc, old);
            let _ = DeleteObject(HGDIOBJ(icon_font.0));
        }
    }
    let draw = |text: &str, size: i32, mut rc: RECT, flags| {
        if text.is_empty() {
            return;
        }
        let font = crate::ui::make_font_at(size, FONT_WEIGHT, dpi);
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let mut units: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(hdc, &mut units, &mut rc, flags);
        units.zeroize();
        SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
    };
    TEXT.with(|t| {
        draw(
            &t.borrow(),
            layout.font,
            layout.text_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        )
    });
    if layout.cap_rc.right > layout.cap_rc.left {
        CAP_TEXT.with(|c| {
            draw(
                &c.borrow(),
                CAP_FONT,
                layout.cap_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        });
    }
    let _ = GdiFlush();
    let mut mask: Vec<u8> = px
        .chunks_exact(4)
        .map(|p| ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3) as u8)
        .collect();
    let mut composed = offer_pill::compose(layout.geometry, layout.palette, &mask);
    px.copy_from_slice(&composed);
    // The glyph coverage is the typed text as a picture: wipe it.
    mask.zeroize();
    composed.zeroize();
}

/// Draw the whole pill, `w`×`h`, opaque, into `hdc`.
unsafe fn render(hdc: HDC, w: i32, h: i32, _bits: *mut u8) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };

    let (fill, _edge, ink) = if crate::ui::high_contrast() {
        contrast_colours(STYLE.load(Ordering::Relaxed))
    } else if RICH.with(|r| r.borrow().is_some()) {
        // Spec Section 11: neutral #5C5B63 corner message with white text (COLORREF 0x00BBGGRR).
        (0x0063_5B5C, 0x008E_8D95, 0x00FF_FFFF)
    } else {
        let (fill, edge) = TEXT.with(|t| tag_colours(&t.borrow(), STYLE.load(Ordering::Relaxed)));
        (fill, edge, 0x00FF_FFFF)
    };
    let brush = CreateSolidBrush(COLORREF(fill));
    FillRect(hdc, &rc, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));

    // White text in the interface typeface (Spec 6.4: 16 px icon glyph coloured by kind, no disc).
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(ink));
    let font = crate::ui::make_font_at(FONT_SIZE, FONT_WEIGHT, DPI.load(Ordering::Relaxed));
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let drew_rich = RICH.with(|r| match r.borrow().as_ref() {
        Some(rich) => {
            draw_rich(hdc, rich, ink, crate::ui::high_contrast());
            true
        }
        None => false,
    });
    if !drew_rich && WRAPPED.load(Ordering::Relaxed) {
        let dpi = DPI.load(Ordering::Relaxed);
        rc.left += px_at(PAD_X, dpi);
        rc.right -= px_at(PAD_X, dpi);
        rc.top += px_at(PAD_Y, dpi);
        rc.bottom -= px_at(PAD_Y, dpi);
    }
    if !drew_rich {
        if REVIEW_LIST.load(Ordering::Relaxed) {
            let dpi = DPI.load(Ordering::Relaxed);
            TEXT.with(|t| draw_review_lines(hdc, &t.borrow(), rc, dpi));
        } else {
            TEXT.with(|t| draw_centered(hdc, &t.borrow(), &mut rc));
        }
    }
    SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
}

/// The pill as pixels, ready to hand to Windows: 32 bits per pixel, the
/// colour already multiplied by the alpha, which is 255 inside the pill and
/// falls off over the last pixel of each rounded corner. Windows blends it
/// onto the screen itself, so the corners are smooth instead of stepped, and
/// the fade is one more factor in that blend.
struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

impl Surface {
    unsafe fn free(self) {
        SelectObject(self.dc, self.old);
        let _ = DeleteObject(HGDIOBJ(self.bmp.0));
        let _ = DeleteDC(self.dc);
    }
}

/// How much of the pixel at (`x`, `y`) of a `w`×`h` rounded rectangle with
/// corner radius `r` is inside it, 0 to 1: the pixel's centre against the
/// corner arc, with a one-pixel ramp across the edge.
fn coverage(x: i32, y: i32, w: i32, h: i32, r: f32) -> f32 {
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let cx = if fx < r {
        r
    } else if fx > w as f32 - r {
        w as f32 - r
    } else {
        return 1.0;
    };
    let cy = if fy < r {
        r
    } else if fy > h as f32 - r {
        h as f32 - r
    } else {
        return 1.0;
    };
    let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
    (r - d + 0.5).clamp(0.0, 1.0)
}

/// Paint a disc filling `icon` (a square) into `px` (BGRA, `w`×`h`) in
/// `colour` (a COLORREF), blending the edge pixels by how much of each the
/// disc covers.
#[cfg(test)]
fn blend_disc(px: &mut [u8], w: i32, h: i32, icon: RECT, colour: u32) {
    let r = (icon.right - icon.left) as f32 / 2.0;
    let (cx, cy) = (icon.left as f32 + r, icon.top as f32 + r);
    let to = [
        ((colour >> 16) & 0xFF) as f32, // blue
        ((colour >> 8) & 0xFF) as f32,  // green
        (colour & 0xFF) as f32,         // red
    ];
    for y in (icon.top - 1).max(0)..(icon.bottom + 1).min(h) {
        for x in (icon.left - 1).max(0)..(icon.right + 1).min(w) {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let c = (r - d + 0.5).clamp(0.0, 1.0);
            if c > 0.0 {
                let i = ((y * w + x) * 4) as usize;
                for (k, target) in to.iter().enumerate() {
                    let from = px[i + k] as f32;
                    px[i + k] = (from + (target - from) * c).round() as u8;
                }
            }
        }
    }
}

fn inner_box_coverage(x: i32, y: i32, w: i32, h: i32, r: f32, bw: f32) -> f32 {
    let iw = (w as f32 - 2.0 * bw).max(0.0);
    let ih = (h as f32 - 2.0 * bw).max(0.0);
    if iw <= 0.0 || ih <= 0.0 {
        return 0.0;
    }
    let ir = (r - bw).max(0.0).min(iw * 0.5).min(ih * 0.5);
    let fx = (x as f32 + 0.5 - w as f32 * 0.5).abs();
    let fy = (y as f32 + 0.5 - h as f32 * 0.5).abs();
    let hx = iw * 0.5 - ir;
    let hy = ih * 0.5 - ir;
    let qx = fx - hx;
    let qy = fy - hy;
    let sdf = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - ir;
    (0.5 - sdf).clamp(0.0, 1.0)
}

/// Give every pixel of `px` (BGRA, `w`×`h`, drawn opaque) its alpha from
/// [`coverage`] scaled by `opacity` (0..=255), optionally painting an
/// anti-aliased inner border (`(r, g, b, width)`), and premultiply its colour.
fn round_corners_alpha_bordered(
    px: &mut [u8],
    w: i32,
    h: i32,
    corner: i32,
    opacity: u8,
    border: Option<(u8, u8, u8, i32)>,
) {
    let r = corner as f32 / 2.0;
    let op = opacity as u32;
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let cov = (coverage(x, y, w, h, r) * 255.0).round() as u32;
            if let Some((br, bg, bb, bw)) = border {
                if cov > 0 && bw > 0 {
                    let inner = inner_box_coverage(x, y, w, h, r, bw as f32);
                    let edge_t = 1.0 - inner;
                    if edge_t > 0.0 {
                        px[i] = (px[i] as f32 + (bb as f32 - px[i] as f32) * edge_t)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        px[i + 1] = (px[i + 1] as f32 + (bg as f32 - px[i + 1] as f32) * edge_t)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        px[i + 2] = (px[i + 2] as f32 + (br as f32 - px[i + 2] as f32) * edge_t)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                    }
                }
            }
            let a = (cov * op + 127) / 255;
            for c in &mut px[i..i + 3] {
                *c = (*c as u32 * a / 255) as u8;
            }
            px[i + 3] = a as u8;
        }
    }
}

#[cfg(test)]
fn round_corners_alpha(px: &mut [u8], w: i32, h: i32, corner: i32, opacity: u8) {
    round_corners_alpha_bordered(px, w, h, corner, opacity, None);
}

#[cfg(test)]
fn round_corners(px: &mut [u8], w: i32, h: i32, corner: i32) {
    round_corners_alpha(px, w, h, corner, 255);
}

#[inline]
fn cref_to_rgb(cref: u32) -> u32 {
    ((cref & 0xFF) << 16) | (cref & 0xFF00) | ((cref >> 16) & 0xFF)
}

/// Render crisp DirectWrite grayscale coverage directly onto `dc` (premultiplied 32bpp DIB)
/// and pass it into [`offer_pill::compose`] — zero GDI ClearType RGB stem fringing.
unsafe fn render_offer_d2d(dc: HDC, layout: &OfferLayout, bits: *mut u8) -> bool {
    let (w, h) = (layout.geometry.w, layout.geometry.h);
    if w <= 0 || h <= 0 {
        return false;
    }
    let dpi = DPI.load(Ordering::Relaxed);
    {
        let Some(mut canvas) = D2dCanvas::begin_premultiplied(dc, w, h, None, 0.0, 0.0, true) else {
            return false;
        };
        if layout.icon_rc.right > layout.icon_rc.left {
            if let Some(iface) = d2d::icon_font_face() {
                canvas.draw_text(
                    &icons::PRIVACY.to_string(),
                    layout.icon_rc.left as f32,
                    layout.icon_rc.top as f32,
                    (layout.icon_rc.right - layout.icon_rc.left) as f32,
                    (layout.icon_rc.bottom - layout.icon_rc.top) as f32,
                    px_at(13, dpi).max(1) as f32,
                    iface,
                    0xFFFFFF,
                    255,
                    Align::Center,
                    VAlign::Center,
                    false,
                    false,
                );
            }
        }
        TEXT.with(|t| {
            let s = t.borrow();
            if !s.is_empty() {
                canvas.draw_text(
                    &s,
                    layout.text_rc.left as f32,
                    layout.text_rc.top as f32,
                    (layout.text_rc.right - layout.text_rc.left) as f32,
                    (layout.text_rc.bottom - layout.text_rc.top) as f32,
                    px_at(layout.font, dpi).max(1) as f32,
                    FontFace::BodyBold,
                    0xFFFFFF,
                    255,
                    Align::Left,
                    VAlign::Center,
                    false,
                    true,
                );
            }
        });
        if layout.cap_rc.right > layout.cap_rc.left {
            CAP_TEXT.with(|c| {
                let s = c.borrow();
                if !s.is_empty() {
                    canvas.draw_text(
                        &s,
                        layout.cap_rc.left as f32,
                        layout.cap_rc.top as f32,
                        (layout.cap_rc.right - layout.cap_rc.left) as f32,
                        (layout.cap_rc.bottom - layout.cap_rc.top) as f32,
                        px_at(CAP_FONT, dpi).max(1) as f32,
                        FontFace::BodyBold,
                        0xFFFFFF,
                        255,
                        Align::Center,
                        VAlign::Center,
                        false,
                        false,
                    );
                }
            });
        }
        if !canvas.finish() {
            return false;
        }
    }
    let _ = GdiFlush();
    let n = (w * h) as usize;
    let src_u32 = std::slice::from_raw_parts(bits as *const u32, n);
    let mask: Vec<u8> = src_u32.iter().map(|&px| (px >> 24) as u8).collect();
    let mut composed = offer_pill::compose(layout.geometry, layout.palette, &mask);
    let dst = std::slice::from_raw_parts_mut(bits, composed.len());
    dst.copy_from_slice(&composed);
    composed.zeroize();
    true
}

/// Render non-offer pills, badges, corner notices, and review lists via premultiplied Direct2D +
/// DirectWrite Grayscale text for smooth rounded corners and crisp glyphs.
unsafe fn render_card_d2d(dc: HDC, w: i32, h: i32, corner: i32) -> bool {
    if w <= 0 || h <= 0 {
        return false;
    }
    let dpi = DPI.load(Ordering::Relaxed);
    let hc = crate::ui::high_contrast();
    let badge = STYLE.load(Ordering::Relaxed);
    let (fill_c, border_c, ink_c) = if hc {
        contrast_colours(badge)
    } else {
        let (f, b) = if RICH.with(|r| r.borrow().is_some()) {
            (0x0063_5B5C, 0x007B_7273)
        } else {
            TEXT.with(|t| tag_colours(&t.borrow(), badge))
        };
        (f, b, 0x00FF_FFFF)
    };
    let fill_rgb = cref_to_rgb(fill_c);
    let border_rgb = cref_to_rgb(border_c);
    let ink_rgb = cref_to_rgb(ink_c);
    let opacity = if !hc && RICH.with(|r| r.borrow().is_some()) {
        (255.0 * righttype::theme::capsule::TOAST_ALPHA).round() as u8
    } else {
        255
    };
    let stroke_w = if hc { px_at(2, dpi).max(2) as f32 } else { 1.0 };
    let radius = (corner as f32 / 2.0).min(w as f32 * 0.5).min(h as f32 * 0.5);

    let Some(mut canvas) = D2dCanvas::begin_premultiplied(dc, w, h, None, 0.0, 0.0, true) else {
        return false;
    };
    canvas.fill_and_stroke_round(
        0.0,
        0.0,
        w as f32,
        h as f32,
        radius,
        fill_rgb,
        opacity,
        border_rgb,
        opacity,
        stroke_w,
    );

    let drew_rich = RICH.with(|r| match r.borrow().as_ref() {
        Some(rich) => {
            let glyph_rgb = if hc {
                ink_rgb
            } else {
                cref_to_rgb(kind_glyph_colour(rich.kind))
            };
            if let Some(iface) = d2d::icon_font_face() {
                canvas.draw_text(
                    &kind_glyph(rich.kind).to_string(),
                    rich.icon.left as f32,
                    rich.icon.top as f32,
                    (rich.icon.right - rich.icon.left) as f32,
                    (rich.icon.bottom - rich.icon.top) as f32,
                    px_at(16, dpi).max(1) as f32,
                    iface,
                    glyph_rgb,
                    255,
                    Align::Center,
                    VAlign::Center,
                    false,
                    false,
                );
            }
            if !rich.title.is_empty() {
                canvas.draw_text(
                    &rich.title,
                    rich.title_rc.left as f32,
                    rich.title_rc.top as f32,
                    (rich.title_rc.right - rich.title_rc.left) as f32,
                    (rich.title_rc.bottom - rich.title_rc.top) as f32,
                    px_at(FONT_SIZE, dpi).max(1) as f32,
                    FontFace::BodyBold,
                    ink_rgb,
                    255,
                    Align::Left,
                    VAlign::Top,
                    true,
                    true,
                );
            }
            if let Some(detail) = rich.detail.as_deref() {
                if !detail.is_empty() {
                    let dim_rgb = if hc { ink_rgb } else { 0xE4E4E8 };
                    canvas.draw_text(
                        detail,
                        rich.detail_rc.left as f32,
                        rich.detail_rc.top as f32,
                        (rich.detail_rc.right - rich.detail_rc.left) as f32,
                        (rich.detail_rc.bottom - rich.detail_rc.top) as f32,
                        px_at(DETAIL_SIZE, dpi).max(1) as f32,
                        FontFace::Body,
                        dim_rgb,
                        255,
                        Align::Left,
                        VAlign::Top,
                        true,
                        true,
                    );
                }
            }
            true
        }
        None => false,
    });

    if !drew_rich {
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        if WRAPPED.load(Ordering::Relaxed) {
            rc.left += px_at(PAD_X, dpi);
            rc.right -= px_at(PAD_X, dpi);
            rc.top += px_at(PAD_Y, dpi);
            rc.bottom -= px_at(PAD_Y, dpi);
        }
        if REVIEW_LIST.load(Ordering::Relaxed) {
            let line_px = px_at(DETAIL_SIZE, dpi).max(1) as f32;
            let inner_w = (rc.right - rc.left).max(1) as f32;
            let (_, line_h_f) = d2d::measure_text("Ag", line_px, FontFace::BodyBold, inner_w, false);
            let line_h = line_h_f.ceil().max(1.0);
            TEXT.with(|t| {
                let txt = t.borrow();
                let mut y = rc.top as f32;
                for line in txt.lines() {
                    if y >= rc.bottom as f32 {
                        break;
                    }
                    if !line.is_empty() {
                        canvas.draw_text(
                            line,
                            rc.left as f32,
                            y,
                            inner_w,
                            (rc.bottom as f32 - y).min(line_h),
                            line_px,
                            FontFace::BodyBold,
                            ink_rgb,
                            255,
                            Align::Left,
                            VAlign::Top,
                            false,
                            true,
                        );
                    }
                    y += line_h;
                }
            });
        } else {
            let wrap = WRAPPED.load(Ordering::Relaxed);
            TEXT.with(|t| {
                let txt = t.borrow();
                if !txt.is_empty() {
                    canvas.draw_text(
                        &txt,
                        rc.left as f32,
                        rc.top as f32,
                        (rc.right - rc.left) as f32,
                        (rc.bottom - rc.top) as f32,
                        px_at(FONT_SIZE, dpi).max(1) as f32,
                        FontFace::BodyBold,
                        ink_rgb,
                        255,
                        Align::Center,
                        if wrap { VAlign::Top } else { VAlign::Center },
                        wrap,
                        wrap,
                    );
                }
            });
        }
    }

    canvas.finish()
}

/// Draw the pill into a new surface of `w`×`h` with corner diameter `corner`.
unsafe fn build_surface(w: i32, h: i32, corner: i32) -> Option<Surface> {
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(screen);
    ReleaseDC(None, screen);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let bmp = match CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
        Ok(bmp) if !bits.is_null() => bmp,
        _ => {
            let _ = DeleteDC(dc);
            return None;
        }
    };
    let old = SelectObject(dc, HGDIOBJ(bmp.0));
    if let Some(layout) = OFFER.with(|o| o.get()) {
        if !render_offer_d2d(dc, &layout, bits as *mut u8) {
            render_offer(dc, &layout, bits as *mut u8);
        }
    } else if !render_card_d2d(dc, w, h, corner) {
        render(dc, w, h, bits as *mut u8);
        let _ = GdiFlush();
        let hc = crate::ui::high_contrast();
        let opacity = if !hc && RICH.with(|r| r.borrow().is_some()) {
            (255.0 * righttype::theme::capsule::TOAST_ALPHA).round() as u8
        } else {
            255
        };
        let hc_border = hc.then(|| {
            let (_, edge, _) = contrast_colours(STYLE.load(Ordering::Relaxed));
            let bw = px_at(2, DPI.load(Ordering::Relaxed)).max(2);
            (
                (edge & 0xFF) as u8,
                ((edge >> 8) & 0xFF) as u8,
                ((edge >> 16) & 0xFF) as u8,
                bw,
            )
        });
        round_corners_alpha_bordered(
            std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize),
            w,
            h,
            corner,
            opacity,
            hc_border,
        );
    }
    Some(Surface { dc, bmp, old, w, h })
}

/// Put the surface on screen with its top-left at (`x`, `y`), `alpha` (0–255)
/// as its overall opacity.
unsafe fn present(hwnd: HWND, x: i32, y: i32, alpha: u8) {
    SURFACE.with(|s| {
        if let Some(s) = s.borrow().as_ref() {
            let at = POINT { x, y };
            let size = SIZE { cx: s.w, cy: s.h };
            let from = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&at),
                Some(&size),
                s.dc,
                Some(&from),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    });
}

/// Windows asks for a paint now and then; the pill is drawn by [`present`],
/// so there is nothing to do but say it was seen.
unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    BeginPaint(hwnd, &mut ps);
    let _ = EndPaint(hwnd, &ps);
}

/// The icon glyph colour (COLORREF `0x00BBGGRR`) for each corner-message kind
/// on `#5C5B63` neutral fill (Spec 6.4).
fn kind_glyph_colour(kind: Kind) -> u32 {
    match kind {
        Kind::Done | Kind::Info => crate::ui::colorref(crate::ui::pal().offer_edge).0,
        Kind::Undo => 0x00E8_E4E4,
        Kind::Attention => 0x005B_B9F0,
        Kind::Problem => 0x0099_A6FF,
    }
}

fn kind_glyph(kind: Kind) -> char {
    match kind {
        Kind::Done => icons::CHECK,
        Kind::Undo => icons::UNDO,
        Kind::Info => icons::INFO,
        Kind::Attention => icons::WARNING,
        Kind::Problem => icons::ERROR,
    }
}

/// Draw a corner message's 16 px icon glyph (coloured by kind), title, and detail.
unsafe fn draw_rich(hdc: HDC, rich: &Rich, ink: u32, high_contrast: bool) {
    let dpi = DPI.load(Ordering::Relaxed);
    let glyph_ink = if high_contrast {
        ink
    } else {
        kind_glyph_colour(rich.kind)
    };
    let i = rich.icon;
    if let Some(font) = crate::ui::make_icon_font_at(16, dpi) {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        SetTextColor(hdc, COLORREF(glyph_ink));
        let mut glyph: Vec<u16> = kind_glyph(rich.kind).to_string().encode_utf16().collect();
        let mut rc = i;
        DrawTextW(
            hdc,
            &mut glyph,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
    let flags = DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX;
    let draw = |text: &str, size: i32, weight: i32, colour: u32, mut rc: RECT| {
        if text.is_empty() {
            return;
        }
        let font = crate::ui::make_font_at(size, weight, dpi);
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        SetTextColor(hdc, COLORREF(colour));
        let mut units: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(hdc, &mut units, &mut rc, flags);
        units.zeroize();
        SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
    };
    if !rich.title.is_empty() {
        draw(&rich.title, FONT_SIZE, FONT_WEIGHT, ink, rich.title_rc);
    }
    if let Some(detail) = rich.detail.as_deref() {
        let dim = if high_contrast { ink } else { 0x00E8_E4E4 };
        draw(detail, DETAIL_SIZE, 400, dim, rich.detail_rc);
    }
}

/// Draw `text` centred in `rc`.
///
/// Nothing for empty text: DrawTextW reads the first character even when told
/// the text is 0 long, and an empty `Vec`'s pointer is a dangling 0x2. That
/// crashed RightType (0xC000041D) when a paint arrived after [`hide`] had
/// wiped the text, which Edge's timing made happen.
unsafe fn draw_centered(hdc: HDC, text: &str, rc: &mut RECT) {
    if text.is_empty() {
        return;
    }
    let mut units: Vec<u16> = text.encode_utf16().collect();
    let flags = if WRAPPED.load(Ordering::Relaxed) {
        DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX
    } else {
        DT_CENTER | DT_VCENTER | DT_SINGLELINE
    };
    DrawTextW(hdc, &mut units, rc, flags);
    units.zeroize();
}

/// Draw the multi-line field-review list left-aligned inside `rc`.
unsafe fn draw_review_lines(hdc: HDC, text: &str, rc: RECT, dpi: u32) {
    if text.is_empty() {
        return;
    }
    let font = crate::ui::make_font_at(DETAIL_SIZE, FONT_WEIGHT, dpi);
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let inner = (rc.right - rc.left).max(1);
    let line_h = crate::ui::measure(hdc, "Ag", inner, font).max(1);
    let mut y = rc.top;
    for line in text.lines() {
        if y >= rc.bottom {
            break;
        }
        if !line.is_empty() {
            let mut units: Vec<u16> = line.encode_utf16().collect();
            let mut line_rc = RECT {
                left: rc.left,
                top: y,
                right: rc.right,
                bottom: (y + line_h).min(rc.bottom),
            };
            DrawTextW(
                hdc,
                &mut units,
                &mut line_rc,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            units.zeroize();
        }
        y += line_h;
    }
    SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
}

/// Fill and border of the pill: a tag's own colour, or dark for messages.
fn tag_colours(text: &str, badge: bool) -> (u32, u32) {
    match (badge, text) {
        (true, "TH") | (true, "ไทย") => (0x005C_6F1F, 0x007A_8F33), // teal
        (true, "EN") | (true, "ENG") => (0x0097_572B, 0x00B3_7040), // blue
        (true, "CAPS") => (0x0000_5A8A, 0x0010_74AA),               // amber
        // A spelling fix: its own colour, so it is not mistaken for a
        // keyboard fix.
        (false, t) if t.starts_with("Spelling:") || t.starts_with("แก้คำสะกด:") => {
            (0x0078_3C6A, 0x0092_5487)
        } // purple
        _ => (0x002A_2A2A, 0x0045_4545),
    }
}

/// Fill, border and text of the pill under Windows' High Contrast: the
/// theme's own colours (selection colours for a tag), as COLORREFs.
fn contrast_colours(badge: bool) -> (u32, u32, u32) {
    use windows::Win32::Graphics::Gdi::{
        GetSysColor, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    };
    unsafe {
        let edge = GetSysColor(COLOR_WINDOWTEXT);
        if badge {
            (
                GetSysColor(COLOR_HIGHLIGHT),
                edge,
                GetSysColor(COLOR_HIGHLIGHTTEXT),
            )
        } else {
            (GetSysColor(COLOR_WINDOW), edge, edge)
        }
    }
}

unsafe fn hide(hwnd: HWND) {
    let _ = KillTimer(hwnd, ANIM_TIMER_ID);
    crate::ui::vsync_unsubscribe_external(hwnd);
    vsync_pending().store(false, Ordering::Release);
    ANIM.with(|c| c.set(None));
    let _ = ShowWindow(hwnd, SW_HIDE);
    SURFACE.with(|s| {
        if let Some(old) = s.borrow_mut().take() {
            old.free();
        }
    });
    // A suggestion preview is typed content: do not keep it past its display.
    TEXT.with(|t| t.borrow_mut().zeroize());
    CAP_TEXT.with(|c| c.borrow_mut().zeroize());
    OFFER.with(|o| o.set(None));
    REVIEW_LIST.store(false, Ordering::Relaxed);
    RICH.with(|r| {
        if let Some(rich) = r.borrow_mut().as_mut() {
            rich.wipe();
        }
        *r.borrow_mut() = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_smooth_and_the_middle_is_solid() {
        // A one-line pill: 120×34, radius 17.
        let (w, h, r) = (120, 34, 17.0);
        assert_eq!(coverage(0, 0, w, h, r), 0.0, "the corner pixel is outside");
        assert_eq!(coverage(60, 17, w, h, r), 1.0, "the middle is inside");
        assert_eq!(coverage(60, 0, w, h, r), 1.0, "the straight edge is whole");
        assert_eq!(coverage(17, 17, w, h, r), 1.0, "the arc's centre");
        // On the arc itself the pixel is part covered: neither 0 nor 1.
        let edge: Vec<f32> = (0..17).map(|i| coverage(i, 3, w, h, r)).collect();
        assert!(
            edge.iter().any(|&c| c > 0.05 && c < 0.95),
            "an anti-aliased ramp, not a step: {edge:?}"
        );
        // Both ends and both rows agree.
        assert_eq!(coverage(0, 0, w, h, r), coverage(w - 1, h - 1, w, h, r));
        assert_eq!(coverage(2, 5, w, h, r), coverage(w - 3, h - 6, w, h, r));
    }

    #[test]
    fn a_disc_is_smooth_at_its_edge_and_solid_inside() {
        let (w, h) = (30, 30);
        let mut px = vec![40u8; (w * h * 4) as usize];
        let icon = RECT {
            left: 3,
            top: 3,
            right: 27,
            bottom: 27,
        };
        // COLORREF 0x00BBGGRR: red 200, green 100, blue 50.
        blend_disc(&mut px, w, h, icon, 0x0032_64C8);
        let at = |x: i32, y: i32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        assert_eq!(at(15, 15), [50, 100, 200], "inside is the colour, as BGR");
        assert_eq!(at(0, 0), [40, 40, 40], "outside is untouched");
        let ramp = (3..15).map(|x| at(x, 6)).any(|p| p[2] > 40 && p[2] < 200);
        assert!(ramp, "a part-covered pixel on the arc");
    }

    #[test]
    fn rounding_premultiplies_and_leaves_the_inside_untouched() {
        let (w, h) = (40, 34);
        let mut px = vec![200u8; (w * h * 4) as usize];
        round_corners(&mut px, w, h, 34);
        let at = |x: i32, y: i32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(20, 17), [200, 200, 200, 255], "inside is opaque");
        assert_eq!(at(0, 0), [0, 0, 0, 0], "outside is clear");
        let edge = (0..17)
            .map(|x| at(x, 4))
            .find(|p| p[3] > 0 && p[3] < 255)
            .expect("a part-covered pixel on the arc");
        assert_eq!(edge[0] as u32, 200 * edge[3] as u32 / 255, "premultiplied");
    }
    use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};

    #[test]
    fn an_offer_drops_the_tab_words_its_key_cap_says() {
        assert_eq!(offer_label("!=  →  ≠   ·   Tab"), "!=  →  ≠");
        assert_eq!(offer_label("x² + 1"), "x² + 1");
        assert_eq!(offer_label("Tab"), "Tab");
        assert_eq!(offer_label("DataTab"), "DataTab");
        assert_eq!(offer_label("StartTab"), "StartTab");
        assert_eq!(offer_label("Alt+Tab"), "Alt+Tab");
        assert_eq!(offer_label("คำ  ·  Tab"), "คำ");
    }

    /// The pill can be painted after its text was wiped (`hide` clears it
    /// for privacy while a paint is still queued). Painting it then must not
    /// crash: in Edge it did, with an access violation in DrawTextW reading
    /// address 0x2 (0xC000041D).
    #[test]
    fn painting_after_the_text_was_wiped_does_not_crash() {
        unsafe {
            let hdc = CreateCompatibleDC(None);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 100,
                bottom: 30,
            };
            draw_centered(hdc, "", &mut rc);
            draw_centered(hdc, "TH", &mut rc);
            let _ = DeleteDC(hdc);
        }
    }
}
