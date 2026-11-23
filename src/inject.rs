//! Correction injection — Windows only. **The Bug 2 fix.**
//!
//! In a standard Windows text box (Edit, RichEdit: Notepad, WordPad, dialogs)
//! the box itself is told to replace the word (`EM_SETSEL` + `EM_REPLACESEL`,
//! one undoable edit): no keys at all, so nothing the typist presses meanwhile
//! can land in between and nothing depends on how fast the app reads keys.
//! Everywhere else the correction is typed, as below.
//!
//! RightLang's manual switch sometimes emitted `ggg…` garbage because it replayed
//! virtual keys while a physical key/modifier was still held, so the OS saw
//! auto-repeat or inherited a stuck modifier. RightType never replays VKs for the
//! text: it
//!
//! 1. **releases any held modifiers** (Shift/Ctrl/Alt) first,
//! 2. deletes the mistyped word with backspaces, then
//! 3. injects the correction as a **single atomic Unicode `SendInput` batch**
//!    (`KEYEVENTF_UNICODE`), so apps receive `WM_CHAR` codepoints directly — no
//!    layout switch, no race, and Thai combining order is preserved.
//!
//! The whole batch is sent in one `SendInput` call so no other input can
//! interleave (text after deletions goes in a second call 40 ms later: see
//! [`needs_gap`]), and the [`INJECTING`](crate::hook::INJECTING) guard plus the
//! `LLKHF_INJECTED` flag keep the hook from reprocessing our own events.

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_BACK, VK_DELETE,
    VK_LEFT, VK_SHIFT, VK_SPACE,
};

use crate::hook::{held_modifiers, INJECTING, INJECT_TAG};
use zeroize::Zeroize;

/// How often, and how long apart, a text box behind the keys is asked again.
const CATCH_UP_TRIES: usize = 2;
const CATCH_UP_WAIT: std::time::Duration = std::time::Duration::from_millis(25);

/// Kill switch for the Chromium Shift+Left select-and-type route
/// (`config.toml`: `chromium_select_edit`, on by default).
static CHROMIUM_SELECT_EDIT: AtomicBool = AtomicBool::new(true);

pub fn chromium_select_edit() -> bool {
    CHROMIUM_SELECT_EDIT.load(Ordering::Relaxed)
}

pub fn set_chromium_select_edit(on: bool) {
    CHROMIUM_SELECT_EDIT.store(on, Ordering::Relaxed);
}

/// True only while `dispatch_batch` is actively driving the Chromium
/// `Shift+Left` select-and-type route.
static SELECT_INJECTING: AtomicBool = AtomicBool::new(false);

pub fn is_select_injecting() -> bool {
    SELECT_INJECTING.load(Ordering::Acquire)
}

