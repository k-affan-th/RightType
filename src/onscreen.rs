//! Keys shown on screen (2.3 C8) — Windows only. What may be shown is in
//! [`righttype::keycast`]: shortcuts and keys that type nothing, never
//! letters; the keyboard hook shows nothing in password fields and apps on
//! the safety list. Unlike RightType's own hints, this caption is left in
//! screen recordings and sharing: that is what it is for. Off unless
//! turned on; nothing is kept once it fades.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use native_windows_gui as nwg;
use righttype::d2d::{self, Align, FontFace, LayeredD2d, VAlign};
use righttype::motion;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, KillTimer, SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
};

use crate::ui;

/// How long the caption stays after the last key.
const HOLD_MS: u32 = 2000;
/// Keys shown at once, newest last.
const MAX: usize = 3;
const INK: ui::Rgb = 0xF5F5F7;
const FILL: ui::Rgb = 0x222226;
const RIM: ui::Rgb = 0x464652;
const TIMER_HOLD: usize = 1;

static ON: AtomicBool = AtomicBool::new(false);
static HOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(HOLD_MS);
static VSYNC_PENDING: OnceLock<Arc<AtomicBool>> = OnceLock::new();

fn vsync_pending() -> &'static Arc<AtomicBool> {
    VSYNC_PENDING.get_or_init(|| Arc::new(AtomicBool::new(false)))
}

pub fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

pub fn set_enabled(on: bool) {
    ON.store(on, Ordering::Relaxed);
    if !on {
        hide();
    }
}

struct Cast {
    window: nwg::Window,
    hwnd: HWND,
    layered: Option<LayeredD2d>,
    x: i32,
    y: i32,
    alpha: u8,
    fade: Option<(motion::Phase, std::time::Instant)>,
    _handler: Option<nwg::RawEventHandler>,
}

