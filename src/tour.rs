//! The tour — Windows only.
//!
//! A few short chapters that walk through the Settings window: the window is
//! dimmed, an anti-aliased hole is cut around the real target controls via
//! Direct2D, and a small scaled window beside it explains what they do, with
//! Back, Next and Skip. Settings navigates deterministically via
//! `settings::tour_highlight_rect` + `WM_NAVIGATE_PAGE` and scrolls any off-screen
//! target into view automatically.

use std::cell::RefCell;
use std::rc::Rc;

use native_windows_gui as nwg;
use righttype::i18n::{tr, trf, T};
use righttype::ui_layout;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, FindWindowW, GetWindowRect, SetWindowPos, HMENU, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, WINDOW_EX_STYLE, WINDOW_STYLE,
};

use crate::icons;
use crate::ui::{self, pal, Surface, TextStyle};

/// The chapters, in the order the tour offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chapter {
    /// Fixing wrong-layout text: the modes, the off switch, the hotkeys.
    Fixing,
    /// Your words, your short codes, a mode for each app.
    Yours,
    /// The keyboard tools and the health check.
    Keyboard,
    /// What it never does, and updates.
    Privacy,
}

impl Chapter {
    pub const ALL: [Chapter; 4] = [
        Chapter::Fixing,
        Chapter::Yours,
        Chapter::Keyboard,
        Chapter::Privacy,
    ];
}

struct Step {
    /// Target page (`1..=8`) in Settings (`settings::PAGE_*`).
    page: u8,
    /// Optional sub-tab on `PAGE_WORDS` (`0` = Learned, `1` = Snippets, `2` = Apps).
    tab: Option<usize>,
    /// Target control group slot on that page/tab (`settings::tour_highlight_rect`).
    slot: u8,
    title: T,
    body: T,
}

const FIXING: &[Step] = &[
    Step {
        page: 1,
        tab: None,
        slot: 0,
        title: T::TourA1Title,
        body: T::TourA1Body,
    },
    Step {
        page: 1,
        tab: None,
        slot: 1,
        title: T::TourA2Title,
        body: T::TourA2Body,
    },
    Step {
        page: 3,
        tab: None,
        slot: 0,
        title: T::TourA3Title,
        body: T::TourA3Body,
    },
];

const YOURS: &[Step] = &[
    Step {
        page: 5,
        tab: Some(0),
        slot: 0,
        title: T::TourB1Title,
        body: T::TourB1Body,
    },
    Step {
        page: 5,
        tab: Some(1),
        slot: 0,
        title: T::TourB2Title,
        body: T::TourB2Body,
    },
    Step {
        page: 5,
        tab: Some(2),
        slot: 0,
        title: T::TourB3Title,
        body: T::TourB3Body,
    },
];

const KEYBOARD: &[Step] = &[
    Step {
        page: 6,
        tab: None,
        slot: 0,
        title: T::TourC1Title,
        body: T::TourC1Body,
    },
    Step {
        page: 6,
        tab: None,
        slot: 1,
        title: T::TourC2Title,
        body: T::TourC2Body,
    },
];

const PRIVACY: &[Step] = &[
    Step {
        page: 7,
        tab: None,
        slot: 0,
        title: T::TourD1Title,
        body: T::TourD1Body,
    },
    Step {
        page: 7,
        tab: None,
        slot: 1,
        title: T::TourD2Title,
        body: T::TourD2Body,
    },
];

fn steps(chapter: Chapter) -> &'static [Step] {
    match chapter {
        Chapter::Fixing => FIXING,
        Chapter::Yours => YOURS,
        Chapter::Keyboard => KEYBOARD,
        Chapter::Privacy => PRIVACY,
    }
}

// --------------------------------------------------------------- the dimming

/// A layered Direct2D curtain over the window being toured: dark, with an
/// anti-aliased rounded cutout and accent ring around the spotlight controls.
struct Dim {
    hwnd: HWND,
    surf: RefCell<Option<righttype::d2d::LayeredD2d>>,
}