/// Replace the just-typed word with `text`.
///
/// `backspaces` characters are deleted first (the mistyped word plus the boundary
/// key that completed it), then `text` is injected, then `trailing_vk` — the
/// boundary key (space/enter/tab) — is re-pressed so the separator the user typed
/// is preserved.
///
/// # Safety
/// Calls `SendInput`; must run while the keyboard hook is installed so its own
/// events are recognised (via `LLKHF_INJECTED`) and ignored.
pub unsafe fn apply(backspaces: usize, text: &str, trailing_vk: Option<u16>) -> bool {
    let context = CONTEXT.with(|c| c.borrow_mut().take());
    apply_in_context(
        backspaces,
        text,
        trailing_vk,
        context.as_deref().map(String::as_str),
        None,
        true,
    ) == LiveEdit::Applied
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveEdit {
    Applied,
    /// No edit was dispatched and the focus still matches.
    Untouched,
    /// The focus moved or Windows may have applied some of the edit.
    Uncertain,
}

/// Apply a live replacement only while the original focus and expected
/// prefix still identify the text. The newest physical key has not landed.
pub unsafe fn apply_live(prefix: &str, text: &str, window: isize, generation: u64) -> LiveEdit {
    clear_expected_before_caret();
    let focus = LiveFocus { window, generation };
    apply_in_context(
        prefix.chars().count(),
        text,
        None,
        Some(prefix),
        Some(focus),
        true,
    )
}

/// Right Alt has already been released by the caller. Other modifiers belong
/// to the typist and must keep their state if another key arrives.
pub unsafe fn apply_after_right_alt(backspaces: usize, text: &str) -> bool {
    clear_expected_before_caret();
    apply_in_context(backspaces, text, None, None, None, false) == LiveEdit::Applied
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LiveFocus {
    window: isize,
    generation: u64,
}

impl LiveFocus {
    unsafe fn current() -> Self {
        Self {
            window: windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize,
            generation: crate::focus::generation(),
        }
    }
}

unsafe fn apply_in_context(
    backspaces: usize,
    text: &str,
    trailing_vk: Option<u16>,
    context: Option<&str>,
    live: Option<LiveFocus>,
    release_modifiers: bool,
) -> LiveEdit {
    let still_focused = || live.map_or(true, |focus| focus == LiveFocus::current());
    if backspaces == 0 && text.is_empty() && trailing_vk.is_none() {
        return LiveEdit::Applied;
    }
    // Word marks text with the language of the keyboard on when it arrives:
    // switch first, so Thai is not written as English (red squiggles). The
    // request is posted ahead of the keys below, so Word handles it first.
    if live.is_none() {
        if !text.is_empty() {
            crate::hook::prepare_layout_for(text);
        }
        crate::hook::ghost_applied(backspaces, text, trailing_vk);
    }
    // A standard Windows text box is told to replace the word itself, in one
    // message: nothing the typist presses meanwhile can land between our
    // keys, and nothing depends on how fast the app reads them (Windows 11
    // Notepad garbled keys-typed corrections).
    let text_box = if e2e_env("RIGHTTYPE_E2E_NO_TEXTBOX") {
        Err("turned off for a test")
    } else {
        crate::focus::TextBox::focused()
    };
    let native_box = text_box.is_ok();
    if let Ok(tb) = text_box {
        if !still_focused() {
            return LiveEdit::Uncertain;
        }
        let mut whole = text.to_string();
        let trailing = match trailing_vk {
            Some(vk) if vk == VK_SPACE.0 => {
                whole.push(' ');
                None
            }
            other => other,
        };
        // A box a few keys behind (Windows 11 Notepad while keys are still
        // arriving) catches up within milliseconds: ask again before falling
        // back to keys, which that box garbles (CI: `l;ครับ บบบบ`).
        let mut replaced = tb.replace_before_caret(backspaces, &whole, context, live.is_some());
        for _ in 0..CATCH_UP_TRIES {
            if crate::hook::budget_left(CATCH_UP_WAIT * 4) < CATCH_UP_WAIT * 4 {
                break;
            }
            if !matches!(replaced, Err(crate::focus::ReplaceError::Untouched(why)) if why == crate::focus::NOT_CAUGHT_UP)
            {
                break;
            }
            std::thread::sleep(CATCH_UP_WAIT);
            if !still_focused() {
                whole.zeroize();
                return LiveEdit::Uncertain;
            }
            replaced = tb.replace_before_caret(backspaces, &whole, context, live.is_some());
        }
        whole.zeroize();
        match replaced {
            Ok(()) => {
                crate::hook::e2e_trace(format!("inject: text box replaced {backspaces}"));
                righttype::diag::note(
                    "replaced by the text box",
                    &[
                        ("deleted", backspaces.into()),
                        ("typed", text.chars().count().into()),
                    ],
                );
                if live.is_some() {
                    if !still_focused() {
                        return LiveEdit::Uncertain;
                    }
                    crate::hook::ghost_applied(backspaces, text, trailing_vk);
                }
                let Some(vk) = trailing else {
                    return LiveEdit::Applied;
                };
                let mut inputs = Vec::with_capacity(6);
                release_held(&mut inputs);
                inputs.push(key(vk, false));
                inputs.push(key(vk, true));
                return if send(&inputs) {
                    LiveEdit::Applied
                } else {
                    LiveEdit::Uncertain
                };
            }
            Err(crate::focus::ReplaceError::Untouched(why)) => {
                if live.is_some() {
                    return if still_focused() {
                        LiveEdit::Untouched
                    } else {
                        LiveEdit::Uncertain
                    };
                }
                crate::hook::e2e_trace(format!("inject: text box not used ({why}), keys instead"));
                righttype::diag::note("text box not used", &[("why", why.into())]);
            }
            Err(crate::focus::ReplaceError::Unknown(why)) => {
                crate::hook::e2e_trace(format!("inject: text box replace unclear ({why})"));
                righttype::diag::note(
                    "text box result unclear, not retyped",
                    &[("why", why.into())],
                );
                return LiveEdit::Uncertain;
            }
        }
    }
    let tracked_backspaces = backspaces;
    let backspaces = if let Some(expected) = context.filter(|_| live.is_some()) {
        let Some(confirmed) = live_screen_count(expected, backspaces, still_focused) else {
            return if still_focused() {
                LiveEdit::Untouched
            } else {
                LiveEdit::Uncertain
            };
        };
        if !still_focused() {
            return LiveEdit::Uncertain;
        }
        confirmed
    } else if !native_box {
        on_screen_count(backspaces, context)
    } else {
        backspaces
    };
    // 1. Decide how deletions and text will be sent.
    //    A browser address bar may have selected a completion after the
    //    caret: Delete clears it (and does nothing otherwise, since the word
    //    being replaced always ends at the caret), so each Backspace then
    //    removes a typed character.
    // Excel's AutoComplete selects the rest of a cell the same way; there
    // Delete is sent only when something is selected, since a cell may
    // hold text after the caret.
    let exe = crate::hook::current_app();
    let is_slow = exe.as_deref().is_some_and(crate::verify::is_slow);
    let excel_completion = live.is_none()
        && backspaces > 0
        && exe
            .as_deref()
            .is_some_and(righttype::compat::completes_inline)
        && crate::focus::has_selection_within(std::time::Duration::from_millis(40));
    // The live path already confirmed a collapsed caret. Delete there would
    // eat the next character if the caret is inside an existing line.
    let clear_inline_completion =
        live.is_none() && backspaces > 0 && (crate::focus::completes_inline() || excel_completion);
    // A Chromium window (Chrome, Edge, the Claude app) shows every key as its
    // own frame: deleting then retyping paints a blank or half-written word
    // between them. On the verified live path only (`apply_live`), select the
    // word with Shift+Left and type over it in one batch — excluding Google
    // Docs/Sheets/Slides, web terminals, password fields, inline-completing
    // fields, slow apps, and when turned off by config or e2e override.
    let select = if let Some(focus) = live {
        let title = window_title(focus.window);
        let is_password = crate::safety::is_password_field() || crate::focus::is_password_field();
        should_select(&SelectPolicy {
            live: true,
            exe: exe.as_deref(),
            window_title: &title,
            domain: crate::hook::current_domain(),
            is_slow,
            is_password,
            completes_inline: crate::focus::completes_inline(),
            config_enabled: chromium_select_edit(),
            env_disabled: e2e_env("RIGHTTYPE_E2E_NO_SELECT"),
            backspaces,
            text,
            context,
        })
    } else {
        false
    };
    if !still_focused() {
        return LiveEdit::Uncertain;
    }
    INJECTING.store(true, Ordering::SeqCst);
    let held = if release_modifiers {
        held_modifiers()
    } else {
        Vec::new()
    };
    // Windows 11 Notepad reads Unicode characters that arrive while it is
    // still handling the Backspaces as the last one sent (`สวัสดี` became
    // `ีีีีีี`, and `l;ylfu` put back over Thai `l;ylfuuuuuu`), so text waits
    // until the deletions have landed. Zero gap applies only to the select
    // route; the Backspace fallback keeps the pre-fdcd7db gap.
    let gap = delete_gap(select, is_slow, e2e_env("RIGHTTYPE_E2E_NO_GAP"));
    let BuiltBatch { inputs, split, gap } = build_batch(
        &held,
        clear_inline_completion,
        select,
        backspaces,
        text,
        trailing_vk,
        gap,
    );

    if inputs.is_empty() {
        INJECTING.store(false, Ordering::SeqCst);
        return LiveEdit::Applied;
    }

    // One atomic batch (two when the text must wait for the deletions),
    // guarded so the hook skips every event we generate. `SendInput` returns
    // once every event has passed the low-level hooks, so the pause is a
    // real gap in what the app receives.
    if !still_focused() {
        INJECTING.store(false, Ordering::SeqCst);
        return LiveEdit::Uncertain;
    }
    struct SelectGuard(bool);
    impl Drop for SelectGuard {
        fn drop(&mut self) {
            if self.0 {
                SELECT_INJECTING.store(false, Ordering::SeqCst);
            }
        }
    }
    if select {
        SELECT_INJECTING.store(true, Ordering::SeqCst);
    }
    let _select_guard = SelectGuard(select);
    let (sent, outcome) = dispatch_batch(
        &inputs,
        split,
        gap,
        select,
        still_focused,
        |slice| unsafe { SendInput(slice, size_of::<INPUT>() as i32) as usize },
        |d| std::thread::sleep(crate::hook::budget_left(d)),
    );
    drop(_select_guard);
    INJECTING.store(false, Ordering::SeqCst);
    righttype::diag::note(
        "typed as keys",
        &[
            ("deleted", backspaces.into()),
            ("typed", text.chars().count().into()),
            (
                "waited_ms",
                (split.map_or(0, |_| gap.as_millis() as usize)).into(),
            ),
            ("all_sent", (sent == inputs.len()).into()),
        ],
    );
    // Check what the app shows, when the whole correction is before the caret.
    if sent == inputs.len() && backspaces > 0 {
        match trailing_vk {
            None => crate::verify::after_keys(text, exe),
            Some(vk) if vk == VK_SPACE.0 => {
                let mut whole = format!("{text} ");
                crate::verify::after_keys(&whole, exe);
                whole.zeroize();
            }
            Some(_) => {}
        }
    }
    if outcome == LiveEdit::Applied && live.is_some() {
        // The tracked keys include any Thai marks the app dropped.
        crate::hook::ghost_applied(tracked_backspaces, text, trailing_vk);
    }
    outcome
}

fn live_screen_count(
    expected: &str,
    count: usize,
    still_focused: impl Fn() -> bool,
) -> Option<usize> {
    use std::time::Duration;
    let sequence_checked = crate::hook::tags_language_here();
    for attempt in 0..3 {
        if !still_focused() {
            return None;
        }
        let last_read = attempt == 2;
        let wait =
            crate::hook::budget_left(Duration::from_millis(if last_read && sequence_checked {
                60
            } else {
                15
            }));
        if let Some(before) = crate::focus::text_before_caret_within(count + 2, wait) {
            if before.ends_with(expected) {
                return Some(count);
            }
            // A trailing mark may be queued behind the accessibility read.
            // Give it time to land before accepting a shorter reading from
            // controls known to apply Thai input sequence checking.
            if last_read && sequence_checked {
                return righttype::render::sequence_checked_chars_on_screen(expected, &before);
            }
        }
        if attempt < 2 {
            std::thread::sleep(crate::hook::budget_left(Duration::from_millis(5)));
        }
    }
    crate::hook::e2e_trace("live English: expected prefix not confirmed".to_string());
    None
}

/// How many characters to delete in an app that is not a standard text box
/// (Word, a browser): what it really holds before the caret, asked through
/// UI Automation. Word applies Thai input sequence checking to typed keys
/// and drops a vowel or tone mark with no letter for it — `Unicode` typed
/// on the Thai layout is ๊ืรแนกำ, and Word keeps รแนกำ — so deleting one
/// character per key typed ate into the text before the word. Only when
/// what is deleted has such marks; any doubt keeps the count of keys.
fn on_screen_count(backspaces: usize, context: Option<&str>) -> usize {
    let Some(context) = context.filter(|_| backspaces > 0) else {
        return backspaces;
    };
    let n = context.chars().count();
    let replaced: String = context.chars().skip(n.saturating_sub(backspaces)).collect();
    let droppable = |c: char| {
        matches!(c, '\u{0E31}' | '\u{0E33}')
            || ('\u{0E34}'..='\u{0E3A}').contains(&c)
            || ('\u{0E47}'..='\u{0E4E}').contains(&c)
    };
    if !replaced.chars().any(droppable) {
        return backspaces;
    }
    let wait = crate::hook::budget_left(std::time::Duration::from_millis(60));
    let Some(before) = crate::focus::text_before_caret_within(n + 2, wait) else {
        return backspaces;
    };
    match righttype::render::chars_on_screen(&replaced, &before) {
        Some(there) if there < backspaces => {
            crate::hook::e2e_trace(format!(
                "inject: the app dropped {} marks: deleting {there}",
                backspaces - there
            ));
            righttype::diag::note(
                "app dropped Thai marks",
                &[("typed", backspaces.into()), ("there", there.into())],
            );
            there
        }
        _ => backspaces,
    }
}

thread_local! {
    /// What the next [`apply`] expects just before the caret; see
    /// [`expect_before_caret`].
    static CONTEXT: std::cell::RefCell<Option<zeroize::Zeroizing<String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Tell the next [`apply`] (on this thread) what the app should be showing
/// just before the caret, the deleted characters last. A standard text box is
/// then checked first: if it has not handled the latest keys yet, the
/// correction goes in as keys (they queue behind them); if it dropped Thai
/// marks it would not accept, only what is there is deleted.
pub fn expect_before_caret(text: &str) {
    CONTEXT.with(|c| *c.borrow_mut() = Some(zeroize::Zeroizing::new(text.to_string())));
}

/// Clear any previously staged [`expect_before_caret`] context on this thread.
pub fn clear_expected_before_caret() {
    CONTEXT.with(|c| {
        c.borrow_mut().take();
    });
}

/// Press NumLock once (ours: the hook lets it through untouched).
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn toggle_numlock() {
    let _ = send(&[key(0x90, false), key(0x90, true)]);
}

/// Press a shortcut: `keys` down in order (modifiers first), then up in
/// reverse. Tagged as ours, so the keyboard hook lets it through.
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn press_chord(keys: &[u16]) -> bool {
    let mut inputs: Vec<INPUT> = keys.iter().map(|&vk| key(vk, false)).collect();
    inputs.extend(keys.iter().rev().map(|&vk| key(vk, true)));
    send(&inputs)
}

/// Instant buffer reversal: batch delete mistyped characters with backspaces
/// and atomically re-inject the converted Unicode text without touching clipboard.
///
/// # Safety
/// Calls SendInput.
pub unsafe fn inject_reversal(backspaces: usize, text: &str) -> bool {
    clear_expected_before_caret();
    apply(backspaces, text, None)
}

/// Send the key-up of each of `keys` (keys Windows counts as held down).
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn release_keys(keys: &[u16]) {
    let ups: Vec<INPUT> = keys.iter().map(|&vk| key(vk, true)).collect();
    let _ = send(&ups);
}

/// Press CapsLock once (ours: the hook lets it through untouched).
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn toggle_capslock() {
    let _ = send(&[key(0x14, false), key(0x14, true)]);
}

/// Type `vk` once more (down, then up, in one batch), tagged as ours so the
/// hook lets it through: a key pressed during a CapsLock tap, typed again
/// once the layout has switched. Modifiers the typist holds apply as usual.
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn replay_key(vk: u16) -> bool {
    let mut down = key(vk, false);
    if is_extended(vk) {
        down.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    }
    let mut up = down;
    up.Anonymous.ki.dwFlags |= KEYEVENTF_KEYUP;
    send(&[down, up])
}

#[cfg(feature = "hook-timing")]
pub(crate) unsafe fn replay_deferred_events(
    events: impl IntoIterator<Item = (u16, bool, bool)>,
) -> bool {
    let inputs: Vec<_> = events
        .into_iter()
        .map(|(vk, up, extended)| {
            let mut input = key(vk, up);
            input.Anonymous.ki.dwExtraInfo = crate::hook::DEFERRED_REPLAY_TAG;
            if extended {
                input.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
            }
            input
        })
        .collect();
    inputs.is_empty() || SendInput(&inputs, size_of::<INPUT>() as i32) as usize == inputs.len()
}

/// Inject closing delimiter character followed by VK_LEFT to place the caret
/// between the opened and closed delimiter pair. Zero heap allocations.
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn inject_closing_pair(close: char) -> bool {
    let code = close as u16;
    let mut left_down = key(0x25, false); // VK_LEFT
    left_down.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    let mut left_up = key(0x25, true);
    left_up.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;

    let inputs = [
        unicode(code, false),
        unicode(code, true),
        left_down,
        left_up,
    ];
    send(&inputs)
}

/// Emit synthetic VK_RIGHT to step the caret over an expected closing delimiter.
/// Zero heap allocations.
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn inject_skip_over() -> bool {
    let mut right_down = key(0x27, false); // VK_RIGHT
    right_down.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    let mut right_up = key(0x27, true);
    right_up.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;

    let inputs = [right_down, right_up];
    send(&inputs)
}

/// Symmetric delete: swallow backspace at empty pair `(|)` and delete both delimiters.
/// Sends VK_RIGHT followed by 2x VK_BACK. Zero heap allocations.
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn inject_symmetric_backspace() -> bool {
    let mut right_down = key(0x27, false); // VK_RIGHT
    right_down.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    let mut right_up = key(0x27, true);
    right_up.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;

    let bs_down = key(VK_BACK.0, false);
    let bs_up = key(VK_BACK.0, true);

    let inputs = [
        right_down,
        right_up,
        bs_down,
        bs_up,
        bs_down,
        bs_up,
    ];
    send(&inputs)
}

/// Keys that need the extended flag to be told apart from the numeric
/// keypad's (arrows, the Insert/Home/PgUp block, Divide, Apps).
fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x6F | 0x5D)
}

/// Debug e2e builds: a switch the test harness sets. Always off in release.
fn e2e_env(name: &str) -> bool {
    cfg!(debug_assertions) && std::env::var_os(name).is_some()
}

/// How long text waits after the Backspaces that precede it. The CI probe
/// on Windows 11 Notepad: Thai sent at once or right after, 0 of 3 intact;
/// 30 ms later, 3 of 3.
const DELETE_GAP: std::time::Duration = std::time::Duration::from_millis(40);

/// Does `text` have to wait for `backspaces` deletions to land first? Any
/// text after deletions: English put back over Thai was garbled the same
/// way. Text with nothing to delete (a mid-word append) has nothing to wait
/// for.
fn needs_gap(backspaces: usize, text: &str) -> bool {
    backspaces > 0 && !text.is_empty()
}

/// Send `inputs` as one batch, guarded so the hook skips them.
unsafe fn send(inputs: &[INPUT]) -> bool {
    INJECTING.store(true, Ordering::SeqCst);
    let sent = SendInput(inputs, size_of::<INPUT>() as i32);
    INJECTING.store(false, Ordering::SeqCst);
    sent as usize == inputs.len()
}

/// An unassigned virtual key, pressed to "mask" an Alt release (the same trick
/// AutoHotkey uses, vk E8).
const VK_MENU_MASK: u16 = 0xE8;

/// Let go of Right Alt the typist tapped, with an unassigned key pressed
/// first, so the app does not take the tap as "open the menu bar" (Word's
/// key tips, a classic menu): RightType used the tap itself.
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn release_right_alt_masked() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
    let mut release = key(0xA5, true);
    release.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    send(&[key(VK_MENU_MASK, false), key(VK_MENU_MASK, true), release])
}

