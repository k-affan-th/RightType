//! First-run welcome + anytime hotkeys help — Windows only.
//!
//! One small window, and the one place RightType asks for attention: what it
//! does (with a live example), the hotkeys, the current mode, and a single
//! button. Shown automatically on first launch (config `onboarded`) and
//! reopenable from the tray menu, where it lists every hotkey.

use std::cell::RefCell;
use std::rc::Rc;

use native_windows_gui as nwg;
use righttype::hotkeys::Action;
use righttype::i18n::{tr, trf, T};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::HDC;

use crate::icons;
use crate::settings::hotkey_rows;
use crate::ui::{self, card, divider, field, pal, rect, Gfx, Surface, TextStyle};
use crate::{config, hook};

const W: i32 = 560;
const X: i32 = 32;
const ROW: i32 = 46;

struct Welcome {
    window: nwg::Window,
    surface: Rc<Surface>,
    handler: RefCell<Option<nwg::EventHandler>>,
    /// First run only: polls the try-it box so the result can be shown live.
    #[allow(deprecated)]
    timer: RefCell<Option<nwg::Timer>>,
}

/// Vertical layout shared by the controls and the background painter.
#[derive(Clone, Copy)]
struct Layout {
    w: i32,
    cw: i32,
    row: i32,
    example_y: Option<i32>,
    example_h: i32,
    field_y: i32,
    field_h: i32,
    lang_w: i32,
    tour_w: i32,
    start_w: i32,
    btn_h: i32,
    keys_y: i32,
    rows: usize,
    startup_y: Option<i32>,
    startup_h: i32,
    foot_y: i32,
    height: i32,
}

fn default_startup_checked(already_enabled: bool, packaged: bool) -> bool {
    already_enabled || packaged
}

fn layout(first_run: bool) -> Layout {
    use righttype::ui_layout::scale_text;
    let ts = ui::text_scale_pct();
    let w = scale_text(W, ts.min(135)).max(W);
    let cw = w - 2 * X;
    let row = scale_text(ROW, ts).max(ROW);
    let lang_w = scale_text(80, ts).max(80);
    let tour_w = scale_text(214, ts).max(214);
    let start_w = scale_text(150, ts).max(150);
    let btn_h = scale_text(36, ts).max(36);
    if first_run {
        // Language switch row, headline, sub, keyboards line, then the example.
        let example_y = scale_text(196, ts.min(125)).max(196);
        let example_h = scale_text(72, ts).max(72);
        let field_y = example_y + example_h + scale_text(32, ts).max(32);
        let field_h = scale_text(38, ts).max(38);
        let keys_y = field_y + field_h + scale_text(78, ts).max(78);
        let rows = 4;
        let startup_y = keys_y + rows as i32 * row + 8 + 12;
        let startup_h = scale_text(64, ts).max(64);
        let foot_y = startup_y + startup_h + 14;
        Layout {
            w,
            cw,
            row,
            example_y: Some(example_y),
            example_h,
            field_y,
            field_h,
            lang_w,
            tour_w,
            start_w,
            btn_h,
            keys_y,
            rows,
            startup_y: Some(startup_y),
            startup_h,
            foot_y,
            height: foot_y + 56 + btn_h + 28,
        }
    } else {
        let keys_y = scale_text(84, ts.min(125)).max(84);
        let rows = hotkey_rows().len();
        let foot_y = keys_y + rows as i32 * row + 8 + 20;
        Layout {
            w,
            cw,
            row,
            example_y: None,
            example_h: 0,
            field_y: 0,
            field_h: 0,
            lang_w,
            tour_w,
            start_w,
            btn_h,
            keys_y,
            rows,
            startup_y: None,
            startup_h: 0,
            foot_y,
            height: foot_y + 36 + btn_h + 24,
        }
    }
}

/// Show the welcome/help window. `first_run` picks the introduction; closing
/// it then records that onboarding is done.
pub fn show(first_run: bool) {
    show_inner(first_run, None);
}