impl Dim {
    fn new() -> Option<Dim> {
        if !righttype::d2d::init() {
            return None;
        }
        const WS_POPUP: u32 = 0x8000_0000;
        const WS_EX_TOPMOST: u32 = 0x8;
        const WS_EX_TRANSPARENT: u32 = 0x20;
        const WS_EX_TOOLWINDOW: u32 = 0x80;
        const WS_EX_LAYERED: u32 = 0x8_0000;
        const WS_EX_NOACTIVATE: u32 = 0x800_0000;
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(
                    WS_EX_TOPMOST
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOOLWINDOW
                        | WS_EX_LAYERED
                        | WS_EX_NOACTIVATE,
                ),
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(WS_POPUP),
                0,
                0,
                1,
                1,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).unwrap_or_default(),
                None,
            )
        }
        .ok()?;
        Some(Dim {
            hwnd,
            surf: RefCell::new(None),
        })
    }

    /// Cover `over` (screen pixels), with an anti-aliased cutout at `hole` (screen pixels).
    fn show(&self, over: RECT, hole: Option<RECT>) {
        let (w, h) = (over.right - over.left, over.bottom - over.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let mut slot = self.surf.borrow_mut();
        let needs_new = slot
            .as_ref()
            .map_or(true, |s| s.width() != w || s.height() != h);
        if needs_new {
            if let Some(existing) = slot.as_mut() {
                if !existing.resize(w, h) {
                    *slot = righttype::d2d::LayeredD2d::new(w, h);
                }
            } else {
                *slot = righttype::d2d::LayeredD2d::new(w, h);
            }
        }
        let Some(surf) = slot.as_mut() else {
            return;
        };

        if let Some(mut c) = surf.begin(true) {
            c.fill_rect(0.0, 0.0, w as f32, h as f32, 0x0E_10_14, 0xB4);
            let _ = c.finish();
        }
        if let Some(hole) = hole {
            let (x, y) = ((hole.left - over.left) as f32, (hole.top - over.top) as f32);
            let (hw, hh) = (
                (hole.right - hole.left) as f32,
                (hole.bottom - hole.top) as f32,
            );
            let radius = ui::pxf(8.0);
            surf.punch_round_hole(x, y, hw, hh, radius);
            if let Some(mut c) = surf.begin(false) {
                c.stroke_round(x, y, hw, hh, radius, ui::pxf(2.0).max(1.5), pal().accent, 255);
                let _ = c.finish();
            }
        }
        surf.present(self.hwnd, over.left, over.top, 255);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                over.left,
                over.top,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

impl Drop for Dim {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

// ------------------------------------------------------------ the explaining

fn callout_dims() -> (i32, i32) {
    let ts = ui::text_scale_pct();
    let w = ui_layout::scale_text(412, ts).clamp(412, 580);
    let h = ui_layout::scale_text(240, ts).clamp(240, 360);
    (w, h)
}

const PAD: i32 = 22;

struct Callout {
    window: nwg::Window,
    surface: Rc<Surface>,
    handler: RefCell<Option<nwg::EventHandler>>,
    count: u16,
    title: u16,
    body: u16,
    back: u16,
    next: u16,
    skip: u16,
}

struct Running {
    chapter: Chapter,
    at: usize,
    callout: Rc<Callout>,
    dim: Option<Dim>,
}

thread_local! {
    static TOUR: RefCell<Option<Running>> = const { RefCell::new(None) };
}

/// Begin `chapter` (opening Settings if it is not open).
pub fn start(chapter: Chapter) {
    end();
    ui::refresh();
    let started = std::time::Instant::now();
    let (cw, ch) = callout_dims();
    let ts = ui::text_scale_pct();
    let btn_h = ui_layout::scale_text(34, ts).clamp(34, 48);
    let skip_w = ui_layout::scale_text(110, ts).clamp(110, 154);
    let next_w = ui_layout::scale_text(118, ts).clamp(118, 162);
    let back_w = ui_layout::scale_text(98, ts).clamp(98, 138);
    let mut window = nwg::Window::default();
    let _ = nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW)
        .size((cw, ch))
        .title(tr(T::TourTitle))
        .topmost(true)
        .build(&mut window);
    let surface = Surface::attach(&window, 0x5254_0030, Box::new(|_g, _hdc, _rc, _page| {}));
    let s = &surface;
    let p = pal();
    let count_h = ui_layout::scale_text(18, ts).max(18);
    let title_h = ui_layout::scale_text(30, ts).max(30);
    let foot_y = ch - PAD - btn_h;
    let body_y = 16 + count_h + 4 + title_h + 6;
    let body_h = (foot_y - 10 - body_y).max(52);
    let count = s.label("", TextStyle::Small, (PAD, 16, cw - 2 * PAD, count_h), p.bg, 0);
    let title = s.label("", TextStyle::Subtitle, (PAD, 16 + count_h + 4, cw - 2 * PAD, title_h), p.bg, 0);
    let body = s.label("", TextStyle::Dim, (PAD, body_y, cw - 2 * PAD, body_h), p.bg, 0);
    let skip = s.button_icon(
        tr(T::BtnTourSkip),
        icons::CLOSE,
        false,
        (PAD, foot_y, skip_w, btn_h),
        p.bg,
        0,
    );
    let back = s.button_icon(
        tr(T::BtnTourBack),
        icons::BACK,
        false,
        (cw - PAD - next_w - 8 - back_w, foot_y, back_w, btn_h),
        p.bg,
        0,
    );
    let next = s.button_icon(
        tr(T::BtnTourNext),
        icons::CHEVRON,
        true,
        (cw - PAD - next_w, foot_y, next_w, btn_h),
        p.bg,
        0,
    );
    ui::size_and_center(surface.hwnd, cw, ch);
    let callout = Rc::new(Callout {
        window,
        surface,
        handler: RefCell::new(None),
        count,
        title,
        body,
        back,
        next,
        skip,
    });
    if let Some(h) = callout.window.handle.hwnd() {
        ui::present(HWND(h as _), "tour", started);
    } else {
        callout.window.set_visible(true);
    }

    callout.surface.on_click(move |id| {
        let (at, last) = TOUR.with(|t| {
            t.borrow()
                .as_ref()
                .map(|r| (r.at, steps(r.chapter).len() - 1))
                .unwrap_or((0, 0))
        });
        let (back, next, skip) = TOUR.with(|t| {
            t.borrow()
                .as_ref()
                .map(|r| (r.callout.back, r.callout.next, r.callout.skip))
                .unwrap_or((0, 0, 0))
        });
        if id == skip {
            end();
        } else if id == next {
            if at >= last {
                match Chapter::ALL.iter().position(|c| *c == chapter) {
                    Some(n) if n + 1 < Chapter::ALL.len() => start(Chapter::ALL[n + 1]),
                    _ => end(),
                }
            } else {
                go_to(at + 1);
            }
        } else if id == back && at > 0 {
            go_to(at - 1);
        }
    });
    let for_close = callout.clone();
    let handler =
        nwg::full_bind_event_handler(&callout.window.handle, move |evt, _data, handle| {
            if matches!(evt, nwg::Event::OnWindowClose) && handle == for_close.window.handle {
                end();
            }
        });
    *callout.handler.borrow_mut() = Some(handler);

    TOUR.with(|t| {
        *t.borrow_mut() = Some(Running {
            chapter,
            at: 0,
            callout,
            dim: Dim::new(),
        })
    });
    go_to(0);
}

/// Leave the tour: the dimming and the explaining window go.
pub fn end() {
    let running = TOUR.with(|t| t.borrow_mut().take());
    let Some(running) = running else {
        return;
    };
    drop(running.dim);
    let callout = running.callout;
    callout.surface.detach();
    if let Some(h) = callout.handler.borrow_mut().take() {
        nwg::unbind_event_handler(&h);
    }
    callout.window.close();
}

/// Show step `i` of the running chapter.
pub(crate) fn go_to(i: usize) {
    let Some((chapter, callout)) = TOUR.with(|t| {
        t.borrow_mut().as_mut().map(|r| {
            r.at = i;
            (r.chapter, r.callout.clone())
        })
    }) else {
        return;
    };
    let list = steps(chapter);
    let step = &list[i];
    let hole = crate::settings::tour_highlight_rect(step.page, step.tab, step.slot);
    let Some(settings) = find_settings() else {
        end();
        return;
    };
    let over = frame_rect(settings);
    TOUR.with(|t| {
        if let Some(r) = t.borrow().as_ref() {
            if let Some(dim) = &r.dim {
                dim.show(over, hole.map(|h| grow(h, ui::px(6), over)));
            }
        }
    });

    let s = &callout.surface;
    s.set_text(
        callout.count,
        &trf(
            T::TourStepOf,
            &[
                ("n", &(i + 1).to_string()),
                ("total", &list.len().to_string()),
            ],
        ),
    );
    s.set_text(callout.title, tr(step.title));
    s.set_text(callout.body, tr(step.body));
    s.set_text(
        callout.next,
        tr(
            if i + 1 == list.len() && chapter == Chapter::ALL[Chapter::ALL.len() - 1] {
                T::BtnTourDone
            } else {
                T::BtnTourNext
            },
        ),
    );
    place(
        callout.surface.hwnd,
        hole.map(|h| grow(h, ui::px(6), over)),
        over,
    );
    unsafe {
        let _ = SetWindowPos(
            callout.surface.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                | SWP_NOACTIVATE,
        );
    }
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
            callout.surface.hwnd_of(callout.back),
            if i == 0 {
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE
            } else {
                windows::Win32::UI::WindowsAndMessaging::SW_SHOW
            },
        );
    }
    ui::redraw_all(callout.surface.hwnd);
}

