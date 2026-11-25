//! "How each app is doing" (2.3 P4) — Windows only. A table of this
//! session's counts per program ([`righttype::app_quality`]): words fixed,
//! read back as sent or shown differently, and undone, with a note on what
//! to do. Opened from the statistics window.

use std::cell::RefCell;
use std::rc::Rc;

use native_windows_gui as nwg;
use righttype::app_quality::{verdict, Verdict};
use righttype::i18n::{tr, T};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::HDC;

use crate::icons;
use crate::ui::{self, pal, ControlRect96, Gfx, Surface, TextStyle};
use righttype::ui_layout::scale_text;

const W: i32 = 840;
const H: i32 = 480;
const PAD: i32 = 24;

struct ByApp {
    window: nwg::Window,
    surface: Rc<Surface>,
    handler: RefCell<Option<nwg::RawEventHandler>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<ByApp>>> = const { RefCell::new(None) };
}

fn note(v: Verdict) -> &'static str {
    tr(match v {
        Verdict::Good => T::ByAppGood,
        Verdict::OftenUndone => T::ByAppUndone,
        Verdict::ShownWrong => T::ByAppShownWrong,
        Verdict::Unknown => T::ByAppUnknown,
    })
}

fn close(b: &Rc<ByApp>) {
    b.surface.detach();
    if let Some(h) = b.handler.borrow_mut().take() {
        let _ = nwg::unbind_raw_event_handler(&h);
    }
    b.window.close();
}

fn col_widths(w96: i32, ts: u32) -> [i32; 6] {
    let inner = (w96 - 2 * PAD - 28).max(400);
    let num = scale_text(84, ts.min(125)).max(76).min(inner / 7);
    let app = scale_text(150, ts.min(125)).max(136).min(inner / 3);
    let note_w = (inner - app - 4 * num).max(120);
    [app, num, num, num, num, note_w]
}

pub fn open() {
    if let Some(b) = CURRENT.with(|c| c.borrow_mut().take()) {
        close(&b);
    }
    let started = std::time::Instant::now();
    ui::refresh();
    let ts = ui::text_scale_pct();
    let win_w = scale_text(W, ts.min(125)).max(W);
    let head_h = scale_text(36, ts).max(36);
    let foot_h = scale_text(42, ts).max(40);
    let top_y = 16 + head_h + 10;
    let table_h = (H - top_y - foot_h - 26).max(200);
    let foot_y = top_y + table_h + 12;

    let mut window = nwg::Window::default();
    if nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW)
        .size((win_w, H))
        .title(tr(T::ByAppTitle))
        .build(&mut window)
        .is_err()
    {
        return;
    }
    let surface = Surface::attach(&window, 0x5254_0020, Box::new(paint));
    let s = &surface;
    let p = pal();
    let title_id = s.label(
        tr(T::ByAppTitle),
        TextStyle::Title,
        (PAD, 16, win_w - 2 * PAD, head_h),
        p.bg,
        0,
    );
    let widths = col_widths(win_w, ts);
    let table = s.table(
        &[
            (tr(T::ByAppApp), widths[0]),
            (tr(T::ByAppFixed), widths[1]),
            (tr(T::ByAppRight), widths[2]),
            (tr(T::ByAppWrong), widths[3]),
            (tr(T::ByAppUndoneCol), widths[4]),
            (tr(T::ByAppNote), widths[5]),
        ],
        (PAD, top_y, win_w - 2 * PAD, table_h),
        0,
    );
    s.set_table_empty_state(table, icons::APPS, tr(T::EmptyByAppTitle), tr(T::EmptyByAppSub));
    let foot_id = s.label(
        tr(T::ByAppFoot),
        TextStyle::Small,
        (PAD, foot_y, win_w - 2 * PAD, foot_h),
        p.bg,
        0,
    );
    let rows: Vec<Vec<String>> = crate::stats::app_rows()
        .into_iter()
        .map(|(exe, q)| {
            vec![
                exe,
                q.fixed.to_string(),
                q.shown_right.to_string(),
                q.shown_wrong.to_string(),
                q.undone.to_string(),
                note(verdict(q)).to_string(),
            ]
        })
        .collect();
    s.set_rows(table, &rows, None);
    ui::size_and_center(surface.hwnd, win_w, H);
    surface.enable_resize(620, 360);
    let b = Rc::new(ByApp {
        window,
        surface,
        handler: RefCell::new(None),
    });
    let weak = Rc::downgrade(&b);
    b.surface.on_relayout(move |w96, h96| {
        let Some(b) = weak.upgrade() else { return };
        let cw = (w96 - 2 * PAD).max(200);
        let th = (h96 - top_y - foot_h - 26).max(120);
        let fy = top_y + th + 12;
        let updates: [ControlRect96; 3] = [
            (title_id, (PAD, 16, cw, head_h)),
            (table, (PAD, top_y, cw, th)),
            (foot_id, (PAD, fy, cw, foot_h)),
        ];
        b.surface.move_controls(&updates);
        b.surface.set_table_col_widths(table, &col_widths(w96, ts));
    });
    ui::present(b.surface.hwnd, "by app", started);
    let weak = Rc::downgrade(&b);
    let raw = nwg::bind_raw_event_handler(&b.window.handle, 0x5254_0021, move |_h, msg, w, _| {
        const WM_CLOSE: u32 = 0x0010;
        const WM_COMMAND: u32 = 0x0111;
        let b = weak.upgrade()?;
        if msg == WM_CLOSE || (msg == WM_COMMAND && w & 0xFFFF == 2) {
            CURRENT.with(|c| c.borrow_mut().take());
            close(&b);
            return Some(0);
        }
        None
    })
    .ok();
    *b.handler.borrow_mut() = raw;
    CURRENT.with(|c| *c.borrow_mut() = Some(b));
}

fn paint(_g: &Gfx, _hdc: HDC, _rc: RECT, _page: u8) {}