fn show_inner(first_run: bool, startup_choice: Option<bool>) {
    let started = std::time::Instant::now();
    if first_run && hook::mode() != hook::Mode::Auto {
        // A fresh install starts in Auto, so the try-it box below fixes the
        // word at once. Settings and Ctrl+CapsLock change it anytime; the
        // choice is saved when the welcome window closes.
        hook::set_mode(hook::Mode::Auto);
    }
    ui::refresh();
    let lay = layout(first_run);
    let mut window = nwg::Window::default();
    let _ = nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW)
        .size((lay.w, lay.height))
        .title(tr(if first_run {
            T::WelcomeTitle
        } else {
            T::HelpTitle
        }))
        .build(&mut window);

    let surface = Surface::attach(
        &window,
        0x5254_0011,
        Box::new(move |g, hdc, rc, _| paint(g, hdc, rc, &lay)),
    );
    let s = &surface;
    let p = pal();

    let mut lang_en = None;
    let mut lang_th = None;
    let mut try_edit = None;
    let mut try_result = None;
    if let Some(example_y) = lay.example_y {
        // Interface language: preselected from Windows, one tap to change.
        let th_on = righttype::i18n::lang() == righttype::i18n::Lang::Th;
        lang_en = Some(s.button_icon(
            "English",
            '\0',
            !th_on,
            (X + lay.cw - 2 * lay.lang_w - 4, 12, lay.lang_w, 32),
            p.bg,
            0,
        ));
        lang_th = Some(s.button_icon(
            "ไทย",
            '\0',
            th_on,
            (X + lay.cw - lay.lang_w, 12, lay.lang_w, 32),
            p.bg,
            0,
        ));
        s.label(
            tr(T::WelcomeHeadline),
            TextStyle::Title,
            (X, 52, lay.cw, 44),
            p.bg,
            0,
        );
        s.label(tr(T::WelcomeSub), TextStyle::Dim, (X, 102, lay.cw, 48), p.bg, 0);
        let (thai, english) = crate::health::keyboard_counts();
        let kb = format!(
            "{} {thai} · {} {english}",
            tr(T::HealthThai),
            tr(T::HealthEnglish)
        );
        let kb_line = if thai == 0 {
            tr(T::WelcomeNoThai).to_string()
        } else {
            trf(T::WelcomeKeyboards, &[("kb", &kb)])
        };
        s.label(&kb_line, TextStyle::Dim, (X, 152, lay.cw, 36), p.bg, 0);
        s.label(
            tr(T::WelcomeExample),
            TextStyle::Subtitle,
            (X + 24, example_y + 18, lay.cw - 48, lay.example_h - 32),
            p.surface,
            0,
        );
        // A box to try it in, right here: RightType works in its own
        // window like in any other (Auto fixes the word at the space; in
        // Manual, Shift+Backspace does).
        s.label(
            tr(if hook::mode() == hook::Mode::Auto {
                T::WelcomeTry
            } else {
                T::WelcomeTryManual
            }),
            TextStyle::Dim,
            (X, lay.field_y - 24, lay.cw, 22),
            p.bg,
            0,
        );
        try_edit = Some(s.edit("", (X + 6, lay.field_y + 5, lay.cw - 12, lay.field_h - 10), 0));
        // Filled in by the timer below once the word has (or has not) changed.
        try_result = Some(s.label(
            "",
            TextStyle::State,
            (X, lay.field_y + lay.field_h + 6, lay.cw, 38),
            p.bg,
            0,
        ));
        s.label(
            tr(T::HeadHotkeys),
            TextStyle::Section(icons::HOTKEYS),
            (X, lay.keys_y - 32, lay.cw, 24),
            p.bg,
            0,
        );
    } else {
        s.label(
            tr(T::HelpHeadline),
            TextStyle::Title,
            (X, 26, lay.cw, 40),
            p.bg,
            0,
        );
    }
    // The hotkey rows: each gets a tick once the keyboard hook has really
    // received that hotkey (first run only; see the timer below).
    let mut rows: Vec<(u16, Action, String, String)> = Vec::new();
    for (i, (action, keys)) in hotkey_rows().into_iter().take(lay.rows).enumerate() {
        let y = lay.keys_y + 4 + i as i32 * lay.row;
        let label = tr(action).to_string();
        let id = s.label(
            &format!("{label}\t{keys}"),
            TextStyle::Keys,
            (X + 20, y + 8, lay.cw - 40, lay.row - 12),
            p.surface,
            0,
        );
        rows.push((id, Action::ALL[i], label, keys));
    }
    let mut startup_toggle = None;
    if let Some(sy) = lay.startup_y {
        let id = s.toggle_icon(
            tr(T::RowStartup),
            tr(T::SubStartup),
            icons::START_WITH_WINDOWS,
            (X + 4, sy + 4, lay.cw - 8, lay.startup_h - 8),
            p.surface,
            0,
        );
        let initial = startup_choice.unwrap_or_else(|| {
            default_startup_checked(crate::startup::is_enabled(), crate::startup::is_packaged())
        });
        s.set_checked(id, initial);
        startup_toggle = Some(id);
    }
    let foot_y = lay.foot_y;
    let mode = tr(match hook::mode() {
        hook::Mode::Auto => T::ModeAuto,
        hook::Mode::Suggest => T::ModeSuggest,
        hook::Mode::Manual => T::ModeManual,
        hook::Mode::Code => T::ModeCode,
    });
    // First run: the mode line gets the full width, and the buttons sit below it.
    s.label(
        &trf(T::WelcomeMode, &[("mode", mode)]),
        TextStyle::Dim,
        (X, foot_y, if first_run { lay.cw } else { lay.cw - lay.start_w - 20 }, 50),
        p.bg,
        0,
    );
    let tour_btn = first_run.then(|| {
        s.button_icon(
            tr(T::BtnWelcomeTour),
            icons::HOTKEYS,
            true,
            (X + lay.cw - lay.tour_w, foot_y + 56, lay.tour_w, lay.btn_h),
            p.bg,
            0,
        )
    });
    let start = s.button_icon(
        tr(if first_run {
            T::BtnGetStarted
        } else {
            T::BtnClose
        }),
        if first_run {
            icons::CHECK
        } else {
            icons::CLOSE
        },
        // With a tour offered, "Get started" is the quiet choice.
        !first_run,
        if first_run {
            (
                X + lay.cw - lay.tour_w - 12 - lay.start_w,
                foot_y + 56,
                lay.start_w,
                lay.btn_h,
            )
        } else {
            (X + lay.cw - lay.start_w, foot_y + 4, lay.start_w, lay.btn_h)
        },
        p.bg,
        0,
    );

    ui::size_and_center(surface.hwnd, lay.w, lay.height);
    let win = Rc::new(Welcome {
        window,
        surface,
        handler: RefCell::new(None),
        timer: RefCell::new(None),
    });
    if let Some(h) = win.window.handle.hwnd() {
        crate::ui::present(windows::Win32::Foundation::HWND(h as _), "welcome", started);
    } else {
        win.window.set_visible(true);
    }

    let weak = Rc::downgrade(&win);
    win.surface.on_click(move |id| {
        let Some(win) = weak.upgrade() else { return };
        if id == start {
            finish(&win, first_run, false, startup_toggle);
        } else if Some(id) == tour_btn {
            finish(&win, first_run, true, startup_toggle);
        } else if Some(id) == startup_toggle {
            let wanted = win.surface.checked(id);
            crate::startup::set_enabled(wanted);
            win.surface.set_checked(id, crate::startup::is_enabled());
        } else if Some(id) == lang_en || Some(id) == lang_th {
            let lang = if Some(id) == lang_th {
                righttype::i18n::Lang::Th
            } else {
                righttype::i18n::Lang::En
            };
            if lang != righttype::i18n::lang() {
                let cur_startup = startup_toggle.map(|sid| win.surface.checked(sid));
                config::set_language(Some(lang));
                config::persist();
                // Every string changes: rebuild the window in the new language.
                close(&win);
                show_inner(first_run, cur_startup);
            }
        }
    });

    // First run: watch the try-it box so it can say, live, whether the word
    // was fixed or what to check when it was not.
    let live = try_edit.zip(try_result);
    if live.is_some() {
        #[allow(deprecated)]
        {
            let mut timer = nwg::Timer::default();
            if nwg::Timer::builder()
                .parent(&win.window)
                .interval(300)
                .stopped(false)
                .build(&mut timer)
                .is_ok()
            {
                *win.timer.borrow_mut() = Some(timer);
            }
        }
    }
    let seen = std::cell::RefCell::new((String::new(), 0u32));
    // Once a word has been fixed it stays fixed for the steps below, even
    // after Shift+Backspace flips the text back to English.
    let ever_fixed = std::cell::Cell::new(false);
    let win_h = win.clone();
    let handler = nwg::full_bind_event_handler(&win.window.handle, move |evt, _data, handle| {
        if matches!(evt, nwg::Event::OnWindowClose) && handle == win_h.window.handle {
            finish(&win_h, first_run, false, startup_toggle);
        } else if matches!(evt, nwg::Event::OnTimerTick) {
            let Some((edit, result)) = live else { return };
            let s = &win_h.surface;
            let text = s.text_of(edit);
            let mut seen = seen.borrow_mut();
            seen.1 = if text == seen.0 { seen.1 + 1 } else { 0 };
            seen.0 = text.clone();
            if text.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)) {
                ever_fixed.set(true);
            }
            let fixed = ever_fixed.get();
            let keys = hook::hotkeys();
            let (flip, cycle) = (
                hook::hotkey_seen(Action::Flip),
                hook::hotkey_seen(Action::Cycle),
            );
            // Step by step: fix a word, flip it back, change the mode.
            let shown = if fixed && flip && cycle {
                tr(T::WelcomeStepDone).to_string()
            } else if fixed && flip {
                trf(
                    T::WelcomeStepMode,
                    &[
                        ("flip", &keys.chord(Action::Flip).format()),
                        ("mode", &keys.chord(Action::Cycle).format()),
                    ],
                )
            } else if fixed {
                trf(
                    T::WelcomeStepFlip,
                    &[("flip", &keys.chord(Action::Flip).format())],
                )
            } else if !text.trim().is_empty() && seen.1 >= 5 {
                // About 1.5 s of nothing happening after typing.
                tr(T::WelcomeTryNot).to_string()
            } else {
                String::new()
            };
            if s.text_of(result) != shown {
                s.set_text(result, &shown);
            }
            for (id, action, label, keys) in &rows {
                let line = if hook::hotkey_seen(*action) {
                    format!("\u{2713} {label}\t{keys}")
                } else {
                    format!("{label}\t{keys}")
                };
                if s.text_of(*id) != line {
                    s.set_text(*id, &line);
                }
            }
        }
    });
    *win.handler.borrow_mut() = Some(handler);
}

