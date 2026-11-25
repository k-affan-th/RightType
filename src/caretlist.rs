//! The list at the text cursor (2.4 A) — Windows only. Shift tapped twice
//! opens it under the caret; what is typed then searches special
//! characters and snippets ([`righttype::atcaret`]) and never reaches the
//! document: the keyboard hook hands the keys to the list, as it does for
//! the palette. Enter or Tab types the row picked into the app, Esc closes.
//!
//! One window that never takes the focus, drawn in one paint (no child
//! controls: the palette taught that a repaint per control can make the
//! keyboard hook late). The search text is wiped when the list closes.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};

use native_windows_gui as nwg;
use righttype::atcaret::{self, Command, Kind, Row};
use righttype::chars::{Category, Group};
use righttype::d2d::{self, Align, D2dCanvas, FontFace, LayeredD2d, VAlign};
use righttype::i18n::{lang, tr, trf, Lang, T};
use righttype::motion;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, KillTimer, PostMessageW, SetTimer, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE,
};
use zeroize::Zeroize;

use crate::ui::{self, pal};

const W: i32 = 460;
const PAD: i32 = 8;
const SHADOW_96: i32 = 10;
const SEARCH_H: i32 = 44;
const ROW_H: i32 = 36;
const FOOT_H: i32 = 26;
/// One character's cell in the grid shown before anything is searched.
const CELL: i32 = 44;
/// A key handed over by the hook (wParam: the key; lParam: its character).
const WM_CARET_KEY: u32 = 0x8000 + 0x5A2;
/// The search worker has rows (see [`RESULT`]).
const WM_CARET_ROWS: u32 = 0x8000 + 0x5A3;
/// Filter this long after the last key (a search can take a few ms).
const FILTER_MS: u32 = 60;
const TIMER_FILTER: usize = 1;
const TIMER_WATCH: usize = 2;

static VSYNC_PENDING: OnceLock<Arc<AtomicBool>> = OnceLock::new();

fn vsync_pending() -> &'static Arc<AtomicBool> {
    VSYNC_PENDING.get_or_init(|| Arc::new(AtomicBool::new(false)))
}

#[derive(Clone, Copy)]
struct Metrics {
    shadow: i32,
    pad: i32,
    search_h: i32,
    row_h: i32,
    foot_h: i32,
    cell: i32,
    card_w: i32,
    grid_cols: usize,
    body_px: f32,
    dim_px: f32,
    big_px: f32,
    icon_px: f32,
}

fn metrics() -> Metrics {
    let scale_y = |v: i32| ui::text_px(v).max(ui::px(v));
    let shadow = ui::px(SHADOW_96);
    let pad = ui::px(PAD);
    let search_h = scale_y(SEARCH_H);
    let row_h = scale_y(ROW_H);
    let foot_h = scale_y(FOOT_H);
    let cell = scale_y(CELL);
    let ts = ui::text_scale_pct().min(150) as i32;
    let card_w = (ui::px(W) as i64 * (100 + (ts - 100) / 2) as i64 / 100) as i32;
    let grid_cols = ((card_w - 2 * pad) / cell).max(4) as usize;
    Metrics {
        shadow,
        pad,
        search_h,
        row_h,
        foot_h,
        cell,
        card_w,
        grid_cols,
        body_px: scale_y(14) as f32,
        dim_px: scale_y(12) as f32,
        big_px: scale_y(20) as f32,
        icon_px: ui::px(16).max(12) as f32,
    }
}

fn px_rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w.max(0),
        bottom: y + h.max(0),
    }
}

static ENABLED: AtomicBool = AtomicBool::new(true);
/// The open list's window (0: closed).
static OPEN: AtomicIsize = AtomicIsize::new(0);
/// The window the list types into.
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Shift was tapped twice and the list is about to open: keys typed in
/// the meantime are the search's (CI: the `e` of `degree` reached Notepad
/// before the list was there).
static OPENING: AtomicBool = AtomicBool::new(false);
static EARLY: std::sync::Mutex<Vec<(u16, Option<char>)>> = std::sync::Mutex::new(Vec::new());

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn is_open() -> bool {
    OPEN.load(Ordering::Acquire) != 0
}

/// Keys are collected while the list opens as well as while it is visible.
pub(crate) fn takes_keys() -> bool {
    is_open() || OPENING.load(Ordering::Acquire)
}

struct List {
    _window: nwg::Window,
    hwnd: HWND,
    layered: RefCell<Option<LayeredD2d>>,
    _handler: Option<nwg::RawEventHandler>,
}

#[derive(Default)]
struct State {
    query: String,
    category: Option<Category>,
    group: Option<Group>,
    rows: Vec<Row>,
    page: usize,
    selected: usize,
    /// The app's commands, read when the list opened (names and keys only).
    commands: Vec<Command>,
    /// The app has an equation editor and superscript keys (Word,
    /// PowerPoint, OneNote): math is offered into it too.
    math_app: bool,
    /// A command that could lose work, picked once: Enter again runs it.
    armed: Option<usize>,
    /// Counts changes to `query`; `shown` is the count the rows are for.
    query_gen: u64,
    shown_gen: u64,
    /// Enter (or Tab) came before the rows for the search did: pick when
    /// they come.
    pick_pending: bool,
    /// Ctrl+P: the next key typed is where the selected character goes.
    pinning: bool,
    /// The highlight slides from this row to `selected`, since `slide_at`.
    slide_from: f32,
    slide_at: Option<std::time::Instant>,
    /// Opening (fade in, rise into place) or closing (fade out), since.
    fade: Option<(motion::Phase, std::time::Instant)>,
    /// Where the card's top-left rests (screen pixels, excluding shadow margin).
    rest_x: i32,
    rest_y: i32,
    alpha: u8,
    drop_px: i32,
    /// The text cursor's top and bottom, the top to use without one, and the
    /// work area's top and bottom: for placing the list again when its rows
    /// make it taller.
    caret_span: Option<(i32, i32)>,
    fallback_top: i32,
    work: (i32, i32),
}

impl State {
    fn pages(&self) -> usize {
        if is_grid(self) {
            return 1;
        }
        self.rows.len().div_ceil(atcaret::MAX_ROWS).max(1)
    }