/// Append key-ups for every modifier still physically held.
///
/// A bare Alt press-and-release with nothing in between is an *Alt tap*, which
/// Windows, Chromium and Electron treat as "activate the menu bar" — after that
/// every injected key goes to the menu, not the text. Alt+CapsLock (accept a
/// suggestion) is exactly such a sequence from the app's point of view, since
/// the CapsLock is swallowed. So an unassigned key is tapped first, making the
/// release an ordinary chord release instead of a tap.
pub fn release_held(inputs: &mut Vec<INPUT>) {
    release_modifiers(inputs, &held_modifiers());
}

/// Append key-ups for every modifier VK in `held` (including right-side and
/// Win modifiers). Taps [`VK_MENU_MASK`] first when any Alt or Win key is
/// being released so the release does not activate the menu bar or Start Menu.
fn release_modifiers(inputs: &mut Vec<INPUT>, held: &[u16]) {
    if held
        .iter()
        .any(|&vk| matches!(vk, 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C))
    {
        inputs.push(key(VK_MENU_MASK, false));
        inputs.push(key(VK_MENU_MASK, true));
    }
    for &vk in held {
        let extended = matches!(vk, 0xA3 | 0xA5 | 0x5B | 0x5C);
        inputs.push(if extended {
            key_extended(vk, true)
        } else {
            key(vk, true)
        });
    }
}