// ------------------------------------------------------------------- helpers

fn find_settings() -> Option<HWND> {
    if let Some(hwnd) = crate::settings::hwnd() {
        return Some(hwnd);
    }
    let title: Vec<u16> = format!("{}\0", tr(T::SettingsTitle))
        .encode_utf16()
        .collect();
    let hwnd = unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) }.ok()?;
    (!hwnd.0.is_null()).then_some(hwnd)
}

fn frame_rect(hwnd: HWND) -> RECT {
    let mut rc = RECT::default();
    let got = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rc as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if got.is_ok() && rc.right > rc.left && rc.bottom > rc.top {
        rc
    } else {
        window_rect(hwnd)
    }
}

fn window_rect(hwnd: HWND) -> RECT {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rc);
    }
    rc
}

/// `r` grown by `by` on every side, kept inside `within`.
fn grow(r: RECT, by: i32, within: RECT) -> RECT {
    RECT {
        left: (r.left - by).max(within.left + 2),
        top: (r.top - by).max(within.top + 2),
        right: (r.right + by).min(within.right - 2),
        bottom: (r.bottom + by).min(within.bottom - 2),
    }
}

fn overlaps(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

/// Put the explaining window beside the hole (below, above, right of or left
/// of it, the first that fits on the screen without covering it), or at the
/// right of the toured window when there is no hole.
fn place(callout: HWND, hole: Option<RECT>, over: RECT) {
    let me = window_rect(callout);
    let (w, h) = (me.right - me.left, me.bottom - me.top);
    let wa = unsafe { ui::work_area(MonitorFromRect(&over, MONITOR_DEFAULTTONEAREST)) };
    let gap = ui::px(14);
    let fits = |x: i32, y: i32| {
        let r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        r.left >= wa.left && r.top >= wa.top && r.right <= wa.right && r.bottom <= wa.bottom
    };
    let (mut x, mut y) = (
        wa.left + ((wa.right - wa.left) - w) / 2,
        wa.top + ((wa.bottom - wa.top) - h) / 2,
    );
    if let Some(hole) = hole {
        let cx = (hole.left + (hole.right - hole.left) / 2 - w / 2)
            .clamp(wa.left, (wa.right - w).max(wa.left));
        let candidates = [
            (cx, hole.bottom + gap),
            (cx, hole.top - gap - h),
            (hole.right + gap, hole.top),
            (hole.left - gap - w, hole.top),
        ];
        let chosen = candidates.iter().find(|&&(px, py)| {
            fits(px, py)
                && !overlaps(
                    RECT {
                        left: px,
                        top: py,
                        right: px + w,
                        bottom: py + h,
                    },
                    hole,
                )
        });
        if let Some(&(px, py)) = chosen {
            (x, y) = (px, py);
        } else {
            x = if hole.left > over.left + (over.right - over.left) / 2 {
                over.left + gap
            } else {
                over.right - w - gap
            };
            y = (over.bottom - h - gap).max(wa.top);
        }
    }
    unsafe {
        let _ = SetWindowPos(
            callout,
            HWND_TOPMOST,
            x.clamp(wa.left, (wa.right - w).max(wa.left)),
            y.clamp(wa.top, (wa.bottom - h).max(wa.top)),
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_has_its_words_and_valid_settings_target() {
        for chapter in Chapter::ALL {
            let list = steps(chapter);
            assert!(!list.is_empty(), "{chapter:?}");
            for step in list {
                assert!(!tr(step.title).is_empty() && !tr(step.body).is_empty());
                assert!((1..=8).contains(&step.page), "invalid page {}", step.page);
                if step.page == 5 {
                    assert!(step.tab.is_some_and(|t| t <= 2));
                }
            }
        }
    }

    #[test]
    fn a_hole_never_leaves_the_window_it_dims() {
        let over = RECT {
            left: 100,
            top: 100,
            right: 500,
            bottom: 400,
        };
        let hole = RECT {
            left: 90,
            top: 95,
            right: 510,
            bottom: 410,
        };
        let g = grow(hole, 6, over);
        assert!(
            g.left >= over.left
                && g.top >= over.top
                && g.right <= over.right
                && g.bottom <= over.bottom
        );
    }
}