    fn visible_rows(&self) -> &[Row] {
        if is_grid(self) {
            return &self.rows;
        }
        let start = self.page * atcaret::MAX_ROWS;
        &self.rows[start..(start + atcaret::MAX_ROWS).min(self.rows.len())]
    }

    fn footer_y(&self, m: &Metrics) -> i32 {
        let count = if self.pages() > 1 {
            atcaret::MAX_ROWS
        } else {
            self.rows.len().max(1)
        };
        m.search_h + m.pad / 2 + count as i32 * m.row_h
    }

    /// The highlight's row, part way through a slide.
    fn highlight(&self) -> f32 {
        let to = self.selected as f32;
        match self.slide_at {
            Some(at) => {
                let t = motion::slide(at.elapsed().as_millis() as u32);
                self.slide_from + (to - self.slide_from) * t
            }
            None => to,
        }
    }
}

thread_local! {
    static LIST: RefCell<Option<List>> = const { RefCell::new(None) };
    static STATE: RefCell<State> = RefCell::new(State::default());
    static PALETTE_SEARCH: RefCell<Option<(isize, zeroize::Zeroizing<String>)>> = const { RefCell::new(None) };
}

pub fn request_open_from_palette(target: isize, query: String) {
    PALETTE_SEARCH.with(|search| {
        *search.borrow_mut() = Some((target, zeroize::Zeroizing::new(query)));
    });
    request_open();
}

/// Open the list (from the keyboard hook: the window is shown after the
/// hook returns).
pub fn request_open() {
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    unsafe extern "system" fn fire(_: HWND, _: u32, id: usize, _: u32) {
        let _ = KillTimer(None, id);
        open();
    }
    if unsafe { SetTimer(None, 0, 1, Some(fire)) } == 0 {
        OPENING.store(false, Ordering::Release);
        PALETTE_SEARCH.with(|search| {
            search.borrow_mut().take();
        });
    }
}

/// The keyboard hook hands the open list its keys: typing and Backspace
/// edit the search, Up/Down move, Enter/Tab type the row, Esc closes.
/// Returns whether the list took the key (the hook then swallows it).
pub fn key(vk: u16, ch: Option<char>) -> bool {
    let open = OPEN.load(Ordering::Acquire);
    if open == 0 {
        if !OPENING.load(Ordering::Acquire) {
            return false;
        }
        // Still opening: kept for it, in order.
        let printable = ch.is_some_and(|c| !c.is_control());
        if !printable && !matches!(vk, 0x08 | 0x09 | 0x0D | 0x1B | 0x21 | 0x22 | 0x25..=0x28) {
            return false;
        }
        if let Ok(mut early) = EARLY.lock() {
            early.push((vk, ch.filter(|c| !c.is_control())));
        }
        return true;
    }
    let fg = unsafe { GetForegroundWindow() }.0 as isize;
    if fg != TARGET.load(Ordering::Acquire) && fg != open {
        crate::hook::e2e_trace(format!(
            "caret list: key {vk:#x} passed on, another window in front ({fg:#x})"
        ));
        return false;
    }
    let printable = ch.is_some_and(|c| !c.is_control());
    if !printable && !matches!(vk, 0x08 | 0x09 | 0x0D | 0x1B | 0x21 | 0x22 | 0x25..=0x28) {
        return false;
    }
    unsafe {
        let _ = PostMessageW(
            HWND(open as *mut _),
            WM_CARET_KEY,
            WPARAM(vk as usize),
            LPARAM(if printable {
                ch.map_or(0, |c| c as isize)
            } else {
                0
            }),
        );
    }
    true
}

fn ensure() -> Option<HWND> {
    if let Some(h) = LIST.with(|l| l.borrow().as_ref().map(|l| l.hwnd)) {
        return Some(h);
    }
    let mut window = nwg::Window::default();
    // Topmost, off the taskbar, never activated (the app keeps the focus),
    // layered (premultiplied Direct2D fades in and out at 144 Hz).
    const EX: u32 = 0x0000_0008 | 0x0000_0080 | 0x0800_0000 | 0x0008_0000;
    let m = metrics();
    nwg::Window::builder()
        .flags(nwg::WindowFlags::POPUP)
        .ex_flags(EX)
        .size((m.card_w + m.shadow * 2, m.search_h + m.shadow * 2))
        .position((-4000, -4000))
        .title(tr(T::CaretListTitle))
        .build(&mut window)
        .ok()?;
    let hwnd = HWND(window.handle.hwnd()? as _);
    let handler = nwg::bind_raw_event_handler(&window.handle, 0x5254_0023, |_h, msg, w, l| {
        const WM_TIMER: u32 = 0x0113;
        const WM_MOUSEACTIVATE: u32 = 0x0021;
        const WM_LBUTTONUP: u32 = 0x0202;
        const MA_NOACTIVATE: isize = 3;
        match msg {
            WM_CARET_KEY => {
                on_key(w as u16, char::from_u32(l as u32).filter(|c| *c != '\0'));
                Some(0)
            }
            WM_CARET_ROWS => {
                rows_arrived();
                Some(0)
            }
            WM_TIMER if w == TIMER_FILTER => {
                unsafe {
                    let _ = KillTimer(HWND(_h as _), TIMER_FILTER);
                }
                refilter();
                Some(0)
            }
            WM_TIMER if w == TIMER_WATCH => {
                // The typist went to another window: the list goes.
                let fg = unsafe { GetForegroundWindow() }.0 as isize;
                if fg != TARGET.load(Ordering::Acquire) && fg != OPEN.load(Ordering::Acquire) {
                    close();
                }
                Some(0)
            }
            m if m == ui::WM_APP_VSYNC => {
                vsync_pending().store(false, Ordering::Release);
                animate();
                Some(0)
            }
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_LBUTTONUP => {
                let sh = metrics().shadow;
                click_row(i32::from(l as i16) - sh, i32::from((l >> 16) as i16) - sh);
                Some(0)
            }
            _ => None,
        }
    })
    .ok();
    LIST.with(|l| {
        *l.borrow_mut() = Some(List {
            _window: window,
            hwnd,
            layered: RefCell::new(None),
            _handler: handler,
        })
    });
    Some(hwnd)
}