/// Press `vk` (a modifier) again if the typist still holds it but Windows
/// no longer thinks so, after [`apply`] let go of it: the next key of a
/// held Ctrl+Backspace must still come with Ctrl.
///
/// # Safety
/// Calls `SendInput`.
pub unsafe fn hold_again(vk: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    if GetAsyncKeyState(vk as i32) as u16 & 0x8000 == 0 {
        send(&[key(vk, false)]);
    }
}

/// Current title of `hwnd` (or the foreground window if `hwnd == 0`).
unsafe fn window_title(hwnd: isize) -> String {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    let hwnd = if hwnd != 0 {
        HWND(hwnd as *mut _)
    } else {
        GetForegroundWindow()
    };
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 512];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

/// L1/L2 domain bitmask for `(exe, title)` (re-evaluated live so browser tab
/// switches to a web terminal are caught even when the HWND does not change).
fn focus_domain(exe: Option<&str>, title: &str) -> u32 {
    let dm = righttype::domain::DomainManager::new();
    dm.update_focus_l1_l2(exe.unwrap_or(""), title);
    dm.current_domain()
}

struct SelectPolicy<'a> {
    live: bool,
    exe: Option<&'a str>,
    window_title: &'a str,
    domain: u32,
    is_slow: bool,
    is_password: bool,
    completes_inline: bool,
    config_enabled: bool,
    env_disabled: bool,
    backspaces: usize,
    text: &'a str,
    context: Option<&'a str>,
}