/// Close the window and record that onboarding is done. On a first run,
/// either start the tour, or say where RightType went: it has no window of its
/// own, so without a word it would look like nothing happened.
fn finish(win: &Rc<Welcome>, first_run: bool, tour: bool, startup_toggle: Option<u16>) {
    if first_run {
        if let Some(sid) = startup_toggle {
            if win.surface.checked(sid) && !crate::startup::is_enabled() {
                crate::startup::set_enabled(true);
            }
        }
        config::mark_onboarded();
        // Save what the welcome window set up (a fresh install starts in Auto).
        config::persist();
    }
    // Without the tour, the window flies into the tray icon and, as it lands,
    // a pill says RightType is running. The window is photographed first, so
    // closing it below cannot interrupt the flight.
    if first_run && !tour {
        if let Some(h) = win.window.handle.hwnd() {
            // The pill is made by the UI thread: the flight runs on its own.
            crate::dock::fly_to_tray(windows::Win32::Foundation::HWND(h as _), || {
                crate::tray::on_ui(crate::tray::UI_WELCOME_DONE)
            });
            close(win);
            return;
        }
    }
    close(win);
    if first_run {
        if tour {
            crate::tour::start(crate::tour::Chapter::ALL[0]);
        } else {
            crate::overlay::show(tr(T::WelcomeInTray));
        }
    }
}