fn open() {
    // However this ends, it is no longer opening; keys typed meanwhile go
    // to the list (or, if it cannot open, nowhere: they were the search's).
    OPENING.store(false, Ordering::Release);
    let early: Vec<(u16, Option<char>)> = EARLY
        .lock()
        .map(|mut e| std::mem::take(&mut *e))
        .unwrap_or_default();
    let pending = PALETTE_SEARCH.with(|search| search.borrow_mut().take());
    let started = std::time::Instant::now();
    let target = unsafe { GetForegroundWindow() };
    let (expected, mut query) = pending.unwrap_or_default();
    if is_open() || target.0.is_null() || (expected != 0 && expected != target.0 as isize) {
        return;
    }
    ui::refresh();
    let Some(hwnd) = ensure() else {
        return;
    };
    let commands = crate::sheet::app_commands(target);
    let exe = unsafe { crate::safety::foreground_exe(target) }.unwrap_or_default();
    let math_app = MATH_APPS.contains(&exe.to_ascii_lowercase().as_str());
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        *s = State {
            commands,
            math_app,
            query: std::mem::take(&mut *query),
            query_gen: s.query_gen + 1,
            ..State::default()
        }
    });
    TARGET.store(target.0 as isize, Ordering::Release);
    OPEN.store(hwnd.0 as isize, Ordering::Release);
    let m = metrics();
    let caret = crate::caret::find_caret();
    unsafe {
        let mut wr = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(target, &mut wr);
        let x = match caret {
            Some(c) => c.left,
            None => wr.left + ((wr.right - wr.left) - m.card_w) / 2,
        };
        // Kept on the screen the caret is on.
        let monitor = match caret {
            Some(c) => windows::Win32::Graphics::Gdi::MonitorFromPoint(
                windows::Win32::Foundation::POINT {
                    x: c.left,
                    y: c.bottom,
                },
                windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
            ),
            None => windows::Win32::Graphics::Gdi::MonitorFromWindow(
                target,
                windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
            ),
        };
        let wa = ui::work_area(monitor);
        let h = height(&m, 0);
        let x = x.clamp(wa.left, (wa.right - m.card_w).max(wa.left));
        let caret_span = caret.map(|c| (c.top, c.bottom));
        let fallback_top = wr.top + ui::px(80);
        let work = (wa.top, wa.bottom);
        let y = righttype::summon::pane_top(caret_span, fallback_top, h, ui::px(4), work);
        let animate = ui::animations_on();
        let first = motion::frame(motion::Phase::Enter, 0);
        let alpha = if animate { first.alpha } else { 255 };
        let drop_px = if animate {
            ui::px(first.drop_px.round() as i32)
        } else {
            0
        };
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.rest_x = x;
            s.rest_y = y;
            s.alpha = alpha;
            s.drop_px = drop_px;
            s.caret_span = caret_span;
            s.fallback_top = fallback_top;
            s.work = work;
            s.fade = animate.then(|| (motion::Phase::Enter, std::time::Instant::now()));
        });
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WDA_EXCLUDEFROMCAPTURE,
        );
        SetTimer(hwnd, TIMER_WATCH, 300, None);
        if animate {
            ui::vsync_subscribe_external(hwnd, vsync_pending());
        }
    }
    // Show the categories or start the search carried over from the palette.
    refilter();
    redraw(hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    crate::hook::e2e_trace(format!(
        "caret list: opened in {} ms",
        started.elapsed().as_millis()
    ));
    crate::hook::trace_note("caret list: open");
    for (vk, ch) in early {
        if !is_open() {
            break;
        }
        on_key(vk, ch);
    }
}

/// The grid (nothing searched yet: the characters pinned and used lately,
/// glyphs only) or the list.
fn is_grid(s: &State) -> bool {
    s.query.is_empty()
        && s.category == Some(Category::Favorites)
        && s.rows.first().is_some_and(|r| r.kind == Kind::Character)
}

/// The card's height for what it shows (screen pixels, excluding shadow).
fn height_now(m: &Metrics) -> i32 {
    STATE.with(|s| {
        let s = s.borrow();
        if is_grid(&s) {
            let lines = s.rows.len().div_ceil(m.grid_cols).max(1) as i32;
            m.search_h + m.pad / 2 + lines * m.cell + m.foot_h + m.pad
        } else {
            height(m, s.rows.len().min(atcaret::MAX_ROWS))
        }
    })
}

thread_local! {
    /// Characters picked from the list lately (in memory only), newest first.
    static RECENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// What the grid shows: the characters used lately, then every one pinned.
fn grid_rows() -> Vec<Row> {
    let m = metrics();
    let mut chars: Vec<String> = RECENT.with(|r| r.borrow().clone());
    for c in crate::hook::char_sets().all_pinned() {
        if !chars.contains(&c) {
            chars.push(c);
        }
    }
    chars.truncate(m.grid_cols * 4);
    chars
        .into_iter()
        .map(|c| atcaret::Row::character(&c))
        .collect()
}

/// Ctrl+P on a character: the next key typed is the key it is pinned to
/// (its Right Alt set). True when there is a character to pin.
pub fn pin_start() -> bool {
    let hwnd = OPEN.load(Ordering::Acquire);
    if hwnd == 0 {
        return false;
    }
    let ok = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let ok = s
            .visible_rows()
            .get(s.selected)
            .is_some_and(|r| r.kind == Kind::Character)
            && s.shown_gen == s.query_gen;
        s.pinning = ok;
        ok
    });
    if ok {
        redraw(HWND(hwnd as *mut _));
    }
    ok
}

fn height(m: &Metrics, rows: usize) -> i32 {
    let rows = rows.max(1) as i32;
    m.search_h + rows * m.row_h + m.foot_h + m.pad
}

/// A mouse click at screen point (`x`, `y`): outside the list it puts it
/// away. The list never takes the focus, so clicking elsewhere in the same
/// window does not close it by itself, and until it closes it takes the
/// digits, arrows and Enter that were meant for the app.
pub fn click_at(x: i32, y: i32) {
    let open = OPEN.load(Ordering::Acquire);
    if open == 0 {
        return;
    }
    let mut r = RECT::default();
    let pane = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowRect(HWND(open as *mut _), &mut r)
    }
    .ok()
    .map(|()| (r.left, r.top, r.right, r.bottom));
    if righttype::summon::click_closes(pane, x, y) {
        crate::hook::trace_note("caret list: a click elsewhere closed it");
        close();
    }
}

