//! Usage counters + themed statistics window — Windows only.
//!
//! The session counters live in memory only and reset every restart. For the
//! 7-day view the user can opt in to **daily counts** (`righttype::usage`):
//! two numbers per calendar day in `stats.toml` — never what was typed, never
//! when or where. Turning it off deletes the file.
//!
//! Opening the window while one is already visible replaces it with a fresh
//! copy, so the numbers are always current.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use righttype::usage::{self, Daily, Day};
use serde::{Deserialize, Serialize};

use native_windows_gui as nwg;
use righttype::i18n::{tr, trf, T};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::Gdi::{DeleteObject, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, HGDIOBJ};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::icons;
use crate::learn;
use crate::ui::{self, card, pal, rect, Gfx, Surface, TextStyle};

static AUTO: AtomicU64 = AtomicU64::new(0);
/// Daily counts are kept (opt-in).
static KEEP: AtomicBool = AtomicBool::new(false);
static DIRTY: AtomicBool = AtomicBool::new(false);
static TICKS: AtomicU32 = AtomicU32::new(0);
static DAILY: Mutex<Option<Daily>> = Mutex::new(None);
static MANUAL: AtomicU64 = AtomicU64::new(0);
static OPEN_STATS: AtomicIsize = AtomicIsize::new(0);

const WM_CLOSE: u32 = 0x0010;

/// Record one correction made automatically (Auto mode: boundary or live).
/// How corrections land per app, this session (memory only).
static QUALITY: Mutex<Option<righttype::app_quality::Book>> = Mutex::new(None);

pub fn app_event(exe: &str, event: righttype::app_quality::Event) {
    crate::hook::e2e_trace(format!("app quality: {exe} {event:?}"));
    if let Ok(mut b) = QUALITY.lock() {
        b.get_or_insert_with(Default::default).record(exe, event);
    }
}

/// What became of each rewrite, by cause, this session (memory only, no text).
static LEDGER: Mutex<Option<righttype::ledger::Ledger>> = Mutex::new(None);

/// Count a rewrite. Called from the keyboard hook, so it never waits: if the
/// ledger is busy (the report is being written) the count is skipped.
pub fn ledger_rewrite(cause: righttype::ledger::Cause) {
    if let Ok(mut l) = LEDGER.try_lock() {
        l.get_or_insert_with(Default::default)
            .record(cause, righttype::ledger::Outcome::Kept);
    }
}

/// A counted rewrite turned out otherwise (undone, caret moved away).
pub fn ledger_change(
    cause: righttype::ledger::Cause,
    from: righttype::ledger::Outcome,
    to: righttype::ledger::Outcome,
) {
    if let Ok(mut l) = LEDGER.try_lock() {
        l.get_or_insert_with(Default::default)
            .change(cause, from, to);
    }
}

/// The ledger as report lines: names and numbers only.
pub fn ledger_lines() -> Vec<String> {
    LEDGER
        .lock()
        .ok()
        .and_then(|l| l.as_ref().map(|l| l.lines()))
        .unwrap_or_default()
}

pub fn app_rows() -> Vec<(String, righttype::app_quality::Quality)> {
    QUALITY
        .lock()
        .ok()
        .and_then(|b| b.as_ref().map(|b| b.rows()))
        .unwrap_or_default()
}

pub fn record_auto() {
    if let Some(exe) = crate::hook::current_app() {
        app_event(&exe, righttype::app_quality::Event::Fixed);
    }
    AUTO.fetch_add(1, Ordering::Relaxed);
    with_daily(|d, today| d.record_auto(today));
}

/// Record one correction made via a manual hotkey (fix-word or fix-selection).
pub fn record_manual() {
    record_manual_n(1);
}

/// Record `n` words fixed by hand at once (the Fix text window).
pub fn record_manual_n(n: u64) {
    MANUAL.fetch_add(n, Ordering::Relaxed);
    with_daily(|d, today| d.record_manual(today, n));
}