fn close(win: &Rc<Welcome>) {
    win.surface.detach();
    if let Some(h) = win.handler.borrow_mut().take() {
        nwg::unbind_event_handler(&h);
    }
    win.timer.borrow_mut().take();
    win.window.close();
}

fn paint(g: &Gfx, hdc: HDC, _rc: RECT, lay: &Layout) {
    if let Some(example_y) = lay.example_y {
        card(g, rect(X, example_y, lay.cw, lay.example_h));
        // The box to try it in, framed like the other fields.
        field(g, rect(X, lay.field_y, lay.cw, lay.field_h));
    }
    card(g, rect(X, lay.keys_y, lay.cw, lay.rows as i32 * lay.row + 8));
    for i in 1..lay.rows as i32 {
        divider(hdc, X + 16, lay.keys_y + 4 + i * lay.row - 1, lay.cw - 32);
    }
    if let Some(sy) = lay.startup_y {
        card(g, rect(X, sy, lay.cw, lay.startup_h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_startup_checked_covers_packaged_and_win32_cases() {
        assert!(!default_startup_checked(false, false));
        assert!(default_startup_checked(true, false));
        assert!(default_startup_checked(false, true));
        assert!(default_startup_checked(true, true));
    }

    #[test]
    fn first_run_layout_places_startup_card_between_hotkeys_and_footer() {
        let first = layout(true);
        let sy = first.startup_y.expect("first run must reserve startup card");
        let hotkeys_bottom = first.keys_y + first.rows as i32 * first.row + 8;
        assert!(sy > hotkeys_bottom);
        assert!(first.startup_h >= 64);
        assert!(first.foot_y > sy + first.startup_h);
        assert!(first.height > first.foot_y + first.btn_h);

        let help = layout(false);
        assert!(help.startup_y.is_none());
        assert_eq!(help.startup_h, 0);
        assert!(help.height > help.foot_y + help.btn_h);
    }
}