fn close() {
    let hwnd = OPEN.swap(0, Ordering::AcqRel);
    TARGET.store(0, Ordering::Release);
    let animate = ui::animations_on();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.query.zeroize();
        s.rows.clear();
        s.page = 0;
        s.commands.clear();
        s.armed = None;
        s.selected = 0;
        s.slide_at = None;
        s.fade = animate.then(|| (motion::Phase::Exit, std::time::Instant::now()));
    });
    if hwnd != 0 {
        unsafe {
            let h = HWND(hwnd as *mut _);
            let _ = KillTimer(h, TIMER_WATCH);
            let _ = KillTimer(h, TIMER_FILTER);
            if animate {
                ui::vsync_subscribe_external(h, vsync_pending());
            } else {
                ui::vsync_unsubscribe_external(h);
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
    }
    crate::hook::trace_note("caret list: closed");
}

fn present_now(hwnd: HWND) {
    let m = metrics();
    let (x, y, alpha) = STATE.with(|s| {
        let s = s.borrow();
        (s.rest_x - m.shadow, s.rest_y + s.drop_px - m.shadow, s.alpha)
    });
    LIST.with(|l| {
        if let Some(list) = l.borrow().as_ref() {
            if let Some(surf) = list.layered.borrow().as_ref() {
                surf.present(hwnd, x, y, alpha);
            }
        }
    });
}

/// One animation frame at 144 Hz VSync: the fade (in or out) and the highlight's slide.
fn animate() {
    let Some(hwnd) = LIST.with(|l| l.borrow().as_ref().map(|l| l.hwnd)) else {
        return;
    };
    let (fade, sliding) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.slide_at
            .is_some_and(|at| at.elapsed().as_millis() as u32 >= motion::SLIDE_MS)
        {
            s.slide_at = None;
        }
        (s.fade, s.slide_at.is_some())
    });
    let mut busy = sliding;
    let mut need_present = false;
    if let Some((phase, since)) = fade {
        let f = motion::frame(phase, since.elapsed().as_millis() as u32);
        let drop_px = if phase == motion::Phase::Enter {
            ui::px(f.drop_px.round() as i32)
        } else {
            0
        };
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.alpha = f.alpha;
            s.drop_px = drop_px;
            if f.done {
                s.fade = None;
            }
        });
        need_present = true;
        if f.done {
            if phase == motion::Phase::Exit {
                ui::vsync_unsubscribe_external(hwnd);
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                return;
            }
        } else {
            busy = true;
        }
    }
    if sliding {
        redraw(hwnd);
    } else if need_present {
        present_now(hwnd);
    }
    if !busy {
        ui::vsync_unsubscribe_external(hwnd);
    }
}

fn on_key(vk: u16, ch: Option<char>) {
    let hwnd = OPEN.load(Ordering::Acquire);
    if hwnd == 0 {
        return;
    }
    let h = HWND(hwnd as *mut _);
    // Pinning: the key typed is where the character goes; Esc leaves it.
    if STATE.with(|s| s.borrow().pinning) {
        let row = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.pinning = false;
            s.visible_rows().get(s.selected).cloned()
        });
        if let (Some(key), Some(row)) = (ch.filter(|c| !c.is_whitespace()), row) {
            let on = crate::hook::pin_char(key, &row.text);
            let (k, c) = (key.to_string(), row.text.clone());
            crate::overlay::show(&trf(
                if on {
                    T::CaretListPinned
                } else {
                    T::CaretListUnpinned
                },
                &[("ch", &c), ("key", &k)],
            ));
            if STATE.with(|s| s.borrow().query.is_empty()) {
                refilter();
            }
        }
        redraw(h);
        return;
    }
    let grid = STATE.with(|s| is_grid(&s.borrow()));
    if grid && matches!(vk, 0x25..=0x28) {
        let m = metrics();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let n = s.rows.len();
            s.selected = match vk {
                0x25 => s.selected.saturating_sub(1),
                0x27 => (s.selected + 1).min(n - 1),
                0x26 => s.selected.saturating_sub(m.grid_cols),
                _ => (s.selected + m.grid_cols).min(n - 1),
            };
        });
        redraw(h);
        return;
    }
    match (vk, ch) {
        (_, Some(c)) => {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.category = None;
                s.group = None;
                s.query.push(c);
                s.query_gen += 1;
            });
            unsafe {
                SetTimer(h, TIMER_FILTER, FILTER_MS, None);
            }
        }
        (0x08 | 0x1B, _)
            if STATE.with(|s| {
                let s = s.borrow();
                s.query.is_empty() && (s.category.is_some() || s.group.is_some())
            }) =>
        {
            browse_back();
            return;
        }
        (0x08, _) => {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.query.pop();
                s.query_gen += 1;
            });
            unsafe {
                SetTimer(h, TIMER_FILTER, FILTER_MS, None);
            }
        }
        (0x0D | 0x09, _) => {
            // What was typed last may not be searched yet: pick once it is.
            unsafe {
                let _ = KillTimer(h, TIMER_FILTER);
            }
            let ready = STATE.with(|s| {
                let s = s.borrow();
                s.shown_gen == s.query_gen
            });
            if ready {
                pick();
            } else {
                STATE.with(|s| s.borrow_mut().pick_pending = true);
                refilter();
            }
            return;
        }
        (0x1B, _) => {
            close();
            return;
        }
        (0x21 | 0x25, _) => change_page(-1),
        (0x22 | 0x27, _) => change_page(1),
        (0x26 | 0x28, _) => {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                let n = s.visible_rows().len();
                if n > 0 {
                    // From wherever the highlight is now, even mid-slide.
                    s.slide_from = s.highlight();
                    s.selected = if vk == 0x26 {
                        s.selected.saturating_sub(1)
                    } else {
                        (s.selected + 1).min(n - 1)
                    };
                    s.slide_at = Some(std::time::Instant::now());
                }
            });
            ui::vsync_subscribe_external(h, vsync_pending());
        }
        _ => {}
    }
    redraw(h);
}