/// Decide whether to use the Shift+Left select-and-type route. Only applies on
/// the verified live path in Chromium/Claude, never in Google Docs/Sheets/Slides,
/// web terminals (`DOMAIN_TERMINAL`), password fields, inline-completing fields,
/// slow apps, or when disabled by config or the e2e override.
fn should_select(p: &SelectPolicy<'_>) -> bool {
    p.live
        && p.config_enabled
        && !p.env_disabled
        && p.exe.is_some_and(righttype::compat::selects_then_types)
        && !p.is_slow
        && !p.is_password
        && !p.completes_inline
        && !p.exe.is_some_and(righttype::compat::completes_inline)
        && !righttype::compat::is_google_docs(p.window_title)
        && ((p.domain | focus_domain(p.exe, p.window_title))
            & righttype::domain::DOMAIN_TERMINAL)
            == 0
        && p.backspaces > 0
        && !p.text.is_empty()
        && p.context
            .is_some_and(|c| selects_one_per_key(c, p.backspaces))
}

/// Pause between deletions and text: zero on the select route (or when e2e
/// disables gaps); otherwise `SLOW_GAP` for slow apps and `DELETE_GAP` by default.
fn delete_gap(select: bool, is_slow: bool, no_gap_env: bool) -> std::time::Duration {
    if select {
        std::time::Duration::ZERO
    } else if is_slow {
        crate::verify::SLOW_GAP
    } else if no_gap_env {
        std::time::Duration::ZERO
    } else {
        DELETE_GAP
    }
}

struct BuiltBatch {
    inputs: Vec<INPUT>,
    split: Option<usize>,
    gap: std::time::Duration,
}

fn build_batch(
    held: &[u16],
    clear_inline_completion: bool,
    select: bool,
    backspaces: usize,
    text: &str,
    trailing_vk: Option<u16>,
    gap: std::time::Duration,
) -> BuiltBatch {
    let mut inputs: Vec<INPUT> =
        Vec::with_capacity(held.len() + backspaces * 2 + text.len() * 2 + 8);

    // 1. Release any modifier still physically held, so it can't taint the batch.
    release_modifiers(&mut inputs, held);

    // 2. Delete the mistyped word (and the boundary key that triggered us),
    //    or select it with Shift+Left on the verified Chromium live path.
    if clear_inline_completion {
        inputs.push(key(VK_DELETE.0, false));
        inputs.push(key(VK_DELETE.0, true));
    }
    if select {
        inputs.push(key(VK_SHIFT.0, false));
        for _ in 0..backspaces {
            inputs.push(key_extended(VK_LEFT.0, false));
            inputs.push(key_extended(VK_LEFT.0, true));
        }
        inputs.push(key(VK_SHIFT.0, true));
    } else {
        for _ in 0..backspaces {
            inputs.push(key(VK_BACK.0, false));
            inputs.push(key(VK_BACK.0, true));
        }
    }

    let split = (!select && needs_gap(backspaces, text) && !gap.is_zero()).then_some(inputs.len());

    // 3. Inject the correction as raw Unicode code units (handles non-BMP too).
    let mut chars = text.chars().peekable();
    let mut units = [0u16; 2];
    while let Some(ch) = chars.next() {
        let next = chars.peek().copied();
        // Chromium takes a key that goes down again with no key-up between
        // for an auto-repeat and drops it (`rr` came out `r`): on the select
        // route send a key-up only where the same code point comes next, and
        // at the end.
        let up = !select || next.is_none() || next == Some(ch);
        for &unit in ch.encode_utf16(&mut units).iter() {
            inputs.push(unicode(unit, false));
            if up {
                inputs.push(unicode(unit, true));
            }
        }
    }

    // 4. Re-emit the boundary key the user pressed.
    if let Some(vk) = trailing_vk {
        inputs.push(key(vk, false));
        inputs.push(key(vk, true));
    }

    BuiltBatch { inputs, split, gap }
}