/// Today as a day number, in local time.
fn today() -> u32 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    usage::day_number(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

fn with_daily(f: impl FnOnce(&mut Daily, u32)) {
    if !KEEP.load(Ordering::Relaxed) {
        return;
    }
    if let Some(daily) = DAILY.lock().unwrap().as_mut() {
        f(daily, today());
        DIRTY.store(true, Ordering::Relaxed);
    }
}

#[derive(Serialize, Deserialize, Default)]
struct StatsFile {
    /// Day number (days since 1970-01-01) → [automatic, hotkey].
    #[serde(default)]
    days: std::collections::BTreeMap<String, [u64; 2]>,
}

fn stats_path() -> Option<PathBuf> {
    let mut p = crate::data_dir::righttype_dir()?;
    p.push("stats.toml");
    Some(p)
}

pub fn keeps_daily() -> bool {
    KEEP.load(Ordering::Relaxed)
}

/// Turn daily counts on (loading any saved ones) or off (deleting them).
pub fn set_keep_daily(on: bool) {
    KEEP.store(on, Ordering::Relaxed);
    if on {
        let file: StatsFile = stats_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        let entries = file
            .days
            .into_iter()
            .filter_map(|(k, [auto, manual])| Some((k.parse::<u32>().ok()?, Day { auto, manual })));
        let entries: Vec<(u32, Day)> = entries.collect();
        let loaded = entries.len();
        let daily = Daily::from_entries(entries, today());
        // Expired days were dropped on load: write that back, so the file
        // never holds more than the promised 56 days.
        if daily.entries().count() != loaded {
            DIRTY.store(true, Ordering::Relaxed);
        }
        *DAILY.lock().unwrap() = Some(daily);
    } else {
        *DAILY.lock().unwrap() = None;
        DIRTY.store(false, Ordering::Relaxed);
        if let Some(p) = stats_path() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Write the daily counts if they changed.
pub fn save() {
    if !DIRTY.swap(false, Ordering::Relaxed) {
        return;
    }
    let file = match DAILY.lock().unwrap().as_ref() {
        Some(daily) => StatsFile {
            days: daily
                .entries()
                .map(|(d, c)| (d.to_string(), [c.auto, c.manual]))
                .collect(),
        },
        None => return,
    };
    let Some(p) = stats_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = toml::to_string(&file) {
        let _ = std::fs::write(p, text);
    }
}

/// Session timer tick (1.5 s): save about once a minute while counts change.
pub fn tick() {
    if TICKS.fetch_add(1, Ordering::Relaxed) + 1 >= 40 {
        TICKS.store(0, Ordering::Relaxed);
        // A PC left running for weeks still ages out old days.
        if let Some(daily) = DAILY.lock().unwrap().as_mut() {
            if daily.prune(today()) {
                DIRTY.store(true, Ordering::Relaxed);
            }
        }
        save();
    }
}

/// The last 7 days, oldest first, when daily counts are kept.
fn last_week() -> Option<[(u32, Day); 7]> {
    DAILY.lock().unwrap().as_ref().map(|d| d.last_week(today()))
}

/// Rough time a correction saves, in seconds, using the typing benchmark's
/// human timings (`examples/typing_benchmark.rs`: 0.30 s a keystroke, 0.60 s
/// to switch layout, 0.80 s to notice a wrong word, 0.40 s for
/// Shift+Backspace) and a typical 6-key word. An automatic fix saves noticing,
/// deleting and retyping the word and switching layout; a hotkey fix saves the
/// same minus the noticing, plus the hotkey itself.
const SECONDS_PER_AUTO: f64 = 0.80 + 6.0 * 0.30 + 0.60 + 6.0 * 0.30;
const SECONDS_PER_MANUAL: f64 = 6.0 * 0.30 + 0.60 + 6.0 * 0.30 - 0.40;

/// Estimated seconds saved by `auto` and `manual` corrections.
pub fn seconds_saved(auto: u64, manual: u64) -> u64 {
    (auto as f64 * SECONDS_PER_AUTO + manual as f64 * SECONDS_PER_MANUAL).round() as u64
}

/// "42 s" under a minute, whole minutes after that.
fn format_saved(seconds: u64) -> String {
    use righttype::i18n::trf;
    if seconds < 60 {
        trf(T::StatsSavedSeconds, &[("n", &seconds.to_string())])
    } else {
        trf(T::StatsSavedValue, &[("n", &(seconds / 60).to_string())])
    }
}

/// `(auto corrections, manual corrections)` since this run started.
pub fn snapshot() -> (u64, u64) {
    (AUTO.load(Ordering::Relaxed), MANUAL.load(Ordering::Relaxed))
}

const W: i32 = 680;
const WEEK_H: i32 = 196;
const X: i32 = 28;
const TILE_GAP: i32 = 16;
const TILE_H: i32 = 118;

#[derive(Clone, Copy)]
struct StatsLayout {
    w: i32,
    h: i32,
    x: i32,
    tile_y: i32,
    tile_w: i32,
    tile_h: i32,
    tile_gap: i32,
    caption_y: i32,
    note_y: i32,
    note_h: i32,
    week_y: i32,
    week_h: i32,
    keep_y: i32,
    keep_h: i32,
    btn_y: i32,
    btn_h: i32,
    by_app_w: i32,
    close_w: i32,
}

impl StatsLayout {
    fn for_scale(ts: u32) -> Self {
        use righttype::ui_layout::scale_text;
        let x = X;
        let tile_gap = TILE_GAP;
        let w = scale_text(W, ts.min(135)).max(W);
        let tile_w = (w - 2 * x - 3 * tile_gap) / 4;
        let head_h = scale_text(36, ts).max(36);
        let tile_y = 22 + head_h + 18;
        let tile_h = scale_text(TILE_H, ts).max(TILE_H);
        let caption_y = tile_h - scale_text(52, ts).max(50);
        let note_y = tile_y + tile_h + 18;
        let note_h = scale_text(36, ts).max(36);
        let week_y = note_y + note_h + 10;
        let week_h = WEEK_H;
        let keep_y = week_y + week_h + 14;
        let keep_h = scale_text(72, ts).max(72);
        let btn_h = scale_text(34, ts).max(34);
        let btn_y = keep_y + keep_h + 18;
        let h = btn_y + btn_h + 24;
        let by_app_w = scale_text(150, ts).max(150);
        let close_w = scale_text(110, ts).max(110);
        Self {
            w,
            h,
            x,
            tile_y,
            tile_w,
            tile_h,
            tile_gap,
            caption_y,
            note_y,
            note_h,
            week_y,
            week_h,
            keep_y,
            keep_h,
            btn_y,
            btn_h,
            by_app_w,
            close_w,
        }
    }
}

type WeekData = Option<[(u32, Day); 7]>;

struct StatsWindow {
    window: nwg::Window,
    surface: Rc<Surface>,
    handler: RefCell<Option<nwg::EventHandler>>,
    values: [u16; 4],
    week_lbl: u16,
    week: Rc<RefCell<WeekData>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<StatsWindow>>> = const { RefCell::new(None) };
}

fn week_summary_text(week: Option<&[(u32, Day); 7]>) -> String {
    match week {
        Some(days) => {
            let auto: u64 = days.iter().map(|(_, d)| d.auto).sum();
            let manual: u64 = days.iter().map(|(_, d)| d.manual).sum();
            trf(
                T::StatsWeekTotal,
                &[
                    ("n", &(auto + manual).to_string()),
                    ("m", &(seconds_saved(auto, manual) / 60).to_string()),
                ],
            )
        }
        None => tr(T::StatsWeekOff).to_string(),
    }
}

fn counter_strings() -> [String; 4] {
    let (auto, manual) = snapshot();
    [
        auto.to_string(),
        manual.to_string(),
        learn::count().to_string(),
        format_saved(seconds_saved(auto, manual)),
    ]
}

fn refresh_open(win: &StatsWindow) {
    let vals = counter_strings();
    for (id, text) in win.values.iter().zip(vals.iter()) {
        win.surface.set_text(*id, text);
    }
    let next_week = last_week();
    *win.week.borrow_mut() = next_week;
    win.surface
        .set_text(win.week_lbl, &week_summary_text(next_week.as_ref()));
    ui::redraw_all(win.surface.hwnd);
}

/// Open (or refresh) the statistics window.
pub fn open() {
    if let Some(win) = CURRENT.with(|c| c.borrow().clone()) {
        if let Some(h) = win.window.handle.hwnd() {
            let hwnd = HWND(h as _);
            refresh_open(&win);
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
            }
            return;
        }
        CURRENT.with(|c| {
            c.borrow_mut().take();
        });
    }
    let prev = OPEN_STATS.load(Ordering::Acquire);
    if prev != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(prev as *mut core::ffi::c_void),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
    let started = std::time::Instant::now();
    ui::refresh();
    let ts = ui::text_scale_pct();
    let lay = StatsLayout::for_scale(ts);

    let mut window = nwg::Window::default();
    let _ = nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW)
        .size((lay.w, lay.h))
        .title(tr(T::StatsTitle))
        .build(&mut window);
    let week_state = Rc::new(RefCell::new(last_week()));
    let week_paint = week_state.clone();
    let surface = Surface::attach(
        &window,
        0x5254_0012,
        Box::new(move |g, hdc, rc, page| {
            paint(g, hdc, rc, page, lay, week_paint.borrow().as_ref());
        }),
    );
    let s = &surface;
    let p = pal();

    s.label(
        tr(T::StatsHead),
        TextStyle::Title,
        (lay.x, 22, lay.w - 2 * lay.x, righttype::ui_layout::scale_text(36, ts).max(36)),
        p.bg,
        0,
    );
    let vals = counter_strings();
    let captions = [T::StatsAuto, T::StatsManual, T::StatsLearned, T::StatsSaved];
    let mut value_ids = [0u16; 4];
    for i in 0..4 {
        let x = lay.x + i as i32 * (lay.tile_w + lay.tile_gap);
        value_ids[i] = s.label(
            &vals[i],
            TextStyle::Display,
            (x + 18, lay.tile_y + 14, lay.tile_w - 36, 48),
            p.surface,
            0,
        );
        s.label(
            tr(captions[i]),
            TextStyle::Small,
            (
                x + 18 + 22,
                lay.tile_y + lay.caption_y,
                lay.tile_w - 36 - 22,
                (lay.tile_h - lay.caption_y - 8).max(36),
            ),
            p.surface,
            0,
        );
    }
    s.label(
        tr(T::StatsNote),
        TextStyle::Small,
        (lay.x, lay.note_y, lay.w - 2 * lay.x, lay.note_h),
        p.bg,
        0,
    );
    s.label(
        tr(T::StatsWeekHead),
        TextStyle::Section(icons::SCORE),
        (lay.x + 18, lay.week_y + 14, lay.w - 2 * lay.x - 36, 22),
        p.surface,
        0,
    );
    let week_line = week_summary_text(week_state.borrow().as_ref());
    let week_lbl = s.label(
        &week_line,
        TextStyle::Dim,
        (lay.x + 18, lay.week_y + 38, lay.w - 2 * lay.x - 36, 24),
        p.surface,
        0,
    );
    let keep = s.toggle_icon(
        tr(T::RowKeepStats),
        tr(T::SubKeepStats),
        icons::CALENDAR,
        (lay.x + 4, lay.keep_y + 4, lay.w - 2 * lay.x - 8, lay.keep_h - 8),
        p.surface,
        0,
    );
    s.set_checked(keep, keeps_daily());
    let by_app = s.button_icon(
        tr(T::ByAppButton),
        icons::APPS,
        false,
        (lay.x, lay.btn_y, lay.by_app_w, lay.btn_h),
        p.bg,
        0,
    );
    let close = s.button_icon(
        tr(T::BtnClose),
        icons::CLOSE,
        false,
        (lay.w - lay.x - lay.close_w, lay.btn_y, lay.close_w, lay.btn_h),
        p.bg,
        0,
    );

    ui::size_and_center(surface.hwnd, lay.w, lay.h);
    let win = Rc::new(StatsWindow {
        window,
        surface,
        handler: RefCell::new(None),
        values: value_ids,
        week_lbl,
        week: week_state,
    });
    if let Some(h) = win.window.handle.hwnd() {
        crate::ui::present(HWND(h as _), "stats", started);
    } else {
        win.window.set_visible(true);
    }
    OPEN_STATS.store(win.surface.hwnd.0 as isize, Ordering::Release);
    CURRENT.with(|c| *c.borrow_mut() = Some(win.clone()));

    let weak = Rc::downgrade(&win);
    win.surface.on_click(move |id| {
        if id == keep {
            if let Some(win) = weak.upgrade() {
                set_keep_daily(win.surface.checked(keep));
                crate::config::persist();
                refresh_open(&win);
            }
        } else if id == by_app {
            crate::by_app::open();
        } else if id == close {
            if let Some(win) = weak.upgrade() {
                finish(&win);
            }
        }
    });
    let win_h = win.clone();
    let handler = nwg::full_bind_event_handler(&win.window.handle, move |evt, _data, handle| {
        if matches!(evt, nwg::Event::OnWindowClose) && handle == win_h.window.handle {
            finish(&win_h);
        }
    });
    *win.handler.borrow_mut() = Some(handler);
}

fn finish(win: &Rc<StatsWindow>) {
    let my = win.surface.hwnd.0 as isize;
    let _ = OPEN_STATS.compare_exchange(my, 0, Ordering::AcqRel, Ordering::Acquire);
    CURRENT.with(|c| {
        if c.borrow().as_ref().is_some_and(|w| Rc::ptr_eq(w, win)) {
            c.borrow_mut().take();
        }
    });
    win.surface.detach();
    if let Some(h) = win.handler.borrow_mut().take() {
        nwg::unbind_event_handler(&h);
    }
    win.window.close();
}

fn paint(
    g: &Gfx,
    hdc: HDC,
    _rc: RECT,
    _page: u8,
    lay: StatsLayout,
    week: Option<&[(u32, Day); 7]>,
) {
    for i in 0..4 {
        let x = lay.x + i * (lay.tile_w + lay.tile_gap);
        card(g, rect(x, lay.tile_y, lay.tile_w, lay.tile_h));
        let icon = [
            icons::MODE_AUTO,
            icons::KEYBOARD,
            icons::LEARNED,
            icons::REST,
        ][i as usize];
        ui::icon_glyph(
            hdc,
            rect(x + 18, lay.tile_y + lay.caption_y, 18, 18),
            icon,
            pal().text_dim,
        );
    }
    card(g, rect(lay.x, lay.week_y, lay.w - 2 * lay.x, lay.week_h));
    card(g, rect(lay.x, lay.keep_y, lay.w - 2 * lay.x, lay.keep_h));
    let Some(days) = week else {
        return;
    };
    // Seven bars, automatic fixes in the accent colour stacked under hotkey
    // fixes in the dim text colour; the day of the month under each.
    let p = pal();
    let max = days
        .iter()
        .map(|(_, d)| d.auto + d.manual)
        .max()
        .unwrap_or(0)
        .max(1);
    let chart_x = lay.x + 18;
    let chart_w = lay.w - 2 * lay.x - 36;
    let slot = chart_w / 7;
    let bar_w = (slot - 16).clamp(24, 34);
    let base = lay.week_y + lay.week_h - 34;
    let full = 96;
    let font = ui::make_font(12, 400);
    for (i, (day, counts)) in days.iter().enumerate() {
        let x = chart_x + i as i32 * slot + (slot - bar_w) / 2;
        let total = counts.auto + counts.manual;
        let h = (total * full as u64 / max) as i32;
        let h_auto = (counts.auto * full as u64 / max) as i32;
        g.fill_round(rect(x, base - full, bar_w, full), ui::px(4) as f32, p.inset);
        if h > 0 {
            g.fill_round(rect(x, base - h, bar_w, h), ui::px(4) as f32, p.text_dim);
        }
        if h_auto > 0 {
            g.fill_round(
                rect(x, base - h_auto, bar_w, h_auto),
                ui::px(4) as f32,
                p.accent,
            );
        }
        let (month, dom) = usage::month_day(*day);
        ui::text(
            hdc,
            &format!("{dom}/{month}"),
            rect(x - 14, base + 6, bar_w + 28, 18),
            font,
            p.text_dim,
            DT_CENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    unsafe {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_saved_is_a_plain_estimate() {
        assert_eq!(seconds_saved(0, 0), 0);
        assert_eq!(seconds_saved(1, 0), 5);
        assert_eq!(seconds_saved(0, 10), 38);
    }
}