/// Apps with an equation editor (Alt+=) and superscript keys.
const MATH_APPS: &[&str] = &["winword.exe", "powerpnt.exe", "onenote.exe"];

/// A search for the worker.
struct Job {
    math_app: bool,
    query_gen: u64,
    query: zeroize::Zeroizing<String>,
    snippets: Vec<righttype::snippets::Snippet>,
    commands: Vec<Command>,
    thai: bool,
    hwnd: isize,
    category: Option<Category>,
}

/// The worker's latest rows, and the search they are for.
static RESULT: std::sync::Mutex<Option<(u64, Vec<Row>)>> = std::sync::Mutex::new(None);

/// The search runs on a thread of its own: over every character Unicode
/// names it takes milliseconds (hundreds in a debug build), and on the UI
/// thread, which runs the keyboard hook, that long makes Windows hand keys
/// straight to the app (CI: `ae` of `replace` reached Notepad).
fn search_worker() -> &'static std::sync::Mutex<std::sync::mpsc::Sender<Job>> {
    static TX: std::sync::OnceLock<std::sync::Mutex<std::sync::mpsc::Sender<Job>>> =
        std::sync::OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("caret list search".into())
            .spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    // Only the newest search matters.
                    while let Ok(newer) = rx.try_recv() {
                        job = newer;
                    }
                    let rows = if let Some(category) = job.category {
                        let mut rows = atcaret::category_symbols(category, job.thai);
                        rows.push(Row::back(tr(T::CaretListBack)));
                        rows
                    } else {
                        let mut rows =
                            atcaret::search(&job.query, &job.snippets, &job.commands, job.thai);
                        if job.math_app {
                            atcaret::add_app_math(&mut rows, &job.query, job.thai);
                        }
                        rows
                    };
                    if let Ok(mut r) = RESULT.lock() {
                        *r = Some((job.query_gen, rows));
                    }
                    unsafe {
                        let _ = PostMessageW(
                            HWND(job.hwnd as *mut _),
                            WM_CARET_ROWS,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        std::sync::Mutex::new(tx)
    })
}

/// Search for what is typed now (the rows come in [`rows_arrived`]).
fn refilter() {
    let hwnd = OPEN.load(Ordering::Acquire);
    if hwnd == 0 {
        return;
    }
    let (empty, group, category, generation) = STATE.with(|s| {
        let s = s.borrow();
        (s.query.is_empty(), s.group, s.category, s.query_gen)
    });
    if empty {
        let rows = match category {
            None => {
                let mut rows = atcaret::categories(group, lang() == Lang::Th);
                if group.is_some() {
                    rows.push(Row::back(tr(T::CaretListBack)));
                }
                Some(rows)
            }
            Some(Category::Favorites) => {
                let mut rows = grid_rows();
                if rows.is_empty() {
                    rows.push(Row::back(tr(T::CaretListBack)));
                }
                Some(rows)
            }
            _ => None,
        };
        if let Some(rows) = rows {
            show_rows(generation, rows);
            return;
        }
    }
    let job = STATE.with(|s| {
        let s = s.borrow();
        Job {
            query_gen: s.query_gen,
            query: zeroize::Zeroizing::new(s.query.clone()),
            snippets: crate::hook::snippets(),
            commands: s.commands.clone(),
            math_app: s.math_app,
            thai: lang() == Lang::Th,
            hwnd,
            category,
        }
    });
    if let Ok(tx) = search_worker().lock() {
        let _ = tx.send(job);
    }
}

/// The worker's rows: shown if they are for the search typed now, then
/// picked from if Enter is waiting for them.
fn rows_arrived() {
    let Some((generation, rows)) = RESULT.lock().ok().and_then(|mut r| r.take()) else {
        return;
    };
    show_rows(generation, rows);
}

fn show_rows(generation: u64, rows: Vec<Row>) {
    let hwnd = OPEN.load(Ordering::Acquire);
    let current = STATE.with(|s| s.borrow().query_gen == generation);
    if hwnd == 0 || !current {
        return;
    }
    let pick_now = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.rows = rows;
        s.page = 0;
        s.shown_gen = generation;
        s.armed = None;
        s.selected = 0;
        s.slide_from = 0.0;
        s.slide_at = None;
        #[cfg(debug_assertions)]
        if DEMO_ARMED.swap(false, Ordering::Relaxed) {
            s.armed = Some(0);
        }
        std::mem::take(&mut s.pick_pending)
    });
    let m = metrics();
    // The rows make the list taller than it was when it opened: place it
    // again for the new height, so it does not run off the screen.
    let height = height_now(&m);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let y = righttype::summon::pane_top(
            s.caret_span,
            s.fallback_top,
            height,
            ui::px(4),
            s.work,
        );
        s.rest_y = y;
    });
    redraw(HWND(hwnd as *mut _));
    if pick_now {
        pick();
    }
}

fn browse(group: Option<Group>, category: Option<Category>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.group = group;
        s.category = category;
        s.rows.clear();
        s.page = 0;
        s.selected = 0;
        s.query_gen += 1;
        s.pick_pending = false;
    });
    refilter();
}

fn browse_back() {
    let group = STATE.with(|s| {
        let s = s.borrow();
        s.group.filter(|_| s.category.is_some())
    });
    browse(group, None);
}

fn change_page(delta: isize) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.shown_gen != s.query_gen {
            return;
        }
        let page = s.page.saturating_add_signed(delta).min(s.pages() - 1);
        if page != s.page {
            s.page = page;
            s.selected = 0;
            s.armed = None;
            s.slide_at = None;
        }
    });
}

fn page_buttons(m: &Metrics, y: i32) -> (RECT, RECT) {
    let bw = ui::px(28);
    (
        px_rect(m.card_w - m.pad - ui::px(112), y, bw, m.foot_h),
        px_rect(m.card_w - m.pad - bw, y, bw, m.foot_h),
    )
}