thread_local! {
    static CAST: RefCell<Option<Cast>> = const { RefCell::new(None) };
    /// What is shown: each key and how many times in a row.
    static SHOWN: RefCell<Vec<(String, u32)>> = const { RefCell::new(Vec::new()) };
    static PENDING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Show `label` (from the keyboard hook: the window is touched after the
/// hook returns).
pub fn show(label: String) {
    PENDING.with(|p| *p.borrow_mut() = Some(label));
    unsafe extern "system" fn fire(_: HWND, _: u32, id: usize, _: u32) {
        let _ = KillTimer(None, id);
        if let Some(label) = PENDING.with(|p| p.borrow_mut().take()) {
            show_now(label);
        }
    }
    unsafe {
        SetTimer(None, 0, 1, Some(fire));
    }
}

/// Show what is waiting now (debug renders).
#[cfg(debug_assertions)]
pub fn flush() {
    HOLD.store(60_000, Ordering::Relaxed);
    if let Some(label) = PENDING.with(|p| p.borrow_mut().take()) {
        show_now(label);
    }
}

fn ensure() -> Option<HWND> {
    if let Some(h) = CAST.with(|c| c.borrow().as_ref().map(|c| c.hwnd)) {
        return Some(h);
    }
    let mut window = nwg::Window::default();
    // Topmost, off the taskbar, never activated, layered, and clicks go
    // through to what is under it.
    const EX: u32 = 0x0000_0008 | 0x0000_0080 | 0x0800_0000 | 0x0008_0000 | 0x0000_0020;
    nwg::Window::builder()
        .flags(nwg::WindowFlags::POPUP)
        .ex_flags(EX)
        .size((ui::px(300), ui::px(64)))
        .position((-4000, -4000))
        .title("")
        .build(&mut window)
        .ok()?;
    let hwnd = HWND(window.handle.hwnd()? as _);
    let handler = nwg::bind_raw_event_handler(&window.handle, 0x5254_001F, |h, msg, w, _| {
        const WM_TIMER: u32 = 0x0113;
        if msg == WM_TIMER && w == TIMER_HOLD {
            unsafe {
                let _ = KillTimer(HWND(h as _), TIMER_HOLD);
            }
            start_fade_out();
            return Some(0);
        }
        if msg == ui::WM_APP_VSYNC {
            vsync_pending().store(false, Ordering::Release);
            tick_fade();
            return Some(0);
        }
        None
    })
    .ok();
    CAST.with(|c| {
        *c.borrow_mut() = Some(Cast {
            window,
            hwnd,
            layered: None,
            x: 0,
            y: 0,
            alpha: 255,
            fade: None,
            _handler: handler,
        })
    });
    Some(hwnd)
}

fn start_fade_out() {
    let hwnd = CAST.with(|c| {
        let mut borrow = c.borrow_mut();
        let cast = borrow.as_mut()?;
        if !ui::animations_on() {
            return Some((cast.hwnd, false));
        }
        cast.fade = Some((motion::Phase::Exit, std::time::Instant::now()));
        Some((cast.hwnd, true))
    });
    match hwnd {
        Some((_, false)) => hide(),
        Some((h, true)) => ui::vsync_subscribe_external(h, vsync_pending()),
        None => {}
    }
}

fn tick_fade() {
    let mut done_action: Option<(HWND, bool)> = None;
    CAST.with(|c| {
        let mut borrow = c.borrow_mut();
        let Some(cast) = borrow.as_mut() else {
            return;
        };
        let Some((phase, since)) = cast.fade else {
            done_action = Some((cast.hwnd, false));
            return;
        };
        let elapsed = since.elapsed().as_millis().min(u32::MAX as u128) as u32;
        let f = motion::frame(phase, elapsed);
        cast.alpha = f.alpha;
        let dy = if phase == motion::Phase::Enter {
            ui::px(f.drop_px.round() as i32)
        } else {
            0
        };
        if let Some(surf) = cast.layered.as_ref() {
            surf.present(cast.hwnd, cast.x, cast.y + dy, f.alpha);
        }
        if f.done {
            cast.fade = None;
            done_action = Some((cast.hwnd, phase == motion::Phase::Exit));
        }
    });
    if let Some((h, exit_done)) = done_action {
        ui::vsync_unsubscribe_external(h);
        if exit_done {
            hide();
        }
    }
}

fn show_now(label: String) {
    if !enabled() {
        return;
    }
    ui::refresh();
    crate::hook::e2e_trace(format!("keys on screen: {label}"));
    SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        match s.last_mut() {
            Some((last, n)) if *last == label => *n += 1,
            _ => s.push((label, 1)),
        }
        let extra = s.len().saturating_sub(MAX);
        s.drain(..extra);
    });
    let Some(hwnd) = ensure() else {
        return;
    };
    let text = line();
    let wa = ui::work_area(unsafe {
        windows::Win32::Graphics::Gdi::MonitorFromWindow(
            GetForegroundWindow(),
            windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
        )
    });
    let wa_w = (wa.right - wa.left).max(ui::px(240));
    let font_px = ui::text_px(18).max(ui::px(18)) as f32;
    let shadow = ui::px(10);
    let pad_x = ui::px(22);
    let pad_y = ui::px(10);
    let max_text_w = (wa_w - ui::px(48) - shadow * 2 - pad_x * 2).max(120) as f32;
    let (tw, th) = d2d::measure_text(&text, font_px, FontFace::BodyBold, max_text_w, false);
    let card_w = (tw.ceil() as i32 + pad_x * 2).clamp(ui::px(160), wa_w - ui::px(32));
    let card_h = (th.ceil() as i32 + pad_y * 2).max(ui::px(44));
    let win_w = card_w + shadow * 2;
    let win_h = card_h + shadow * 2;
    let x = wa.left + ((wa.right - wa.left) - win_w) / 2;
    let y = wa.bottom - win_h - ui::px(64);
    let animate = ui::animations_on();
    let first_fade = animate.then(|| {
        let f = motion::frame(motion::Phase::Enter, 0);
        (motion::Phase::Enter, f)
    });
    let alpha = first_fade.map(|(_, f)| f.alpha).unwrap_or(255);
    let drop = first_fade
        .map(|(_, f)| ui::px(f.drop_px.round() as i32))
        .unwrap_or(0);

    let presented = CAST.with(|c| {
        let mut borrow = c.borrow_mut();
        let Some(cast) = borrow.as_mut() else {
            return false;
        };
        if cast.layered.is_none() {
            cast.layered = LayeredD2d::new(win_w, win_h);
        }
        let Some(surf) = cast.layered.as_mut() else {
            return false;
        };
        if !surf.resize(win_w, win_h) {
            return false;
        }
        let Some(mut canvas) = surf.begin(true) else {
            return false;
        };
        let radius = card_h as f32 * 0.5;
        canvas.soft_shadow_round(
            shadow as f32,
            shadow as f32,
            card_w as f32,
            card_h as f32,
            radius,
            4.0,
            7.0,
            42,
        );
        canvas.fill_and_stroke_round(
            shadow as f32,
            shadow as f32,
            card_w as f32,
            card_h as f32,
            radius,
            FILL,
            238,
            RIM,
            220,
            1.0,
        );
        canvas.draw_text(
            &text,
            (shadow + pad_x) as f32,
            shadow as f32,
            (card_w - pad_x * 2) as f32,
            card_h as f32,
            font_px,
            FontFace::BodyBold,
            INK,
            255,
            Align::Center,
            VAlign::Center,
            false,
            true,
        );
        if !canvas.finish() {
            return false;
        }
        cast.x = x;
        cast.y = y;
        cast.alpha = alpha;
        cast.fade = first_fade.map(|(ph, _)| (ph, std::time::Instant::now()));
        surf.present(hwnd, x, y + drop, alpha)
    });
    if !presented {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_HOLD, HOLD.load(Ordering::Relaxed), None);
    }
    if first_fade.is_some() {
        ui::vsync_subscribe_external(hwnd, vsync_pending());
    } else {
        ui::vsync_unsubscribe_external(hwnd);
    }
    let _ = &CAST;
}

fn hide() {
    SHOWN.with(|s| s.borrow_mut().clear());
    CAST.with(|c| {
        if let Some(cast) = c.borrow_mut().as_mut() {
            cast.fade = None;
            ui::vsync_unsubscribe_external(cast.hwnd);
            unsafe {
                let _ = KillTimer(cast.hwnd, TIMER_HOLD);
                let _ = ShowWindow(cast.hwnd, SW_HIDE);
            }
            let _ = &cast.window;
        }
    });
}

/// The keys shown, as one line: `Ctrl+C   Ctrl+V ×2`.
fn line() -> String {
    SHOWN.with(|s| {
        s.borrow()
            .iter()
            .map(|(k, n)| {
                if *n > 1 {
                    format!("{k} ×{n}")
                } else {
                    k.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("    ")
    })
}
