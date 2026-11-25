//! The **Fix text** window — Windows only.
//!
//! Paste a paragraph typed in the wrong layout (or take it straight from the
//! clipboard) and get it back fixed, word by word, by the same rules the hook
//! uses while you type ([`righttype::repair`]). Nothing is saved: the text
//! lives in the window's two text boxes and in short-lived strings that are
//! wiped after use, and it is gone when the window closes.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};

use native_windows_gui as nwg;
use righttype::i18n::{tr, trf, T};
use righttype::{dict, repair};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE};
use zeroize::Zeroize;

use crate::icons;
use crate::ui::{self, field, pal, rect, Gfx, Surface, TextStyle};

static OPEN: AtomicIsize = AtomicIsize::new(0);

const W: i32 = 720;
const X: i32 = 28;
const IN_H: i32 = 146;
const OUT_H: i32 = 126;
/// How many changed words the status line lists by name.
const LISTED: usize = 3;

struct Ids {
    input: u16,
    output: u16,
    fix: u16,
    paste_fix: u16,
    copy: u16,
    close: u16,
    status: u16,
}

#[derive(Clone, Copy)]
struct FixLayout {
    cw: i32,
    in_y: i32,
    in_h: i32,
    out_y: i32,
    out_h: i32,
}

struct FixerWindow {
    window: nwg::Window,
    surface: Rc<Surface>,
    ids: Ids,
    handler: RefCell<Option<nwg::EventHandler>>,
}

/// Open the Fix text window, or bring the open one forward.
pub fn open() {
    open_with(None);
}

/// Open with `text` already pasted and fixed (debug harness: screenshots).
#[cfg(debug_assertions)]
pub fn open_demo(text: &str) {
    open_with(Some(text));
}