fn dispatch_batch<F, W>(
    inputs: &[INPUT],
    split: Option<usize>,
    gap: std::time::Duration,
    select: bool,
    still_focused: impl Fn() -> bool,
    mut send_slice: F,
    mut wait: W,
) -> (usize, LiveEdit)
where
    F: FnMut(&[INPUT]) -> usize,
    W: FnMut(std::time::Duration),
{
    let (first, rest) = inputs.split_at(split.unwrap_or(inputs.len()));
    let mut sent = send_slice(first);
    if sent == first.len() && !rest.is_empty() {
        // The pause, within what is left of the key's time in the hook.
        wait(gap);
        if still_focused() {
            sent += send_slice(rest);
        }
    }
    // If SendInput returned fewer events than requested on the select route,
    // release Shift so it can never stay stuck down, and report Uncertain so
    // the caller leaves the text as typed.
    if select && sent < inputs.len() {
        let release_shift = [key(VK_SHIFT.0, true)];
        let _ = send_slice(&release_shift);
    }
    let outcome = if sent == inputs.len() && still_focused() {
        LiveEdit::Applied
    } else if select {
        LiveEdit::Uncertain
    } else if sent == 0 && still_focused() {
        LiveEdit::Untouched
    } else {
        LiveEdit::Uncertain
    };
    (sent, outcome)
}

/// Whether the last `count` characters of `context` each move the caret by
/// one arrow key, so selecting them with Shift+Left covers exactly what
/// Backspace would delete: plain ASCII, and Thai letters, digits and leading
/// vowels (a base character each). Not a Thai vowel or tone mark or sara am
/// (they join the letter before them), and no tab or line break.
fn selects_one_per_key(context: &str, count: usize) -> bool {
    let n = context.chars().count();
    n >= count
        && context.chars().skip(n - count).all(|c| {
            (c.is_ascii() && !c.is_ascii_control())
                || matches!(c, '\u{0E01}'..='\u{0E30}' | '\u{0E32}' | '\u{0E40}'..='\u{0E46}' | '\u{0E50}'..='\u{0E59}')
        })
}

/// A key that needs the extended flag (the arrows), pressed or released.
fn key_extended(vk: u16, up: bool) -> INPUT {
    let mut input = key(vk, up);
    unsafe {
        input.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    }
    input
}

/// A virtual-key press or release.
fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: INJECT_TAG,
            },
        },
    }
}