fn click_row(x: i32, y: i32) {
    if unsafe { GetForegroundWindow() }.0 as isize != TARGET.load(Ordering::Acquire) {
        return;
    }
    let m = metrics();
    let (delta, back) = STATE.with(|s| {
        let s = s.borrow();
        if s.pages() <= 1 || s.pinning || s.shown_gen != s.query_gen {
            return (0, false);
        }
        let contains = |r: RECT| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
        let y = s.footer_y(&m);
        let (prev, next) = page_buttons(&m, y);
        let delta = if contains(prev) {
            -1
        } else if contains(next) {
            1
        } else {
            0
        };
        let back = s.category.is_some() && contains(px_rect(m.pad, y, ui::px(146), m.foot_h));
        (delta, back)
    });
    if back {
        browse_back();
        return;
    }
    if delta != 0 {
        change_page(delta);
        let hwnd = OPEN.load(Ordering::Acquire);
        redraw(HWND(hwnd as *mut _));
        return;
    }
    let pickable = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.pinning || s.shown_gen != s.query_gen {
            return false;
        }
        let grid = is_grid(&s);
        let top = m.search_h + m.pad / 2;
        let gap = ui::px(4);
        let row_gap = ui::px(2);
        let Some(index) = (0..s.visible_rows().len()).find(|&i| {
            let rect = if grid {
                let (col, line) = ((i % m.grid_cols) as i32, (i / m.grid_cols) as i32);
                px_rect(m.pad + col * m.cell, top + line * m.cell, m.cell - gap, m.cell - gap)
            } else {
                px_rect(m.pad, top + i as i32 * m.row_h, m.card_w - 2 * m.pad, m.row_h - row_gap)
            };
            (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
        }) else {
            return false;
        };
        s.selected = index;
        true
    });
    if pickable {
        pick();
    }
}

/// Type the selected row into the app and close.
fn pick() {
    let target = TARGET.load(Ordering::Acquire);
    let row = STATE.with(|s| {
        let s = s.borrow();
        s.visible_rows().get(s.selected).cloned()
    });
    match row.as_ref().map(|r| r.kind) {
        Some(Kind::Group(group)) => return browse(Some(group), None),
        Some(Kind::Category(category)) => {
            let group = STATE.with(|s| s.borrow().group);
            return browse(group, Some(category));
        }
        Some(Kind::Back) => return browse_back(),
        _ => {}
    }
    // A row saying why LaTeX cannot be written: stay open to fix the search.
    if row.as_ref().is_some_and(|r| r.text.is_empty()) {
        return;
    }
    // A command that could lose work takes Enter twice.
    if let Some(r) = row.as_ref().filter(|r| r.kind == Kind::Command) {
        let cmd = Command {
            name: r.label.clone(),
            keys: r.text.clone(),
            other: String::new(),
        };
        let first = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let first = atcaret::needs_confirming(&cmd) && s.armed != Some(s.selected);
            if first {
                s.armed = Some(s.selected);
            }
            first
        });
        if first {
            crate::hook::trace_note("caret list: command needs Enter again");
            let hwnd = OPEN.load(Ordering::Acquire);
            if hwnd != 0 {
                redraw(HWND(hwnd as *mut _));
            }
            return;
        }
    }
    close();
    let Some(row) = row else {
        return;
    };
    if row.kind == Kind::Command {
        crate::hook::trace_note("caret list: command run");
        if crate::sheet::press_in(target, &row.text) {
            // The keys for next time (2.4 E3).
            crate::overlay::show(&trf(T::CaretListNextTime, &[("keys", &row.text)]));
        }
        return;
    }
    if row.kind == Kind::Character {
        let cols = metrics().grid_cols;
        RECENT.with(|r| {
            let mut r = r.borrow_mut();
            r.retain(|c| *c != row.text);
            r.insert(0, row.text.clone());
            r.truncate(cols);
        });
    }
    if matches!(row.kind, Kind::Snippet | Kind::EquationIn) {
        if let Some(Ok(steps)) = righttype::macros::steps(&row.text) {
            crate::hook::trace_note("caret list: macro run");
            crate::manual::request_macro(target, steps, true);
            return;
        }
        // Steps that cannot run are never typed as they are written.
        if row.kind == Kind::EquationIn {
            return;
        }
    }
    let text = match row.kind {
        Kind::Snippet => righttype::snippets::fill(&row.text, &crate::hook::snippet_now()),
        _ => row.text,
    };
    crate::hook::trace_note("caret list: row typed");
    crate::manual::request_type(target, text, false);
}

/// Icons (Segoe Fluent Icons / MDL2 Assets).
const ICON_SEARCH: &str = "\u{E721}";
const ICON_SNIPPET: &str = "\u{E70B}";
const ICON_EQUATION: &str = "\u{E8EF}";
const ICON_COMMAND: &str = "\u{E945}";
const ICON_WARNING: &str = "\u{E7BA}";