fn open_with(initial: Option<&str>) {
    let existing = OPEN.load(Ordering::Acquire);
    if existing != 0 {
        unsafe {
            let hwnd = HWND(existing as *mut _);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    let started = std::time::Instant::now();
    ui::refresh();
    let ts = ui::text_scale_pct();
    let paste_w = righttype::ui_layout::scale_text(180, ts).max(180);
    let fix_w = righttype::ui_layout::scale_text(140, ts).max(140);
    let copy_w = righttype::ui_layout::scale_text(120, ts).max(120);
    let close_w = righttype::ui_layout::scale_text(128, ts).max(128);
    let btn_h = righttype::ui_layout::scale_text(34, ts).clamp(34, 44);
    let head_h = righttype::ui_layout::scale_text(36, ts).max(36);
    let intro_h = righttype::ui_layout::scale_text(44, ts).max(44);
    let win_w = righttype::ui_layout::scale_text(W, ts.min(125)).max(W);
    let cw = win_w - 2 * X;
    let in_y = 60 + intro_h + 30;
    let in_h = IN_H;
    let out_y = in_y + in_h + btn_h + 58;
    let out_h = OUT_H;
    let status_h = righttype::ui_layout::scale_text(52, ts).max(52);
    let bottom_h = status_h.max(btn_h);
    let win_h = out_y + out_h + bottom_h + 36;
    let layout_cell = Rc::new(std::cell::Cell::new(FixLayout {
        cw,
        in_y,
        in_h,
        out_y,
        out_h,
    }));
    let layout_paint = layout_cell.clone();

    let mut window = nwg::Window::default();
    let _ = nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW)
        .size((win_w, win_h))
        .title(tr(T::FixTitle))
        .build(&mut window);
    let surface = Surface::attach(
        &window,
        0x5254_0013,
        Box::new(move |g, hdc, rc, page| {
            paint_layout(g, hdc, rc, page, layout_paint.get());
        }),
    );
    let s = &surface;
    let p = pal();

    let head_lbl = s.label(tr(T::FixHead), TextStyle::Title, (X, 18, cw, head_h), p.bg, 0);
    let intro_lbl = s.label(tr(T::FixIntro), TextStyle::Dim, (X, 60, cw, intro_h), p.bg, 0);
    let in_lbl = s.label(
        tr(T::FixInput),
        TextStyle::BodyStrong,
        (X, in_y - 24, cw, 20),
        p.bg,
        0,
    );
    let input = s.edit("", (X + 10, in_y + 8, cw - 20, in_h - 16), 0);
    let paste_fix = s.button_icon(
        tr(T::BtnPasteFix),
        icons::PASTE,
        false,
        (X, in_y + in_h + 12, paste_w, btn_h),
        p.bg,
        0,
    );
    let fix = s.button_icon(
        tr(T::BtnFix),
        icons::TOOLS,
        true,
        (X + cw - fix_w, in_y + in_h + 12, fix_w, btn_h),
        p.bg,
        0,
    );
    let out_lbl = s.label(
        tr(T::FixOutput),
        TextStyle::BodyStrong,
        (X, out_y - 24, cw, 20),
        p.bg,
        0,
    );
    let output = s.edit("", (X + 10, out_y + 8, cw - 20, out_h - 16), 0);
    let status = s.label(
        "",
        TextStyle::Small,
        (X, out_y + out_h + 12, (cw - copy_w - close_w - 22).max(140), status_h),
        p.bg,
        0,
    );
    let copy = s.button_icon(
        tr(T::BtnCopy),
        icons::COPY,
        false,
        (X + cw - copy_w - close_w - 8, out_y + out_h + 12, copy_w, btn_h),
        p.bg,
        0,
    );
    let close = s.button_icon(
        tr(T::BtnClose),
        icons::CLOSE,
        false,
        (X + cw - close_w, out_y + out_h + 12, close_w, btn_h),
        p.bg,
        0,
    );

    ui::size_and_center(surface.hwnd, win_w, win_h);
    surface.enable_resize(560, 460);
    let hwnd_isize = surface.hwnd.0 as isize;
    let win = Rc::new(FixerWindow {
        window,
        surface,
        ids: Ids {
            input,
            output,
            fix,
            paste_fix,
            copy,
            close,
            status,
        },
        handler: RefCell::new(None),
    });
    let weak = Rc::downgrade(&win);
    win.surface.on_relayout(move |w96, h96| {
        let Some(win) = weak.upgrade() else { return };
        let cw = (w96 - 2 * X).max(200);
        let avail_boxes = (h96 - in_y - btn_h - bottom_h - 94).max(160);
        let ih = (avail_boxes * 54 / 100).max(80);
        let oh = (avail_boxes - ih).max(80);
        let oy = in_y + ih + btn_h + 58;
        layout_cell.set(FixLayout {
            cw,
            in_y,
            in_h: ih,
            out_y: oy,
            out_h: oh,
        });
        let updates: [ui::ControlRect96; 11] = [
            (head_lbl, (X, 18, cw, head_h)),
            (intro_lbl, (X, 60, cw, intro_h)),
            (in_lbl, (X, in_y - 24, cw, 20)),
            (input, (X + 10, in_y + 8, cw - 20, ih - 16)),
            (paste_fix, (X, in_y + ih + 12, paste_w, btn_h)),
            (fix, (X + cw - fix_w, in_y + ih + 12, fix_w, btn_h)),
            (out_lbl, (X, oy - 24, cw, 20)),
            (output, (X + 10, oy + 8, cw - 20, oh - 16)),
            (status, (X, oy + oh + 12, (cw - copy_w - close_w - 22).max(140), status_h)),
            (copy, (X + cw - copy_w - close_w - 8, oy + oh + 12, copy_w, btn_h)),
            (close, (X + cw - close_w, oy + oh + 12, close_w, btn_h)),
        ];
        win.surface.move_controls(&updates);
    });
    if let Some(text) = initial {
        win.surface.set_text(win.ids.input, text);
        fix_into_output(&win, text);
    }
    if let Some(h) = win.window.handle.hwnd() {
        crate::ui::present(HWND(h as _), "fix text", started);
    } else {
        win.window.set_visible(true);
    }
    OPEN.store(hwnd_isize, Ordering::Release);

    let weak = Rc::downgrade(&win);
    win.surface.on_click(move |id| {
        if let Some(win) = weak.upgrade() {
            clicked(&win, id);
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

fn clicked(win: &Rc<FixerWindow>, id: u16) {
    let ids = &win.ids;
    let s = &win.surface;
    if id == ids.fix {
        let mut text = s.text_of(ids.input);
        fix_into_output(win, &text);
        text.zeroize();
    } else if id == ids.paste_fix {
        match unsafe { crate::clipboard::get_text() } {
            Some(mut text) => {
                s.set_text(ids.input, &text);
                fix_into_output(win, &text);
                text.zeroize();
            }
            None => s.set_text(ids.status, tr(T::ErrClipboardEmpty)),
        }
    } else if id == ids.copy {
        let mut text = s.text_of(ids.output);
        let ok = !text.is_empty() && unsafe { crate::clipboard::set_text(&text) };
        text.zeroize();
        s.set_text(
            ids.status,
            tr(if ok {
                T::FixCopied
            } else {
                T::ErrClipboardBusy
            }),
        );
    } else if id == ids.close {
        finish(win);
    }
}

/// Fix `text` and show the result, with a line saying what changed.
fn fix_into_output(win: &FixerWindow, text: &str) {
    let s = &win.surface;
    let mut repaired = repair::repair(text, dict::english(), dict::thai());
    // Edit controls want CRLF; keep whatever line breaks came in, but turn a
    // bare LF into CRLF so lines do not run together.
    let mut shown = repaired.text.replace("\r\n", "\n").replace('\n', "\r\n");
    s.set_text(win.ids.output, &shown);
    shown.zeroize();
    let n = repaired.changes.len();
    let mut status = if n == 0 {
        tr(T::FixNothing).to_string()
    } else {
        let listed: Vec<String> = repaired
            .changes
            .iter()
            .take(LISTED)
            .map(|c| format!("{} → {}", c.original, c.fixed))
            .collect();
        let more = if n > LISTED { ", …" } else { "" };
        format!(
            "{} {}{more}",
            trf(T::FixChanged, &[("n", &n.to_string())]),
            listed.join(", ")
        )
    };
    s.set_text(win.ids.status, &status);
    status.zeroize();
    repaired.text.zeroize();
    for change in repaired.changes.iter_mut() {
        change.original.zeroize();
        change.fixed.zeroize();
    }
    if n > 0 {
        crate::stats::record_manual_n(n as u64);
    }
}

fn finish(win: &Rc<FixerWindow>) {
    let my = win.surface.hwnd.0 as isize;
    let _ = OPEN.compare_exchange(my, 0, Ordering::AcqRel, Ordering::Acquire);
    // Do not leave the text in the controls' memory longer than needed.
    win.surface.set_text(win.ids.input, "");
    win.surface.set_text(win.ids.output, "");
    win.surface.set_text(win.ids.status, "");
    win.surface.detach();
    if let Some(h) = win.handler.borrow_mut().take() {
        nwg::unbind_event_handler(&h);
    }
    win.window.close();
}

fn paint_layout(g: &Gfx, _hdc: HDC, _rc: RECT, _page: u8, lay: FixLayout) {
    field(g, rect(X, lay.in_y, lay.cw, lay.in_h));
    field(g, rect(X, lay.out_y, lay.cw, lay.out_h));
}