/// A single UTF-16 code unit injected as a Unicode character event.
fn unicode(unit: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: if up {
                    KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                } else {
                    KEYEVENTF_UNICODE
                },
                time: 0,
                dwExtraInfo: INJECT_TAG,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK, VK_LEFT,
        VK_SHIFT, VK_SPACE,
    };

    use super::{
        build_batch, clear_expected_before_caret, delete_gap, dispatch_batch, expect_before_caret,
        needs_gap, selects_one_per_key, should_select, LiveEdit, SelectPolicy, CONTEXT, DELETE_GAP,
        VK_MENU_MASK,
    };

    #[derive(Debug, PartialEq, Eq)]
    enum Ev {
        Key { vk: u16, up: bool, extended: bool },
        Char { unit: u16, up: bool },
    }

    fn decode(inputs: &[INPUT]) -> Vec<Ev> {
        inputs
            .iter()
            .map(|input| {
                let ki = unsafe { input.Anonymous.ki };
                let flags = ki.dwFlags.0;
                let up = (flags & KEYEVENTF_KEYUP.0) != 0;
                let extended = (flags & KEYEVENTF_EXTENDEDKEY.0) != 0;
                if (flags & KEYEVENTF_UNICODE.0) != 0 {
                    Ev::Char {
                        unit: ki.wScan,
                        up,
                    }
                } else {
                    Ev::Key {
                        vk: ki.wVk.0,
                        up,
                        extended,
                    }
                }
            })
            .collect()
    }

    fn chromium_live_policy() -> SelectPolicy<'static> {
        SelectPolicy {
            live: true,
            exe: Some("chrome.exe"),
            window_title: "Inbox - Google Chrome",
            domain: righttype::domain::DOMAIN_GENERAL,
            is_slow: false,
            is_password: false,
            completes_inline: false,
            config_enabled: true,
            env_disabled: false,
            backspaces: 3,
            text: "xyz",
            context: Some("abc"),
        }
    }

    #[test]
    fn a_word_is_selected_only_when_each_key_moves_one_character() {
        // The keys of a Thai word typed on the English layout: plain ASCII.
        assert!(selects_one_per_key("hello l;ylf", 5));
        assert!(selects_one_per_key("l;ylf", 5));
        // Thai letters are a stop each; marks and sara am join the letter before.
        assert!(selects_one_per_key("แนหหดแะ", 7));
        assert!(!selects_one_per_key("ทำ", 2));
        assert!(!selects_one_per_key("สวัสดี", 6));
        assert!(!selects_one_per_key("ok สวัสดี", 3));
        // Only the characters to be replaced count: Thai before them is fine.
        assert!(selects_one_per_key("สวัสดี abc", 3));
        // More to delete than the text known.
        assert!(!selects_one_per_key("abc", 4));
        // A tab or a line break is no plain character.
        assert!(!selects_one_per_key("a	b", 3));
    }

    #[test]
    fn thai_after_deletions_waits_for_them() {
        assert!(needs_gap(5, "สวัสดี"));
        assert!(!needs_gap(0, "สวัสดี")); // a mid-word append deletes nothing
        assert!(needs_gap(6, "l;ylfu")); // English over Thai too
        assert!(!needs_gap(3, "")); // only deleting
    }

    #[test]
    fn select_route_builds_shift_left_pairs_then_packets_with_no_backspace() {
        let p = chromium_live_policy();
        assert!(should_select(&p));
        let gap = delete_gap(true, false, false);
        assert!(gap.is_zero());
        let batch = build_batch(&[], false, true, 3, "xyz", None, gap);
        assert_eq!(batch.split, None);
        let events = decode(&batch.inputs);
        assert!(!events
            .iter()
            .any(|e| matches!(e, Ev::Key { vk, .. } if *vk == VK_BACK.0)));
        assert_eq!(
            events,
            vec![
                Ev::Key {
                    vk: VK_SHIFT.0,
                    up: false,
                    extended: false,
                },
                Ev::Key {
                    vk: VK_LEFT.0,
                    up: false,
                    extended: true,
                },
                Ev::Key {
                    vk: VK_LEFT.0,
                    up: true,
                    extended: true,
                },
                Ev::Key {
                    vk: VK_LEFT.0,
                    up: false,
                    extended: true,
                },
                Ev::Key {
                    vk: VK_LEFT.0,
                    up: true,
                    extended: true,
                },
                Ev::Key {
                    vk: VK_LEFT.0,
                    up: false,
                    extended: true,
                },
                Ev::Key {
                    vk: VK_LEFT.0,
                    up: true,
                    extended: true,
                },
                Ev::Key {
                    vk: VK_SHIFT.0,
                    up: true,
                    extended: false,
                },
                Ev::Char {
                    unit: 'x' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'y' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'z' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'z' as u16,
                    up: true,
                },
            ]
        );
    }

    #[test]
    fn backspace_route_is_unchanged_and_keeps_gap() {
        // Non-live, non-Chromium, and Thai-with-marks in Chromium all use Backspace.
        let mut non_live = chromium_live_policy();
        non_live.live = false;
        assert!(!should_select(&non_live));

        let mut notepad = chromium_live_policy();
        notepad.exe = Some("notepad.exe");
        assert!(!should_select(&notepad));

        let mut thai_marks = chromium_live_policy();
        thai_marks.context = Some("สวัสดี");
        thai_marks.backspaces = 6;
        assert!(!should_select(&thai_marks));

        // Backspace fallback keeps the pre-fdcd7db gap even in Chromium.
        let gap = delete_gap(false, false, false);
        assert_eq!(gap, DELETE_GAP);
        assert_eq!(delete_gap(false, true, false), crate::verify::SLOW_GAP);

        let batch = build_batch(&[], false, false, 2, "ab", Some(VK_SPACE.0), gap);
        assert_eq!(batch.split, Some(4));
        assert_eq!(
            decode(&batch.inputs),
            vec![
                Ev::Key {
                    vk: VK_BACK.0,
                    up: false,
                    extended: false,
                },
                Ev::Key {
                    vk: VK_BACK.0,
                    up: true,
                    extended: false,
                },
                Ev::Key {
                    vk: VK_BACK.0,
                    up: false,
                    extended: false,
                },
                Ev::Key {
                    vk: VK_BACK.0,
                    up: true,
                    extended: false,
                },
                Ev::Char {
                    unit: 'a' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'a' as u16,
                    up: true,
                },
                Ev::Char {
                    unit: 'b' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'b' as u16,
                    up: true,
                },
                Ev::Key {
                    vk: VK_SPACE.0,
                    up: false,
                    extended: false,
                },
                Ev::Key {
                    vk: VK_SPACE.0,
                    up: true,
                    extended: false,
                },
            ]
        );
    }

    #[test]
    fn select_route_repeated_chars_and_surrogate_pairs_get_key_ups() {
        let char_events = |text: &str| -> Vec<Ev> {
            let batch = build_batch(&[], false, true, 2, text, None, Duration::ZERO);
            decode(&batch.inputs)
                .into_iter()
                .filter(|e| matches!(e, Ev::Char { .. }))
                .collect()
        };

        // Repeated ASCII: "rr" must emit key-up between the two 'r's.
        assert_eq!(
            char_events("rr"),
            vec![
                Ev::Char {
                    unit: 'r' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'r' as u16,
                    up: true,
                },
                Ev::Char {
                    unit: 'r' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'r' as u16,
                    up: true,
                },
            ]
        );

        // Repeated Thai BMP: "รร" must emit key-up between the two 'ร's.
        let ro = 'ร' as u16;
        assert_eq!(
            char_events("รร"),
            vec![
                Ev::Char {
                    unit: ro,
                    up: false,
                },
                Ev::Char { unit: ro, up: true },
                Ev::Char {
                    unit: ro,
                    up: false,
                },
                Ev::Char { unit: ro, up: true },
            ]
        );

        // Repeated non-BMP surrogate pair: "😀😀" compares the full code point,
        // so both UTF-16 units of the first emoji get key-ups before the second.
        let mut buf = [0u16; 2];
        let pair = '😀'.encode_utf16(&mut buf);
        assert_eq!(pair.len(), 2);
        assert_eq!(
            char_events("😀😀"),
            vec![
                Ev::Char {
                    unit: pair[0],
                    up: false,
                },
                Ev::Char {
                    unit: pair[0],
                    up: true,
                },
                Ev::Char {
                    unit: pair[1],
                    up: false,
                },
                Ev::Char {
                    unit: pair[1],
                    up: true,
                },
                Ev::Char {
                    unit: pair[0],
                    up: false,
                },
                Ev::Char {
                    unit: pair[0],
                    up: true,
                },
                Ev::Char {
                    unit: pair[1],
                    up: false,
                },
                Ev::Char {
                    unit: pair[1],
                    up: true,
                },
            ]
        );

        // Non-repeated surrogate pair followed by ASCII only emits key-up at end.
        assert_eq!(
            char_events("😀😀a"),
            vec![
                Ev::Char {
                    unit: pair[0],
                    up: false,
                },
                Ev::Char {
                    unit: pair[0],
                    up: true,
                },
                Ev::Char {
                    unit: pair[1],
                    up: false,
                },
                Ev::Char {
                    unit: pair[1],
                    up: true,
                },
                Ev::Char {
                    unit: pair[0],
                    up: false,
                },
                Ev::Char {
                    unit: pair[1],
                    up: false,
                },
                Ev::Char {
                    unit: 'a' as u16,
                    up: false,
                },
                Ev::Char {
                    unit: 'a' as u16,
                    up: true,
                },
            ]
        );
    }

    #[test]
    fn right_side_and_win_modifiers_are_released_before_shift_left() {
        let held = [0xA3u16, 0x11, 0xA1, 0x10, 0xA5, 0x12, 0x5B, 0x5C];
        let batch = build_batch(&held, false, true, 1, "a", None, Duration::ZERO);
        let events = decode(&batch.inputs);
        let shift_down_pos = events
            .iter()
            .position(|e| {
                *e == Ev::Key {
                    vk: VK_SHIFT.0,
                    up: false,
                    extended: false,
                }
            })
            .expect("Shift+Left down present");
        let prefix = &events[..shift_down_pos];
        assert_eq!(
            prefix,
            &[
                Ev::Key {
                    vk: VK_MENU_MASK,
                    up: false,
                    extended: false,
                },
                Ev::Key {
                    vk: VK_MENU_MASK,
                    up: true,
                    extended: false,
                },
                Ev::Key {
                    vk: 0xA3, // VK_RCONTROL
                    up: true,
                    extended: true,
                },
                Ev::Key {
                    vk: 0x11, // VK_CONTROL
                    up: true,
                    extended: false,
                },
                Ev::Key {
                    vk: 0xA1, // VK_RSHIFT
                    up: true,
                    extended: false,
                },
                Ev::Key {
                    vk: 0x10, // VK_SHIFT
                    up: true,
                    extended: false,
                },
                Ev::Key {
                    vk: 0xA5, // VK_RMENU
                    up: true,
                    extended: true,
                },
                Ev::Key {
                    vk: 0x12, // VK_MENU
                    up: true,
                    extended: false,
                },
                Ev::Key {
                    vk: 0x5B, // VK_LWIN
                    up: true,
                    extended: true,
                },
                Ev::Key {
                    vk: 0x5C, // VK_RWIN
                    up: true,
                    extended: true,
                },
            ]
        );

        // Right Ctrl alone needs no menu mask, and releases before Shift down.
        let rctrl_batch = build_batch(&[0xA3, 0x11], false, true, 1, "a", None, Duration::ZERO);
        let rctrl_events = decode(&rctrl_batch.inputs);
        assert_eq!(
            &rctrl_events[..3],
            &[
                Ev::Key {
                    vk: 0xA3,
                    up: true,
                    extended: true,
                },
                Ev::Key {
                    vk: 0x11,
                    up: true,
                    extended: false,
                },
                Ev::Key {
                    vk: VK_SHIFT.0,
                    up: false,
                    extended: false,
                },
            ]
        );
    }

    #[test]
    fn kill_switch_off_forces_backspace_route() {
        let mut off = chromium_live_policy();
        off.config_enabled = false;
        assert!(!should_select(&off));

        let mut env_off = chromium_live_policy();
        env_off.env_disabled = true;
        assert!(!should_select(&env_off));
    }

    #[test]
    fn google_docs_terminals_passwords_and_inline_fields_use_backspace_route() {
        for title in [
            "Report - Google Docs - Google Chrome",
            "Budget - Google Sheets - Google Chrome",
            "Deck - Google Slides - Microsoft Edge",
            "Cloud Shell - Terminal - Google Chrome",
            "bash - Google Chrome",
        ] {
            let mut p = chromium_live_policy();
            p.window_title = title;
            assert!(!should_select(&p), "must not select in {title:?}");
        }

        let mut domain_terminal = chromium_live_policy();
        domain_terminal.domain = righttype::domain::DOMAIN_TERMINAL;
        assert!(!should_select(&domain_terminal));

        let mut password = chromium_live_policy();
        password.is_password = true;
        assert!(!should_select(&password));

        let mut inline = chromium_live_policy();
        inline.completes_inline = true;
        assert!(!should_select(&inline));

        let mut slow = chromium_live_policy();
        slow.is_slow = true;
        assert!(!should_select(&slow));

        let mut claude = chromium_live_policy();
        claude.exe = Some("claude.exe");
        claude.window_title = "Claude";
        assert!(should_select(&claude));
    }

    #[test]
    fn partial_send_on_select_route_releases_shift_and_reports_uncertain() {
        let batch = build_batch(&[], false, true, 2, "hi", None, Duration::ZERO);
        let mut sent_batches: Vec<Vec<Ev>> = Vec::new();
        let (sent, outcome) = dispatch_batch(
            &batch.inputs,
            batch.split,
            batch.gap,
            true,
            || true,
            |slice| {
                sent_batches.push(decode(slice));
                if sent_batches.len() == 1 {
                    // Simulate partial SendInput after Shift down.
                    2
                } else {
                    slice.len()
                }
            },
            |_| {},
        );
        assert_eq!(sent, 2);
        assert_eq!(outcome, LiveEdit::Uncertain);
        assert_eq!(sent_batches.len(), 2);
        assert_eq!(
            sent_batches[1],
            vec![Ev::Key {
                vk: VK_SHIFT.0,
                up: true,
                extended: false,
            }]
        );
    }

    #[test]
    fn clear_expected_before_caret_drops_stale_context() {
        expect_before_caret("ascii");
        clear_expected_before_caret();
        assert!(CONTEXT.with(|c| c.borrow().is_none()));
    }
}