fn redraw(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let m = metrics();
    let card_h = height_now(&m);
    let win_w = m.card_w + m.shadow * 2;
    let win_h = card_h + m.shadow * 2;
    let (win_x, win_y, alpha) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.rest_x - m.shadow,
            s.rest_y + s.drop_px - m.shadow,
            s.alpha.max(1),
        )
    });
    LIST.with(|l| {
        let borrow = l.borrow();
        let Some(list) = borrow.as_ref() else {
            return;
        };
        let mut slot = list.layered.borrow_mut();
        if slot.is_none() {
            *slot = LayeredD2d::new(win_w, win_h);
        }
        let Some(surf) = slot.as_mut() else {
            return;
        };
        if !surf.resize(win_w, win_h) {
            return;
        }
        let Some(mut canvas) = surf.begin(true) else {
            return;
        };
        paint_card(&mut canvas, &m, card_h);
        if canvas.finish() {
            surf.present(hwnd, win_x, win_y, alpha);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_text_rc(
    c: &mut D2dCanvas,
    s: &str,
    rc: RECT,
    size_px: f32,
    face: FontFace,
    rgb: u32,
    align: Align,
    ellipsis: bool,
) {
    c.draw_text(
        s,
        rc.left as f32,
        rc.top as f32,
        (rc.right - rc.left) as f32,
        (rc.bottom - rc.top) as f32,
        size_px,
        face,
        rgb,
        255,
        align,
        VAlign::Center,
        false,
        ellipsis,
    );
}

fn paint_card(c: &mut D2dCanvas, m: &Metrics, card_h: i32) {
    let p = pal();
    let hc = ui::is_high_contrast();
    let radius = ui::pxf(8.0);
    if !hc {
        c.soft_shadow_round(
            m.shadow as f32,
            m.shadow as f32,
            m.card_w as f32,
            card_h as f32,
            radius,
            4.0,
            8.0,
            42,
        );
    }
    c.fill_and_stroke_round(
        m.shadow as f32,
        m.shadow as f32,
        m.card_w as f32,
        card_h as f32,
        radius,
        p.surface,
        if hc { 255 } else { 248 },
        if hc { p.text } else { p.border },
        255,
        if hc { 2.0 } else { 1.0 },
    );
    c.set_origin(m.shadow as f32, m.shadow as f32);

    let icon_face = d2d::icon_font_face();
    let icon = |c: &mut D2dCanvas, s: &str, rc: RECT, color: u32| {
        if let Some(iface) = icon_face {
            draw_text_rc(c, s, rc, m.icon_px, iface, color, Align::Center, false);
        }
    };

    STATE.with(|s| {
        let s = s.borrow();
        let search_h = m.search_h - m.pad;
        let search = px_rect(m.pad, m.pad, m.card_w - 2 * m.pad, search_h);
        c.fill_round(
            search.left as f32,
            search.top as f32,
            (search.right - search.left) as f32,
            (search.bottom - search.top) as f32,
            ui::pxf(6.0),
            p.inset,
            255,
        );
        icon(c, ICON_SEARCH, px_rect(m.pad + ui::px(4), m.pad, ui::px(32), search_h), p.text_dim);
        let text_x = if icon_face.is_some() {
            m.pad + ui::px(38)
        } else {
            m.pad + ui::px(12)
        };
        let text_rc = px_rect(text_x, m.pad, m.card_w - m.pad - ui::px(12) - text_x, search_h);
        if s.query.is_empty() {
            let thai = lang() == Lang::Th;
            let hint = if let Some(category) = s.category {
                let (en, th, _) = category.browse();
                if thai { th } else { en }
            } else if let Some(group) = s.group {
                let (en, th, _, _) = group.browse();
                if thai { th } else { en }
            } else {
                tr(T::CaretListHint)
            };
            draw_text_rc(c, hint, text_rc, m.body_px, FontFace::Body, p.text_dim, Align::Left, false);
        } else {
            draw_text_rc(c, &s.query, text_rc, m.body_px, FontFace::Body, p.text, Align::Left, true);
            let (tw, _) = d2d::measure_text(&s.query, m.body_px, FontFace::Body, 4096.0, false);
            let x = (text_rc.left as f32 + tw + 2.0).min(text_rc.right as f32);
            let mid = (text_rc.top + text_rc.bottom) as f32 * 0.5;
            let cur_h = (m.body_px * 1.2).max(14.0);
            c.fill_round(
                x,
                mid - cur_h * 0.5,
                ui::pxf(2.0).max(1.5),
                cur_h,
                1.0,
                p.accent,
                255,
            );
        }

        let top_list = m.search_h + m.pad / 2;
        let row_y = |i: f32| top_list + (i * m.row_h as f32).round() as i32;
        if s.rows.is_empty() && !s.query.is_empty() {
            icon(
                c,
                ICON_SEARCH,
                px_rect(m.pad + ui::px(16), m.search_h, ui::px(32), m.row_h),
                p.text_dim,
            );
            draw_text_rc(
                c,
                tr(T::CaretListNone),
                px_rect(m.pad + ui::px(56), m.search_h, m.card_w - 2 * m.pad - ui::px(68), m.row_h),
                m.body_px,
                FontFace::Body,
                p.text_dim,
                Align::Left,
                false,
            );
        }
        if is_grid(&s) {
            let cell_gap = ui::px(4);
            for (i, row) in s.rows.iter().enumerate() {
                let (col, line) = ((i % m.grid_cols) as i32, (i / m.grid_cols) as i32);
                let cell = px_rect(
                    m.pad + col * m.cell,
                    top_list + line * m.cell,
                    m.cell - cell_gap,
                    m.cell - cell_gap,
                );
                let selected = i == s.selected;
                if selected {
                    c.fill_round(
                        cell.left as f32,
                        cell.top as f32,
                        (cell.right - cell.left) as f32,
                        (cell.bottom - cell.top) as f32,
                        ui::pxf(6.0),
                        p.accent,
                        255,
                    );
                }
                draw_text_rc(
                    c,
                    &row.glyph,
                    cell,
                    m.big_px,
                    FontFace::Body,
                    if selected { p.on_accent } else { p.text },
                    Align::Center,
                    false,
                );
            }
            let lines = s.rows.len().div_ceil(m.grid_cols) as i32;
            let hint = if s.pinning {
                let ch = s.rows.get(s.selected).map(|r| r.text.as_str()).unwrap_or("");
                trf(T::CaretListPinHint, &[("ch", ch)])
            } else {
                tr(T::CaretListKeysGrid).to_string()
            };
            draw_text_rc(
                c,
                &hint,
                px_rect(m.pad + ui::px(12), top_list + lines * m.cell, m.card_w - 2 * m.pad - ui::px(24), m.foot_h),
                m.dim_px,
                FontFace::Body,
                if s.pinning { p.accent } else { p.text_dim },
                Align::Left,
                true,
            );
            return;
        }
        let row_gap = ui::px(2);
        if !s.rows.is_empty() {
            let hl_y = row_y(s.highlight());
            c.fill_round(
                m.pad as f32,
                hl_y as f32,
                (m.card_w - 2 * m.pad) as f32,
                (m.row_h - row_gap) as f32,
                ui::pxf(6.0),
                p.accent,
                255,
            );
        }
        let glyph_w = ui::px(56);
        let label_off = ui::px(68);
        let detail_w = ui::px(92);
        let detail_off = ui::px(100);
        for (i, row) in s.visible_rows().iter().enumerate() {
            let y = row_y(i as f32);
            let selected = i == s.selected;
            let (ink, faint) = if selected {
                (p.on_accent, p.on_accent)
            } else {
                (p.text, p.text_dim)
            };
            let rh = m.row_h - row_gap;
            let glyph_rc = px_rect(m.pad + ui::px(4), y, glyph_w, rh);
            let label_rc = px_rect(m.pad + label_off, y, m.card_w - 2 * m.pad - label_off - ui::px(96), rh);
            let detail_rc = px_rect(m.card_w - m.pad - detail_off, y, detail_w, rh);
            match row.kind {
                Kind::Character | Kind::Group(_) | Kind::Category(_) | Kind::Back => {
                    draw_text_rc(c, &row.glyph, glyph_rc, m.big_px, FontFace::Body, ink, Align::Center, false);
                    draw_text_rc(c, &row.label, label_rc, m.body_px, FontFace::Body, ink, Align::Left, true);
                    draw_text_rc(c, &row.detail, detail_rc, m.dim_px, FontFace::Body, faint, Align::Right, true);
                }
                Kind::Snippet => {
                    if icon_face.is_some() {
                        icon(c, ICON_SNIPPET, glyph_rc, ink);
                    } else {
                        draw_text_rc(c, "…", glyph_rc, m.big_px, FontFace::Body, ink, Align::Center, false);
                    }
                    draw_text_rc(c, &row.label, label_rc, m.body_px, FontFace::Body, ink, Align::Left, true);
                    draw_text_rc(c, &row.glyph, detail_rc, m.dim_px, FontFace::Body, faint, Align::Right, true);
                }
                Kind::Command => {
                    let armed = s.armed == Some(i);
                    if icon_face.is_some() {
                        icon(c, if armed { ICON_WARNING } else { ICON_COMMAND }, glyph_rc, ink);
                    } else {
                        draw_text_rc(c, "⌘", glyph_rc, m.big_px, FontFace::Body, ink, Align::Center, false);
                    }
                    let label = if armed {
                        trf(T::CaretListAgain, &[("what", &row.label)])
                    } else {
                        row.label.clone()
                    };
                    draw_text_rc(c, &label, label_rc, m.body_px, FontFace::Body, ink, Align::Left, true);
                    draw_text_rc(c, &row.detail, detail_rc, m.dim_px, FontFace::Body, faint, Align::Right, true);
                }
                Kind::Equation | Kind::EquationIn => {
                    let ok = !row.text.is_empty();
                    if icon_face.is_some() {
                        icon(
                            c,
                            if ok { ICON_EQUATION } else { ICON_WARNING },
                            glyph_rc,
                            if ok { ink } else { faint },
                        );
                    } else {
                        draw_text_rc(c, "∑", glyph_rc, m.big_px, FontFace::Body, ink, Align::Center, false);
                    }
                    draw_text_rc(
                        c,
                        &row.label,
                        label_rc,
                        if ok { m.big_px } else { m.body_px },
                        FontFace::Body,
                        if ok { ink } else { faint },
                        Align::Left,
                        true,
                    );
                    draw_text_rc(c, &row.detail, detail_rc, m.dim_px, FontFace::Body, faint, Align::Right, true);
                }
            }
        }
        let foot_y = s.footer_y(m);
        let pages = s.pages();
        let on_command = s.visible_rows().get(s.selected).is_some_and(|r| r.kind == Kind::Command);
        let pin_hint = s.pinning.then(|| {
            let ch = s.visible_rows().get(s.selected).map(|r| r.text.as_str()).unwrap_or("");
            trf(T::CaretListPinHint, &[("ch", ch)])
        });
        let foot_text = pin_hint.as_deref().unwrap_or(tr(if on_command {
            T::CaretListKeysRun
        } else if pages > 1 {
            if s.category.is_some() { T::CaretListPagesBack } else { T::CaretListPages }
        } else if s.query.is_empty() {
            if s.category.is_some() { T::CaretListCategoryKeys } else { T::CaretListBrowseKeys }
        } else {
            T::CaretListKeys
        }));
        draw_text_rc(
            c,
            foot_text,
            px_rect(
                m.pad + ui::px(12),
                foot_y,
                m.card_w - 2 * m.pad - ui::px(if pages > 1 { 124 } else { 24 }),
                m.foot_h,
            ),
            m.dim_px,
            FontFace::Body,
            p.text_dim,
            Align::Left,
            true,
        );
        if pages > 1 {
            let (prev, next) = page_buttons(m, foot_y);
            for (glyph, rect, enabled) in [("‹", prev, s.page > 0), ("›", next, s.page + 1 < pages)] {
                if enabled {
                    c.fill_round(
                        rect.left as f32,
                        rect.top as f32,
                        (rect.right - rect.left) as f32,
                        (rect.bottom - rect.top) as f32,
                        ui::pxf(4.0),
                        p.inset,
                        255,
                    );
                }
                draw_text_rc(
                    c,
                    glyph,
                    rect,
                    m.body_px,
                    FontFace::Body,
                    if enabled { p.text } else { p.text_dim },
                    Align::Center,
                    false,
                );
            }
            draw_text_rc(
                c,
                &format!("{}/{}", s.page + 1, pages),
                px_rect(m.card_w - m.pad - ui::px(84), foot_y, ui::px(56), m.foot_h),
                m.dim_px,
                FontFace::Body,
                p.text_dim,
                Align::Center,
                false,
            );
        }
    });
}

/// Open with a search already typed (debug renders).
#[cfg(debug_assertions)]
pub fn open_demo(query: &str) {
    open();
    #[cfg(debug_assertions)]
    if DEMO_MATH_APP.load(Ordering::Relaxed) {
        STATE.with(|s| s.borrow_mut().math_app = true);
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.query = query.to_string();
        s.query_gen += 1;
    });
    refilter();
}

/// The same, with the first row's Enter-again state showing once the
/// rows are in.
#[cfg(debug_assertions)]
pub fn open_demo_armed(query: &str) {
    DEMO_ARMED.store(true, Ordering::Relaxed);
    open_demo(query);
}

#[cfg(debug_assertions)]
static DEMO_ARMED: AtomicBool = AtomicBool::new(false);

/// The list as in Word: math offered into its equation editor too.
#[cfg(debug_assertions)]
pub fn open_demo_math_app(query: &str) {
    DEMO_MATH_APP.store(true, Ordering::Relaxed);
    open_demo(query);
}

#[cfg(debug_assertions)]
static DEMO_MATH_APP: AtomicBool = AtomicBool::new(false);
