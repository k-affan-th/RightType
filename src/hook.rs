//! Low-level keyboard hook (`WH_KEYBOARD_LL`) — Windows only.
//!
//! This is the whole input→correct pipeline, run **synchronously on the hook
//! thread**. Keys pass through normally while we accumulate the current word; in
//! Auto mode a boundary that completes a wrong-layout word is **swallowed** and we
//! inject `backspaces + correction + boundary` in one atomic batch. Doing it
//! synchronously and swallowing the trigger makes the replacement race-free: the
//! mistyped letters are already in the target app before we inject, and because
//! every keystroke is serialised through this one thread, nothing can interleave —
//! even under fast typing. (An earlier async-worker design raced and garbled.)
//!
//! Modifier state (Shift/Ctrl/Alt/Caps) is read live from `GetAsyncKeyState` /
//! `GetKeyState` rather than tracked from the event stream. Tracking it ourselves
//! let a modifier *stick* whenever a key-up was missed — e.g. the Alt+Shift used to
//! switch keyboard layout — which then captured every following letter as if Shift
//! were held. Reading the real key state each time makes sticking impossible.
//!
//! The work here is tiny (a `ToUnicodeEx` call + two hashed dictionary lookups +
//! a small `SendInput`), so the callback stays far under the `LowLevelHooksTimeout`
//! that evicts slow hooks — see `docs/archive/PLAN.md`, Bug 1. We also ignore our own
//! injected events (tagged in `dwExtraInfo`, plus `LLKHF_INJECTED`) so a
//! correction can never feed back into itself.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use zeroize::Zeroize;

use righttype::buffer::{Key, WordBuffer};
use righttype::capskey::{clamp_hold_ms, Action as CapsAction, CapsKey, CapsMode, HOLD_DEFAULT_MS};
use righttype::diag::{self, Shape};
use righttype::hotkeys::{Action, Chord, Hotkeys};
use righttype::layout::{auto_convert_with_layout, LayoutId};
use righttype::ledger::{Cause, Direction, Ending, Len, Outcome, Path};
use righttype::per_app::AppMode;
use righttype::recent::Recent;
use righttype::render;
use righttype::{dict, policy, secret};

use std::ffi::c_void;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_PACKET;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, GetKeyboardLayoutList, ToUnicodeEx, HKL,
    VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, GA_ROOT, GUITHREADINFO, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_INPUTLANGCHANGEREQUEST, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDOWN,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_KEYUP,
};

use crate::{inject, manual, safety};

/// Magic value stamped into `dwExtraInfo` on every event the injector sends, so
/// the hook can recognise and skip our own input with zero timing dependency. The
/// flag travels *with* the event, unlike a shared "injecting" boolean. ("RTYP")
pub const INJECT_TAG: usize = 0x5254_5950;
#[cfg(feature = "hook-timing")]
pub(crate) const DEFERRED_REPLAY_TAG: usize = 0x5254_4452;

/// Set while we inject, as a secondary guard. The tag above is authoritative.
pub static INJECTING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Manual = 0,
    Auto = 1,
    Suggest = 2,
    /// Per-app only: code editors (see `righttype::code`).
    Code = 3,
}

impl Mode {
    fn next(self) -> Self {
        match self {
            Self::Manual => Self::Auto,
            Self::Auto => Self::Suggest,
            Self::Suggest | Self::Code => Self::Manual,
        }
    }

    /// Toast text announcing this mode, in the interface language.
    pub fn label(self) -> &'static str {
        use righttype::i18n::{tr, T};
        tr(match self {
            Self::Manual => T::ToastModeManual,
            Self::Auto => T::ToastModeAuto,
            Self::Suggest => T::ToastModeSuggest,
            Self::Code => T::ToastModeCode,
        })
    }
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Manual as u8);

/// The key last pressed and not yet released (a further key-down of it is an
/// auto-repeat).
static HELD_KEY: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// The hotkeys in use (Settings → Hotkeys).
static HOTKEYS: std::sync::RwLock<Option<Hotkeys>> = std::sync::RwLock::new(None);

pub fn hotkeys() -> Hotkeys {
    HOTKEYS.read().unwrap().clone().unwrap_or_default()
}

pub fn set_hotkeys(hotkeys: Hotkeys) {
    *HOTKEYS.write().unwrap() = Some(hotkeys);
}

/// Settings is waiting for the next chord for this action; the result is
/// posted to `hwnd` as [`WM_HOTKEY_CAPTURED`].
static CAPTURE: Mutex<Option<(Action, isize)>> = Mutex::new(None);
/// The captured chord (`None` inside = cancelled with Esc).
static CAPTURED: Mutex<Option<(Action, Option<Chord>)>> = Mutex::new(None);
pub const WM_HOTKEY_CAPTURED: u32 = 0x8000 + 0x530;

/// Capture the next chord pressed anywhere as the new hotkey for `action`.
pub fn begin_capture(action: Action, hwnd: isize) {
    *CAPTURE.lock().unwrap() = Some((action, hwnd));
}

pub fn cancel_capture() {
    CAPTURE.lock().unwrap().take();
}

/// The chord captured for Settings, once it has been posted.
pub fn take_captured() -> Option<(Action, Option<Chord>)> {
    CAPTURED.lock().unwrap().take()
}

/// While Settings captures a hotkey: the first non-modifier key (CapsLock
/// counts) with the modifiers held is the chord; Esc cancels. The key is
/// swallowed either way.
unsafe fn capture_key(vk: u16) -> bool {
    let Some((action, hwnd)) = *CAPTURE.lock().unwrap() else {
        return false;
    };
    if is_modifier(vk) && vk != VK_CAPITAL.0 {
        return false;
    }
    CAPTURE.lock().unwrap().take();
    let chord = (vk != VK_ESCAPE.0)
        .then(|| Chord::new(is_down(VK_CONTROL), is_down(VK_SHIFT), is_down(VK_MENU), vk));
    *CAPTURED.lock().unwrap() = Some((action, chord));
    let _ = PostMessageW(
        HWND(hwnd as *mut c_void),
        WM_HOTKEY_CAPTURED,
        WPARAM(0),
        LPARAM(0),
    );
    true
}

/// Master on/off, controlled from the tray. When off the hook passes every key
/// straight through and touches nothing.
static ENABLED: AtomicBool = AtomicBool::new(true);

/// What the CapsLock key does (see `CapsMode`), as its discriminant.
static CAPS_MODE: AtomicU8 = AtomicU8::new(0);
/// How long CapsLock must be held to act as CapsLock, in milliseconds.
static CAPS_HOLD_MS: AtomicU32 = AtomicU32::new(HOLD_DEFAULT_MS);

pub fn caps_mode() -> CapsMode {
    match CAPS_MODE.load(Ordering::Relaxed) {
        1 => CapsMode::TapSwitches,
        2 => CapsMode::CapsDisabled,
        _ => CapsMode::Off,
    }
}

pub fn set_caps_mode(m: CapsMode) {
    CAPS_MODE.store(
        match m {
            CapsMode::Off => 0,
            CapsMode::TapSwitches => 1,
            CapsMode::CapsDisabled => 2,
        },
        Ordering::Relaxed,
    );
}

pub fn caps_hold_ms() -> u32 {
    CAPS_HOLD_MS.load(Ordering::Relaxed)
}

pub fn set_caps_hold_ms(ms: u32) {
    let ms = clamp_hold_ms(ms);
    CAPS_HOLD_MS.store(ms, Ordering::Relaxed);
    // The hook thread's machine; a call from another thread updates that
    // thread's copy only, so the hook also syncs it at every press.
    CAPS.with(|c| {
        if let Ok(mut c) = c.try_borrow_mut() {
            c.set_hold_ms(ms);
        }
    });
}

/// How long after the switch a rolled-over key is typed again: the target
/// app must have taken the layout change first. Windows posts the change
/// ahead of the replayed key, so even 0 worked in Notepad; 30 ms leaves room
/// for a busy app (see the e2e probe `capslock_switch.py`).
const CAPS_REPLAY_DELAY_MS: u32 = 30;

thread_local! {
    /// CapsLock as the language key (see `righttype::capskey`). Lives on the
    /// hook thread; its timers run there too.
    static CAPS: RefCell<CapsKey> = RefCell::new(CapsKey::new(caps_hold_ms()));
    /// The running hold timer (0: none).
    static CAPS_TIMER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The foreground window when the press began: a press that ends in
    /// another window does nothing.
    static CAPS_WINDOW: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// CapsLock is physically down (a down seen, its release not yet), so a
    /// down now is an auto-repeat. Kept apart from `HELD_KEY`, which a key
    /// pressed during the press takes over.
    static CAPS_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Keys taken during a press, typed again once the layout has switched:
    /// `(virtual key, Shift held when it was pressed)`.
    static CAPS_REPLAY: RefCell<Vec<(u16, bool)>> = const { RefCell::new(Vec::new()) };
}

thread_local! {
    /// The last rewrite counted in the ledger, so an Undo right after it is
    /// charged to it.
    static LAST_REWRITE: std::cell::Cell<Option<(Cause, Instant)>> = const { std::cell::Cell::new(None) };
    /// Backspaces that may still pass before one reaches into the last
    /// rewrite: the first removes the Space/Enter/Tab that ended the word.
    static REWRITE_BS_SKIP: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

fn ending_of(vk: Option<u16>) -> Ending {
    match vk {
        Some(v) if v == VK_RETURN.0 => Ending::Enter,
        Some(v) if v == VK_TAB.0 => Ending::Tab,
        Some(_) => Ending::Space,
        None => Ending::None,
    }
}

fn ledger_cause(path: Path, direction: Direction, ending: Ending, chars: usize) -> Cause {
    Cause {
        path,
        direction,
        ending,
        // Read where a rewrite is counted (rare), from what the focus worker
        // already learnt when the focus moved: no UI Automation call here.
        field: crate::focus::field_kind(),
        len: Len::of(chars),
    }
}

/// Count a rewrite in the outcome ledger (names and counts, never text).
fn ledger_rewrite(path: Path, direction: Direction, ending: Ending, chars: usize) {
    let cause = ledger_cause(path, direction, ending, chars);
    crate::stats::ledger_rewrite(cause);
    LAST_REWRITE.with(|l| l.set(Some((cause, Instant::now()))));
    REWRITE_BS_SKIP.with(|s| s.set(u8::from(ending != Ending::None)));
}

/// A key reached the app after the last counted rewrite. Typing or a caret
/// move closes the watch; a Backspace that gets past the word's ending and
/// into the rewritten text changes that rewrite from Kept to BackspacedOver,
/// once (the same 30 s window as Undo).
fn watch_rewrite(key: Key) -> Option<Cause> {
    match key {
        Key::Backspace => {
            let (cause, at) = LAST_REWRITE.with(|l| l.get())?;
            if at.elapsed() > Duration::from_secs(30) {
                LAST_REWRITE.with(|l| l.set(None));
                return None;
            }
            if REWRITE_BS_SKIP.with(|s| s.get()) > 0 {
                REWRITE_BS_SKIP.with(|s| s.set(0));
                return None;
            }
            LAST_REWRITE.with(|l| l.set(None));
            Some(cause)
        }
        _ => {
            LAST_REWRITE.with(|l| l.set(None));
            None
        }
    }
}

fn caps_pressed() -> bool {
    CAPS.with(|c| c.borrow().is_pressed())
}

/// Forget the press in progress (focus moved, or CapsLock went somewhere
/// the machine is not used) and stop its timer. The held flag goes too, so
/// the next down is a fresh press even if this press's release is never
/// seen.
fn caps_reset() {
    caps_timer_kill();
    CAPS.with(|c| c.borrow_mut().focus_changed());
    CAPS_HELD.with(|h| h.set(false));
}

/// A CapsLock down is an auto-repeat only while CapsLock is held and the
/// machine has a press going: a held flag left over from a release the hook
/// never saw (UAC, another hook) must not make the next tap a "repeat".
fn caps_is_repeat(was_held: bool, down: bool, machine_pressed: bool) -> bool {
    down && was_held && machine_pressed
}

/// A CapsLock release the hook skips (it came while RightType's own keys
/// were being sent, so it reads as ours) must still end a press of the
/// machine's: left Down, the hold timer would turn CapsLock on for what was
/// a tap. Not our own tagged keys (`toggle_capslock`).
///
/// (`GetAsyncKeyState` cannot tell whether CapsLock is still held: a key
/// the hook swallowed never reaches that state, so a real hold reads as
/// "up" too.)
fn skipped_release_ends_press(vk: u16, key_up: bool, tagged: bool, machine_pressed: bool) -> bool {
    vk == VK_CAPITAL.0 && key_up && !tagged && machine_pressed
}

/// See [`skipped_release_ends_press`]: forget the press (no switch, no
/// CapsLock). Runs inside the hook, maybe while our `SendInput` is in
/// progress, so it only resets state and does no input of its own.
fn caps_release_skipped(vk: u16, key_up: bool, tagged: bool) {
    let pressed = CAPS.with(|c| c.try_borrow().is_ok_and(|c| c.is_pressed()));
    if skipped_release_ends_press(vk, key_up, tagged, pressed) {
        e2e_trace("CapsLock release came while sending keys: press forgotten".into());
        caps_timer_kill();
        CAPS.with(|c| {
            if let Ok(mut c) = c.try_borrow_mut() {
                c.focus_changed();
            }
        });
        CAPS_HELD.with(|h| h.set(false));
    }
}

/// Whether CapsLock is the language key, from what is true now. Ctrl, Alt
/// or Win held makes it a chord, never a language switch (the hotkeys are
/// matched before this).
fn caps_gate(
    enabled: bool,
    mode_on: bool,
    sensitive_app: bool,
    full_screen: bool,
    on_in_app: bool,
    chord_modifier_held: bool,
) -> bool {
    enabled && mode_on && !sensitive_app && !full_screen && on_in_app && !chord_modifier_held
}

/// Ctrl, Alt or a Win key is held now.
unsafe fn chord_modifier_held() -> bool {
    is_down(VK_CONTROL)
        || is_down(VK_MENU)
        || is_down(VIRTUAL_KEY(0x5B))
        || is_down(VIRTUAL_KEY(0x5C))
}

fn caps_timer_kill() {
    let id = CAPS_TIMER.with(|t| t.replace(0));
    if id != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
        }
    }
}

unsafe fn caps_timer_start(ms: u32) {
    caps_timer_kill();
    let id = windows::Win32::UI::WindowsAndMessaging::SetTimer(None, 0, ms, Some(caps_hold_fired));
    CAPS_TIMER.with(|t| t.set(id));
}

/// The foreground window is no longer the one the press began in.
unsafe fn caps_window_moved() -> bool {
    GetForegroundWindow().0 as isize != CAPS_WINDOW.with(|w| w.get())
}

/// The hold timer: CapsLock held long enough acts at once (and says so),
/// without waiting for the release.
unsafe extern "system" fn caps_hold_fired(_: HWND, _: u32, id: usize, _: u32) {
    let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
    if CAPS_TIMER.with(|t| t.get()) != id {
        return; // replaced or cancelled meanwhile
    }
    CAPS_TIMER.with(|t| t.set(0));
    if caps_window_moved() {
        caps_reset();
        return;
    }
    let action = CAPS.with(|c| c.borrow_mut().hold_elapsed(Instant::now()));
    if action == CapsAction::None && caps_pressed() {
        // A timer can come a tick early: look again shortly.
        caps_timer_start(16);
        return;
    }
    caps_act(action, None);
}

/// Switch Thai/English for a CapsLock tap. Returns whether a switch is on
/// its way (not when no layout to switch to is installed).
unsafe fn caps_switch() -> bool {
    let to = match policy::supported_layout_id(layout_id(effective_layout())) {
        Some(policy::InputLayout::ThaiKedmanee) => policy::InputLayout::UsQwerty,
        _ => policy::InputLayout::ThaiKedmanee,
    };
    activate_layout(to);
    let switched = policy::supported_layout_id(layout_id(effective_layout())) == Some(to);
    if switched {
        feedback_switch(|| caps_in_password_field());
    }
    if switched && crate::caret::is_enabled() && !caps_in_password_field() {
        crate::overlay::badge_at_caret(match to {
            policy::InputLayout::ThaiKedmanee => "ไทย",
            policy::InputLayout::UsQwerty => "EN",
        });
    }
    switched
}

/// No badge at a password field (the switch itself still happens there).
unsafe fn caps_in_password_field() -> bool {
    safety::is_password_field() || crate::focus::is_password_field()
}

/// Carry out what the CapsLock machine decided. No waiting: posts and one
/// `SendInput` at most, so it fits in the hook's time.
unsafe fn caps_act(action: CapsAction, vk: Option<u16>) {
    match action {
        CapsAction::None => {}
        CapsAction::Switch => {
            trace_note("CapsLock tap: language switched");
            caps_switch();
        }
        CapsAction::ToggleCapsLock => {
            // "CapsLock off" mode: a hold does nothing at all.
            if caps_mode() == CapsMode::TapSwitches {
                trace_note("CapsLock held: CapsLock toggled");
                // Turning it on: say so before a sentence comes out in capitals.
                let turning_on = !caps_on();
                inject::toggle_capslock();
                if turning_on && !caps_in_password_field() {
                    crate::overlay::notice_at_caret("CAPS");
                }
            }
        }
        CapsAction::Revert => {
            trace_note("CapsLock peek released: reverted to original layout");
            caps_switch();
        }
        CapsAction::SwitchThenReplay => {
            // A key the switch could not apply to is dropped, never typed
            // twice or in the old layout.
            if caps_switch() {
                if let Some(vk) = vk {
                    trace_note("CapsLock rollover: key typed in the new layout");
                    caps_replay_later(vk);
                }
            } else {
                trace_note("CapsLock rollover: no layout to switch to, key dropped");
            }
        }
    }
}

/// Type `vk` again after [`CAPS_REPLAY_DELAY_MS`], after any key already
/// waiting (keys come out in the order they were pressed).
unsafe fn caps_replay_later(vk: u16) {
    let first = CAPS_REPLAY.with(|q| {
        let mut q = q.borrow_mut();
        q.push((vk, is_down(VK_SHIFT)));
        q.len() == 1
    });
    if !first {
        return; // the timer for the first one types them all
    }
    unsafe extern "system" fn fire(_: HWND, _: u32, id: usize, _: u32) {
        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
        let keys = CAPS_REPLAY.with(|q| std::mem::take(&mut *q.borrow_mut()));
        caps_replay_now(keys);
    }
    let id = if caps_replay_timer_fails_for_test() {
        0
    } else {
        windows::Win32::UI::WindowsAndMessaging::SetTimer(None, 0, CAPS_REPLAY_DELAY_MS, Some(fire))
    };
    // No timer (Windows out of timers): nothing would ever empty the queue,
    // and `caps_other_key` swallows every key while it is not empty. Type
    // the waiting keys now instead. The switch was posted ahead of them, so
    // they still come out in the new layout (0 ms passed in the probe), in
    // order, none lost — dropping them would lose the typed key.
    let keys = CAPS_REPLAY.with(|q| replay_unscheduled(&mut q.borrow_mut(), id));
    if !keys.is_empty() {
        trace_note("CapsLock rollover: no timer, key typed at once");
        caps_replay_now(keys);
    }
}

/// The keys to type at once: all those waiting when no timer was started
/// for them (`timer` is 0), none otherwise. Keeps "the queue is not empty
/// only while a timer will empty it".
fn replay_unscheduled(queue: &mut Vec<(u16, bool)>, timer: usize) -> Vec<(u16, bool)> {
    if timer == 0 {
        std::mem::take(queue)
    } else {
        Vec::new()
    }
}

/// Debug e2e builds: `RIGHTTYPE_E2E_REPLAY_TIMER_FAILS` makes the replay
/// timer "fail", to exercise the path above. Always off in release.
fn caps_replay_timer_fails_for_test() -> bool {
    cfg!(debug_assertions)
        && debug_e2e_accepts_injected()
        && std::env::var_os("RIGHTTYPE_E2E_REPLAY_TIMER_FAILS").is_some()
}

// Opt-in fixture prototype. The timer dispatches on the message-loop thread
// after the low-level callback returns. A production dispatcher also needs a
// replay path that maintains editing state under overload.
#[cfg(feature = "hook-timing")]
mod deferred_native {
    use super::*;
    use righttype::deferred_edit::{Context, DeferredEdit, Enqueue, Outcome};
    use zeroize::Zeroizing;

    #[derive(Clone, Copy)]
    enum Replay {
        Boundary,
        Edge(u16, bool, bool),
    }

    unsafe fn replay(work: Work, outcome: Outcome) {
        let context = work.context;
        let field = work.field;
        let events = work.keys.complete(context, outcome);
        let edges: Vec<_> = events
            .into_iter()
            .flat_map(|event| {
                match event {
                    Replay::Boundary => [
                        Some((VK_SPACE.0, false, false)),
                        Some((VK_SPACE.0, true, false)),
                    ],
                    Replay::Edge(vk, up, extended) => [Some((vk, up, extended)), None],
                }
                .into_iter()
                .flatten()
            })
            .collect();
        if edges.is_empty() {
            return;
        }
        REPLAYING.with(|slot| {
            let previous = slot.replace(Some(ReplayBatch {
                context,
                field,
                edges: edges.iter().copied().collect(),
            }));
            debug_assert!(previous.is_none(), "replay cannot start another replay");
        });
        let sent = inject::replay_deferred_events(edges);
        REPLAYING.with(|slot| slot.take());
        if !sent {
            righttype::diag::note("deferred key replay incomplete", &[]);
            caret_may_have_moved();
        }
    }

    struct Work {
        timer: usize,
        started: bool,
        boundary_released: bool,
        context: Context,
        field: isize,
        original: Zeroizing<String>,
        corrected: Zeroizing<String>,
        keys: DeferredEdit<Replay, 128>,
    }

    struct ReplayBatch {
        context: Context,
        field: isize,
        edges: std::collections::VecDeque<(u16, bool, bool)>,
    }

    pub(super) enum Admission {
        External,
        Replay,
        Stale,
    }

    thread_local! {
        static PENDING: RefCell<Option<Work>> = const { RefCell::new(None) };
        static REPLAYING: RefCell<Option<ReplayBatch>> = const { RefCell::new(None) };
    }

    pub(super) unsafe fn admit_replayed(kb: &KBDLLHOOKSTRUCT, msg: u32) -> Admission {
        if kb.dwExtraInfo != DEFERRED_REPLAY_TAG || (kb.flags.0 & LLKHF_INJECTED.0) == 0 {
            return Admission::External;
        }
        let up = msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN;
        let edge = (kb.vkCode as u16, up, kb.flags.0 & 1 != 0);
        let destination = REPLAYING.with(|slot| {
            let mut slot = slot.borrow_mut();
            let batch = slot.as_mut()?;
            if batch.edges.front() != Some(&edge) {
                return None;
            }
            batch.edges.pop_front();
            Some((batch.context, batch.field))
        });
        let Some((expected, field)) = destination else {
            return Admission::External;
        };
        if destination_is_current(expected, field) {
            Admission::Replay
        } else {
            Admission::Stale
        }
    }

    unsafe fn context() -> Context {
        Context {
            window: GetForegroundWindow().0 as isize,
            generation: crate::focus::generation(),
        }
    }

    unsafe fn destination_is_current(expected: Context, field: isize) -> bool {
        context() == expected
            && crate::focus::has_current_answer()
            && crate::focus::TextBox::focused().is_ok_and(|target| target.identity() == field)
    }

    pub(super) unsafe fn schedule(original: &str, corrected: &str) -> bool {
        if !debug_e2e_accepts_injected() || std::env::var_os("RIGHTTYPE_E2E_DEFER_NATIVE").is_none() {
            return false;
        }
        if REPLAYING.with(|slot| slot.borrow().is_some()) {
            return false;
        }
        if is_current_chat_app()
            || tags_language_here()
            || caps_on()
            || is_down(VK_SHIFT)
            || is_down(VK_CONTROL)
            || is_down(VK_MENU)
        {
            return false;
        }
        let Ok(field) = crate::focus::TextBox::focused() else {
            return false;
        };
        let context = context();
        let work = Work {
            timer: 0,
            started: false,
            boundary_released: false,
            context,
            field: field.identity(),
            original: Zeroizing::new(original.to_owned()),
            corrected: Zeroizing::new(corrected.to_owned()),
            keys: DeferredEdit::new(context, Replay::Boundary),
        };
        if PENDING.with(|slot| slot.borrow().is_some()) {
            return false;
        }
        PENDING.with(|slot| *slot.borrow_mut() = Some(work));
        let timer = if std::env::var_os("RIGHTTYPE_E2E_DEFER_NATIVE_TIMER_FAIL").is_some() {
            0
        } else {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(None, 0, 1, Some(finish))
        };
        if timer == 0 {
            PENDING.with(|slot| slot.borrow_mut().take());
        } else {
            PENDING.with(|slot| slot.borrow_mut().as_mut().unwrap().timer = timer);
        }
        timer != 0
    }

    pub(super) unsafe fn hold(vk: u16, up: bool, extended: bool) -> bool {
        if REPLAYING.with(|slot| slot.borrow().is_some()) {
            return false;
        }
        let mut fallback = None;
        let held = PENDING.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(work) = slot.as_mut() else {
                return false;
            };
            let now = context();
            if !crate::focus::has_current_answer()
                || !crate::focus::TextBox::focused().is_ok_and(|field| field.identity() == work.field)
            {
                slot.take();
                return false;
            }
            if vk == VK_SPACE.0 && up && !work.boundary_released {
                work.boundary_released = true;
                return true;
            }
            let edge = Replay::Edge(vk, up, extended);
            let queued = if work.started {
                work.keys.enqueue_in_flight(now, edge)
            } else {
                work.keys.enqueue(now, edge)
            };
            match queued {
                Enqueue::Held => {
                    if !work.started && work.keys.remaining() == 0 {
                        fallback = slot.take();
                    }
                    true
                }
                Enqueue::FocusChanged => {
                    slot.take();
                    false
                }
                Enqueue::Full => {
                    if !work.started {
                        fallback = slot.take();
                    }
                    false
                }
            }
        });
        if let Some(work) = fallback {
            replay(work, Outcome::Untouched);
        }
        held
    }

    unsafe extern "system" fn finish(_: HWND, _: u32, timer: usize, _: u32) {
        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, timer);
        // Keep an empty batch in the slot during cross-process calls. Nested
        // keyboard events join that batch until the edit has finished.
        let Some(work) = PENDING.with(|slot| {
            let mut slot = slot.borrow_mut();
            let work = slot.as_mut()?;
            if work.timer != timer || work.started {
                return None;
            }
            work.started = true;
            Some((
                work.context,
                work.field,
                std::mem::take(&mut work.original),
                std::mem::take(&mut work.corrected),
            ))
        }) else {
            return;
        };
        let (original_context, identity, original, corrected) = work;
        let valid = || destination_is_current(original_context, identity);
        let mut outcome = Outcome::Uncertain;
        if valid() {
            if !is_enabled() || mode_here() != Some(Mode::Auto) {
                outcome = Outcome::Untouched;
            } else if let Ok(field) = crate::focus::TextBox::focused() {
                let replacement = Zeroizing::new(format!("{} ", corrected.as_str()));
                outcome = match field.replace_before_caret_if(
                    original.chars().count(),
                    &replacement,
                    Some(&original),
                    true,
                    || valid() && is_enabled() && mode_here() == Some(Mode::Auto),
                ) {
                    Ok(()) => {
                        if valid() {
                            let restore = Zeroizing::new(format!("{} ", original.as_str()));
                            set_undo(replacement.chars().count(), &restore, UndoKind::AutoWord);
                            crate::stats::record_auto();
                            feedback_correction(&original, &corrected);
                            remember_completed(&corrected, VK_SPACE.0, true);
                            activate_layout(layout_of(&corrected));
                        }
                        Outcome::Applied
                    }
                    Err(crate::focus::ReplaceError::Untouched(_)) => Outcome::Untouched,
                    Err(crate::focus::ReplaceError::Unknown(_)) => Outcome::Uncertain,
                };
            }
        }
        if let Some(work) = PENDING.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_ref().is_some_and(|work| work.timer == timer) {
                slot.take()
            } else {
                None
            }
        }) {
            if valid() {
                replay(work, outcome);
            }
        }
    }
}

/// Type rolled-over keys again, each with Shift as it was when it was
/// pressed: Shift let go meanwhile is pressed with it, Shift pressed
/// meanwhile (the next letter's) is let go around it.
unsafe fn caps_replay_now(keys: Vec<(u16, bool)>) {
    for (vk, shifted) in keys {
        let shift_now = is_down(VK_SHIFT);
        if shifted && !shift_now {
            inject::press_chord(&[VK_SHIFT.0, vk]);
        } else if !shifted && shift_now {
            inject::release_keys(&[VK_SHIFT.0]);
            inject::replay_key(vk);
            inject::hold_again(VK_SHIFT.0);
        } else {
            inject::replay_key(vk);
        }
    }
}

/// Whether CapsLock is the language key here; otherwise it is plain
/// CapsLock. Password fields are deliberately not excluded: switching the
/// language there is harmless and is what the typist pressed it for.
unsafe fn caps_machine_here() -> bool {
    caps_gate(
        is_enabled(),
        caps_mode() != CapsMode::Off,
        STATE.with(|s| s.borrow().sensitive_app),
        safety::is_full_screen(),
        mode_here().is_some(),
        chord_modifier_held(),
    )
}

/// A key other than CapsLock and the modifiers went down. While CapsLock is
/// down it is a rollover: the language switches and the key is typed again
/// in the new one. Returns `true` to swallow the key.
unsafe fn caps_other_key(vk: u16, repeat: bool) -> bool {
    // Win counts as a modifier here (Caps+Win+key is a shortcut).
    if is_modifier(vk) || vk == VK_CAPITAL.0 || vk == 0x5B || vk == 0x5C {
        return false;
    }
    // A key behind a replay still waiting goes after it.
    if !repeat && CAPS_REPLAY.with(|q| !q.borrow().is_empty()) {
        caps_replay_later(vk);
        return true;
    }
    if !caps_pressed() {
        return false;
    }
    if chord_modifier_held() {
        // A shortcut (Alt+Tab, Ctrl+C) during the press, not typing: the
        // press is over and the key is the app's.
        trace_note("CapsLock press ended by a shortcut");
        caps_reset();
        return false;
    }
    if repeat {
        return false;
    }
    let action = CAPS.with(|c| c.borrow_mut().other_key_down(Instant::now()));
    if action != CapsAction::SwitchThenReplay {
        return false;
    }
    caps_timer_kill();
    caps_act(action, Some(vk));
    // The word starts with the replayed key, which the hook never sees (it
    // is ours): the buffer would miss its first letter, so this word is the
    // typist's and is left alone.
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.buf.clear();
        st.owned = None;
        st.mark = TokenMark::Decided { learn: false };
    });
    true
}

/// How many more automatic fixes this session show the Shift+Backspace tip.
static UNDO_TIPS_LEFT: AtomicU32 = AtomicU32::new(3);

/// Is RightType currently enabled?
pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Enable or disable all correction.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    if !on {
        manual::close_review();
        cancel_layout_sync();
        completion_clear();
        line_tracker_reset();
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.buf.clear();
            st.owned = None;
            st.mark = TokenMark::Plain;
            st.undo = None;
            st.recent.clear();
            st.offers.clear();
            st.live_hint = None;
            st.lexical_tracker.reset();
        });
    }
}

fn cancel_layout_sync() {
    STATE.with(|state| state.borrow_mut().pending_hkl = None);
    ENGINE.with(|engine| engine.borrow_mut().quenching.cancel());
}

pub fn mode() -> Mode {
    match MODE.load(Ordering::Relaxed) {
        1 => Mode::Auto,
        2 => Mode::Suggest,
        _ => Mode::Manual,
    }
}

/// Behavior for an embedded RightType typing sandbox (`Edit` control inside Settings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxMode {
    FollowSelected,
    AlwaysAuto,
}

static PASSTHROUGH_HWNDS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static SANDBOX_HWNDS: Mutex<Vec<(isize, SandboxMode)>> = Mutex::new(Vec::new());

/// Register own-window Edit controls whose input must pass through untouched
/// (Settings Search, Word list / Phrase entry, Snippet trigger).
pub fn set_passthrough_hwnds(hwnds: &[isize]) {
    if let Ok(mut guard) = PASSTHROUGH_HWNDS.lock() {
        *guard = hwnds.to_vec();
    }
}

/// Register own-window typing sandboxes and how `mode_here` treats them.
pub fn set_sandbox_hwnds(hwnds: &[(isize, SandboxMode)]) {
    if let Ok(mut guard) = SANDBOX_HWNDS.lock() {
        *guard = hwnds.to_vec();
    }
}

unsafe fn focused_own_control() -> isize {
    let fg = GetForegroundWindow();
    if fg.0.is_null() {
        return 0;
    }
    let mut pid = 0u32;
    let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
    if pid == 0 || pid != windows::Win32::System::Threading::GetCurrentProcessId() {
        return 0;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if GetGUIThreadInfo(tid, &mut info).is_ok() && !info.hwndFocus.0.is_null() {
        let mut focus_pid = 0u32;
        GetWindowThreadProcessId(info.hwndFocus, Some(&mut focus_pid));
        if focus_pid == pid {
            return info.hwndFocus.0 as isize;
        }
    }
    let tracked = crate::focus::own_focused_hwnd();
    if tracked != 0 {
        tracked
    } else {
        fg.0 as isize
    }
}

fn is_passthrough_hwnd(hwnd: isize) -> bool {
    hwnd != 0
        && PASSTHROUGH_HWNDS
            .lock()
            .ok()
            .is_some_and(|list| list.contains(&hwnd))
}

unsafe fn is_passthrough_own() -> bool {
    is_passthrough_hwnd(focused_own_control())
}

fn sandbox_mode_for_hwnd(hwnd: isize) -> Option<SandboxMode> {
    if hwnd == 0 {
        return None;
    }
    SANDBOX_HWNDS
        .lock()
        .ok()
        .and_then(|list| list.iter().copied().find(|(h, _)| *h == hwnd).map(|(_, m)| m))
}

#[cfg(test)]
fn mode_for_own_hwnd(
    own_hwnd: isize,
    passthrough: &[isize],
    sandbox: &[(isize, SandboxMode)],
    selected_mode: Mode,
    base: Option<Mode>,
) -> Option<Mode> {
    if own_hwnd != 0 {
        if passthrough.contains(&own_hwnd) {
            return None;
        }
        if let Some((_, sb_mode)) = sandbox.iter().copied().find(|(h, _)| *h == own_hwnd) {
            return Some(match sb_mode {
                SandboxMode::FollowSelected => selected_mode,
                SandboxMode::AlwaysAuto => Mode::Auto,
            });
        }
    }
    base
}

/// Mode active in the current app (`apps`), falling back to `mode()` when none.
/// Returns `None` when RightType is off in this field/app or inside an own
/// passthrough input box (Settings Search / phrase / snippet trigger).
fn mode_here() -> Option<Mode> {
    let own_hwnd = unsafe { focused_own_control() };
    if own_hwnd != 0 {
        if is_passthrough_hwnd(own_hwnd) {
            return None;
        }
        if let Some(sb_mode) = sandbox_mode_for_hwnd(own_hwnd) {
            return Some(match sb_mode {
                SandboxMode::FollowSelected => mode(),
                SandboxMode::AlwaysAuto => Mode::Auto,
            });
        }
    }
    if crate::focus::field_is_off() {
        return None;
    }
    let own = STATE.with(|s| s.borrow().app_exe.as_deref().and_then(crate::apps::lookup));
    match own {
        Some(AppMode::Off) => None,
        Some(AppMode::Auto) => Some(Mode::Auto),
        Some(AppMode::Suggest) => Some(Mode::Suggest),
        Some(AppMode::Manual) => Some(Mode::Manual),
        Some(AppMode::Code) => Some(Mode::Code),
        None => Some(mode()),
    }
}

impl From<Mode> for AppMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Auto => AppMode::Auto,
            Mode::Suggest => AppMode::Suggest,
            Mode::Manual => AppMode::Manual,
            Mode::Code => AppMode::Code,
        }
    }
}

/// Ctrl+CapsLock: cycle the mode. In an app with its own mode that is the
/// mode cycled (so the hotkey does what it visibly does there); elsewhere the
/// global one.
unsafe fn cycle_mode() {
    use righttype::i18n::{tr, trf, T};
    let exe = safety::foreground_exe(GetForegroundWindow());
    let own = exe.as_deref().and_then(crate::apps::lookup);
    match (exe, own) {
        (Some(exe), Some(own)) => {
            let next = match own {
                AppMode::Manual => Mode::Auto,
                AppMode::Auto => Mode::Suggest,
                // Suggest, or Off (switched on again by the hotkey).
                _ => Mode::Manual,
            };
            crate::apps::set(&exe, Some(next.into()));
            crate::overlay::show(&trf(
                T::ToastAppMode,
                &[
                    (
                        "mode",
                        tr(match next {
                            Mode::Auto => T::ModeAuto,
                            Mode::Suggest => T::ModeSuggest,
                            Mode::Manual => T::ModeManual,
                            Mode::Code => T::ModeCode,
                        }),
                    ),
                    ("app", &exe),
                ],
            ));
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.offers.clear();
                st.live_hint = None;
                st.bracket_tracker.reset();
                st.reversal_buffer.clear();
            });
            completion_clear();
        }
        _ => {
            let next = mode().next();
            set_mode(next);
            completion_clear();
            STATE.with(|s| s.borrow_mut().live_hint = None);
            crate::overlay::show(next.label());
        }
    }
    crate::config::persist_async();
}

pub fn set_mode(mode: Mode) {
    MODE.store(mode as u8, Ordering::Relaxed);
    STATE.with(|s| s.borrow_mut().offers.clear());
}

thread_local! {
    /// Per-thread pipeline state. The hook callback always runs on the installing
    /// thread, so this persists across callbacks without locking.
    static STATE: RefCell<HookState> = RefCell::new(HookState::new());
    /// Autonomous Zero-Friction Engine driving momentum, domain, dual-hypothesis decoding,
    /// and in-flight key quenching.
    pub static ENGINE: RefCell<righttype::syncer::AutonomousEngine> = RefCell::new(righttype::syncer::AutonomousEngine::new());
}

struct HookState {
    buf: WordBuffer,
    seed: secret::SeedTracker,
    lexical_tracker: righttype::code::LexicalTracker,
    bracket_tracker: righttype::bracket::BracketTracker,
    reversal_buffer: righttype::reversal::ReversalBuffer,
    /// Foreground window + keyboard layout the buffer belongs to. When either
    /// changes — Alt-Tab, a click into another app, or a Thai/Eng layout switch —
    /// the buffered word no longer matches what's in front of the caret, so we
    /// drop it. This keeps the buffer honest across exactly the cases the user
    /// hit (switching layout mid-sentence left stale context behind).
    last_hwnd: isize,
    last_hkl: isize,
    /// Focus generation supplied by the UIA WinEvent hook. This catches focus
    /// changes between controls in the same top-level window.
    last_focus_generation: u64,
    /// When the context last changed (the run was dropped).
    context_since: Instant,
    /// Whether the current foreground app is blacklisted (wallet / password
    /// manager / terminal). Recomputed only when the window changes — opening the
    /// process every keystroke would be wasteful.
    sensitive_app: bool,
    /// The foreground app's executable name (lower case), for its per-app mode.
    /// Recomputed with `sensitive_app`.
    app_exe: Option<String>,
    /// Whether the foreground window title is Google Sheets (where Tab moves
    /// between cells and cells complete inline). Updated on window or focus changes.
    google_sheets: bool,
    /// The most recent correction, kept for one-shot Undo (Ctrl+Shift+CapsLock).
    /// Cleared after use and whenever focus/layout changes (an undo that retypes
    /// into a different window/context than the one it corrected would be wrong).
    undo: Option<UndoRecord>,
    /// The layout we requested to switch to, while the target app has not yet
    /// reported it. Keystrokes in that window are translated with *this* layout:
    /// the app processes our posted switch before the next key's input message,
    /// so it already types in the new layout even though `GetKeyboardLayout`
    /// still reports the old one.
    pending_hkl: Option<PendingLayout>,
    /// D-008: set while we own what is on screen for the current run.
    owned: Option<OwnedRun>,
    /// D-009: who has decided what the current token is.
    mark: TokenMark,
    /// The last few completed words, as on screen, for Shift+Backspace right
    /// after a boundary (pressed again: the word before, and so on).
    recent: Recent,
    /// Suggest hints still on offer (see `righttype::offers`).
    offers: righttype::offers::OfferQueue,
    /// A Suggest hint shown while the word is still being typed (Suggest
    /// mode): Tab flips the word in progress. Only where it was shown.
    live_hint: Option<LiveHint>,
}

#[derive(Clone, Copy)]
struct LiveHint {
    hwnd: isize,
    focus_generation: u64,
    created: Instant,
}

impl HookState {
    fn new() -> Self {
        Self {
            buf: WordBuffer::new(),
            seed: secret::SeedTracker::new(),
            lexical_tracker: righttype::code::LexicalTracker::new(),
            bracket_tracker: righttype::bracket::BracketTracker::new(),
            reversal_buffer: righttype::reversal::ReversalBuffer::new(),
            last_hwnd: 0,
            last_hkl: 0,
            last_focus_generation: 0,
            context_since: Instant::now(),
            sensitive_app: false,
            app_exe: None,
            google_sheets: false,
            undo: None,
            pending_hkl: None,
            owned: None,
            mark: TokenMark::Plain,
            recent: Recent::new(),
            offers: righttype::offers::OfferQueue::new(),
            live_hint: None,
        }
    }
}

/// D-009: who has decided what the token in progress is. Reset at every
/// boundary and every time the buffer is dropped.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenMark {
    /// Nobody yet: Auto may render and revise it.
    Plain,
    /// RightType converted part of it on its own (an anchored run) and the rest
    /// is arriving natively in the new layout. The buffer holds the whole token
    /// as it is on screen, so its boundary can still revise all of it.
    Converted,
    /// Already corrected to English. The boundary records the whole token
    /// without passing it through wrong-layout detection again.
    LiveEnglish,
    /// The live attempt made no edit. Try once more on the whole word.
    DeferredEnglish,
    /// The typist settled it by hand (withdrew our reading, undid an anchor, or
    /// flipped it). Auto leaves it alone; `learn` when what they rejected was
    /// RightType's own conversion, so the finished word is remembered.
    Decided { learn: bool },
}

/// How long a requested layout switch may stay unconfirmed before we assume
/// the app ignored it and fall back to what Windows reports.
const PENDING_LAYOUT_GRACE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
struct PendingLayout {
    hkl: isize,
    since: Instant,
    window: isize,
    focus_generation: u64,
}

impl PendingLayout {
    fn belongs_to(self, window: isize, focus_generation: u64) -> bool {
        self.window == window && self.focus_generation == focus_generation
    }
}

/// D-008: a run whose on-screen text RightType is currently responsible for.
///
/// While this exists every keystroke is swallowed and the screen is moved to the
/// run's current best reading, so a reading chosen early can still be withdrawn.
/// It lives exactly as long as the run in [`WordBuffer`] does and is wiped at the
/// same moments, so revisability costs no extra retention of typed text.
struct OwnedRun {
    /// What we have put on screen for this run.
    rendered: String,
    /// Consecutive keystrokes the Thai reading has survived.
    stable: usize,
}

impl Drop for OwnedRun {
    fn drop(&mut self) {
        self.rendered.zeroize();
    }
}

/// Tab takes a Suggest hint only this soon after it appeared; later, Tab is
/// just Tab again.
const SUGGEST_TAB_WINDOW: Duration = Duration::from_secs(4);

/// A reversible correction: how many characters to delete, and what to retype
/// to restore the pre-correction text exactly.
struct UndoRecord {
    /// Characters now present in the app (after the correction) to delete.
    injected_len: usize,
    /// Text to retype to restore what was there before.
    restore_text: String,
    /// A contextual undo must find the same displayed suffix before editing it.
    verified_suffix: Option<zeroize::Zeroizing<String>>,
    kind: UndoKind,
    created_at: Instant,
}

/// Who made a correction, which decides what undoing it teaches us.
#[derive(Clone, Copy, PartialEq, Eq)]
enum UndoKind {
    /// The typist asked for it (hotkey, suggestion): undo just reverts.
    Manual,
    /// RightType corrected a complete word on its own. Undoing it says "that
    /// was a real word", so the restored word is learned.
    AutoWord,
    Contextual,
    /// RightType read the short word before the one just typed as Thai too
    /// (`policy::lookback_reading`). Undoing it puts both back as typed and
    /// teaches the dictionary that the earlier word is English (`LOOKBACK_PREV`).
    LookBack,
    /// RightType read the short word right after a number it converted as Thai
    /// (`policy::after_number_reading`). Undoing it puts the word back as typed
    /// and keeps it English (`AFTER_NUMBER_WORD`).
    AfterNumber,
    /// RightType put a name typed on the Thai keyboard back as English
    /// (`policy::name_reading`). Undoing it puts the Thai back as typed and
    /// teaches nothing to either dictionary: the Thai is not a word, it is
    /// only left alone from now on (`NAME_KEPT`).
    Name,
    /// RightType anchored a run mid-word. Undoing it hands the token back to
    /// the typist; it is learned once they finish it.
    AutoMidToken,
    /// RightType put right a word typed with CapsLock on by accident and
    /// turned CapsLock off. Undoing it (Ctrl+Shift+CapsLock, or the next
    /// Shift+Backspace) puts the capitals back and turns CapsLock on again:
    /// they were meant (code, acronyms).
    CapsAccident,
    /// RightType put right a common Thai misspelling (this one). Undoing it
    /// (Shift+Backspace, Ctrl+Shift+CapsLock, or Backspace right after)
    /// puts back what was typed, and that word is not fixed again this run.
    /// The misspelling is kept in `SPELLING_FIXED` until the fix is undone
    /// or another word is fixed.
    Spelling,
    /// A snippet was expanded. Undoing it puts the trigger back; nothing is
    /// learned.
    Snippet,
}

/// The typist's snippets (Settings → Snippets).
static SNIPPETS: std::sync::RwLock<Vec<righttype::snippets::Snippet>> =
    std::sync::RwLock::new(Vec::new());

pub fn snippets() -> Vec<righttype::snippets::Snippet> {
    SNIPPETS.read().map(|l| l.clone()).unwrap_or_default()
}

pub fn set_snippets(list: Vec<righttype::snippets::Snippet>) {
    if let Ok(mut l) = SNIPPETS.write() {
        *l = list;
    }
}

/// Put a snippet's `text` in place of its trigger `word`, then the boundary
/// `vk`. Line breaks are typed as Enter.
/// The local date and time, for a snippet's date and time fields.
pub(crate) fn snippet_now() -> righttype::snippets::Now {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    righttype::snippets::Now {
        year: t.wYear as u32,
        month: t.wMonth as u32,
        day: t.wDay as u32,
        weekday: t.wDayOfWeek as u32,
        hour: t.wHour as u32,
        minute: t.wMinute as u32,
    }
}

unsafe fn expand_snippet(word: &str, vk: u16, text: &str) -> bool {
    // A macro: take the trigger away, then the worker runs its steps (they
    // wait and press keys, so not here on the hook).
    if let Some(Ok(steps)) = righttype::macros::steps(text) {
        let shown = policy::shown_with_caps(word, caps_on());
        inject::expect_before_caret(&shown);
        if !inject::apply(word.chars().count(), "", None) {
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
            return false;
        }
        crate::manual::request_macro(GetForegroundWindow().0 as isize, steps, false);
        return true;
    }
    // Its date and time fields, for now.
    let now = snippet_now();
    let filled = zeroize::Zeroizing::new(righttype::snippets::fill(text, &now));
    let text = filled.as_str();
    let shown = policy::shown_with_caps(word, caps_on());
    inject::expect_before_caret(&shown);
    let lines: Vec<&str> = text.split('\n').collect();
    let chat = is_current_chat_app();
    for (i, line) in lines.iter().enumerate() {
        let delete = if i == 0 { word.chars().count() } else { 0 };
        if i + 1 < lines.len() {
            if chat {
                if !inject::apply(delete, line, None)
                    || !inject::press_chord(&[VK_SHIFT.0, VK_RETURN.0])
                {
                    crate::overlay::show(righttype::i18n::tr(
                        righttype::i18n::T::ErrCorrectionInject,
                    ));
                    return false;
                }
            } else if !inject::apply(delete, line, Some(VK_RETURN.0)) {
                crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
                return false;
            }
        } else if !inject::apply(delete, line, Some(vk)) {
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
            return false;
        }
    }
    let mut restore = format!("{shown}{}", boundary_literal(vk));
    set_undo(text.chars().count() + 1, &restore, UndoKind::Snippet);
    restore.zeroize();
    true
}

/// Put right common Thai misspellings (opt-in; `righttype::spelling`).
static FIX_SPELLING: AtomicBool = AtomicBool::new(false);

pub fn fixes_spelling() -> bool {
    FIX_SPELLING.load(Ordering::Relaxed)
}

pub fn set_fixes_spelling(on: bool) {
    FIX_SPELLING.store(on, Ordering::Relaxed);
}

/// Write English prefixes with their hyphen (`relogin` → `re-login`; on by
/// default; `righttype::english::hyphenated`).
static FIX_HYPHENS: AtomicBool = AtomicBool::new(true);

pub fn fixes_hyphens() -> bool {
    FIX_HYPHENS.load(Ordering::Relaxed)
}

pub fn set_fixes_hyphens(on: bool) {
    FIX_HYPHENS.store(on, Ordering::Relaxed);
}

/// Auto shows Thai while a word is typed (on by default). Off, a word is judged
/// only at its boundary, as in programs that tag text by language.
static LIVE_TYPING: AtomicBool = AtomicBool::new(true);

pub fn live_typing() -> bool {
    LIVE_TYPING.load(Ordering::Relaxed)
}

pub fn set_live_typing(on: bool) {
    LIVE_TYPING.store(on, Ordering::Relaxed);
}

/// Code editors start with live typing off; this keeps it on there too.
static LIVE_TYPING_IN_EDITORS: AtomicBool = AtomicBool::new(false);

pub fn live_typing_in_editors() -> bool {
    LIVE_TYPING_IN_EDITORS.load(Ordering::Relaxed)
}

pub fn set_live_typing_in_editors(on: bool) {
    LIVE_TYPING_IN_EDITORS.store(on, Ordering::Relaxed);
}

/// Live typing in the focused program: the setting, except in code editors
/// unless the user kept it on there.
fn live_typing_here() -> bool {
    live_typing()
        && (live_typing_in_editors()
            || !current_app().is_some_and(|e| righttype::code::is_code_editor(&e)))
}

/// What to do about a key that changes how the next keys type (NumLock off
/// on the keypad, Insert): nothing, say so, or put it right.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyGuard {
    Off,
    Warn,
    /// The keypad: turn NumLock on and type the digit. Insert: hold it back.
    Fix,
}

impl KeyGuard {
    pub fn name(self) -> &'static str {
        match self {
            KeyGuard::Off => "off",
            KeyGuard::Warn => "warn",
            KeyGuard::Fix => "fix",
        }
    }

    pub fn parse(s: &str) -> KeyGuard {
        match s.trim() {
            "off" => KeyGuard::Off,
            "fix" | "block" => KeyGuard::Fix,
            _ => KeyGuard::Warn,
        }
    }

    fn from_u8(v: u8) -> KeyGuard {
        match v {
            0 => KeyGuard::Off,
            2 => KeyGuard::Fix,
            _ => KeyGuard::Warn,
        }
    }
}

static NUMLOCK_MODE: AtomicU8 = AtomicU8::new(1);
static INSERT_MODE: AtomicU8 = AtomicU8::new(1);

pub fn numlock_mode() -> KeyGuard {
    KeyGuard::from_u8(NUMLOCK_MODE.load(Ordering::Relaxed))
}

pub fn set_numlock_mode(mode: KeyGuard) {
    NUMLOCK_MODE.store(mode as u8, Ordering::Relaxed);
}

pub fn insert_mode() -> KeyGuard {
    KeyGuard::from_u8(INSERT_MODE.load(Ordering::Relaxed))
}

pub fn set_insert_mode(mode: KeyGuard) {
    INSERT_MODE.store(mode as u8, Ordering::Relaxed);
}

/// The digit a numeric-keypad key types with NumLock on, for the key it
/// sends with NumLock off (`extended` keys are the separate arrow and
/// editing keys, not the keypad).
fn keypad_digit(vk: u16, extended: bool) -> Option<char> {
    if extended {
        return None;
    }
    Some(match vk {
        0x2D => '0', // Insert
        0x23 => '1', // End
        0x28 => '2', // Down
        0x22 => '3', // Page Down
        0x25 => '4', // Left
        0x0C => '5', // Clear
        0x27 => '6', // Right
        0x24 => '7', // Home
        0x26 => '8', // Up
        0x21 => '9', // Page Up
        _ => return None,
    })
}

/// A warning shown at most once a minute.
static NUM_WARNED: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

fn warn_once(last: &std::sync::Mutex<Option<Instant>>, tag: &str, message: righttype::i18n::T) {
    let mut last = last.lock().unwrap();
    if last.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
        return;
    }
    *last = Some(Instant::now());
    trace_note("keypad with NumLock off: said so");
    crate::overlay::notice_at_caret(tag);
    crate::overlay::show(righttype::i18n::tr(message));
}

/// Offer the rest of a long word (Tab takes it): on for new installs.
static COMPLETE_THAI: AtomicBool = AtomicBool::new(true);
/// Remember lines typed often (10–120 chars, 3 sightings -> phrases.txt) and
/// offer the rest for Tab. Off by default for everyone.
static REMEMBER_LINES: AtomicBool = AtomicBool::new(false);
/// Fast atomic mirror of `!PHRASES.is_empty()` so per-key phrase checks skip
/// locking `PHRASES` when no lines have been remembered yet.
static HAS_REMEMBERED_PHRASES: AtomicBool = AtomicBool::new(false);
/// Signals the hook thread to zeroize its thread-local `LINE_TRACKER` after
/// another thread (e.g. Settings UI) disables `remember_lines` or clears
/// remembered lines.
static LINE_TRACKER_RESET: AtomicBool = AtomicBool::new(false);
/// Remembered lines store (candidates in memory, remembered lines persisted to
/// `%APPDATA%\RightType\phrases.txt`). Hook reads/writes use non-blocking
/// `try_read`/`try_write` only.
static PHRASES: std::sync::RwLock<righttype::phrases::Phrases> =
    std::sync::RwLock::new(righttype::phrases::Phrases::new());
/// Coalescing background persistence worker for `phrases.txt` (never does disk
/// I/O on the keyboard hook thread).
static PHRASES_SAVE_TX: OnceLock<std::sync::mpsc::SyncSender<()>> = OnceLock::new();

/// Serializes unit tests that mutate global completion / hold / snippet locks
/// so parallel `cargo test --features winos` runs never race each other.
#[cfg(test)]
pub(crate) static COMPLETION_TEST_LOCK: Mutex<()> = Mutex::new(());

pub fn completes_thai() -> bool {
    COMPLETE_THAI.load(Ordering::Relaxed)
}

pub fn set_completes_thai(on: bool) {
    COMPLETE_THAI.store(on, Ordering::Relaxed);
    if !on {
        completion_clear_kind(CompletionKind::LongWord);
    }
}

pub fn remembers_lines() -> bool {
    REMEMBER_LINES.load(Ordering::Relaxed)
}

pub fn set_remembers_lines(on: bool) {
    REMEMBER_LINES.store(on, Ordering::Relaxed);
    if !on {
        LINE_TRACKER_RESET.store(true, Ordering::Release);
        completion_clear_kind(CompletionKind::RememberedLine);
        line_tracker_reset();
        if let Ok(mut p) = PHRASES.write() {
            p.clear_candidates();
        }
    }
}

fn phrases_path() -> Option<std::path::PathBuf> {
    let mut p = crate::data_dir::righttype_dir()?;
    p.push("phrases.txt");
    Some(p)
}

fn phrases_save_now() {
    let Some(path) = phrases_path() else {
        return;
    };
    let snapshot = match PHRASES.read() {
        Ok(p) => (!p.is_empty()).then(|| p.format_lines()),
        Err(_) => return,
    };
    match snapshot {
        Some(text) => {
            let _ = righttype::phrases::write_atomic(&path, &text);
        }
        None => {
            if path.exists() && std::fs::remove_file(&path).is_err() {
                let _ = righttype::phrases::write_atomic(&path, "");
            }
        }
    }
}

fn phrases_persist_async() {
    let tx = PHRASES_SAVE_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let _ = std::thread::Builder::new()
            .name("righttype-phrases".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    phrases_save_now();
                }
            });
        tx
    });
    let _ = tx.try_send(());
}

/// Load remembered lines from `%APPDATA%\RightType\phrases.txt` at startup.
/// Missing file leaves the list empty and writes nothing.
pub fn phrases_load() {
    let loaded = phrases_path()
        .map(righttype::phrases::Phrases::load)
        .unwrap_or_default();
    let has = !loaded.is_empty();
    if let Ok(mut p) = PHRASES.write() {
        *p = loaded;
    }
    HAS_REMEMBERED_PHRASES.store(has, Ordering::Release);
}

/// All remembered lines, for Settings.
pub fn phrases_list() -> Vec<String> {
    PHRASES.read().map(|p| p.list()).unwrap_or_default()
}

/// Remove one remembered line by index (Settings) and update `phrases.txt`.
pub fn phrases_remove(i: usize) {
    let empty = if let Ok(mut p) = PHRASES.write() {
        p.remove(i);
        p.is_empty()
    } else {
        return;
    };
    HAS_REMEMBERED_PHRASES.store(!empty, Ordering::Release);
    if empty {
        completion_clear_kind(CompletionKind::RememberedLine);
    }
    phrases_persist_async();
}

/// Forget every remembered line and candidate (Settings) and clear `phrases.txt`.
pub fn phrases_clear() {
    if let Ok(mut p) = PHRASES.write() {
        p.clear();
    }
    HAS_REMEMBERED_PHRASES.store(false, Ordering::Release);
    LINE_TRACKER_RESET.store(true, Ordering::Release);
    completion_clear_kind(CompletionKind::RememberedLine);
    line_tracker_reset();
    phrases_persist_async();
}

/// How long a completion on offer can be taken: matches the offer pill's
/// visible hold (`crate::overlay::OFFER_MS`) so Tab never takes an invisible
/// completion.
const COMPLETION_OPEN: Duration = Duration::from_millis(crate::overlay::OFFER_MS as u64);

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompletionKind {
    LongWord,
    RememberedLine,
}

struct Completion {
    kind: CompletionKind,
    /// What Tab types: the characters after those typed.
    rest: String,
    hwnd: isize,
    focus_generation: u64,
    created: Instant,
}

impl Drop for Completion {
    fn drop(&mut self) {
        self.rest.zeroize();
    }
}

thread_local! {
    static COMPLETION: RefCell<Option<Completion>> = const { RefCell::new(None) };
    /// Line typed so far in the current field (at most 120 chars, zeroized;
    /// zero heap allocation while `remember_lines` is off).
    static LINE_TRACKER: RefCell<righttype::phrases::LineTracker> =
        const { RefCell::new(righttype::phrases::LineTracker::new()) };
}

/// Drop any pending completion and dismiss its pill so no stale offer remains
/// on screen.
fn completion_clear() {
    if COMPLETION
        .with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.take()))
        .is_some()
    {
        crate::overlay::dismiss();
    }
}

/// Drop any pending completion of `kind` only and dismiss its pill.
fn completion_clear_kind(kind: CompletionKind) {
    let taken = COMPLETION.with(|c| {
        let Ok(mut slot) = c.try_borrow_mut() else {
            return false;
        };
        if slot.as_ref().is_some_and(|o| o.kind == kind) {
            slot.take();
            true
        } else {
            false
        }
    });
    if taken {
        crate::overlay::dismiss();
    }
}

fn line_begin_key() {
    LINE_TRACKER.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.begin_key();
        }
    });
}

fn line_settle(swallowed: bool) {
    LINE_TRACKER.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.settle(swallowed);
        }
    });
}

fn line_tracker_reset() {
    LINE_TRACKER.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.reset();
        }
    });
}

fn line_tracker_poison() {
    LINE_TRACKER.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.poison();
        }
    });
}

fn line_current_empty() -> bool {
    LINE_TRACKER.with(|t| t.try_borrow().map_or(true, |t| t.current().is_empty()))
}

fn line_applied(backspaces: usize, text: &str, trailing_vk: Option<u16>) {
    use righttype::ghost::Then;
    let then = match trailing_vk {
        None => Then::Nothing,
        Some(vk) if vk == VK_SPACE.0 => Then::Space,
        Some(_) => Then::Other,
    };
    LINE_TRACKER.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.written(backspaces, text, then);
        }
    });
}

/// Build the phrase-observation guard for the current editing context.
unsafe fn current_phrase_guard(
    mode_now: Mode,
    is_terminal_or_code: bool,
) -> righttype::phrases::FieldGuard {
    let (sensitive_app, code_editor, completes_inline, seed_guarding) = STATE.with(|s| {
        s.try_borrow().map_or((true, true, true, true), |st| {
            (
                st.sensitive_app,
                st.app_exe
                    .as_deref()
                    .is_some_and(righttype::code::is_code_editor),
                completion_inline_blocked(&st),
                st.seed.guarding(),
            )
        })
    });
    righttype::phrases::FieldGuard {
        sensitive_app,
        password_field: safety::is_password_field() || crate::focus::is_password_field(),
        terminal_or_code: is_terminal_or_code || mode_now == Mode::Code,
        code_editor,
        completes_inline,
        seed_guarding,
        full_screen: safety::is_full_screen(),
    }
}

/// Feed one translated keystroke to [`LINE_TRACKER`] when `remember_lines` is
/// on and the current field is not guarded.
unsafe fn line_track(key: Key, vk: u16, mode_now: Mode, is_terminal_or_code: bool) {
    let guard = current_phrase_guard(mode_now, is_terminal_or_code);
    if guard.is_blocked() {
        line_tracker_reset();
        return;
    }
    LINE_TRACKER.with(|t| {
        let Ok(mut t) = t.try_borrow_mut() else {
            return;
        };
        match key {
            Key::Char(c) => {
                let shown = if caps_on() && c.is_ascii_alphabetic() {
                    if c.is_ascii_lowercase() {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    }
                } else {
                    c
                };
                t.typed(shown);
            }
            Key::Backspace => t.backspace(),
            Key::Boundary if vk == VK_SPACE.0 => t.typed(' '),
            Key::Boundary if vk == VK_RETURN.0 => {
                // Finished at the end of `process()` once we know Enter was
                // not swallowed and did not trigger secret/seed guards.
            }
            _ => t.reset(),
        }
    });
}

/// Finish the tracked line on Enter and observe it in [`PHRASES`], saving
/// asynchronously on a worker thread when a line reaches 3 sightings.
unsafe fn line_finish_and_observe(mode_now: Mode, is_terminal_or_code: bool) {
    if !remembers_lines() {
        return;
    }
    let guard = current_phrase_guard(mode_now, is_terminal_or_code);
    if guard.is_blocked() {
        line_tracker_reset();
        return;
    }
    let Some(mut line) =
        LINE_TRACKER.with(|t| t.try_borrow_mut().ok().and_then(|mut t| t.finish()))
    else {
        return;
    };
    let promoted = match PHRASES.try_write() {
        Ok(mut p) => p.observe(&line),
        Err(_) => false,
    };
    line.zeroize();
    if promoted {
        HAS_REMEMBERED_PHRASES.store(true, Ordering::Release);
        phrases_persist_async();
    }
}

/// Runtime conditions that block both long-word and remembered-line completions.
#[inline]
fn completion_runtime_blocked(is_replay_or_mod: bool) -> bool {
    is_replay_or_mod
        || hold_on()
        || INJECTING.load(Ordering::Relaxed)
        || HELD_REPLAYED.load(Ordering::Relaxed)
        || WORKER_TOOK_PENDING.load(Ordering::Relaxed)
        || manual::review_active()
        || unsafe { is_passthrough_own() }
}

/// True when neither long-word nor remembered-line completion may run.
#[inline]
fn any_completion_blocked(is_replay_or_mod: bool) -> bool {
    (!completes_thai() && !remembers_lines()) || completion_runtime_blocked(is_replay_or_mod)
}

/// True when long-word completion work must not run.
#[inline]
fn completion_blocked(is_replay_or_mod: bool) -> bool {
    !completes_thai() || completion_runtime_blocked(is_replay_or_mod)
}

/// True when remembered-line completion work must not run.
#[inline]
fn phrase_completion_blocked(is_replay_or_mod: bool) -> bool {
    !remembers_lines() || completion_runtime_blocked(is_replay_or_mod)
}

/// Offer the rest of a remembered line when 6+ characters at the start of a
/// line uniquely match one remembered line. Returns `true` when an offer pill
/// was shown (outranking long-word completion).
fn offer_phrase(
    is_terminal_or_code: bool,
    active_layout: Option<policy::InputLayout>,
) -> bool {
    if !remembers_lines() || !HAS_REMEMBERED_PHRASES.load(Ordering::Relaxed) {
        return false;
    }
    if unsafe { safety::is_password_field() }
        || crate::focus::is_password_field()
        || unsafe { chord_modifier_held() }
    {
        return false;
    }
    offer_phrase_step(is_terminal_or_code, active_layout)
}

/// Pure/atomic body of [`offer_phrase`], separated so unit tests can exercise
/// it without UIA focus hooks.
fn offer_phrase_step(
    is_terminal_or_code: bool,
    active_layout: Option<policy::InputLayout>,
) -> bool {
    if !remembers_lines()
        || !HAS_REMEMBERED_PHRASES.load(Ordering::Relaxed)
        || phrase_completion_blocked(false)
        || is_terminal_or_code
        || safety::is_full_screen()
        || GHOST.with(|g| g.borrow().is_some())
    {
        return false;
    }
    let allowed = STATE.with(|s| {
        let st = s.borrow();
        if st.sensitive_app
            || st.seed.guarding()
            || st.buf.is_poisoned()
            || st.owned.is_some()
            || st.live_hint.is_some()
            || st
                .offers
                .newest()
                .is_some_and(|x| x.tab_takes(SUGGEST_TAB_WINDOW))
            || completion_inline_blocked(&st)
            || st
                .app_exe
                .as_deref()
                .is_some_and(righttype::code::is_code_editor)
        {
            return false;
        }
        let raw = st.buf.current();
        if !raw.is_empty() {
            if let Some(layout) = active_layout {
                match SNIPPETS.try_read() {
                    Ok(list) if !righttype::snippets::starts_a_trigger(&list, raw, layout) => {}
                    _ => return false,
                }
            }
        }
        true
    });
    if !allowed {
        return false;
    }
    let found = LINE_TRACKER.with(|t| {
        let Ok(t) = t.try_borrow() else {
            return None;
        };
        let typed = t.current();
        if typed.len() < righttype::phrases::MIN_OFFER_PREFIX {
            return None;
        }
        let Ok(phrases) = PHRASES.try_read() else {
            return None;
        };
        let rest = phrases.complete(typed)?;
        Some((
            zeroize::Zeroizing::new(format!("→ {typed}{rest}  ·  Tab")),
            rest,
        ))
    });
    if let Some((mut hint, rest)) = found {
        crate::overlay::offer_at(&hint, crate::caret::hint_anchor());
        hint.zeroize();
        COMPLETION.with(|c| {
            *c.borrow_mut() = Some(Completion {
                kind: CompletionKind::RememberedLine,
                rest,
                hwnd: unsafe { GetForegroundWindow() }.0 as isize,
                focus_generation: crate::focus::generation(),
                created: Instant::now(),
            });
        });
        return true;
    }
    false
}

/// True when the focused app or field handles inline completion or cell Tab
/// navigation itself (browser/Explorer address bars, Excel, Google Sheets).
#[inline]
fn completion_inline_blocked(st: &HookState) -> bool {
    crate::focus::completes_inline()
        || crate::focus::field_kind() == righttype::ledger::Field::Address
        || st.google_sheets
        || st
            .app_exe
            .as_deref()
            .is_some_and(righttype::compat::completes_inline)
}

/// Update hook-side state after a long-word completion of `added` characters
/// was injected via Tab (`inject::apply` already appended the characters to
/// `GHOST_TYPED` via `ghost_applied`).
fn completion_accepted_state(added: usize) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.buf.clear();
        st.owned = None;
        st.mark = TokenMark::Plain;
        st.live_hint = None;
        st.undo = None;
        st.recent.clear();
        st.reversal_buffer.clear();
        st.offers.shift_after(added as isize);
    });
}

/// The word being typed (at least three letters, Thai or lowercase English,
/// not itself a word) has exactly one way on with at least five characters left
/// ([`righttype::dict::completion_for`]): show it as an offer pill, for Tab.
fn offer_completion(
    key: Key,
    prev: Option<Completion>,
    prev_seq: u64,
    active_layout: Option<policy::InputLayout>,
    mods_held: bool,
) {
    if crate::focus::is_password_field() || (mods_held && unsafe { chord_modifier_held() }) {
        if prev.is_some() && crate::overlay::show_seq() == prev_seq {
            crate::overlay::dismiss();
        }
        return;
    }
    offer_completion_step_seq(key, prev, prev_seq, active_layout);
}

#[cfg_attr(not(test), allow(dead_code))]
fn offer_completion_step(
    key: Key,
    prev: Option<Completion>,
    active_layout: Option<policy::InputLayout>,
) {
    offer_completion_step_seq(key, prev, crate::overlay::show_seq(), active_layout);
}

fn offer_completion_step_seq(
    key: Key,
    prev: Option<Completion>,
    prev_seq: u64,
    active_layout: Option<policy::InputLayout>,
) {
    struct DismissPrev(bool, u64);
    impl Drop for DismissPrev {
        fn drop(&mut self) {
            if self.0 && crate::overlay::show_seq() == self.1 {
                crate::overlay::dismiss();
            }
        }
    }
    let mut dismiss_prev = DismissPrev(prev.is_some(), prev_seq);
    let Key::Char(ch) = key else {
        return;
    };
    let is_thai_ch = ('\u{0E01}'..='\u{0E4E}').contains(&ch);
    let is_en_ch = ch.is_ascii_lowercase();
    if (!is_thai_ch && !is_en_ch) || completion_blocked(false) {
        return;
    }
    let Some(layout) = active_layout.filter(|l| match l {
        policy::InputLayout::ThaiKedmanee => is_thai_ch,
        policy::InputLayout::UsQwerty => is_en_ch,
    }) else {
        return;
    };
    if GHOST.with(|g| g.borrow().is_some())
        || ENGINE.with(|e| {
            e.borrow().domain.current_domain()
                & (righttype::domain::DOMAIN_TERMINAL | righttype::domain::DOMAIN_PROGRAMMING)
                != 0
        })
    {
        return;
    }
    let found = STATE.with(|s| {
        let st = s.borrow();
        if st.sensitive_app
            || st.seed.guarding()
            || st.buf.is_poisoned()
            || st.owned.is_some()
            || st.live_hint.is_some()
            || st.mark != TokenMark::Plain
            || completion_inline_blocked(&st)
            || st
                .app_exe
                .as_deref()
                .is_some_and(righttype::code::is_code_editor)
        {
            return None;
        }
        let raw = st.buf.current();
        if is_en_ch {
            if raw.len() < 3 || !raw.bytes().all(|b| b.is_ascii_lowercase()) {
                return None;
            }
        } else if raw.len() < 9 || !raw.chars().all(|c| ('\u{0E01}'..='\u{0E4E}').contains(&c)) {
            return None;
        }
        // Re-check every advance against the >= 5 remaining characters and
        // single-candidate rules; typing past the threshold drops the offer.
        let next_rest = dict::completion_for(raw, dict::english(), dict::thai())?;
        if is_en_ch && (unsafe { caps_on() } || righttype::secret::is_secret_token(raw)) {
            return None;
        }
        match SNIPPETS.try_read() {
            Ok(list) if !righttype::snippets::starts_a_trigger(&list, raw, layout) => {}
            _ => return None,
        }
        Some((
            zeroize::Zeroizing::new(format!("→ {raw}{next_rest}  ·  Tab")),
            next_rest,
        ))
    });
    if let Some((mut hint, rest)) = found {
        dismiss_prev.0 = false;
        crate::overlay::offer_at(&hint, crate::caret::hint_anchor());
        hint.zeroize();
        COMPLETION.with(|c| {
            *c.borrow_mut() = Some(Completion {
                kind: CompletionKind::LongWord,
                rest,
                hwnd: unsafe { GetForegroundWindow() }.0 as isize,
                focus_generation: crate::focus::generation(),
                created: Instant::now(),
            });
        });
    }
}

/// Ghost suggestions (2.4 C): `->` offers →, `x^2` offers x², for Tab.
static GHOSTS: AtomicBool = AtomicBool::new(true);

pub fn ghosts() -> bool {
    GHOSTS.load(Ordering::Relaxed)
}

pub fn set_ghosts(on: bool) {
    GHOSTS.store(on, Ordering::Relaxed);
    if !on {
        ghost_forget();
    }
}

struct GhostOffer {
    replace: usize,
    text: String,
    hwnd: isize,
    focus_generation: u64,
    created: Instant,
}

thread_local! {
    /// The text before the caret, for ghost suggestions: in memory only,
    /// zeroized when let go (`righttype::ghost::Tail`).
    static GHOST_TYPED: RefCell<righttype::ghost::Tail> =
        const { RefCell::new(righttype::ghost::Tail::new()) };
    static GHOST: RefCell<Option<GhostOffer>> = const { RefCell::new(None) };
}

/// Forget the text kept before the caret (never panics if it is in use).
fn ghost_tail_forget() {
    GHOST_TYPED.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.forget();
        }
    });
}

fn ghost_forget() {
    ghost_tail_forget();
    if GHOST.with(|g| g.borrow_mut().take()).is_some() {
        crate::overlay::dismiss();
    }
}

/// Follows what a key did to the text before the caret: a character or a
/// space adds to it, Backspace takes one off, anything else (Enter, Tab,
/// arrows, a chord) forgets it. Taken back in [`ghost_settle`] if the key
/// is kept from the app.
fn ghost_track(key: Key, vk: u16) {
    GHOST_TYPED.with(|t| {
        let mut t = t.borrow_mut();
        match key {
            Key::Char(c) => t.typed(c),
            Key::Backspace => t.backspace(),
            Key::Boundary if vk == VK_SPACE.0 => t.typed(' '),
            _ => t.forget(),
        }
    });
}

/// RightType wrote `text` over the `backspaces` characters before the caret
/// (a word put into the other layout, a snippet, Undo): the text kept for
/// ghost suggestions follows the screen, so `x de]y' 10` corrected to
/// `x กำลัง 10` is still read as math.
pub(crate) fn ghost_applied(backspaces: usize, text: &str, trailing_vk: Option<u16>) {
    use righttype::ghost::Then;
    let then = match trailing_vk {
        None => Then::Nothing,
        Some(vk) if vk == VK_SPACE.0 => Then::Space,
        Some(_) => Then::Other,
    };
    GHOST_TYPED.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.written(backspaces, text, then);
        }
    });
    if remembers_lines() {
        line_applied(backspaces, text, trailing_vk);
    }
}

/// A key starts (not nested): nothing of it is pending yet.
fn ghost_begin_key() {
    GHOST_TYPED.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.begin_key();
        }
    });
}

/// The key has been handled: if it was kept from the app, take back what
/// it did to the text kept for ghost suggestions.
fn ghost_settle(swallowed: bool) {
    GHOST_TYPED.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            t.settle(swallowed);
        }
    });
}

/// RightType wrote over the word in progress itself (a ghost taken, a
/// character stepped with Right Alt): nothing about that word is the hook's
/// to decide or redraw any more. A run it owned stays on screen as it is
/// now — reconciling it would backspace over what was just written.
fn word_overwritten() {
    completion_clear();
    STATE.with(|s| {
        if let Ok(mut st) = s.try_borrow_mut() {
            st.buf.clear();
            st.owned = None;
            st.mark = TokenMark::Plain;
            st.recent.clear();
            st.offers.clear();
            st.live_hint = None;
        }
    });
}

/// The hint for an offer: what was typed, what Tab makes of it.
pub fn ghost_hint(typed: &str, symbol: &str) -> String {
    format!("{typed}  →  {symbol}   ·   Tab")
}

/// Whether a character just typed may bring up a ghost suggestion here.
fn ghost_here(key: Key, mode_now: Mode) -> bool {
    matches!(key, Key::Char(_))
        && ghosts()
        && mode_now != Mode::Code
        && !crate::focus::completes_inline()
        && !current_app().is_some_and(|e| righttype::code::is_code_editor(&e))
}

/// After a character: show the symbol it can become, for Tab.
fn offer_ghost() {
    let offer = GHOST_TYPED.with(|t| righttype::ghost::offer(t.borrow().as_str()));
    let Some(offer) = offer else {
        return;
    };
    let mut typed: String = GHOST_TYPED.with(|t| {
        let t = t.borrow();
        let t = t.as_str();
        let skip = t.chars().count().saturating_sub(offer.replace);
        t.chars().skip(skip).collect()
    });
    let mut hint = ghost_hint(&typed, &offer.text);
    typed.zeroize();
    crate::overlay::offer_at(&hint, crate::caret::hint_anchor());
    hint.zeroize();
    e2e_trace(format!(
        "ghost offered: {}",
        offer
            .text
            .chars()
            .map(|c| format!("U+{:04X}", c as u32))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    GHOST.with(|g| {
        *g.borrow_mut() = Some(GhostOffer {
            replace: offer.replace,
            text: offer.text,
            hwnd: unsafe { GetForegroundWindow() }.0 as isize,
            focus_generation: crate::focus::generation(),
            created: Instant::now(),
        })
    });
}

/// Right Alt tapped after a character steps it through its set (2.4).
static CYCLES: AtomicBool = AtomicBool::new(true);

pub fn cycles_characters() -> bool {
    CYCLES.load(Ordering::Relaxed)
}

pub fn set_cycles_characters(on: bool) {
    CYCLES.store(on, Ordering::Relaxed);
}

static CHAR_SETS: std::sync::RwLock<Option<righttype::charsets::Sets>> =
    std::sync::RwLock::new(None);

/// Every key's set of characters (the defaults with the typist's own).
pub fn char_sets() -> righttype::charsets::Sets {
    CHAR_SETS
        .read()
        .ok()
        .and_then(|s| s.clone())
        .unwrap_or_default()
}

pub fn set_char_sets(sets: righttype::charsets::Sets) {
    if let Ok(mut s) = CHAR_SETS.write() {
        *s = Some(sets);
    }
}

/// Pin `ch` to `key`, or take it off; saved. True when it is pinned.
pub fn pin_char(key: char, ch: &str) -> bool {
    let mut sets = char_sets();
    let on = sets.toggle(key, ch);
    set_char_sets(sets);
    crate::config::persist();
    on
}

/// A character being stepped through its set with Right Alt.
struct Cycle {
    typed: String,
    set: Vec<String>,
    /// 0: as typed; n: the set's n-th.
    at: usize,
    shown: String,
    hwnd: isize,
    focus_generation: u64,
    when: Instant,
}

impl Drop for Cycle {
    fn drop(&mut self) {
        self.typed.zeroize();
        self.shown.zeroize();
    }
}

thread_local! {
    /// When Right Alt went down, while nothing else has been pressed since.
    static RALT_DOWN: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    static CYCLE: RefCell<Option<Cycle>> = const { RefCell::new(None) };
}

/// The longest press of Right Alt that is a tap.
const RALT_TAP: Duration = Duration::from_millis(350);

unsafe fn right_alt_chord() -> bool {
    [VK_CONTROL.0, VK_SHIFT.0, 0xA4, 0x5B, 0x5C]
        .into_iter()
        .any(|vk| is_down(VIRTUAL_KEY(vk)))
}

/// Right Alt was tapped: step the character before the caret (the last one
/// typed) to the next in its set, or start with it. False when there is
/// nothing to step (the tap is then Windows' own).
unsafe fn cycle_character() -> bool {
    if !cycles_characters()
        || STATE.with(|s| s.borrow().sensitive_app)
        || safety::is_password_field()
        || crate::focus::is_password_field()
    {
        return false;
    }
    let hwnd = GetForegroundWindow().0 as isize;
    let generation = crate::focus::generation();
    let fresh = CYCLE.with(|c| {
        c.borrow().as_ref().is_some_and(|c| {
            c.hwnd == hwnd
                && c.focus_generation == generation
                && c.when.elapsed() < Duration::from_millis(crate::overlay::OFFER_MS.into())
        })
    });
    if !fresh {
        let typed = GHOST_TYPED.with(|t| t.borrow().last());
        let Some(typed) = typed.filter(|c| !c.is_whitespace()) else {
            return false;
        };
        let set = char_sets().of(typed);
        if set.is_empty() {
            return false;
        }
        CYCLE.with(|c| {
            *c.borrow_mut() = Some(Cycle {
                typed: typed.to_string(),
                set,
                at: 0,
                shown: typed.to_string(),
                hwnd,
                focus_generation: generation,
                when: Instant::now(),
            })
        });
    }
    let step = CYCLE.with(|c| {
        let mut c = c.borrow_mut();
        let c = c.as_mut()?;
        c.at = (c.at + 1) % (c.set.len() + 1);
        let next = if c.at == 0 {
            c.typed.clone()
        } else {
            c.set[c.at - 1].clone()
        };
        let old = std::mem::replace(&mut c.shown, next.clone());
        c.when = Instant::now();
        Some((
            old,
            next,
            righttype::charsets::strip(&c.typed, &c.set, c.at),
        ))
    });
    let Some((mut old, next, mut strip)) = step else {
        return false;
    };
    let n = old.chars().count();
    old.zeroize();
    if !inject::release_right_alt_masked() {
        CYCLE.with(|c| c.borrow_mut().take());
        return false;
    }
    if !inject::apply_after_right_alt(n, &next) {
        CYCLE.with(|c| c.borrow_mut().take());
        word_overwritten();
        // The replacement release has already been sent.
        return true;
    }
    word_overwritten();
    // What is before the caret now followed what was written
    // (`ghost_applied`), for the next tap and ghost offers.
    crate::overlay::offer_at(&strip, crate::caret::hint_anchor());
    strip.zeroize();
    trace_note("Right Alt: character stepped");
    true
}

/// Esc while stepping: the character as typed again. True when it was.
unsafe fn cycle_back() -> bool {
    let Some(c) = CYCLE.with(|c| c.borrow_mut().take()) else {
        return false;
    };
    if c.at == 0
        || c.hwnd != GetForegroundWindow().0 as isize
        || c.focus_generation != crate::focus::generation()
        || c.when.elapsed() >= Duration::from_millis(crate::overlay::OFFER_MS.into())
    {
        return false;
    }
    crate::overlay::dismiss();
    let done = inject::apply(c.shown.chars().count(), &c.typed, None);
    word_overwritten();
    done
}

/// Why the last word was fixed or left (a `righttype::why::Why`).
static LAST_WHY: AtomicU8 = AtomicU8::new(0);

pub fn last_why() -> righttype::why::Why {
    righttype::why::Why::from_u8(LAST_WHY.load(Ordering::Relaxed))
}

/// The grave key types its character instead of switching the language.
static GRAVE_TYPES: AtomicBool = AtomicBool::new(false);

pub fn grave_types() -> bool {
    GRAVE_TYPES.load(Ordering::Relaxed)
}

pub fn set_grave_types(on: bool) {
    GRAVE_TYPES.store(on, Ordering::Relaxed);
}

/// A language switch that comes with a shortcut is undone.
static GUARD_SWITCH: AtomicBool = AtomicBool::new(false);

pub fn guards_switch() -> bool {
    GUARD_SWITCH.load(Ordering::Relaxed)
}

pub fn set_guards_switch(on: bool) {
    GUARD_SWITCH.store(on, Ordering::Relaxed);
}

/// A switch this soon after a Ctrl/Alt + Shift shortcut came with it.
const SHORTCUT_SWITCH_WINDOW: Duration = Duration::from_millis(700);

thread_local! {
    /// The last Ctrl/Alt + Shift + key shortcut: when, and the keyboard
    /// layout it was pressed on.
    static SHORTCUT: std::cell::Cell<Option<(Instant, isize)>> =
        const { std::cell::Cell::new(None) };
}

/// Ctrl+Backspace after Thai deletes one Thai word (Windows takes the whole
/// run of Thai, which has no spaces between words). On by default.
static DELETE_THAI_WORDS: AtomicBool = AtomicBool::new(true);

pub fn deletes_thai_words() -> bool {
    DELETE_THAI_WORDS.load(Ordering::Relaxed)
}

pub fn set_deletes_thai_words(on: bool) {
    DELETE_THAI_WORDS.store(on, Ordering::Relaxed);
}

/// In a chat app, Enter on a message that looks typed on the wrong keyboard
/// is held once (see `guard_enter`). On by default.
static GUARD_ENTER: AtomicBool = AtomicBool::new(true);

pub fn guards_enter() -> bool {
    GUARD_ENTER.load(Ordering::Relaxed)
}

pub fn set_guards_enter(on: bool) {
    GUARD_ENTER.store(on, Ordering::Relaxed);
}

/// Auto-close paired delimiters across general Windows apps. Off by default.
static AUTO_BRACKET: AtomicBool = AtomicBool::new(false);

pub fn auto_bracket() -> bool {
    AUTO_BRACKET.load(Ordering::Relaxed)
}

/// Wave 1: enable Liquid-Ink / audio click; starts the worker on first use.
pub fn set_wave1_feedback(ink: bool, audio: bool) {
    righttype::feedback::set_liquid_ink(ink);
    righttype::feedback::set_audio_click(audio);
    if (ink || audio) && FEEDBACK_STARTED.set(()).is_ok() {
        if let Some(rx) = righttype::feedback::init_queue(32) {
            righttype::audio::init();
            let _ = std::thread::Builder::new()
                .name("righttype-feedback".into())
                .spawn(move || {
                    let ink = righttype::liquid_ink::LiquidInkController::new();
                    use std::sync::mpsc::RecvTimeoutError;
                    // A correction whose effect waits for the app to finish
                    // writing it and for the cursor to be found.
                    struct Waiting {
                        typed: zeroize::Zeroizing<String>,
                        corrected: zeroize::Zeroizing<String>,
                        since: Instant,
                        /// Where the cursor was last seen, and since when.
                        last: Option<(i32, i32)>,
                        steady: Instant,
                        /// UI Automation: the answer last counted, and how
                        /// many answers in a row agreed.
                        stamp: Option<Instant>,
                        agree: u8,
                    }
                    let mut waiting: Option<Waiting> = None;
                    // When the effect on screen started: UI Automation is
                    // asked for the cursor only around then.
                    let mut effect_since: Option<Instant> = None;
                    // The cursor, without waiting: the system caret or, in
                    // Chrome, Windows 11 Notepad and Electron apps, which
                    // have none, UI Automation's answer (a poller asks it
                    // off this thread, which draws the frames).
                    let cursor = |not_before: Instant, uia: bool| {
                        let (r, stamp) = crate::caret::effect_cursor(not_before, uia)?;
                        Some(((r.left, r.top, (r.bottom - r.top) as f32), stamp))
                    };
                    loop {
                        // While something is shown or awaited this thread
                        // draws frames (each waits for the screen's refresh)
                        // between events; otherwise it sleeps until the next.
                        let busy =
                            waiting.is_some() || ink.as_ref().is_some_and(|c| c.needs_frames());
                        let ev = if busy {
                            match rx.recv_timeout(Duration::from_millis(4)) {
                                Ok(ev) => Some(ev),
                                Err(RecvTimeoutError::Timeout) => None,
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        } else {
                            match rx.recv() {
                                Ok(ev) => Some(ev),
                                Err(_) => break,
                            }
                        };
                        if let Some(ev) = ev {
                            e2e_trace(format!(
                                "feedback event kind={:?} quarantined={}",
                                ev.kind, ev.quarantined
                            ));
                            // The cursor is looked up below, once the app has
                            // written the correction; here only "there may
                            // be an effect".
                            righttype::feedback::handle(&ev, || Some((1, 1, 16.0)), |o, n, _| {
                                waiting = Some(Waiting {
                                    typed: zeroize::Zeroizing::new(o.to_string()),
                                    corrected: zeroize::Zeroizing::new(n.to_string()),
                                    since: Instant::now(),
                                    last: None,
                                    steady: Instant::now(),
                                    stamp: None,
                                    agree: 0,
                                });
                            });
                        }
                        // The effect starts once the cursor has stayed put
                        // for 12 ms (the app has written the correction),
                        // or after 90 ms at most. Not longer: the next key
                        // of a fast typist is some 80 ms away, and would
                        // move the cursor off the corrected word. Letters
                        // that land later are taken in by `follow_caret`.
                        // Without a system caret the cursor comes from UI
                        // Automation: each answer takes 20 to 60 ms, two in
                        // a row at the same place count as steady, and up to
                        // 400 ms are waited. No cursor at all: no effect.
                        if let Some(w) = &mut waiting {
                            let now = cursor(w.since, true);
                            let at = now.map(|((x, y, _), _)| (x, y));
                            let via_uia = now.is_some_and(|(_, stamp)| stamp.is_some());
                            if via_uia {
                                let stamp = now.and_then(|(_, stamp)| stamp);
                                if stamp != w.stamp {
                                    w.stamp = stamp;
                                    w.agree = if at == w.last { w.agree + 1 } else { 0 };
                                    w.last = at;
                                }
                            } else if at != w.last {
                                w.last = at;
                                w.steady = Instant::now();
                            }
                            let waited = w.since.elapsed();
                            // Nothing yet (UI Automation has not answered):
                            // not ready, whatever the time, until the limit.
                            let ready = if now.is_none() {
                                false
                            } else if via_uia {
                                (w.agree >= 1 && waited >= Duration::from_millis(20))
                                    || waited >= Duration::from_millis(400)
                            } else {
                                (waited >= Duration::from_millis(20)
                                    && w.steady.elapsed() >= Duration::from_millis(12))
                                    || waited >= Duration::from_millis(90)
                            };
                            if ready {
                                if let (Some(c), Some(((x, y, h), _))) = (&ink, now) {
                                    let m = righttype::liquid_ink::MorphMetrics::new(x, y, h);
                                    let style = righttype::liquid_ink::style();
                                    c.set_still(!crate::overlay::client_animation_on());
                                    // Not past the text box's left edge.
                                    let left = crate::caret::caret_box().map(|b| b.left + 2);
                                    if !c.trigger_effect_within(style, &w.corrected, m, left) {
                                        c.trigger_morph(&w.typed, &w.corrected, m);
                                    }
                                    effect_since = Some(Instant::now());
                                    e2e_trace(format!(
                                        "effect shown style={} cursor=({x},{y},{h}) via_uia={via_uia} after {} ms",
                                        style.name(),
                                        waited.as_millis()
                                    ));
                                }
                                waiting = None;
                            } else if waited >= Duration::from_millis(400) {
                                // No cursor found: nothing is drawn.
                                e2e_trace("effect not shown: no cursor found".into());
                                waiting = None;
                            }
                        }
                        if let Some(c) = &ink {
                            if c.needs_frames() {
                                let since = effect_since.unwrap_or_else(Instant::now);
                                // UI Automation only in the effect's first
                                // moments, when `follow_caret` can use it.
                                let uia = since.elapsed()
                                    < Duration::from_millis(righttype::liquid_ink::FOLLOW_MS);
                                if let Some(((x, y, h), _)) = cursor(since, uia) {
                                    c.follow_caret(righttype::liquid_ink::MorphMetrics::new(x, y, h));
                                }
                            }
                            c.drive();
                        }
                    }
                });
        }
    }
}

static FEEDBACK_STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();

#[inline]
fn feedback_correction(old: &str, new: &str) {
    // Off by default: no syscalls unless a Wave 1 flag is on.
    if !(righttype::feedback::audio_click() || righttype::feedback::liquid_ink()) {
        return;
    }
    let pw = unsafe { safety::is_password_field() };
    righttype::feedback::dispatch(righttype::feedback::FeedbackKind::Correction, old, new, pw);
}

/// A layout flip the hook made on its own (focus-driven or CapsLock tap).
#[inline]
fn feedback_switch(pw: impl FnOnce() -> bool) {
    if !(righttype::feedback::audio_click() || righttype::feedback::liquid_ink()) {
        return;
    }
    righttype::feedback::dispatch(righttype::feedback::FeedbackKind::LanguageSwitch, "", "", pw());
}

pub fn set_auto_bracket(on: bool) {
    AUTO_BRACKET.store(on, Ordering::Relaxed);
}

/// Chat apps added in the config (see `righttype::per_app::is_chat_app`).
static CHAT_APPS: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

pub fn chat_apps() -> Vec<String> {
    CHAT_APPS.read().map(|a| a.clone()).unwrap_or_default()
}

pub fn set_chat_apps(apps: Vec<String>) {
    if let Ok(mut a) = CHAT_APPS.write() {
        *a = apps;
    }
}

/// How long a held Enter waits for the second press that sends anyway.
const ENTER_HELD_FOR: Duration = Duration::from_secs(5);

thread_local! {
    /// Enter was held here (this window) at this moment: the next Enter
    /// soon after sends.
    static ENTER_HELD: std::cell::Cell<Option<(isize, Instant)>> =
        const { std::cell::Cell::new(None) };
}

/// The focused program marks text with the keyboard language at arrival
/// (Word): see `righttype::compat::tags_language`.
pub(crate) fn tags_language_here() -> bool {
    current_app().is_some_and(|e| righttype::compat::tags_language(&e))
}

/// Before text is written into a program that tags it by keyboard language,
/// put the keyboard of that text on (Thai text, Thai keyboard), so the text
/// carries the right proofing language. Text with no letters is left alone.
pub(crate) unsafe fn prepare_layout_for(text: &str) {
    if !tags_language_here() {
        return;
    }
    let letters = text
        .chars()
        .any(|c| c.is_ascii_alphabetic() || ('\u{0E01}'..='\u{0E4E}').contains(&c));
    if !letters {
        return;
    }
    let target = layout_of(text);
    if policy::supported_layout_id(layout_id(effective_layout())) != Some(target) {
        activate_layout(target);
        // Give the target app (e.g. Word) a moment to process the posted
        // WM_INPUTLANGCHANGEREQUEST so proofing tags match the incoming text.
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn is_current_chat_app() -> bool {
    STATE
        .with(|s| s.borrow().app_exe.clone())
        .is_some_and(|exe| {
            CHAT_APPS
                .read()
                .is_ok_and(|extra| righttype::per_app::is_chat_app(&exe, &extra))
        })
}

/// Hold this Enter? In a chat app (with the guard on, not in Code mode),
/// when the words of the message so far look typed on the wrong keyboard
/// and this is not the second Enter that sends anyway.
unsafe fn hold_enter(mode_now: Mode) -> bool {
    let hwnd = GetForegroundWindow().0 as isize;
    let held = ENTER_HELD.with(|h| h.take());
    if held.is_some_and(|(w, at)| w == hwnd && at.elapsed() < ENTER_HELD_FOR) {
        return false;
    }
    if !guards_enter() || mode_now == Mode::Code {
        return false;
    }
    if !is_current_chat_app() {
        return false;
    }
    let mut words = STATE.with(|s| {
        let st = s.borrow();
        let mut w = st.recent.words();
        let current = st.buf.current();
        if !current.is_empty() {
            w.push(current.to_string());
        }
        w
    });
    let refs: Vec<&str> = words.iter().map(|w| w.as_str()).collect();
    let hold = righttype::repair::looks_mistyped(
        &refs,
        righttype::dict::english(),
        righttype::dict::thai(),
    );
    drop(refs);
    words.iter_mut().for_each(|w| w.zeroize());
    if hold {
        ENTER_HELD.with(|h| h.set(Some((hwnd, Instant::now()))));
        trace_note("enter held: the message looks typed on the wrong keyboard");
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastEnterHeld));
    }
    hold
}

/// A Backspace this soon after a spelling fix takes the fix back instead of
/// deleting: someone surprised by a changed word reaches for Backspace, and
/// deleting into a fix they did not expect leaves a mess.
const SPELLING_GRACE: Duration = Duration::from_millis(1500);

thread_local! {
    /// When the last spelling fix was made (for [`SPELLING_GRACE`]).
    static SPELLING_AT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// Misspellings the typist took a fix back for: left alone from now on.
    static SPELLING_KEPT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Thai as typed of names the typist took back: not read as names again.
    static NAME_KEPT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The Thai as typed of the last name fixed.
    static NAME_FIXED: RefCell<String> = const { RefCell::new(String::new()) };
    /// The misspelling the last spelling fix put right.
    static SPELLING_FIXED: RefCell<String> = const { RefCell::new(String::new()) };
}

impl Drop for UndoRecord {
    fn drop(&mut self) {
        self.restore_text.zeroize();
    }
}

/// Record `restore_text` (what to retype) as the one-shot Undo target for the
/// correction that just replaced it with `injected_len` characters. Refuses
/// secret-shaped text — `detect::detect` already guards the automatic paths, but
/// the manual convert-word hotkey doesn't, so this is the one place that matters.
fn set_undo(injected_len: usize, restore_text: &str, kind: UndoKind) {
    let record = (!secret::is_secret_token(restore_text)).then(|| UndoRecord {
        injected_len,
        restore_text: restore_text.to_string(),
        verified_suffix: None,
        kind,
        created_at: Instant::now(),
    });
    STATE.with(|s| s.borrow_mut().undo = record);
}

/// Promote a live mid-token TH->EN undo record when its trailing boundary key
/// (`Space`/`Enter`/`Tab`) passes through to the app, so Undo deletes the
/// trailing boundary character as well as the replacement.
fn promote_live_english_undo_on_boundary(vk: u16) {
    STATE.with(|s| {
        if let Some(u) = s.borrow_mut().undo.as_mut() {
            if u.kind == UndoKind::AutoMidToken {
                u.injected_len += 1;
                u.restore_text.push(boundary_literal(vk));
                u.kind = UndoKind::AutoWord;
            }
        }
    });
}

/// A fix RightType made here was taken back. Enough of them in one app
/// offer a calmer mode there (see `apps::note_rejection`).
fn note_rejection() {
    use righttype::i18n::{tr, trf, T};
    let Some(exe) = STATE.with(|s| s.borrow().app_exe.clone()) else {
        return;
    };
    let Some(mode) = mode_here() else {
        return;
    };
    if let Some(calmer) = crate::apps::note_rejection(&exe, mode.into()) {
        diag::note(
            "fixes taken back three times in one app: calmer mode offered",
            &[],
        );
        let keys = hotkeys().chord(Action::Palette).format();
        crate::overlay::show(&trf(
            T::ToastOfferMode,
            &[
                ("app", &exe),
                ("mode", tr(crate::tray::app_mode_name(calmer))),
                ("keys", &keys),
            ],
        ));
    }
}

/// Ctrl+Shift+CapsLock: revert the most recent correction, if any. One-shot —
/// the record is consumed whether or not this call finds one.
unsafe fn undo_last_correction() {
    let Some(rec) = STATE.with(|s| s.borrow_mut().undo.take()) else {
        e2e_trace("undo: no record".to_string());
        diag::note("undo: nothing to undo", &[]);
        return;
    };
    if rec.created_at.elapsed() > Duration::from_secs(30) {
        e2e_trace("undo: record expired".to_string());
        diag::note("undo: older than 30 s", &[]);
        return;
    }
    let ok = if let Some(expected) = &rec.verified_suffix {
        STATE.with(|s| s.borrow_mut().recent.clear());
        inject::apply_live(expected, &rec.restore_text, GetForegroundWindow().0 as isize,
            crate::focus::generation()) == inject::LiveEdit::Applied
    } else {
        inject::clear_expected_before_caret();
        inject::apply(rec.injected_len, &rec.restore_text, None)
    };
    e2e_trace(format!("undo apply len={} -> {ok}", rec.injected_len));
    diag::note(
        "undo",
        &[("deleted", rec.injected_len.into()), ("ok", ok.into())],
    );
    if ok {
        let restored = rec.restore_text.trim_end_matches(['\r', '\t', ' ']);
        // The word counted was the correction; the one kept is the original.
        habit_correction(!has_thai(restored), has_thai(restored));
        if !matches!(rec.kind, UndoKind::Manual | UndoKind::Snippet) {
            note_rejection();
            if let Some(exe) = current_app() {
                crate::stats::app_event(&exe, righttype::app_quality::Event::Undone);
            }
            if matches!(rec.kind, UndoKind::AutoWord | UndoKind::AutoMidToken) {
                if let Some((cause, at)) = LAST_REWRITE.with(|l| l.take()) {
                    if at.elapsed() <= Duration::from_secs(30) {
                        crate::stats::ledger_change(cause, Outcome::Kept, Outcome::Undone);
                    }
                }
            }
        }
        let mut kept_spelling = None;
        match rec.kind {
            UndoKind::Manual | UndoKind::Snippet | UndoKind::Contextual => {}
            UndoKind::LookBack => {
                // The typist meant the earlier word as English: keep it so.
                // (Words of fewer than three letters are not learned
                // automatically, but this is an explicit rejection.)
                let previous = LOOKBACK_PREV.with(|p| p.borrow_mut().take());
                if let Some(mut previous) = previous {
                    if !righttype::safety::is_high_entropy_secret(&previous) {
                        let _ = crate::learn::add_explicit(&previous);
                    }
                    previous.zeroize();
                }
            }
            UndoKind::AfterNumber => {
                // The typist meant the word as English: keep it so. The word
                // may hold a `"` (`o"` for น.), which cannot be learned as a
                // word, so it is kept by its keys as well.
                let word = AFTER_NUMBER_WORD.with(|p| p.borrow_mut().take());
                if let Some(mut word) = word {
                    if !righttype::safety::is_high_entropy_secret(&word) {
                        righttype::english::keep_short_as_english(&word);
                        let _ = crate::learn::add_explicit(&word);
                    }
                    word.zeroize();
                }
            }
            UndoKind::Spelling => {
                let wrong = SPELLING_FIXED.with(|f| std::mem::take(&mut *f.borrow_mut()));
                SPELLING_KEPT.with(|k| k.borrow_mut().push(wrong.clone()));
                SPELLING_AT.with(|t| t.set(None));
                kept_spelling = Some(wrong);
            }
            UndoKind::Name => {
                let thai = NAME_FIXED.with(|f| std::mem::take(&mut *f.borrow_mut()));
                NAME_KEPT.with(|k| {
                    let mut k = k.borrow_mut();
                    if k.len() >= 64 {
                        k.remove(0);
                    }
                    k.push(thai);
                });
            }
            UndoKind::CapsAccident => {
                if !caps_on() {
                    inject::toggle_capslock();
                }
                crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastCapsKept));
            }
            UndoKind::AutoWord => {
                if !righttype::safety::is_high_entropy_secret(restored) {
                    crate::learn::learn_now(restored);
                }
            }
            UndoKind::AutoMidToken => STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.buf.replace(restored);
                st.mark = TokenMark::Decided { learn: true };
            }),
        }
        // The typist meant what they typed: keep typing it in its own layout.
        activate_layout(layout_of(restored));
        match kept_spelling {
            Some(wrong) => crate::overlay::show_at(
                &righttype::i18n::trf(righttype::i18n::T::ToastSpellingKept, &[("word", &wrong)]),
                crate::caret::hint_anchor(),
            ),
            None => crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastUndo)),
        }
    } else {
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrUndoInject));
    }
}

/// The literal character a boundary key inserts (matches what a real keypress
/// would produce as `WM_CHAR`), for reconstructing exact Undo text.
fn boundary_literal(vk: u16) -> char {
    if vk == VK_RETURN.0 {
        '\r'
    } else if vk == VK_TAB.0 {
        '\t'
    } else {
        ' '
    }
}

/// The boundary key that types `c` (the inverse of [`boundary_literal`]).
fn boundary_vk(c: char) -> u16 {
    match c {
        '\r' => VK_RETURN.0,
        '\t' => VK_TAB.0,
        _ => VK_SPACE.0,
    }
}

/// The installed hook handle, kept only so [`uninstall`] can remove it. The raw
/// handle is not `Send`; this wrapper asserts it is safe to move between threads
/// (we only ever touch it from install/uninstall, never concurrently).
struct HookHandle(HHOOK);
unsafe impl Send for HookHandle {}
static HOOK: Mutex<Option<HookHandle>> = Mutex::new(None);
/// The low-level mouse hook: a click can move the caret without a keystroke.
static MOUSE_HOOK: Mutex<Option<HookHandle>> = Mutex::new(None);

/// `GetTickCount` time of the last event the hook received (or of its
/// installation). The session watchdog compares it with the system's last-input
/// time to notice a hook Windows removed without any power/session event.
static LAST_HOOK_TICK: AtomicU32 = AtomicU32::new(0);

/// See [`LAST_HOOK_TICK`].
pub fn last_hook_tick() -> u32 {
    LAST_HOOK_TICK.load(Ordering::Relaxed)
}

/// Is `vk` physically held right now? Read from the real async key state so it
/// can never go stale (the reason we don't track modifiers from the event stream).
unsafe fn is_down(vk: VIRTUAL_KEY) -> bool {
    (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0
}

/// Keys another program sent that RightType still acts on:
///
/// * keys for one of RightType's own windows (the welcome window's try-it box,
///   Fix text), where nothing private is typed; and
/// * a hotkey chord (Shift+Backspace, Ctrl+CapsLock ...), so the hotkeys also
///   work from an on-screen keyboard or a remote-control tool, and are not
///   left to act as plain Backspace or CapsLock. Only the chord is taken: the
///   letters typed that way still do not reach the word buffer.
unsafe fn injected_wanted(kb: &KBDLLHOOKSTRUCT) -> bool {
    if foreground_is_own() {
        return true;
    }
    hotkeys()
        .action_for(
            kb.vkCode as u16,
            is_down(VK_CONTROL),
            is_down(VK_SHIFT),
            is_down(VK_MENU),
        )
        .is_some()
}

/// Is the window in front one of RightType's own (the welcome window, Fix
/// text, Settings)?
unsafe fn foreground_is_own() -> bool {
    let mut pid = 0u32;
    GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
    pid != 0 && pid == windows::Win32::System::Threading::GetCurrentProcessId()
}

/// `GetTickCount` time of the last key from the real keyboard (0 = none yet).
static LAST_HARDWARE_KEY: AtomicU32 = AtomicU32::new(0);
/// Keys ignored since the last one from the real keyboard.
static IGNORED_RUN: AtomicU32 = AtomicU32::new(0);
/// When the "keys from other programs are ignored" notice was last asked for.
static LAST_IGNORED_NOTICE: AtomicU32 = AtomicU32::new(0);
/// Ignored keys, with no real key for a while, before the notice is shown.
const IGNORED_NOTICE_AFTER: u32 = 4;
const HARDWARE_QUIET_MS: u32 = 10_000;
const IGNORED_NOTICE_GAP_MS: u32 = 10 * 60_000;

/// Tell where keys come from. If only other programs' keys arrive (a remote
/// tool, the on-screen keyboard) and none from the keyboard itself, nothing of
/// RightType works and nothing says why: say so, once in a while. A password
/// manager's auto-type does not trigger it: the key that started it was real.
fn note_key_source(ignored: bool, hardware: bool, time: u32) {
    if hardware {
        LAST_HARDWARE_KEY.store(time, Ordering::Relaxed);
        IGNORED_RUN.store(0, Ordering::Relaxed);
        return;
    }
    if !ignored {
        return;
    }
    let run = IGNORED_RUN.fetch_add(1, Ordering::Relaxed) + 1;
    let quiet = time.wrapping_sub(LAST_HARDWARE_KEY.load(Ordering::Relaxed)) > HARDWARE_QUIET_MS;
    let last = LAST_IGNORED_NOTICE.load(Ordering::Relaxed);
    let due = last == 0 || time.wrapping_sub(last) > IGNORED_NOTICE_GAP_MS;
    if run >= IGNORED_NOTICE_AFTER && quiet && due {
        LAST_IGNORED_NOTICE.store(time.max(1), Ordering::Relaxed);
        crate::tray::on_ui(crate::tray::UI_IGNORED_KEYS);
    }
}

static HOTKEYS_SEEN: AtomicU32 = AtomicU32::new(0);

/// Has the hook received this hotkey since RightType started? The welcome
/// window ticks the hotkeys off as they are tried.
pub fn hotkey_seen(action: Action) -> bool {
    HOTKEYS_SEEN.load(Ordering::Relaxed) & (1 << action as u32) != 0
}

/// Is CapsLock currently toggled on?
unsafe fn caps_on() -> bool {
    (GetKeyState(VK_CAPITAL.0 as i32) & 0x0001) != 0
}

/// The modifier virtual-keys currently held down, for the injector to release
/// before a correction (the Bug 2 fix). Includes left/right and Win keys so a
/// held right-side modifier (e.g. Right Ctrl) cannot survive a generic key-up
/// and turn Shift+Left into Ctrl+Shift+Left.
pub fn held_modifiers() -> Vec<u16> {
    let mut v = Vec::new();
    unsafe {
        for vk in [
            VK_LSHIFT,
            VK_RSHIFT,
            VK_SHIFT,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_CONTROL,
            VK_LMENU,
            VK_RMENU,
            VK_MENU,
            VK_LWIN,
            VK_RWIN,
        ] {
            if is_down(vk) {
                v.push(vk.0);
            }
        }
    }
    v
}

/// Install the low-level keyboard hook for this thread.
///
/// # Safety
/// The calling thread must run a message loop for the duration of the hook, and
/// must call [`uninstall`] before exiting.
pub unsafe fn install() -> windows::core::Result<()> {
    #[cfg(feature = "hook-timing")]
    timing::start_writer();
    let hmod = GetModuleHandleW(None)?;
    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_proc), HINSTANCE(hmod.0), 0)?;
    *HOOK.lock().unwrap() = Some(HookHandle(hook));
    detect_keyboards();
    // Best-effort: without it a click is only noticed when focus changes.
    if let Ok(mouse) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), HINSTANCE(hmod.0), 0) {
        *MOUSE_HOOK.lock().unwrap() = Some(HookHandle(mouse));
    }
    LAST_HOOK_TICK.store(
        windows::Win32::System::SystemInformation::GetTickCount(),
        Ordering::Relaxed,
    );
    // RAM hardening: pin the word buffer's (already-stable) allocation in
    // physical RAM so a typed secret can never be paged to disk. Locking it
    // here, once, is safe precisely because `WordBuffer` pre-reserves its
    // capacity and never reallocates for its lifetime (see `stable_region`).
    STATE.with(|s| {
        let (ptr, len) = s.borrow().buf.stable_region();
        let _ = crate::ram::lock_region(ptr, len);
    });
    Ok(())
}

/// Remove the hook if installed.
///
/// # Safety
/// Must be called on the same thread that called [`install`].
pub unsafe fn uninstall() {
    FLIP_SHIFT.with(|held| held.set(0));
    if let Some(h) = HOOK.lock().unwrap().take() {
        let _ = UnhookWindowsHookEx(h.0);
    }
    if let Some(h) = MOUSE_HOOK.lock().unwrap().take() {
        let _ = UnhookWindowsHookEx(h.0);
    }
}

/// Tear down and re-establish the hook — the recovery action after a power/session
/// transition that may have silently evicted it (RightLang Bug 1).
///
/// # Safety
/// Same thread + message-loop requirements as [`install`].
pub unsafe fn reinstall() -> windows::core::Result<()> {
    uninstall();
    install()
}

/// A mouse button went down: the click may have moved the caret, so nothing
/// recorded about the text before it can be trusted any more — the same as an
/// arrow key. Only the event type is looked at, never where the click was.
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // The keyboard lock with the mouse locked too (cleaning).
    if code == HC_ACTION as i32 && crate::lock::mouse_event() {
        return LRESULT(1);
    }
    // A click or the wheel while Ctrl is held: not a hold for the list.
    if code == HC_ACTION as i32 && wparam.0 as u32 != 0x0200
    /* WM_MOUSEMOVE */
    {
        ctrl_hold_input(None, false, false);
        shift_tap_input(None, false);
    }
    if code == HC_ACTION as i32
        && matches!(
            wparam.0 as u32,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        )
    {
        caret_may_have_moved();
        // A click anywhere else puts away the panes that do not take the
        // focus: the list at the text cursor, the app's shortcuts, the list
        // for a held key.
        let at = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        crate::caretlist::click_at(at.pt.x, at.pt.y);
        crate::sheet::click_at(at.pt.x, at.pt.y);
        if PICK
            .with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.take()))
            .is_some()
        {
            crate::overlay::dismiss();
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

/// Let go of everything that assumes the caret is where typing left it: the
/// word in progress, a run we own (left on screen as it is), the Undo record,
/// the recent words and a pending suggestion.
fn caret_may_have_moved() {
    manual::close_review();
    ghost_tail_forget();
    if remembers_lines() {
        line_tracker_reset();
    }
    LAST_REWRITE.with(|l| l.set(None));
    let offered = GHOST.with(|g| g.try_borrow_mut().ok().and_then(|mut g| g.take()));
    let completed = COMPLETION.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.take()));
    if offered.is_some() || completed.is_some() {
        crate::overlay::dismiss();
    }
    let live_len = STATE.with(|s| {
        // Never re-entered from inside the keyboard path, but do not panic if
        // a nested hook call ever finds the state borrowed.
        let Ok(mut st) = s.try_borrow_mut() else {
            return None;
        };
        let live = st.owned.as_ref().map(|o| o.rendered.chars().count());
        st.buf.clear();
        st.owned = None;
        st.mark = TokenMark::Plain;
        st.undo = None;
        st.recent.clear();
        st.offers.clear();
        st.live_hint = None;
        st.bracket_tracker.reset();
        st.reversal_buffer.clear();
        live
    });
    // A live reading still on screen is never judged at a word's end now.
    if let Some(chars) = live_len {
        ledger_never_judged(chars);
    }
}

/// A live reading was left on screen without a word end to judge it at.
fn ledger_never_judged(chars: usize) {
    let cause = ledger_cause(
        Path::LiveKept,
        Direction::EnglishToThai,
        Ending::None,
        chars,
    );
    crate::stats::ledger_rewrite(cause);
    crate::stats::ledger_change(cause, Outcome::Kept, Outcome::CaretMovedWhileLive);
}

/// The caret is about to move by the keyboard (an arrow key, Home/End, Esc,
/// Delete, a Ctrl/Alt chord) while a live reading is on screen. The keys typed
/// are still known, so this is judged like a word end: a reading that would
/// not be kept there goes back to the keys, before the key reaches the app.
/// One that would be kept stays, counted as never judged. A mouse click does
/// not come here: where the caret went is unknown, so nothing is injected.
unsafe fn keyboard_caret_move() {
    let seen = STATE.with(|s| {
        let st = s.try_borrow().ok()?;
        let owned = st.owned.as_ref()?;
        let run = st.buf.current().to_string();
        let back = !st.buf.is_poisoned()
            && !run.is_empty()
            && policy::run_goes_back(&run, &owned.rendered, dict::english(), dict::thai());
        Some((run, owned.rendered.chars().count(), back))
    });
    let Some((mut run, shown_chars, back)) = seen else {
        return;
    };
    if back {
        ledger_rewrite(
            Path::LiveWithdrawn,
            Direction::EnglishToThai,
            Ending::None,
            run.chars().count(),
        );
        diag::note(
            "caret moved: live Thai put back to the keys",
            &[("keys", Shape::of(&run).into())],
        );
        withdraw_owned_run_to(&run);
    } else {
        ledger_never_judged(shown_chars);
    }
    run.zeroize();
}

/// How long the keyboard hook takes per key, for the `hook-timing` build: a
/// key waits for this function, and Windows removes a low-level hook that is
/// too slow. Only durations are kept, never which key or what was typed, and
/// they are written out only when `RIGHTTYPE_PERF_FILE` names a file.
/// `tools/hook_timing.py` summarises it; see docs/HOOK_TIMING.md.
#[cfg(feature = "hook-timing")]
mod timing {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use std::sync::OnceLock;

    const KEYS_KEPT: usize = 1 << 16;
    const SPACES_KEPT: usize = 1 << 12;
    /// Publish files after at least this many additional samples.
    const WRITE_EVERY: usize = 250;

    #[allow(clippy::declare_interior_mutable_const)]
    const ZERO: AtomicU32 = AtomicU32::new(0);
    static KEYS: [AtomicU32; KEYS_KEPT] = [ZERO; KEYS_KEPT];
    static SPACES: [AtomicU32; SPACES_KEPT] = [ZERO; SPACES_KEPT];
    static KEYS_N: AtomicUsize = AtomicUsize::new(0);
    static SPACES_N: AtomicUsize = AtomicUsize::new(0);

    pub fn start_writer() {
        static WRITER: OnceLock<()> = OnceLock::new();
        let Some(path) = std::env::var_os("RIGHTTYPE_PERF_FILE") else {
            return;
        };
        WRITER.get_or_init(|| {
            let _ = std::thread::Builder::new()
                .name("hook-timing".into())
                .spawn(move || {
                    let mut written = 0;
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        let count = KEYS_N.load(Ordering::Acquire);
                        if count - written >= WRITE_EVERY {
                            write_files(PathBuf::from(&path), count);
                            written = count;
                        }
                    }
                });
        });
    }

    /// One call of the hook took `nanos`; `space` marks a typed Space, where
    /// the word being finished is judged.
    pub fn record(nanos: u128, space: bool) {
        let ns = nanos.min(u32::MAX as u128) as u32;
        let i = KEYS_N.load(Ordering::Relaxed);
        if space {
            let j = SPACES_N.load(Ordering::Relaxed);
            SPACES[j % SPACES_KEPT].store(ns, Ordering::Relaxed);
            SPACES_N.store(j + 1, Ordering::Release);
        }
        KEYS[i % KEYS_KEPT].store(ns, Ordering::Relaxed);
        KEYS_N.store(i + 1, Ordering::Release);
    }

    fn lines(samples: &[AtomicU32], count: usize) -> String {
        let mut out = String::new();
        for sample in &samples[..count.min(samples.len())] {
            out.push_str(&sample.load(Ordering::Relaxed).to_string());
            out.push(char::from(10u8));
        }
        out
    }

    fn write_files(path: PathBuf, count: usize) {
        let _ = std::fs::write(&path, lines(&KEYS, count));
        let mut spaces = path.into_os_string();
        spaces.push(".space");
        let _ = std::fs::write(spaces, lines(&SPACES, SPACES_N.load(Ordering::Acquire)));
    }
}

/// The `hook-timing` build times [`ll_proc_untimed`]; every other build
/// installs it as it is.
#[cfg(feature = "hook-timing")]
unsafe extern "system" fn ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let started = Instant::now();
    let result = ll_proc_untimed(code, wparam, lparam);
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let space =
            kb.vkCode == 0x20 && wparam.0 as u32 == WM_KEYDOWN && kb.dwExtraInfo != INJECT_TAG;
        timing::record(started.elapsed().as_nanos(), space);
    }
    result
}
#[cfg(not(feature = "hook-timing"))]
use ll_proc_untimed as ll_proc;

unsafe extern "system" fn ll_proc_untimed(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        LAST_HOOK_TICK.store(kb.time, Ordering::Relaxed);
        // The keyboard lock (cleaning, the key tester) comes before
        // everything: no key gets through, ours aside.
        let msg = wparam.0 as u32;
        // When the typist's last key went down: a tag or preview waits for a
        // pause (spec rule 7). One atomic store.
        if kb.dwExtraInfo != INJECT_TAG && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
            crate::caret::note_key();
        }
        if kb.dwExtraInfo != INJECT_TAG
            && kb.dwExtraInfo != righttype::offers::HOLD_REPLAY_TAG
            && ((kb.flags.0 & LLKHF_INJECTED.0) == 0 || debug_e2e_accepts_injected())
        {
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let side = match kb.vkCode {
                0xA0 => 1, // VK_LSHIFT
                0xA1 => 2, // VK_RSHIFT
                0x10 => 4, // VK_SHIFT
                _ => 0,
            };
            if side != 0 {
                FLIP_SHIFT.with(|held| {
                    let bits = held.get();
                    held.set(if down { bits | side } else { bits & !side });
                });
            } else if down
                && kb.vkCode != VK_BACK.0 as u32
                && !hold_on()
                && !INJECTING.load(Ordering::Relaxed)
                && !is_down(VK_SHIFT)
            {
                FLIP_SHIFT.with(|held| held.set(0));
            }
        }
        if kb.dwExtraInfo != INJECT_TAG
            && crate::lock::key_event(
                kb.scanCode as u16,
                kb.flags.0 & 0x01 != 0,
                msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN,
            )
        {
            return LRESULT(1);
        }
        // Typing practice in front: its keys go to it, by their place on
        // the keyboard (so a keyboard not installed can be practised), and
        // nowhere else. Alt and Windows-key shortcuts still work.
        if kb.dwExtraInfo != INJECT_TAG && practice_takes(kb, msg) {
            return LRESULT(1);
        }
        // A key that types twice by itself: counted, and dropped for the
        // keys the typist chose to filter. Hardware only (and the e2e
        // test's keys): other programs' keys do not bounce.
        if kb.dwExtraInfo != INJECT_TAG
            && ((kb.flags.0 & LLKHF_INJECTED.0) == 0 || debug_e2e_accepts_injected())
        {
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            if down && !is_modifier(kb.vkCode as u16) {
                FAST_RUN.with(|f| {
                    let (last, run) = f.get();
                    let quick = kb.time.wrapping_sub(last) <= SCANNER_GAP_MS;
                    f.set((kb.time, if quick { run + 1 } else { 0 }));
                });
            }
            if fake_keyboard_blocks(kb.vkCode as u16, down, kb.time) {
                return LRESULT(1);
            }
            let key = (kb.scanCode as u16, kb.flags.0 & 0x01 != 0);
            if down && !is_modifier(kb.vkCode as u16) {
                comfort_key(kb.vkCode as u16);
            }
            match CHATTER.with(|c| c.borrow_mut().observe(key, down, kb.time)) {
                righttype::chatter::Verdict::Pass => {}
                righttype::chatter::Verdict::Bounce => {
                    e2e_trace(format!("key bounce: scan {:#x}", key.0));
                    diag::note("key bounce", &[]);
                }
                righttype::chatter::Verdict::Drop => {
                    e2e_trace(format!("key bounce dropped: scan {:#x}", key.0));
                    return LRESULT(1);
                }
            }
        }
        // Skip anything we generated: our tag is authoritative and timing-free.
        let externally_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
        #[cfg(feature = "hook-timing")]
        let replayed = match deferred_native::admit_replayed(kb, msg) {
            deferred_native::Admission::External => false,
            deferred_native::Admission::Replay => true,
            deferred_native::Admission::Stale => return LRESULT(1),
        };
        #[cfg(not(feature = "hook-timing"))]
        let replayed = false;
        // Keys other programs send are not typing: a password manager's
        // auto-type must never reach the word buffer. Two kinds are still
        // wanted (see `injected_wanted`).
        let injected_ignored = externally_injected
            && kb.dwExtraInfo != INJECT_TAG
            && kb.dwExtraInfo != righttype::offers::HOLD_REPLAY_TAG
            && !replayed
            && !debug_e2e_accepts_injected()
            && !injected_wanted(kb);
        if wparam.0 as u32 == WM_KEYDOWN && kb.dwExtraInfo != INJECT_TAG {
            note_key_source(injected_ignored, !externally_injected, kb.time);
        }
        #[cfg(feature = "hook-timing")]
        let unrecognized_replay = kb.dwExtraInfo == DEFERRED_REPLAY_TAG && !replayed;
        #[cfg(not(feature = "hook-timing"))]
        let unrecognized_replay = false;
        let ours = kb.dwExtraInfo == INJECT_TAG
            || injected_ignored
            || unrecognized_replay
            || (!replayed && INJECTING.load(Ordering::Relaxed));
        // A key the typist presses while an offer is being taken would land
        // in the middle of the edit: it is held and typed after it (see
        // `hold_intercept`). The hold asks the clock first, on every key.
        if !righttype::offers::is_own_replay(kb.dwExtraInfo, INJECT_TAG)
            && !injected_ignored
            && !replayed
            && hold_intercept(kb, wparam.0 as u32)
        {
            return LRESULT(1);
        }
        if ours {
            let msg = wparam.0 as u32;
            let up = msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN;
            caps_release_skipped(kb.vkCode as u16, up, kb.dwExtraInfo == INJECT_TAG);
        }
        if ours && wparam.0 as u32 == WM_KEYDOWN && !quiet_own_keys() {
            e2e_trace(format!(
                "key vk={:#x} skipped (tag={} injecting={})",
                kb.vkCode,
                kb.dwExtraInfo == INJECT_TAG,
                INJECTING.load(Ordering::Relaxed)
            ));
        }
        if !ours && wparam.0 as u32 == WM_KEYDOWN {
            crate::verify::TYPED.fetch_add(1, Ordering::SeqCst);
        }
        if !ours {
            // A key can arrive while the previous one is still being handled:
            // waiting on a slow text box (SendMessageTimeout) lets Windows
            // call this hook again on the same thread. Handling it then
            // corrected a word twice (CI: 'สสวัสดี'). Such a key goes through
            // untouched, and the word in progress is dropped once the outer
            // call is done: what is on screen is no longer known. (Keys that
            // arrive while our own keys are being sent are handled as before:
            // passing those through turned a Shift+Backspace into a plain
            // Backspace — CI, Edge.)
            let nested = PROCESSING.with(|p| p.get());
            // The key being handled (or one already passed through) handed
            // to the hook again: Windows does that when the hook is slow to
            // return. It is the same key press (same time stamp), and was
            // passed on or is being decided already (CI: `เรียนo`, the `o`
            // that finished `giupo` typed after the fix).
            let event = (kb.vkCode, kb.time, wparam.0 as u32);
            if nested && !replayed && SEEN.with(|s| s.borrow().contains(&event)) {
                e2e_trace(format!(
                    "key vk={:#x} handed to the hook again: dropped",
                    kb.vkCode
                ));
                return LRESULT(1);
            }
            if nested && crate::focus::waiting_on_app() {
                if matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)
                    && !is_modifier(kb.vkCode as u16)
                {
                    manual::close_review();
                }
                SEEN.with(|s| s.borrow_mut().push(event));
                NESTED_KEY.with(|n| n.set(true));
                e2e_trace(format!(
                    "key vk={:#x} arrived while busy: passed through",
                    kb.vkCode
                ));
                return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
            }
            // Restored however `process` ends.
            struct Done(bool);
            impl Drop for Done {
                fn drop(&mut self) {
                    PROCESSING.with(|p| p.set(self.0));
                }
            }
            PROCESSING.with(|p| p.set(true));
            if !nested {
                SEEN.with(|s| {
                    let mut s = s.borrow_mut();
                    s.clear();
                    s.push(event);
                });
            }
            let done = Done(nested);
            let started = Instant::now();
            if !nested {
                HOOK_DEADLINE.with(|d| d.set(Some(started + HOOK_BUDGET)));
            }
            if !nested {
                ghost_begin_key();
                if LINE_TRACKER_RESET.load(Ordering::Relaxed)
                    && LINE_TRACKER_RESET.swap(false, Ordering::AcqRel)
                {
                    line_tracker_reset();
                }
                if remembers_lines() {
                    line_begin_key();
                }
            }
            let swallow = process(wparam.0 as u32, kb);
            if !nested {
                ghost_settle(swallow);
                if remembers_lines() {
                    line_settle(swallow);
                }
            }
            if !nested {
                HOOK_DEADLINE.with(|d| d.set(None));
            }
            drop(done);
            if !nested {
                righttype::timing::HOOK.record(started.elapsed().as_micros() as u64);
                // A slow key is where keys typed meanwhile can slip past.
                if started.elapsed() > Duration::from_millis(100) {
                    e2e_trace(format!(
                        "slow key vk={:#x}: {} ms in the hook",
                        kb.vkCode,
                        started.elapsed().as_millis()
                    ));
                }
                let waited = crate::focus::take_wait_us();
                if waited > 0 {
                    righttype::timing::WAITING.record(waited);
                }
            }
            if NESTED_KEY.with(|n| n.replace(false)) {
                if remembers_lines() {
                    line_tracker_reset();
                }
                STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    st.buf.clear();
                    st.owned = None;
                    st.mark = TokenMark::Plain;
                    st.recent.clear();
                });
            }
            if swallow {
                // We handled this key as a hotkey/correction; swallow it.
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

/// A key pressed on a keyboard: the rest reminder counts it, and keys on
/// screen show it if it is a shortcut — never in a password field or an app
/// on the safety list.
unsafe fn comfort_key(vk: u16) {
    crate::rest::key();
    if !crate::onscreen::enabled()
        || STATE.with(|s| s.borrow().sensitive_app)
        || safety::is_password_field()
        || crate::focus::is_password_field()
    {
        return;
    }
    let mods = righttype::keycast::Mods {
        ctrl: is_down(VK_CONTROL),
        alt: is_down(VK_MENU),
        shift: is_down(VK_SHIFT),
        win: is_down(VIRTUAL_KEY(0x5B)) || is_down(VIRTUAL_KEY(0x5C)),
    };
    if let Some(label) = righttype::keycast::label(vk, mods) {
        crate::onscreen::show(label);
    }
}

thread_local! {
    /// Keys that type twice by themselves (see righttype::chatter).
    static CHATTER: RefCell<righttype::chatter::Chatter> =
        RefCell::new(righttype::chatter::Chatter::new());
}

pub fn set_debounce_keys(keys: Vec<righttype::chatter::KeyId>) {
    CHATTER.with(|c| c.borrow_mut().set_filtered(keys));
}

pub fn debounce_keys() -> Vec<righttype::chatter::KeyId> {
    CHATTER.with(|c| c.borrow().filtered().to_vec())
}

/// Keys seen bouncing (scan code and extended flag) and how often.
pub fn chatter_suspects() -> Vec<(righttype::chatter::KeyId, u32)> {
    CHATTER.with(|c| c.borrow().suspects())
}

/// Keys this close together (ms) come from a machine, not fingers: a
/// barcode scanner (or a device pretending to be a keyboard). Windows
/// stamps keys with a clock that ticks every 15.6 ms, so keys sent back to
/// back can read 16 ms apart.
const SCANNER_GAP_MS: u32 = 20;
/// A scanner's burst is at least this many characters.
const SCANNER_MIN: usize = 6;

thread_local! {
    /// The last key's time, and how many keys in a row came within
    /// [`SCANNER_GAP_MS`] of the one before.
    static FAST_RUN: std::cell::Cell<(u32, usize)> = const { std::cell::Cell::new((0, 0)) };
}

static FIXES_SCANNERS: AtomicBool = AtomicBool::new(true);
static GUARDS_FAKE_KEYBOARDS: AtomicBool = AtomicBool::new(true);

pub fn fixes_scanners() -> bool {
    FIXES_SCANNERS.load(Ordering::Relaxed)
}
pub fn set_fixes_scanners(on: bool) {
    FIXES_SCANNERS.store(on, Ordering::Relaxed);
}
pub fn guards_fake_keyboards() -> bool {
    GUARDS_FAKE_KEYBOARDS.load(Ordering::Relaxed)
}
pub fn set_guards_fake_keyboards(on: bool) {
    GUARDS_FAKE_KEYBOARDS.store(on, Ordering::Relaxed);
}

/// After Win+R, this long (ms) for a fast run to count as a device typing a
/// command into the Run box.
const RUN_BOX_WINDOW_MS: u32 = 3000;
/// A run this long, as fast as a machine, is a device typing.
const FAKE_RUN: usize = 8;
/// Keys stay held back until the device has been quiet this long (ms).
const FAKE_QUIET_MS: u32 = 1000;

thread_local! {
    /// When Win+R was pressed; whether keys are being held back now.
    static RUN_BOX_AT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    static HOLDING_FAKE: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// A device posing as a keyboard (a "BadUSB" stick) opens the Run box with
/// Win+R and types a command into it faster than any hand, then Enter. Once
/// such a run starts, every key is held back (Enter included) until the
/// device goes quiet; the typist is told. A hand never types 8 keys within
/// 20 ms of each other.
unsafe fn fake_keyboard_blocks(vk: u16, down: bool, time: u32) -> bool {
    if !guards_fake_keyboards() {
        return false;
    }
    if let Some(last) = HOLDING_FAKE.with(|h| h.get()) {
        if time.wrapping_sub(last) < FAKE_QUIET_MS {
            HOLDING_FAKE.with(|h| h.set(Some(time)));
            return true;
        }
        HOLDING_FAKE.with(|h| h.set(None));
    }
    if down && vk == b'R' as u16 && (is_down(VIRTUAL_KEY(0x5B)) || is_down(VIRTUAL_KEY(0x5C))) {
        RUN_BOX_AT.with(|r| r.set(Some(time)));
        return false;
    }
    let armed = RUN_BOX_AT
        .with(|r| r.get())
        .is_some_and(|at| time.wrapping_sub(at) < RUN_BOX_WINDOW_MS);
    if armed && down && FAST_RUN.with(|f| f.get().1) >= FAKE_RUN {
        RUN_BOX_AT.with(|r| r.set(None));
        HOLDING_FAKE.with(|h| h.set(Some(time)));
        trace_note("fake keyboard: keys held back");
        diag::note("fake keyboard: keys held back", &[]);
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastFakeKeyboard));
        return true;
    }
    false
}

/// The word just ended (`len` characters, then its boundary key) came in
/// one machine-fast burst.
fn came_in_a_burst(len: usize) -> bool {
    len >= SCANNER_MIN && FAST_RUN.with(|f| f.get().1) >= len
}

static SHORTCUTS_ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn shortcuts_in_english() -> bool {
    SHORTCUTS_ENGLISH.load(Ordering::Relaxed)
}
pub fn set_shortcuts_in_english(on: bool) {
    SHORTCUTS_ENGLISH.store(on, Ordering::Relaxed);
}

thread_local! {
    /// The window switched to English for a Ctrl/Alt shortcut, to switch
    /// back to Thai when the keys are let go.
    static SHORTCUT_ENGLISH_IN: std::cell::Cell<Option<isize>> = const { std::cell::Cell::new(None) };
}

fn is_ctrl_or_alt(vk: u16) -> bool {
    matches!(vk, 0x11 | 0x12 | 0xA2..=0xA5)
}

/// Ctrl or Alt pressed with the Thai keyboard on: English until they are
/// let go, so the letter of the shortcut is a Latin letter (apps and web
/// pages that read the character saw Ctrl+แ for Ctrl+C). The request is
/// posted to the app now, and an app takes posted messages before its next
/// key, so it lands before the letter.
unsafe fn shortcut_keys_pressed(vk: u16) {
    if !is_ctrl_or_alt(vk)
        || !shortcuts_in_english()
        || SHORTCUT_ENGLISH_IN.with(|s| s.get()).is_some()
        || policy::supported_layout_id(layout_id(effective_layout()))
            != Some(policy::InputLayout::ThaiKedmanee)
    {
        return;
    }
    SHORTCUT_ENGLISH_IN.with(|s| s.set(Some(GetForegroundWindow().0 as isize)));
    trace_note("shortcut keys: English");
    activate_layout(policy::InputLayout::UsQwerty);
}

/// Ctrl or Alt let go: back to Thai once neither is held, in the same
/// window (Alt+Tab ends in another one, left as it is).
unsafe fn shortcut_keys_released(vk: u16) {
    let Some(hwnd) = SHORTCUT_ENGLISH_IN.with(|s| s.get()) else {
        return;
    };
    if !is_ctrl_or_alt(vk) {
        return;
    }
    // The key being let go still reads as down until this hook returns.
    let still = [0xA2u16, 0xA3, 0xA4, 0xA5]
        .iter()
        .any(|&k| k != vk && is_down(VIRTUAL_KEY(k)));
    if still {
        return;
    }
    SHORTCUT_ENGLISH_IN.with(|s| s.set(None));
    if GetForegroundWindow().0 as isize == hwnd {
        trace_note("shortcut keys: back to Thai");
        activate_layout(policy::InputLayout::ThaiKedmanee);
    }
}

/// The typing practice window, while it is open (0: none).
pub static PRACTICE_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// Posted to the practice window per key pressed: wParam the character its
/// place types on a US keyboard (with Shift as held; 0 for none), lParam
/// the virtual key.
pub const WM_PRACTICE_KEY: u32 = 0x8000 + 0x5A0;

unsafe fn practice_takes(kb: &KBDLLHOOKSTRUCT, msg: u32) -> bool {
    let window = PRACTICE_WINDOW.load(Ordering::Acquire);
    if window == 0 || GetForegroundWindow().0 as isize != window {
        return false;
    }
    let vk = kb.vkCode as u16;
    if is_down(VK_MENU) || is_down(VIRTUAL_KEY(0x5B)) || is_down(VIRTUAL_KEY(0x5C)) {
        return false;
    }
    if is_modifier(vk) || matches!(vk, 0x12 | 0x5B | 0x5C | 0xA4 | 0xA5) {
        return false;
    }
    if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
        let shift = is_down(VK_SHIFT);
        let us = righttype::keyboard::index_of(kb.scanCode as u16, kb.flags.0 & 0x01 != 0)
            .and_then(|i| righttype::keyboard::KEYS[i].us)
            .or((vk == VK_SPACE.0).then_some(' '))
            .map(|c| {
                if shift {
                    righttype::trainer::shifted(c).unwrap_or(c)
                } else {
                    c
                }
            });
        let _ = PostMessageW(
            HWND(window as *mut c_void),
            WM_PRACTICE_KEY,
            WPARAM(us.map_or(0, |c| c as usize)),
            LPARAM(vk as isize),
        );
    }
    true
}

static PRACTICE_KEEPS_SCORES: AtomicBool = AtomicBool::new(false);

pub fn practice_keeps_scores() -> bool {
    PRACTICE_KEEPS_SCORES.load(Ordering::Relaxed)
}
pub fn set_practice_keeps_scores(on: bool) {
    PRACTICE_KEEPS_SCORES.store(on, Ordering::Relaxed);
}

static CTRL_HOLD_SHEET: AtomicBool = AtomicBool::new(false);

pub fn ctrl_hold_opens_sheet() -> bool {
    CTRL_HOLD_SHEET.load(Ordering::Relaxed)
}
pub fn set_ctrl_hold_opens_sheet(on: bool) {
    CTRL_HOLD_SHEET.store(on, Ordering::Relaxed);
}

/// Ctrl held this long on its own opens the app's shortcut list.
const CTRL_HOLD: Duration = Duration::from_millis(1000);

thread_local! {
    /// When Ctrl went down on its own (any other key or a mouse button
    /// since cancels it).
    static CTRL_ALONE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Ctrl, another key, a mouse button or the wheel: Ctrl held alone for
/// [`CTRL_HOLD`] opens the list; anything else in between cancels it
/// (Ctrl+scroll to zoom, Ctrl+click).
pub fn ctrl_hold_input(vk: Option<u16>, down: bool, repeat: bool) {
    let is_ctrl = matches!(vk, Some(0x11 | 0xA2 | 0xA3));
    if is_ctrl && down && !repeat && ctrl_hold_opens_sheet() {
        CTRL_ALONE.with(|c| c.set(Some(Instant::now())));
        unsafe extern "system" fn fire(_: HWND, _: u32, id: usize, _: u32) {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
            let held = CTRL_ALONE
                .with(|c| c.take())
                .is_some_and(|at| at.elapsed() >= CTRL_HOLD - Duration::from_millis(50));
            if held && (is_down(VK_CONTROL)) && !crate::sheet::is_open() {
                trace_note("Ctrl held: shortcut list");
                crate::sheet::request_open();
            }
        }
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(
                None,
                0,
                CTRL_HOLD.as_millis() as u32,
                Some(fire),
            );
        }
    } else if !(is_ctrl && down) {
        CTRL_ALONE.with(|c| c.set(None));
    }
}

thread_local! {
    /// Shift tapped twice opens the list at the text cursor (2.4 A1).
    static SHIFT_TAPS: RefCell<righttype::summon::DoubleTap> =
        RefCell::new(righttype::summon::DoubleTap::new());
}

/// A key (or, with `None`, a mouse button) for the Shift double tap. Not
/// in password fields, apps on the safety list, or RightType's own windows.
pub fn shift_tap_input(vk: Option<u16>, down: bool) {
    use righttype::summon::Input;
    if !crate::caretlist::enabled() {
        return;
    }
    let input = match vk {
        Some(0x10 | 0xA0 | 0xA1) if down => Input::ShiftDown,
        Some(0x10 | 0xA0 | 0xA1) => Input::ShiftUp,
        _ => Input::Other,
    };
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    if !SHIFT_TAPS.with(|t| t.borrow_mut().input(input, now)) {
        return;
    }
    let private = STATE.with(|s| s.try_borrow().map_or(true, |s| s.sensitive_app))
        || unsafe { safety::is_password_field() }
        || crate::focus::is_password_field()
        || unsafe { is_passthrough_own() };
    if private || crate::caretlist::is_open() || crate::palette::is_open() {
        return;
    }
    trace_note("Shift twice: list at the cursor");
    crate::caretlist::request_open();
}

static START: OnceLock<Instant> = OnceLock::new();

static HOLD_FOR_ACCENTS: AtomicBool = AtomicBool::new(false);

pub fn holds_for_accents() -> bool {
    HOLD_FOR_ACCENTS.load(Ordering::Relaxed)
}
pub fn set_holds_for_accents(on: bool) {
    HOLD_FOR_ACCENTS.store(on, Ordering::Relaxed);
}

/// The list open near the cursor after a key was held: the key, what it
/// offers, and when it opened.
struct Pick {
    vk: u16,
    choices: Vec<String>,
    opened: Instant,
}

thread_local! {
    static PICK: RefCell<Option<Pick>> = const { RefCell::new(None) };
}

/// The list goes away by itself after this long.
const PICK_OPEN: Duration = Duration::from_secs(6);

/// Holding a key that has other characters (`.` → … · •, `e` → é è, a
/// digit → its Thai numeral) opens a numbered list near the cursor at its
/// first auto-repeat; a digit picks (replacing the one character typed),
/// Esc closes it, any other key closes it and goes on as usual. `Some`
/// when the key is decided here (`true`: swallowed).
unsafe fn hold_to_pick(vk: u16, scan: u16, repeat: bool) -> Option<bool> {
    let open = PICK.with(|p| {
        p.borrow()
            .as_ref()
            .map(|p| (p.vk, p.choices.len(), p.opened.elapsed() < PICK_OPEN))
    });
    if let Some((held, count, fresh)) = open {
        if !fresh {
            PICK.with(|p| p.borrow_mut().take());
        } else if vk == held && repeat {
            return Some(true);
        } else {
            let digit = match vk {
                0x31..=0x39 => Some((vk - 0x31) as usize),
                0x61..=0x69 => Some((vk - 0x61) as usize),
                _ => None,
            };
            let pick = PICK.with(|p| p.borrow_mut().take());
            crate::overlay::dismiss();
            if vk == VK_ESCAPE.0 {
                return Some(true);
            }
            if let (Some(i), Some(pick)) = (digit.filter(|i| *i < count), pick) {
                trace_note("held key: character picked");
                // The character typed by the first press goes; the pick
                // takes its place. What is on screen is no longer the word
                // the buffer holds.
                inject::apply(1, &pick.choices[i], None);
                STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    st.buf.clear();
                    st.owned = None;
                    st.mark = TokenMark::Plain;
                    st.recent.clear();
                });
                return Some(true);
            }
            return None;
        }
    }
    if !repeat
        || !holds_for_accents()
        || is_down(VK_CONTROL)
        || is_down(VK_MENU)
        || STATE.with(|s| s.borrow().sensitive_app)
        || safety::is_password_field()
        || crate::focus::is_password_field()
        || !crate::focus::is_text_field()
    {
        return None;
    }
    let typed = translate(vk, scan)?;
    // The same sets Right Alt steps through (the typist's own included).
    let choices = Some(char_sets().of(typed)).filter(|c| !c.is_empty())?;
    let anchor = crate::caret::find_caret()
        .map_or(crate::overlay::Anchor::Corner, crate::overlay::Anchor::Near);
    crate::overlay::show_at(&righttype::accents::shown(&choices), anchor);
    trace_note("held key: choices shown");
    PICK.with(|p| {
        *p.borrow_mut() = Some(Pick {
            vk,
            choices,
            opened: Instant::now(),
        })
    });
    Some(true)
}

/// The most one key may spend in the hook, waits included. Windows lets a
/// key through by itself when the hook takes longer than it allows
/// (`LowLevelHooksTimeout`, 300 ms or more) and removes a hook that does so
/// often; every wait on the way (focus answers, text boxes, the pause
/// between deletions and text) takes from this budget, so their sum stays
/// inside it.
const HOOK_BUDGET: Duration = Duration::from_millis(200);

thread_local! {
    /// When the key being handled must be done by.
    static HOOK_DEADLINE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// How much of the key's [`HOOK_BUDGET`] is left; `max` outside the hook.
pub fn budget_left(max: Duration) -> Duration {
    HOOK_DEADLINE.with(|d| d.get()).map_or(max, |at| {
        at.saturating_duration_since(Instant::now()).min(max)
    })
}

thread_local! {
    /// The hook is handling a key (see the re-entry note in the hook).
    static PROCESSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A key arrived while one was being handled.
    static NESTED_KEY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The key being handled and those passed through while it was:
    /// `(virtual key, time stamp, message)`.
    static SEEN: RefCell<Vec<(u32, u32, u32)>> = const { RefCell::new(Vec::new()) };
}

/// A test run that times what the app paints turns the trace line off for the
/// keys RightType itself sends (a line per key is slow enough to show).
fn quiet_own_keys() -> bool {
    #[cfg(debug_assertions)]
    {
        static QUIET: OnceLock<bool> = OnceLock::new();
        *QUIET.get_or_init(|| std::env::var_os("RIGHTTYPE_E2E_QUIET_OWN_KEYS").is_some())
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

/// Computer-driven Windows E2E necessarily uses `SendInput`, which Windows marks
/// as injected. A debug build may opt into processing those events so the real
/// hook pipeline can be exercised. Release builds compile this escape hatch to
/// `false` and always ignore third-party injected input.
fn debug_e2e_accepts_injected() -> bool {
    #[cfg(debug_assertions)]
    {
        static ACCEPT: OnceLock<bool> = OnceLock::new();
        *ACCEPT.get_or_init(|| std::env::var_os("RIGHTTYPE_E2E_ACCEPT_INJECTED").is_some())
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

#[cfg(debug_assertions)]
pub(crate) fn e2e_trace(msg: String) {
    if debug_e2e_accepts_injected() {
        eprintln!("[rt-e2e] {msg}");
    }
}

#[cfg(not(debug_assertions))]
pub(crate) fn e2e_trace(_: String) {}

/// The keyboard the focused app types with now, if RightType has a table for
/// it (the tray's TH / EN icon).
pub fn current_language() -> Option<policy::InputLayout> {
    unsafe { policy::supported_layout_id(layout_id(effective_layout())) }
}

/// The program the typist is typing in (its file name), as last seen.
pub(crate) fn current_app() -> Option<String> {
    if let Some(exe) = STATE.with(|s| s.try_borrow().ok().and_then(|s| s.app_exe.clone())) {
        return Some(exe);
    }
    unsafe {
        let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
        if !fg.0.is_null() {
            safety::foreground_exe(fg)
        } else {
            None
        }
    }
}

/// The active domain bitmask on the hook thread (`0` if called from another
/// thread where the engine is not driven, or if currently borrowed).
pub(crate) fn current_domain() -> u32 {
    ENGINE.with(|e| e.try_borrow().map_or(0, |e| e.domain.current_domain()))
}

/// A fixed message for both the debug trace and the problem report
/// ([`diag`]); `'static`, so it cannot carry typed text.
pub(crate) fn trace_note(msg: &'static str) {
    e2e_trace(msg.to_string());
    diag::note(msg, &[]);
}

/// Debug e2e builds: report a fatal exception (code, address and the
/// faulting thread's stack) to stderr before Windows ends the process, which
/// otherwise dies with only an exit code (`0xC000041D` when it happens
/// inside a callback Windows made into us). First-chance, so some reported
/// access violations may be ones a system DLL catches itself; the last
/// report before the process ends is the one that killed it.
#[cfg(debug_assertions)]
pub fn report_fatal_exceptions() {
    use windows::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_exception(info: *mut EXCEPTION_POINTERS) -> i32 {
        static REPORTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
        let Some(record) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) else {
            return EXCEPTION_CONTINUE_SEARCH;
        };
        let code = record.ExceptionCode.0 as u32;
        let fatal = matches!(
            code,
            0xC000_0005 // access violation
                | 0xC000_001D // illegal instruction
                | 0xC000_0096 // privileged instruction
                | 0xC000_0374 // heap corruption
                | 0xC000_0409 // stack buffer overrun / fail fast
                | 0xC000_00FD // stack overflow
        );
        if !fatal || REPORTS.fetch_add(1, Ordering::Relaxed) >= 5 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        eprintln!(
            "[rt-e2e] EXCEPTION {code:#010x} at {:?} (info {:x?})",
            record.ExceptionAddress,
            &record.ExceptionInformation[..record.NumberParameters.min(3) as usize]
        );
        // Too little stack left to walk it after an overflow.
        if code != 0xC000_00FD {
            eprintln!("{}", std::backtrace::Backtrace::force_capture());
        }
        EXCEPTION_CONTINUE_SEARCH
    }
    if debug_e2e_accepts_injected() {
        unsafe {
            AddVectoredExceptionHandler(1, Some(on_exception));
        }
    }
}

fn is_modifier(vk: u16) -> bool {
    matches!(
        vk,
        v if v == VK_SHIFT.0
            || v == 0xA0 // VK_LSHIFT
            || v == 0xA1 // VK_RSHIFT
            || v == VK_CONTROL.0
            || v == 0xA2 // VK_LCONTROL
            || v == 0xA3 // VK_RCONTROL
            || v == VK_MENU.0
            || v == 0xA4 // VK_LMENU
            || v == 0xA5 // VK_RMENU
            || v == VK_CAPITAL.0
    )
}

unsafe fn is_layout_switch_trigger(vk: u16) -> bool {
    // 1. Grave Accent (VK_OEM_3 = 0xC0)
    if vk == 0xC0 {
        return true;
    }
    // 2. Win + Space
    if vk == VK_SPACE.0 && (is_down(VIRTUAL_KEY(0x5B)) || is_down(VIRTUAL_KEY(0x5C))) {
        // VK_LWIN = 0x5B, VK_RWIN = 0x5C
        return true;
    }
    // 3. Alt + Shift / Ctrl + Shift (when one of them is pressed while the other modifier is held)
    let is_shift = vk == VK_SHIFT.0 || vk == 0xA0 || vk == 0xA1;
    let is_menu = vk == VK_MENU.0 || vk == 0xA4 || vk == 0xA5;
    let is_ctrl = vk == VK_CONTROL.0 || vk == 0xA2 || vk == 0xA3;

    if (is_shift && (is_down(VK_MENU) || is_down(VK_CONTROL)))
        || (is_menu && is_down(VK_SHIFT))
        || (is_ctrl && is_down(VK_SHIFT))
    {
        return true;
    }

    false
}

/// Process one event. Returns `true` to swallow the current key (we handled a
/// hotkey or corrected a word and re-injected its boundary), `false` to let it
/// pass through normally.
unsafe fn process(msg: u32, kb: &KBDLLHOOKSTRUCT) -> bool {
    // An offer the manual worker took since the last key: counted, learned,
    // Undo set: before any hotkey (Undo) is looked at.
    offer_taken_by_worker_apply();
    let vk = kb.vkCode as u16;
    let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    #[cfg(feature = "hook-timing")]
    if deferred_native::hold(vk, !down, kb.flags.0 & 1 != 0) {
        return true;
    }
    // Windows repeats a held key as more key-downs; only a release ends it.
    let repeat = if down {
        HELD_KEY.swap(vk, Ordering::Relaxed) == vk
    } else {
        let _ = HELD_KEY.compare_exchange(vk, 0, Ordering::Relaxed, Ordering::Relaxed);
        false
    };
    ctrl_hold_input(Some(vk), down, repeat);
    shift_tap_input(Some(vk), down);
    // CapsLock's own repeat flag (see `CAPS_HELD`). A fresh press ends any
    // press still pending (one whose release was never seen, or one a
    // hotkey below takes): the language-key branch starts it again if it
    // gets there.
    let caps_repeat = if vk == VK_CAPITAL.0 {
        let was = CAPS_HELD.with(|h| h.get());
        let repeat = caps_is_repeat(was, down, caps_pressed());
        if down && !repeat {
            caps_reset(); // also clears the held flag: set again just below
        }
        CAPS_HELD.with(|h| h.set(down));
        repeat
    } else {
        false
    };
    if down && caps_other_key(vk, repeat) {
        return true;
    }
    // Right Alt tapped on its own steps the last character through its set.
    if vk == 0xA5 {
        if down && !repeat {
            RALT_DOWN.with(|r| r.set((!right_alt_chord()).then(Instant::now)));
        } else if !down {
            let tap = RALT_DOWN
                .with(|r| r.take())
                .is_some_and(|at| at.elapsed() < RALT_TAP);
            if tap && !right_alt_chord() && cycle_character() {
                return true;
            }
        }
    } else if down {
        RALT_DOWN.with(|r| r.set(None));
        if !is_modifier(vk) {
            // Esc puts the character back; any other key keeps it.
            if vk == VK_ESCAPE.0 && !right_alt_chord() && !is_down(VK_MENU) && cycle_back() {
                return true;
            }
            CYCLE.with(|c| c.borrow_mut().take());
        }
    }
    if !down {
        if vk == VK_BACK.0 {
            FLIP_DOWN.with(|f| f.set(None));
            REVIEW_BACK_HELD.with(|b| b.set(false));
        }
        shortcut_keys_released(vk);
        // Its key-down was swallowed, so the release is too; the machine
        // decides what the press was.
        if vk == VK_CAPITAL.0 && caps_pressed() {
            caps_timer_kill();
            if caps_window_moved() {
                trace_note("CapsLock released in another window: nothing done");
                e2e_trace(format!(
                    "CapsLock down in {:#x}, up in {:#x}",
                    CAPS_WINDOW.with(|w| w.get()),
                    GetForegroundWindow().0 as isize
                ));
                caps_reset();
            } else {
                let action = CAPS.with(|c| c.borrow_mut().caps_up(Instant::now()));
                caps_act(action, None);
            }
            return true;
        }
        return false;
    }
    e2e_trace(format!("key vk={vk:#x} repeat={repeat}"));
    // Shift+Backspace still held: its repeats are the flip's, with or
    // without Shift. A flip sends Shift-up with its keys, so the next
    // repeats arrive as plain Backspace and deleted the words just flipped
    // (CI: `l;ylfu 8iy[`). Swallowed until Backspace is released.
    if vk == VK_BACK.0 && repeat && FLIP_DOWN.with(|f| f.get()).is_some() {
        flip_held_repeat();
        return true;
    }
    if capture_key(vk) {
        return true;
    }
    if !repeat {
        shortcut_keys_pressed(vk);
    }
    if !unsafe { is_passthrough_own() } {
        if let Some(swallow) = hold_to_pick(vk, kb.scanCode as u16, repeat) {
            return swallow;
        }
    }
    // A key-based flip sends a tagged Shift-up before it deletes text.
    // Another Backspace tap must still see Shift until the user's own key-up.
    let shift_down = is_down(VK_SHIFT);
    let ctrl_down = is_down(VK_CONTROL);
    let alt_down = is_down(VK_MENU);
    let shift = shift_down || (vk == VK_BACK.0 && FLIP_SHIFT.with(|held| held.get() != 0));
    let action = hotkeys().action_for(vk, ctrl_down, shift, alt_down);
    if let Some(a) = action {
        HOTKEYS_SEEN.fetch_or(1 << a as u32, Ordering::Relaxed);
    }
    if !is_modifier(vk) && shift_down && (ctrl_down || alt_down) {
        let hkl = STATE.with(|s| s.borrow().last_hkl);
        SHORTCUT.with(|c| c.set(Some((Instant::now(), hkl))));
    }

    // The command palette is open and in front: its keys are its own
    // (arrows, Enter, 1–9, typing to search, Esc), so it works without a
    // mouse. Its own hotkey still closes it.
    if action != Some(Action::Palette)
        && !ctrl_down
        && !alt_down
        && crate::palette::is_open()
    {
        let ch = translate(vk, kb.scanCode as u16);
        if crate::palette::key(vk, ch) {
            return true;
        }
    }
    if (crate::sheet::takes_keys() || crate::caretlist::takes_keys())
        && !ctrl_down
        && !alt_down
    {
        let ch = translate(vk, kb.scanCode as u16);
        if crate::sheet::key(vk, ch) || crate::caretlist::key(vk, ch) {
            return true;
        }
    }
    // Ctrl+P in the list at the cursor: pin the character to a key.
    if vk == u16::from(b'P')
        && is_down(VK_CONTROL)
        && !is_down(VK_MENU)
        && crate::caretlist::is_open()
        && crate::caretlist::pin_start()
    {
        return true;
    }

    // Post-"Fix this field" review (spec 6.3): Left/Right move the marker,
    // Shift+Backspace gives back the marked word, Esc ends, any other key ends
    // and passes to the app unchanged. Checked only while enabled; when no
    // review is open, one atomic load returns immediately.
    if ENABLED.load(Ordering::Relaxed) {
        if vk == VK_BACK.0 {
            if repeat && REVIEW_BACK_HELD.with(|b| b.get()) {
                return true;
            }
            if !repeat {
                REVIEW_BACK_HELD.with(|b| b.set(false));
            }
        }
        if manual::review_active() {
            completion_clear();
            let win_down = is_down(VIRTUAL_KEY(0x5B)) || is_down(VIRTUAL_KEY(0x5C));
            match manual::review_key(
                vk,
                shift,
                ctrl_down,
                alt_down,
                win_down,
                repeat,
                GetForegroundWindow().0 as isize,
                crate::focus::generation(),
            ) {
                manual::ReviewKeyAction::Pass => {}
                manual::ReviewKeyAction::Swallow => return true,
                manual::ReviewKeyAction::GiveBack => {
                    REVIEW_BACK_HELD.with(|b| b.set(true));
                    if let Some(guard) = take_hold_begin_review() {
                        manual::request_review_give_back(
                            GetForegroundWindow().0 as isize,
                            crate::focus::generation(),
                            guard,
                        );
                    }
                    return true;
                }
            }
        }
    }

    let mut is_terminal_or_code = {
        let domain = ENGINE.with(|e| e.borrow().domain.current_domain());
        (domain & (righttype::domain::DOMAIN_TERMINAL | righttype::domain::DOMAIN_PROGRAMMING)) != 0
    };
    let is_replay_key = righttype::offers::is_own_replay(kb.dwExtraInfo, INJECT_TAG);
    let win_down = is_down(VK_LWIN) || is_down(VK_RWIN);
    let enabled = ENABLED.load(Ordering::Relaxed);

    // When Tab alone is pressed while a Tab-takeable pill may be active, settle
    // the UIA focus worker before reading password/inline-completion/generation
    // state so a rapid intra-window focus jump cannot inject into a new field.
    let tab_focus_ok = if enabled
        && vk == VK_TAB.0
        && !shift_down
        && !ctrl_down
        && !alt_down
        && !win_down
        && (COMPLETION.with(|c| {
            c.borrow()
                .as_ref()
                .is_some_and(|o| o.created.elapsed() < COMPLETION_OPEN)
        }) || GHOST.with(|g| {
            g.borrow().as_ref().is_some_and(|o| {
                o.created.elapsed() < Duration::from_millis(crate::overlay::OFFER_MS.into())
            })
        }) || STATE.with(|s| {
            let st = s.borrow();
            st.offers
                .newest()
                .is_some_and(|x| x.tab_takes(SUGGEST_TAB_WINDOW) && x.boundary_vk != VK_TAB.0)
                || st
                    .live_hint
                    .is_some_and(|h| h.created.elapsed() < SUGGEST_TAB_WINDOW)
        })) {
        crate::focus::settle(Duration::from_millis(60));
        crate::focus::has_current_answer()
            && !safety::is_password_field()
            && !crate::focus::is_password_field()
    } else {
        false
    };

    struct PendingPrev(Option<Completion>, u64);
    impl Drop for PendingPrev {
        fn drop(&mut self) {
            if self.0.is_some() && crate::overlay::show_seq() == self.1 {
                crate::overlay::dismiss();
            }
        }
    }

    // Tab (alone) takes a long-word or remembered-line completion on offer;
    // any other key drops it.
    let mut prev_completion = PendingPrev(None, 0);
    if !is_modifier(vk) {
        if !enabled || any_completion_blocked(is_replay_key) {
            completion_clear();
        } else if let Some(offer) = COMPLETION.with(|c| c.borrow_mut().take()) {
            let fresh = offer.hwnd == GetForegroundWindow().0 as isize
                && offer.focus_generation == crate::focus::generation()
                && offer.created.elapsed() < COMPLETION_OPEN;
            let kind_enabled = match offer.kind {
                CompletionKind::LongWord => completes_thai(),
                CompletionKind::RememberedLine => remembers_lines(),
            };
            if vk == VK_TAB.0
                && tab_focus_ok
                && fresh
                && kind_enabled
                && !is_terminal_or_code
                && mode_here().is_some_and(|m| m != Mode::Code)
                && !shift_down
                && !ctrl_down
                && !alt_down
                && !win_down
                && GHOST.with(|g| g.borrow().is_none())
                && STATE.with(|s| {
                    let st = s.borrow();
                    let has_prefix = match offer.kind {
                        CompletionKind::LongWord => !st.buf.current().is_empty(),
                        CompletionKind::RememberedLine => !line_current_empty(),
                    };
                    has_prefix
                        && !st.seed.guarding()
                        && !st.sensitive_app
                        && st.live_hint.is_none()
                        && !st
                            .offers
                            .newest()
                            .is_some_and(|x| x.tab_takes(SUGGEST_TAB_WINDOW))
                        && !completion_inline_blocked(&st)
                        && !st
                            .app_exe
                            .as_deref()
                            .is_some_and(righttype::code::is_code_editor)
                })
            {
                let added = offer.rest.chars().count();
                crate::overlay::dismiss();
                inject::clear_expected_before_caret();
                if inject::apply(0, &offer.rest, None) {
                    trace_note(match offer.kind {
                        CompletionKind::LongWord => "long-word completion taken with Tab",
                        CompletionKind::RememberedLine => "remembered line completed with Tab",
                    });
                    // The word/line is whole and right: nothing left to decide.
                    completion_accepted_state(added);
                    return true;
                }
                // `inject::apply` updated `GHOST_TYPED` (and `LINE_TRACKER`)
                // optimistically before failing; drop them and held offers so
                // counts stay aligned.
                ghost_tail_forget();
                if remembers_lines() {
                    line_tracker_reset();
                }
                STATE.with(|s| s.borrow_mut().offers.clear());
            } else if fresh {
                prev_completion = PendingPrev(Some(offer), crate::overlay::show_seq());
            } else {
                crate::overlay::dismiss();
            }
        }
    }

    // Tab (alone) takes a ghost suggestion on offer; any other key drops it.
    let ghost = GHOST.with(|g| g.borrow_mut().take());
    if let Some(offer) = ghost {
        let fresh = offer.hwnd == GetForegroundWindow().0 as isize
            && offer.focus_generation == crate::focus::generation()
            && offer.created.elapsed() < Duration::from_millis(crate::overlay::OFFER_MS.into());
        if enabled
            && !unsafe { is_passthrough_own() }
            && vk == VK_TAB.0
            && tab_focus_ok
            && fresh
            && !win_down
            && !is_down(VK_SHIFT)
            && !is_down(VK_CONTROL)
            && !is_down(VK_MENU)
        {
            crate::overlay::dismiss();
            if inject::apply(offer.replace, &offer.text, None) {
                trace_note("ghost suggestion taken with Tab");
                ghost_tail_forget();
                // What was typed is a symbol now: no word to decide on.
                word_overwritten();
                return true;
            }
        } else if !is_modifier(vk) {
            crate::overlay::dismiss();
        }
    }

    // Tab (alone) right after a Suggest hint takes it, like Alt+CapsLock. The
    // hint exists only until the next key, so Tab is otherwise untouched.
    // This runs ahead of the context checks below, so it checks for itself
    // that the caret is still where the hint was made: same window, same
    // focused field (a Tab that ended the word may have moved focus, so a
    // hint made at a Tab boundary is never taken by Tab), and not a password
    // field.
    if enabled
        && !unsafe { is_passthrough_own() }
        && vk == VK_TAB.0
        && tab_focus_ok
        && !is_terminal_or_code
        && !win_down
        && !is_down(VK_SHIFT)
        && !is_down(VK_CONTROL)
        && !is_down(VK_MENU)
        && STATE.with(|s| {
            // Only an offer nothing was typed after (the key that ended the
            // word is the one character after it): Tab is Tab again once
            // the typist went on. The Accept hotkey takes it later.
            s.borrow().offers.newest().is_some_and(|x| {
                x.tab_takes(SUGGEST_TAB_WINDOW)
                    && x.boundary_vk != VK_TAB.0
                    && x.hwnd == GetForegroundWindow().0 as isize
                    && x.generation == crate::focus::generation()
            })
        })
    {
        accept_suggestion();
        return true;
    }
    // Tab while a hint is showing for the word still being typed: flip it now.
    if enabled
        && !unsafe { is_passthrough_own() }
        && vk == VK_TAB.0
        && tab_focus_ok
        && !is_terminal_or_code
        && !win_down
        && !is_down(VK_SHIFT)
        && !is_down(VK_CONTROL)
        && !is_down(VK_MENU)
        && STATE.with(|s| {
            let st = s.borrow();
            !st.buf.current().is_empty()
                && st.live_hint.is_some_and(|h| {
                    h.created.elapsed() < SUGGEST_TAB_WINDOW
                        && h.hwnd == GetForegroundWindow().0 as isize
                        && h.focus_generation == crate::focus::generation()
                })
        })
    {
        STATE.with(|s| s.borrow_mut().live_hint = None);
        crate::overlay::dismiss();
        convert_last_word();
        return true;
    }

    // The flip hotkey (Shift+Backspace by default) keeps the recent words.
    let is_flip = action == Some(Action::Flip);
    if !is_flip && action.is_none() && !is_modifier(vk) {
        // Keys that edit or move away from the text before the caret, and any
        // command chord, make the recent words stale. Typing (a character or
        // a boundary) keeps them: it only adds after them.
        let stale = is_down(VK_CONTROL) || is_down(VK_MENU) || moves_or_edits(vk);
        // Held offers (spec 6.2) outlive typing, and Backspace is followed
        // key by key (`offers_track`: one into the word ends the offer).
        // Moving the caret or a command chord ends them.
        let ends_offers =
            is_down(VK_CONTROL) || is_down(VK_MENU) || (moves_or_edits(vk) && vk != VK_BACK.0);
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.recent.end_chain();
            if stale {
                st.recent.clear();
            }
            if ends_offers {
                st.offers.clear();
            }
            st.live_hint = None;
        });
    } else if (action.is_some() && !is_flip) || vk == VK_CAPITAL.0 {
        // Other hotkeys (convert selection, undo, ...) can rewrite text, and
        // CapsLock alone changes what the next keys type.
        // (The held offers stay: the Accept hotkey is one of these. Any
        // other hotkey can rewrite the text, so it ends them.)
        if vk == VK_CAPITAL.0 || action != Some(Action::Accept) {
            completion_clear();
        }
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.recent.clear();
            if action != Some(Action::Accept) {
                st.offers.clear();
                st.live_hint = None;
            }
        });
    }

    // Panic switch (Ctrl+Alt+CapsLock by default) instantly flips master
    // enable, either way. Checked before the enabled gate and the
    // sensitive-context guard below so it always works — including turning
    // back ON, and even from inside a password field or blacklisted app.
    if action == Some(Action::Panic) {
        let now_on = !ENABLED.fetch_xor(true, Ordering::Relaxed);
        if !now_on {
            manual::close_review();
            cancel_layout_sync();
            completion_clear();
            line_tracker_reset();
            GHOST.with(|g| {
                g.borrow_mut().take();
            });
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.live_hint = None;
                st.offers.clear();
            });
        }
        crate::overlay::show(righttype::i18n::tr(if now_on {
            righttype::i18n::T::ToastOn
        } else {
            righttype::i18n::T::ToastOff
        }));
        crate::config::persist_async();
        return true;
    }

    // Master switch: when disabled, pass everything through untouched.
    if !ENABLED.load(Ordering::Relaxed) {
        if ENGINE.with(|engine| engine.borrow().quenching.is_quenching()) {
            cancel_layout_sync();
        }
        e2e_trace("key passed through: disabled".to_string());
        return false;
    }

    // Ctrl+CapsLock: cycle Manual → Auto → Suggest. Swallow so Caps never
    // flips. Handled ahead of the context guards: it never touches text, and
    // Electron apps (Claude, VS Code, Slack, Discord) frequently report a UIA
    // focus we cannot classify, which the guards below must treat as a
    // password field — so the chord used to fall through there and silently
    // toggle CapsLock instead of switching mode.
    if action == Some(Action::Cycle) {
        cycle_mode();
        return true;
    }

    // The keyboard map types only what is clicked on it: it opens everywhere.
    if action == Some(Action::KeyMap) {
        if !repeat {
            crate::keymap::request_toggle();
        }
        return true;
    }

    // The command palette never touches text either: it opens everywhere.
    // Opened after this callback returns, never inside the hook.
    if action == Some(Action::Palette) {
        if !repeat {
            crate::palette::request_open();
        }
        return true;
    }

    // A user-initiated layout switch invalidates buffered caret context. Windows
    // performs the switch itself; we only discard state here.
    //
    // This fires on the *modifier* key-down, before we can tell a layout switch
    // from the Ctrl+Shift prefix of RightType's own Undo hotkey. A run we own
    // must therefore be withdrawn rather than abandoned: dropping it would leave
    // rendered Thai on screen with nothing tracking it, and abandoning it while
    // clearing the buffer would make the next reconcile delete text it no longer
    // has a run for. Withdrawing is right under either reading of the chord.
    if is_layout_switch_trigger(vk) {
        withdraw_owned_run();
        cancel_layout_sync();
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.buf.clear();
            st.mark = TokenMark::Plain;
            st.recent.clear();
            st.reversal_buffer.clear();
        });
    }

    // The focus worker's answer about this key's field first: a short wait,
    // so the first word typed after a click is still corrected. If the
    // answer is still not in, pass keys through and discard the whole token,
    // so a later answer cannot make us rewrite just its suffix.
    crate::focus::settle(Duration::from_millis(60));
    thread_local! {
        static FOCUS_PASSTHROUGH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let boundary = vk == VK_SPACE.0 || vk == VK_TAB.0 || vk == VK_RETURN.0;
    if !crate::focus::has_current_answer() {
        cancel_layout_sync();
        caret_may_have_moved();
        FOCUS_PASSTHROUGH.with(|pending| pending.set(!boundary));
        return false;
    }
    let (queued, layout) = sync_context();
    is_terminal_or_code = ENGINE.with(|e| {
        (e.borrow().domain.current_domain()
            & (righttype::domain::DOMAIN_TERMINAL | righttype::domain::DOMAIN_PROGRAMMING))
            != 0
    });
    if FOCUS_PASSTHROUGH.with(|pending| pending.replace(false)) {
        STATE.with(|state| state.borrow_mut().buf.discard_token());
    }
    note_keyboard(layout);

    // CapsLock as the language key (a tap switches, a hold is CapsLock, a key
    // pressed meanwhile comes out in the new language). Ahead of the
    // password-field guard on purpose: tapping it to change language before
    // typing a password must not give capitals. Blocked and full-screen
    // apps, apps RightType is off in, and the hotkeys above keep plain
    // CapsLock.
    if vk == VK_CAPITAL.0 && action.is_none() {
        if caps_machine_here() {
            if !caps_repeat {
                // A context change noticed on this very key (`sync_context`)
                // reset the machine and the held flag: the key is down.
                CAPS_HELD.with(|h| h.set(true));
                CAPS.with(|c| c.borrow_mut().set_hold_ms(caps_hold_ms()));
                CAPS_WINDOW.with(|w| w.set(GetForegroundWindow().0 as isize));
                caps_timer_start(caps_hold_ms());
                // Whatever the press turns out to be, the next keys type
                // differently: the word in progress is over.
                STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    st.buf.clear();
                    st.owned = None;
                    st.mark = TokenMark::Plain;
                    st.reversal_buffer.clear();
                });
            }
            let action = CAPS.with(|c| c.borrow_mut().caps_down(Instant::now(), caps_repeat));
            caps_act(action, None);
            return true;
        }
        // Plain CapsLock here: no press of the machine's may be left over to
        // swallow this key's release.
        caps_reset();
    }

    // Never run where secrets are typed: blacklisted apps, or password fields
    // (native ES_PASSWORD, or UIA-detected ones in browsers/Electron/UWP).
    let sensitive = STATE.with(|s| s.borrow().sensitive_app);
    let fullscreen = safety::is_full_screen();
    let native_pw = safety::is_password_field();
    let uia_pw = crate::focus::is_password_field();
    if sensitive || fullscreen || native_pw || uia_pw {
        cancel_layout_sync();
        if !repeat
            && !sensitive
            && !fullscreen
            && matches!(
                action,
                Some(Action::Flip | Action::Selection | Action::Undo | Action::Accept)
            )
            && (safety::is_confirmed_password_field() || crate::focus::is_confirmed_password_field())
        {
            crate::overlay::guarded_notice_at_caret(righttype::i18n::tr(
                righttype::i18n::T::NoticePasswordOffHere,
            ));
        }
        e2e_trace(format!(
            "key passed through: sensitive_app={sensitive} native_password={native_pw} uia_protected={uia_pw}"
        ));
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.offers.clear();
            st.bracket_tracker.reset();
            st.reversal_buffer.clear();
        });
        ghost_forget();
        if remembers_lines() {
            line_tracker_reset();
        }
        return false;
    }
    // Switched off in this app (its per-app mode): touch nothing, like a
    // blocked app, but the hotkeys above (on/off, mode cycle) still work.
    let Some(mode_now) = mode_here() else {
        e2e_trace("key passed through: off in this app".to_string());
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.buf.clear();
            st.offers.clear();
            st.live_hint = None;
            st.recent.clear();
            st.bracket_tracker.reset();
            st.reversal_buffer.clear();
        });
        ghost_forget();
        if remembers_lines() {
            line_tracker_reset();
        }
        return false;
    };
    if mode_now == Mode::Auto && !queued.is_empty() {
        let queued_text = zeroize::Zeroizing::new(queued.iter().collect::<String>());
        inject::inject_reversal(0, &queued_text);
    }
    // Poll the actual HKL before intercepting another key. Otherwise the
    // quenching fast path can swallow the very key that would confirm a switch.
    if !repeat
        && action.is_none()
        && mode_now == Mode::Auto
        && !is_down(VK_CONTROL)
        && !is_down(VK_MENU)
        && ENGINE.with(|engine| engine.borrow().quenching.is_quenching())
    {
        let hwnd = GetForegroundWindow();
        let actual = GetKeyboardLayout(GetWindowThreadProcessId(hwnd, None));
        if let Some(ch) = translate_in_layout(vk, kb.scanCode as u16, actual) {
            ENGINE.with(|engine| engine.borrow_mut().quenching.push_in_flight(ch));
            return true;
        }
    }

    // The grave key types its character (`, ~, or _ % on the Thai keyboard)
    // instead of switching the language, when the typist asked for that:
    // Windows' Thai setup makes it the language key, and code and Markdown
    // need it.
    if vk == 0xC0 && grave_types() && action.is_none() && !is_down(VK_CONTROL) && !is_down(VK_MENU)
    {
        let us = if is_down(VK_SHIFT) { "~" } else { "`" };
        let thai = policy::supported_layout_id(layout_id(effective_layout()))
            == Some(policy::InputLayout::ThaiKedmanee);
        let ch = if thai {
            righttype::layout::en_to_th(us)
        } else {
            us.to_string()
        };
        STATE.with(|s| s.borrow_mut().buf.clear());
        if inject::apply(0, &ch, None) {
            return true;
        }
    }

    // Keys that change how the next keys type, without a sign of it: the
    // numeric keypad with NumLock off (it moves the caret instead of typing
    // digits), and Insert (overtype in the apps that have it). Only in a text
    // field, and only plain presses.
    if action.is_none()
        && !is_down(VK_CONTROL)
        && !is_down(VK_MENU)
        && !repeat
        && crate::focus::is_text_field()
    {
        let extended = kb.flags.0 & 0x01 != 0;
        if let Some(digit) = keypad_digit(vk, extended) {
            if !is_down(VK_SHIFT) && GetKeyState(0x90) & 1 == 0 {
                match numlock_mode() {
                    KeyGuard::Fix => {
                        // NumLock on, and the digit the typist meant.
                        inject::toggle_numlock();
                        let mut s = [0u8; 4];
                        if inject::apply(0, digit.encode_utf8(&mut s), None) {
                            trace_note("keypad with NumLock off: turned it on");
                            crate::overlay::notice_at_caret("NUM");
                            return true;
                        }
                    }
                    KeyGuard::Warn => {
                        warn_once(&NUM_WARNED, "NUM", righttype::i18n::T::ToastNumLockOff)
                    }
                    KeyGuard::Off => {}
                }
            }
        } else if vk == VK_INSERT.0 && extended && !is_down(VK_SHIFT) {
            match insert_mode() {
                KeyGuard::Fix => {
                    trace_note("Insert held back in a text field");
                    crate::overlay::show(righttype::i18n::tr(
                        righttype::i18n::T::ToastInsertBlocked,
                    ));
                    return true;
                }
                KeyGuard::Warn => {
                    trace_note("Insert pressed in a text field: said so");
                    crate::overlay::show(righttype::i18n::tr(
                        righttype::i18n::T::ToastInsertPressed,
                    ))
                }
                KeyGuard::Off => {}
            }
        }
    }

    // Zero-Latency Instant Buffer Reversal: Ctrl+Alt+Backspace [RPI: 92.0]
    if vk == VK_BACK.0
        && is_down(VK_CONTROL)
        && is_down(VK_MENU)
        && !is_down(VK_SHIFT)
    {
        if !repeat {
            execute_instant_buffer_reversal();
        }
        return true;
    }

    // Ctrl+Backspace after Thai: one Thai word, not the whole run (Thai has
    // no spaces between words, so Windows takes everything back to the last
    // space). Only when the text before the caret says so; otherwise the key
    // is Windows' own.
    if vk == VK_BACK.0
        && action.is_none()
        && is_down(VK_CONTROL)
        && !is_down(VK_SHIFT)
        && !is_down(VK_MENU)
        && deletes_thai_words()
        && STATE.with(|s| s.borrow().owned.is_none())
        // Browsers, Electron apps and Office already delete one Thai word.
        && !current_app().is_some_and(|e| righttype::compat::breaks_thai_words(&e))
    {
        let before = crate::focus::text_before_caret_within(80, Duration::from_millis(60));
        let n = before
            .as_ref()
            .and_then(|t| righttype::segment::last_word_to_delete(t, righttype::dict::thai()));
        drop(before);
        e2e_trace(format!("ctrl+backspace: thai word of {n:?} characters"));
        if let Some(n) = n {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.buf.clear();
                st.mark = TokenMark::Plain;
                st.recent.clear();
                st.undo = None;
            });
            // The Backspaces go without Ctrl (`apply` lets go of it, or the
            // app would take a word for each); the typist still holds it.
            if inject::apply(n, "", None) {
                if remembers_lines() {
                    line_tracker_reset();
                }
                inject::hold_again(VK_CONTROL.0);
                return true;
            }
        }
    }

    // Enter in a chat app, on a message typed on the wrong keyboard: held
    // once, so it is not sent unreadable (Enter again sends it).
    if vk == VK_RETURN.0 && action.is_none() && !repeat {
        if !is_down(VK_SHIFT)
            && !is_down(VK_CONTROL)
            && !is_down(VK_MENU)
            && STATE.with(|s| s.borrow().owned.is_none())
            && hold_enter(mode_now)
        {
            return true;
        }
    } else if !is_modifier(vk) {
        // Any other key: the next Enter is looked at afresh.
        ENTER_HELD.with(|h| h.set(None));
    }

    // The text hotkeys (CapsLock chords by default).
    {
        if action == Some(Action::Undo) {
            // Undo the last correction (one-shot). Swallow.
            e2e_trace("undo-hotkey received".to_string());
            // A run we still own is the most recent correction there is, and it
            // has no Undo record yet (that is written when the run anchors), so
            // withdrawing our rendering *is* the undo.
            if withdraw_owned_run() {
                note_rejection();
                STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    // Keep the token but mark it decided: without this the very
                    // next keystroke re-evaluates the same text and can
                    // immediately re-apply the reading the typist just rejected.
                    st.mark = TokenMark::Decided { learn: true };
                    st.undo = None;
                });
                crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastUndo));
            } else if !manual::request_undo_selection(
                GetForegroundWindow().0 as isize,
                crate::focus::generation(),
            ) {
                undo_last_correction();
            }
            return true;
        }
        if action == Some(Action::Accept) {
            accept_suggestion();
            return true;
        }
        if action == Some(Action::Selection) {
            // Convert the current selection. Swallow.
            e2e_trace("convert-selection-hotkey received".to_string());
            manual::request_convert_selection(
                GetForegroundWindow().0 as isize,
                crate::focus::generation(),
            );
            return true;
        }
        // CapsLock alone (or a chord that is not a hotkey), where it is not
        // the language key (above), is a normal toggle. A word is kept as if
        // CapsLock were off and shown with its state, so one typed across a
        // toggle is left alone.
        if vk == VK_CAPITAL.0 {
            // Turning it on: say so where the eyes are, before a sentence
            // comes out in capitals (the state flips after this key).
            if !caps_on() {
                crate::overlay::notice_at_caret("CAPS");
            }
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.buf.clear();
                st.owned = None;
                st.mark = TokenMark::Plain;
                st.reversal_buffer.clear();
            });
            return false;
        }
    }

    // Shift+Backspace: flip the current word in place. Always swallowed — even
    // when there's nothing to convert — so the key's auto-repeat can't fall
    // through to a destructive Backspace and delete the result we just injected.
    if is_flip {
        // The word is flipped: an offer for it would type over the wrong text.
        STATE.with(|s| s.borrow_mut().offers.clear());
        e2e_trace(format!(
            "flip: repeat={repeat} buf={} recent={}",
            STATE.with(|s| s.borrow().buf.current().chars().count()),
            STATE.with(|s| s.borrow().recent.len()),
        ));
        if !repeat {
            diag::note(
                "Shift+Backspace",
                &[
                    (
                        "word_in_progress",
                        STATE
                            .with(|s| s.borrow().buf.current().chars().count())
                            .into(),
                    ),
                    (
                        "recent_words",
                        STATE.with(|s| s.borrow().recent.len()).into(),
                    ),
                ],
            );
        }
        // Holding the keys flips the rest of the run in one go, once (after
        // FLIP_HOLD, timed from the press: the repeat delay is the typist's
        // own setting); the other repeats do nothing, or auto-repeat would
        // run back and forth through the words.
        if repeat {
            flip_held_repeat();
            return true;
        }
        FLIP_DOWN.with(|f| f.set(Some((Instant::now(), false))));
        // While we own the run the screen does not match the buffer, so the
        // manual path's backspace count would be wrong. Withdraw our rendering
        // first; the typist asked for the raw keystrokes back.
        if withdraw_owned_run() {
            note_rejection();
            // The typist rejected our reading mid-word. Leave the rest of this
            // token alone, and learn it once it is complete.
            STATE.with(|s| s.borrow_mut().mark = TokenMark::Decided { learn: true });
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastUndo));
            return true;
        }
        convert_last_word();
        return true;
    }

    let Some(key) = classify(vk, kb.scanCode as u16, layout) else {
        e2e_trace(format!("key vk={vk:#x} not classified"));
        // Something we cannot follow (a dead key, a function key): the text
        // before the caret may not be what we recorded. A modifier pressed on
        // its own types nothing — and Shift is how Shift+Backspace starts, so
        // clearing here made it forget the word it was pressed to flip.
        if !is_modifier(vk) {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.recent.clear();
                st.offers.clear();
                st.bracket_tracker.reset();
            });
            ghost_forget();
            if remembers_lines() {
                line_tracker_reset();
            }
        }
        return false;
    };
    ghost_track(key, vk);
    if remembers_lines() && !is_replay_key {
        line_track(key, vk, mode_now, is_terminal_or_code);
    }
    offers_track(key);

    // Backspace right after a spelling fix takes the fix back.
    if key == Key::Backspace
        && SPELLING_AT
            .with(|t| t.take())
            .is_some_and(|at| at.elapsed() < SPELLING_GRACE)
        && STATE.with(|s| {
            s.borrow()
                .undo
                .as_ref()
                .is_some_and(|u| matches!(u.kind, UndoKind::Spelling))
        })
    {
        diag::note("Backspace right after a spelling fix: fix taken back", &[]);
        undo_last_correction();
        return true;
    }
    if matches!(key, Key::Char(_) | Key::Boundary) {
        SPELLING_AT.with(|t| t.set(None));
    }

    // Any text reaching the app moves the caret past a correction's Undo
    // window: the record counts characters from the end, so replaying it now
    // would delete what was just typed instead of what we changed.
    if matches!(key, Key::Char(_) | Key::Backspace | Key::Boundary) {
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            let keep_live_en = key == Key::Boundary
                && st.mark == TokenMark::LiveEnglish
                && st
                    .undo
                    .as_ref()
                    .is_some_and(|u| u.kind == UndoKind::AutoMidToken);
            if !keep_live_en {
                st.undo = None;
            }
        });
    }
    // A caret move by key, with a live reading still shown: judged now, while
    // the typed keys are still known (the buffer is reset just below).
    if key == Key::Reset {
        keyboard_caret_move();
    }
    if let Some(cause) = watch_rewrite(key) {
        crate::stats::ledger_change(cause, Outcome::Kept, Outcome::BackspacedOver);
    }

    // Smart Auto-Bracket & Paired Delimiters (Opt-In, suppressed in code editors and programming domain).
    let auto_bracket_active = auto_bracket() && {
        let domain = ENGINE.with(|e| e.borrow().domain.current_domain());
        STATE.with(|s| {
            let st = s.borrow();
            let exe = st.app_exe.as_deref().unwrap_or("");
            !righttype::code::should_suppress_auto_bracket(domain, exe)
        })
    };

    let reversal_layout = policy::flip_layout_id(layout_id(layout))
        .map(righttype::reversal::Layout::from)
        .unwrap_or(righttype::reversal::Layout::English);

    if auto_bracket_active && !repeat && !is_down(VK_CONTROL) && !is_down(VK_MENU) {
        // 1. Cross-layout physical key overtype (e.g. Thai Kedmanee Shift+VK_0 for closing paren)
        let physical_overtype_close = STATE.with(|s| {
            s.borrow_mut().bracket_tracker.on_physical_overtype(vk, shift)
        });
        if let Some(close_ch) = physical_overtype_close {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.buf.clear();
                st.mark = TokenMark::Plain;
                st.reversal_buffer.push(close_ch, reversal_layout);
                st.lexical_tracker.observe_char(close_ch);
            });
            inject::inject_skip_over();
            return true;
        }

        // 2. Symmetric Backspace delete between empty pair (|)
        if key == Key::Backspace {
            let empty_pair = STATE.with(|s| s.borrow_mut().bracket_tracker.on_backspace());
            if empty_pair {
                STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    st.buf.clear();
                    st.mark = TokenMark::Plain;
                    st.reversal_buffer.pop();
                });
                inject::inject_symmetric_backspace();
                return true;
            }
        }

        // 3. Opening pair injection or smart overtype
        if let Key::Char(c) = key {
            let action = STATE.with(|s| s.borrow_mut().bracket_tracker.on_char(c));
            match action {
                righttype::bracket::BracketAction::InjectPair { close } => {
                    STATE.with(|s| {
                        let mut st = s.borrow_mut();
                        st.buf.clear();
                        st.mark = TokenMark::Plain;
                        st.lexical_tracker.observe_char(c);
                        st.reversal_buffer.push(c, reversal_layout);
                    });
                    inject::inject_closing_pair(close);
                    return false; // Physical opening key passes through to app
                }
                righttype::bracket::BracketAction::SkipOver => {
                    let close_ch = c;
                    STATE.with(|s| {
                        let mut st = s.borrow_mut();
                        st.buf.clear();
                        st.mark = TokenMark::Plain;
                        st.reversal_buffer.push(close_ch, reversal_layout);
                        st.lexical_tracker.observe_char(close_ch);
                    });
                    inject::inject_skip_over();
                    return true; // Swallow key
                }
                righttype::bracket::BracketAction::None => {}
            }
        }
    } else if !auto_bracket_active && matches!(key, Key::Char(_) | Key::Backspace | Key::Boundary) {
        STATE.with(|s| s.borrow_mut().bracket_tracker.reset());
    }

    // Drive the buffer; only a boundary can return a completed word.
    let completed = STATE.with(|s| {
        let mut st = s.borrow_mut();
        let poisoned = st.buf.is_poisoned();
        let completed = st.buf.observe(key);
        match key {
            Key::Char(c) => {
                st.lexical_tracker.observe_char(c);
                st.reversal_buffer.push(c, reversal_layout);
            }
            Key::Backspace => {
                st.lexical_tracker.observe_backspace();
                st.reversal_buffer.pop();
            }
            Key::Boundary => {
                if vk == VK_RETURN.0 {
                    st.lexical_tracker.observe_char('\n');
                    st.reversal_buffer.clear();
                } else if vk == VK_SPACE.0 {
                    st.reversal_buffer.push(' ', reversal_layout);
                } else if vk == VK_TAB.0 {
                    st.reversal_buffer.push('\t', reversal_layout);
                }
            }
            Key::Reset => {
                st.lexical_tracker.reset();
                st.bracket_tracker.reset();
                st.reversal_buffer.clear();
            }
        }
        if completed.is_none() && key == Key::Boundary {
            if vk == VK_SPACE.0 && !poisoned {
                st.recent.extra_space();
            } else {
                st.recent.clear();
            }
        }
        let mut entropy_quarantined = false;
        if let Key::Char(_) = key {
            let current = st.buf.current();
            if !current.is_empty() && righttype::safety::is_high_entropy_secret(current) {
                st.buf.discard_token();
                st.reversal_buffer.clear();
                st.recent.clear();
                st.undo = None;
                st.offers.clear();
                st.live_hint = None;
                if remembers_lines() {
                    line_tracker_poison();
                }
                entropy_quarantined = true;
            }
        }
        (completed, entropy_quarantined)
    });
    let (completed, entropy_quarantined) = completed;
    if entropy_quarantined {
        ghost_forget();
        crate::overlay::dismiss();
    }
    let Some(mut word) = completed else {
        let input_layout = policy::supported_layout_id(layout_id(layout));
        if matches!(key, Key::Char(_))
            && mode_now == Mode::Auto
            && input_layout == Some(policy::InputLayout::ThaiKedmanee)
            && !caps_on()
            && correct_live_english()
        {
            take_down_preview();
            if ghost_here(key, mode_now) {
                offer_ghost();
            }
            return true;
        }
        // D-008 revisable rendering: reconcile the screen with the run's current
        // best reading. Only Char and Backspace change the run, and only a
        // token nobody has decided yet is RightType's to reinterpret.
        // A Backspace re-renders only a run we already own. Before we own
        // one, the screen still holds the character being deleted, so the
        // "run minus the new key" model below would be off by two and leave
        // raw keys mixed into the Thai (`mujouj1⌫` → `muที่นี่`); letting the
        // Backspace through keeps the screen and the buffer in step, and the
        // next key (or the boundary) reads the word again.
        let may_reconcile = match key {
            Key::Char(_) => true,
            Key::Backspace => STATE.with(|s| s.borrow().owned.is_some()),
            _ => false,
        };
        if matches!(key, Key::Char(_))
            && mode_now == Mode::Suggest
            && STATE.with(|s| s.borrow().mark == TokenMark::Plain)
            && policy::supported_layout_id(layout_id(effective_layout()))
                == Some(policy::InputLayout::UsQwerty)
        {
            show_live_hint();
        }
        // In Word the text is tagged with the keyboard language when it
        // arrives, so words are corrected at their boundary only (after the
        // keyboard has been switched), never rewritten key by key.
        if may_reconcile
            && mode_now == Mode::Auto
            && live_typing_here()
            && !tags_language_here()
            && STATE.with(|s| s.borrow().mark == TokenMark::Plain)
            && policy::supported_layout_id(layout_id(effective_layout()))
                == Some(policy::InputLayout::UsQwerty)
        {
            if reconcile_run() {
                take_down_preview();
                // The text kept for ghost suggestions followed what was
                // written (`ghost_applied`): the key that finished a word
                // put into Thai can finish math said in words too.
                if ghost_here(key, mode_now) {
                    offer_ghost();
                }
                return true;
            }
            show_preview();
        }
        if ghost_here(key, mode_now) {
            offer_ghost();
        }
        // Remembered line (outranks long word) or a long word on its way
        // (Thai or English): offer the rest as a pill for Tab.
        if matches!(key, Key::Char(_))
            && mode_now != Mode::Code
            && !ctrl_down
            && !alt_down
            && !win_down
            && !any_completion_blocked(is_replay_key)
        {
            if remembers_lines() && offer_phrase(is_terminal_or_code, input_layout) {
                prev_completion.0 = None;
            } else if !completion_blocked(is_replay_key) {
                offer_completion(
                    key,
                    prev_completion.0.take(),
                    prev_completion.1,
                    input_layout,
                    false,
                );
            }
        }
        // Navigation and focus events move the caret away from the run, so the
        // text we rendered is no longer ours to edit. Let go without touching it.
        if key == Key::Reset {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.owned = None;
                st.mark = TokenMark::Plain;
            });
        } else {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                // Too long to describe any more, or erased back to nothing:
                // either way nothing about the token is ours any more.
                if st.buf.is_poisoned() || st.buf.current().is_empty() {
                    st.mark = TokenMark::Plain;
                }
            });
        }
        if key == Key::Boundary && remembers_lines() && !is_replay_key {
            if vk == VK_RETURN.0 {
                line_finish_and_observe(mode_now, is_terminal_or_code);
            } else if vk == VK_SPACE.0
                && mode_now != Mode::Code
                && !ctrl_down
                && !alt_down
                && !win_down
                && offer_phrase(is_terminal_or_code, input_layout)
            {
                prev_completion.0 = None;
            }
        }
        // Everything else passes through; the buffer already tracked it.
        return false;
    };
    if righttype::safety::is_high_entropy_secret(&word) {
        word.zeroize();
        forget_recent_text();
        return false;
    }
    let mark = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().mark, TokenMark::Plain));
    if mode_now == Mode::Auto
        && !matches!(mark, TokenMark::Decided { .. })
        && !caps_on()
        && apply_contextual_boundary(&word, vk)
    {
        if remembers_lines() && !is_replay_key {
            if vk == VK_RETURN.0 {
                line_finish_and_observe(mode_now, is_terminal_or_code);
            } else if vk == VK_SPACE.0
                && !ctrl_down
                && !alt_down
                && !win_down
                && offer_phrase(is_terminal_or_code, policy::supported_layout_id(layout_id(layout)))
            {
                prev_completion.0 = None;
            }
        }
        word.zeroize();
        return false;
    }
    if mark == TokenMark::LiveEnglish {
        promote_live_english_undo_on_boundary(vk);
        let seed_run = STATE.with(|s| s.borrow_mut().seed.observe_candidate(&word, None));
        remember_as_shown(&word, vk, true);
        if remembers_lines() {
            if seed_run {
                line_tracker_poison();
            } else if !is_replay_key {
                if vk == VK_RETURN.0 {
                    line_finish_and_observe(mode_now, is_terminal_or_code);
                } else if vk == VK_SPACE.0
                    && mode_now != Mode::Code
                    && !ctrl_down
                    && !alt_down
                    && !win_down
                    && offer_phrase(is_terminal_or_code, policy::supported_layout_id(layout_id(layout)))
                {
                    prev_completion.0 = None;
                }
            }
        }
        word.zeroize();
        return false;
    }

    // A boundary ends a run we own. If its reading cannot end as Thai and
    // the keys were all letters, they go back to what was typed and the word
    // is judged like any other below (see `policy::run_goes_back`).
    let back = STATE.with(|s| {
        s.borrow().owned.as_ref().is_some_and(|o| {
            policy::run_goes_back(&word, &o.rendered, dict::english(), dict::thai())
        })
    });
    if back {
        e2e_trace(format!("boundary: {word:?} cannot end as Thai, withdrawn"));
        ledger_rewrite(
            Path::LiveWithdrawn,
            Direction::EnglishToThai,
            ending_of(Some(vk)),
            word.chars().count(),
        );
        diag::note(
            "word end: live Thai put back to the keys",
            &[("keys", Shape::of(&word).into())],
        );
        withdraw_owned_run_to(&word);
    }
    // A live reading kept to the word's end can still end in the letter a
    // closing `:` or `?` gives on the Thai layout: put the mark there.
    if !back {
        close_live_run_with_mark(&word);
    }
    // Otherwise its reading has already been applied to the screen, so the
    // boundary path must not correct it a second time — its backspace count
    // assumes the screen still holds the raw keystrokes.
    if let Some(mut rendered) = anchor_owned_run(&word, vk) {
        e2e_trace("boundary: owned run anchored".to_string());
        diag::note(
            "word end: live Thai kept",
            &[("shown", Shape::of(&rendered).into())],
        );
        if mode_now == Mode::Auto
            && vk == VK_SPACE.0
            && !matches!(mark, TokenMark::Decided { .. })
            && has_thai(&rendered)
            && apply_lookback_boundary(&word, &rendered, &rendered, vk)
        {
            if remembers_lines()
                && !is_replay_key
                && !ctrl_down
                && !alt_down
                && !win_down
                && offer_phrase(is_terminal_or_code, policy::supported_layout_id(layout_id(layout)))
            {
                prev_completion.0 = None;
            }
            rendered.zeroize();
            word.zeroize();
            return false;
        }
        remember_completed(&rendered, vk, true);
        if remembers_lines() && !is_replay_key {
            if vk == VK_RETURN.0 {
                line_finish_and_observe(mode_now, is_terminal_or_code);
            } else if vk == VK_SPACE.0
                && mode_now != Mode::Code
                && !ctrl_down
                && !alt_down
                && !win_down
                && offer_phrase(is_terminal_or_code, policy::supported_layout_id(layout_id(layout)))
            {
                prev_completion.0 = None;
            }
        }
        rendered.zeroize();
        word.zeroize();
        return false;
    }

    // The typist settled this token by hand; honour that, and learn the word
    // when what they rejected was RightType's own conversion.
    if let TokenMark::Decided { learn } = mark {
        // Still part of the typed stream: the seed-phrase guard must see it.
        let seed_run = STATE.with(|s| s.borrow_mut().seed.observe_candidate(&word, None));
        if learn && !seed_run && !righttype::safety::is_high_entropy_secret(&word) {
            crate::learn::learn_now(&word);
        }
        remember_as_shown(&word, vk, false);
        STATE.with(|s| s.borrow_mut().recent.protect_latest_from_context());
        if remembers_lines() {
            if seed_run {
                line_tracker_poison();
            } else if !is_replay_key {
                if vk == VK_RETURN.0 {
                    line_finish_and_observe(mode_now, is_terminal_or_code);
                } else if vk == VK_SPACE.0
                    && mode_now != Mode::Code
                    && !ctrl_down
                    && !alt_down
                    && !win_down
                    && offer_phrase(is_terminal_or_code, policy::supported_layout_id(layout_id(layout)))
                {
                    prev_completion.0 = None;
                }
            }
        }
        word.zeroize();
        return false;
    }

    let active_layout = policy::supported_layout_id(layout_id(effective_layout())).filter(|l| {
        *l != policy::InputLayout::UsQwerty
            || !THAI_UNREADABLE.load(std::sync::atomic::Ordering::Relaxed)
    });

    // A barcode scanner types like a US keyboard, as fast as a machine:
    // with the Thai keyboard on, `8851234567890` came out as Thai. A burst
    // no finger could type, ended by Enter or Tab, goes back to the
    // scanner's characters, in every mode.
    if mark != TokenMark::DeferredEnglish
        && fixes_scanners()
        && active_layout == Some(policy::InputLayout::ThaiKedmanee)
        && (vk == VK_RETURN.0 || vk == VK_TAB.0)
        && came_in_a_burst(word.chars().count())
    {
        let mut scanned = righttype::layout::th_to_en(&word);
        // Timing alone can also describe fast typing. If Auto has a complete
        // mixed-language reading, let the ordinary boundary policy handle it.
        if scanned != *word
            && scanned.chars().all(|c| c.is_ascii_graphic())
            && (mode_now != Mode::Auto
                || policy::joined_technical_reading(
                    &word,
                    policy::InputLayout::ThaiKedmanee,
                    dict::english(),
                    dict::thai(),
                )
                .is_none())
        {
            e2e_trace(format!("scanner burst put back ({} keys)", scanned.len()));
            diag::note(
                "scanner burst put back",
                &[("length", scanned.len().into())],
            );
            inject::expect_before_caret(&word);
            let done = inject::apply(word.chars().count(), &scanned, Some(vk));
            scanned.zeroize();
            STATE.with(|s| s.borrow_mut().recent.clear());
            if remembers_lines() {
                line_tracker_reset();
            }
            word.zeroize();
            return done;
        }
        scanned.zeroize();
    }

    // A snippet's trigger: its text instead, in every mode.
    let snippet = active_layout.and_then(|layout| {
        SNIPPETS
            .read()
            .ok()
            .and_then(|l| righttype::snippets::find(&l, &word, layout).cloned())
    });
    if let Some(mut snippet) = snippet {
        diag::note(
            "snippet expanded",
            &[("text", Shape::of(&snippet.text).into())],
        );
        let done = expand_snippet(&word, vk, &snippet.text);
        snippet.text.zeroize();
        STATE.with(|s| s.borrow_mut().recent.clear());
        word.zeroize();
        // Expanded: the boundary was typed after the text, swallow the key.
        return done;
    }

    let converted = mark == TokenMark::Converted;
    let mut detection = if converted {
        // D-009: the whole token, including the part converted before the
        // anchor, gets its first complete look now.
        policy::revise_converted(&word, dict::english(), dict::thai())
    } else {
        active_layout
            .and_then(|layout| policy::detect_token(&word, layout, dict::english(), dict::thai()))
    };
    // Only `policy` decides what a word becomes. (The 2.7.0 draft let a second
    // engine convert words the policy had left alone, past its guards:
    // `re-login` came out as Thai.)
    e2e_trace(format!(
        "word={word:?} layout={active_layout:?} converted={converted} det={:?} mode={:?}",
        detection.as_ref().map(|d| d.corrected.clone()),
        mode_now
    ));
    diag::note(
        "word end",
        &[
            ("typed", Shape::of(&word).into()),
            (
                "layout",
                match active_layout {
                    Some(policy::InputLayout::UsQwerty) => "English",
                    Some(policy::InputLayout::ThaiKedmanee) => "Thai",
                    None => "other",
                }
                .into(),
            ),
            ("switched_mid_word", converted.into()),
            ("wrong_layout", detection.is_some().into()),
        ],
    );

    // Track the meaningful English stream, including a wrong-layout candidate.
    // This cannot retroactively protect the first words of a phrase (ordinary
    // English overlaps BIP39), but once the run reaches the threshold it blocks
    // Auto, Suggest and learning for the current and following seed words.
    let seed_run = STATE.with(|s| {
        s.borrow_mut()
            .seed
            .observe_candidate(&word, detection.as_ref().map(|d| d.corrected.as_str()))
    });
    if seed_run {
        detection = None;
        forget_recent_text();
    }
    // English put in place of the word is shown as CapsLock shows it.
    if let Some(d) = detection.as_mut() {
        d.corrected = policy::shown_with_caps(&d.corrected, caps_on());
    }

    // Learning sees only ordinary US-QWERTY input for which the production
    // policy found no wrong-layout candidate. This keeps converted candidates
    // and unsupported layouts out of the persistence path.
    // (Not a short word the reading after a number is about to put into Thai:
    // sighted three times it would be learned as English and stop being read.)
    if !seed_run
        && policy::allows_learning(active_layout, detection.is_some())
        && !righttype::safety::is_high_entropy_secret(&word)
        && !(vk == VK_SPACE.0 && mode_now == Mode::Auto && reads_after_number(&word))
    {
        crate::learn::observe(&word);
    }

    // Code mode (code editors): names stay, Thai only in comments and
    // strings, and Thai keys typed for code come back as the English typed.
    let mut code_hint = false;
    if mode_now == Mode::Code && !seed_run {
        if let Some(layout) = active_layout {
            let line_matters = match layout {
                policy::InputLayout::UsQwerty => {
                    detection.is_some() && !righttype::code::looks_like_identifier(&word)
                }
                policy::InputLayout::ThaiKedmanee => {
                    detection.is_none()
                        && righttype::code::thai_keys_look_like_code(&word, dict::thai())
                }
            };
            let prose = if line_matters {
                let in_prose = STATE.with(|s| s.borrow().lexical_tracker.is_prose());
                Some(in_prose)
            } else {
                None
            };
            let verdict = righttype::code::verdict(
                &word,
                layout,
                detection.as_ref().map(|d| d.corrected.as_str()),
                prose,
                dict::thai(),
            );
            diag::note(
                "code mode",
                &[
                    (
                        "line",
                        match prose {
                            Some(true) => "comment or string",
                            Some(false) => "code",
                            None => "unknown",
                        }
                        .into(),
                    ),
                    (
                        "verdict",
                        match &verdict {
                            righttype::code::Verdict::Fix(_) => "fix",
                            righttype::code::Verdict::Hint(_) => "hint",
                            righttype::code::Verdict::Leave => "leave",
                        }
                        .into(),
                    ),
                ],
            );
            let corrected = match verdict {
                righttype::code::Verdict::Fix(c) => Some(c),
                righttype::code::Verdict::Hint(c) => {
                    code_hint = true;
                    Some(c)
                }
                righttype::code::Verdict::Leave => None,
            };
            detection = corrected.map(|corrected| righttype::detect::Detection {
                corrected,
                confidence: righttype::detect::Confidence::High,
                evidence: righttype::detect::Evidence::ExactDictionary,
            });
        }
    }

    // A name typed on the Thai keyboard outside a code editor
    // (`user_profile_id` came out as `ีหำพ๘ยพนดรสำ๘รก`): put back as English
    // when every part is a word (Auto), offered when a part is unknown or in
    // Suggest. Only at a Space (never Enter or Tab: a message may send before
    // anyone sees the change).
    let mut name_offer = false;
    let mut name_fix = false;
    // The cheap shape test first: nearly every Thai word ends here, before
    // any of the checks below is asked.
    if detection.is_none()
        && vk == VK_SPACE.0
        && active_layout == Some(policy::InputLayout::ThaiKedmanee)
        && matches!(mode_now, Mode::Auto | Mode::Suggest)
        && policy::name_may_apply(&word)
        && !seed_run
        && !converted
        && mark == TokenMark::Plain
        && !caps_on()
        && !NAME_KEPT.with(|k| k.borrow().contains(&word))
        && !crate::focus::completes_inline()
        && !current_app().is_some_and(|e| righttype::code::is_code_editor(&e))
        && ENGINE.with(|engine| {
            engine.borrow().domain.current_domain() & righttype::domain::DOMAIN_TERMINAL == 0
        })
    {
        let verdict = policy::name_reading(&word, dict::english(), dict::thai());
        let (english, label) = match verdict {
            policy::NameVerdict::Fix(english) => {
                name_offer = mode_now == Mode::Suggest;
                name_fix = !name_offer;
                (Some(english), "fix")
            }
            policy::NameVerdict::Offer(english) => {
                name_offer = true;
                (Some(english), "offer")
            }
            policy::NameVerdict::No => (None, "no"),
        };
        if english.is_some() {
            diag::note("name read", &[("verdict", label.into())]);
        }
        detection = english.map(|corrected| righttype::detect::Detection {
            corrected,
            confidence: righttype::detect::Confidence::High,
            evidence: righttype::detect::Evidence::Name,
        });
    }

    // CapsLock left on by accident (`hELLO`, or Thai typed with every key
    // shifted): in Auto the word is put as meant and CapsLock turned off.
    // Thai typed in a wrong order that looks right (เเ for แ, ํา for ำ, a
    // tone mark before the vowel): put right when that is a Thai word.
    if detection.is_none()
        && !seed_run
        && mode_now == Mode::Auto
        && policy::supported_layout_id(layout_id(effective_layout()))
            == Some(policy::InputLayout::ThaiKedmanee)
    {
        if let Some(fixed) = policy::thai_spelling(&word, dict::thai()) {
            detection = Some(righttype::detect::Detection {
                corrected: fixed,
                confidence: righttype::detect::Confidence::High,
                evidence: righttype::detect::Evidence::ExactDictionary,
            });
        }
    }
    // A common Thai misspelling (opt-in): put right in Auto, with its own
    // message and the way back.
    let mut spelling: Option<(String, String)> = None;
    if detection.is_none()
        && !seed_run
        && mode_now == Mode::Auto
        && fixes_spelling()
        && policy::supported_layout_id(layout_id(effective_layout()))
            == Some(policy::InputLayout::ThaiKedmanee)
    {
        if let Some((fixed, wrong, right)) = righttype::spelling::fix(&word, dict::thai()) {
            if !SPELLING_KEPT.with(|k| k.borrow().iter().any(|w| w == wrong)) {
                detection = Some(righttype::detect::Detection {
                    corrected: fixed,
                    confidence: righttype::detect::Confidence::High,
                    evidence: righttype::detect::Evidence::ExactDictionary,
                });
                spelling = Some((wrong.to_string(), right.to_string()));
            }
        }
    }
    // One of the typist's own misspellings (Settings → Snippets, "My
    // typo"): put right in Auto like the built-in ones.
    if detection.is_none()
        && !seed_run
        && mode_now == Mode::Auto
        && !SPELLING_KEPT.with(|k| k.borrow().contains(&word))
    {
        let right = SNIPPETS
            .read()
            .ok()
            .and_then(|l| righttype::snippets::find_typo(&l, &word).map(str::to_string));
        if let Some(right) = right {
            spelling = Some((word.clone(), right.clone()));
            detection = Some(righttype::detect::Detection {
                corrected: right,
                confidence: righttype::detect::Confidence::High,
                evidence: righttype::detect::Evidence::ExactDictionary,
            });
        }
    }
    // An English prefix written as style has it (`relogin` → `re-login`), in
    // Auto, in prose: not in code, nor in an address bar.
    if detection.is_none()
        && !seed_run
        && mode_now == Mode::Auto
        && fixes_hyphens()
        && !crate::focus::completes_inline()
        && policy::supported_layout_id(layout_id(effective_layout()))
            == Some(policy::InputLayout::UsQwerty)
        && !SPELLING_KEPT.with(|k| k.borrow().contains(&word))
    {
        if let Some(fixed) = righttype::english::hyphenated(&word, dict::english()) {
            spelling = Some((word.clone(), fixed.clone()));
            detection = Some(righttype::detect::Detection {
                corrected: fixed,
                confidence: righttype::detect::Confidence::High,
                evidence: righttype::detect::Evidence::ExactDictionary,
            });
        }
    }

    // CapsLock left on by accident (`hELLO`, or Thai typed with every key
    // shifted). Auto puts it right and turns CapsLock off, with a way back:
    // capitals may be meant (code, acronyms), and one Shift+Backspace (or
    // Ctrl+Shift+CapsLock) restores them and CapsLock. Manual and Suggest
    // offer it as a hint that Tab takes.
    let mut caps_accident = false;
    if detection.is_none() && !seed_run && caps_on() && mode_now != Mode::Code {
        let layout_now = policy::supported_layout_id(layout_id(effective_layout()));
        if let Some(meant) = layout_now.and_then(|l| policy::caps_accident(&word, l, dict::thai()))
        {
            detection = Some(righttype::detect::Detection {
                corrected: meant,
                confidence: righttype::detect::Confidence::High,
                evidence: righttype::detect::Evidence::ExactDictionary,
            });
            caps_accident = true;
        }
    }

    if detection.is_none()
        && !seed_run
        && !converted
        && mode_now == Mode::Auto
        && fixes_spelling()
        && !caps_on()
        && !crate::focus::completes_inline()
        && !SPELLING_KEPT.with(|kept| kept.borrow().contains(&word))
        && ENGINE.with(|engine| {
            engine.borrow().domain.current_domain()
                & (righttype::domain::DOMAIN_TERMINAL | righttype::domain::DOMAIN_PROGRAMMING)
                == 0
        })
    {
        if let Some(fixed) = active_layout.and_then(|layout| {
            policy::adjacent_key_spelling(&word, layout, dict::english(), dict::thai())
        }) {
            spelling = Some((word.clone(), fixed.clone()));
            detection = Some(righttype::detect::Detection {
                corrected: fixed,
                confidence: righttype::detect::Confidence::High,
                evidence: righttype::detect::Evidence::ExactDictionary,
            });
        }
    }

    // Auto mode commits only at this boundary; Manual mode retains the token for
    // Shift+Backspace.
    let mode_for_word = if caps_accident && mode_now != Mode::Auto {
        Mode::Suggest
    } else if mode_now == Mode::Code {
        if code_hint {
            Mode::Suggest
        } else {
            Mode::Auto
        }
    } else if name_offer {
        Mode::Suggest
    } else {
        mode_now
    };
    // Why, for the palette's "Why?" (the reason only, never the word).
    let why = {
        use righttype::why::{self, Why};
        if seed_run {
            Why::KeptSeed
        } else {
            match (&detection, mode_for_word) {
                (Some(_), Mode::Auto) if spelling.is_some() => Why::FixedSpelling,
                (Some(_), Mode::Auto) if caps_accident => Why::FixedCaps,
                (Some(_), Mode::Auto) if mode_now == Mode::Code => Why::FixedCode,
                (Some(d), Mode::Auto) => why::fixed(
                    &d.corrected,
                    d.evidence == righttype::detect::Evidence::ExactDictionary,
                ),
                (Some(_), Mode::Suggest) => Why::Suggested,
                (Some(_), _) => Why::KeptManual,
                (None, _) => active_layout
                    .map(|l| why::kept(&word, l, dict::english(), dict::thai()))
                    .unwrap_or(Why::KeptUnknown),
            }
        }
    };
    LAST_WHY.store(why as u8, Ordering::Relaxed);
    let had_detection = detection.is_some();
    let swallow = match (mode_for_word, detection) {
        (Mode::Auto, Some(d)) => {
            #[cfg(feature = "hook-timing")]
            if mode_now == Mode::Auto
                && vk == VK_SPACE.0
                && spelling.is_none()
                && !caps_accident
                && mark != TokenMark::DeferredEnglish
                && deferred_native::schedule(&word, &d.corrected)
            {
                word.zeroize();
                return true;
            }
            // The short word before this one is Thai too (the keys `df` before
            // a Thai word are กด): one edit for both, the Space passes through.
            if mode_now == Mode::Auto
                && vk == VK_SPACE.0
                && spelling.is_none()
                && !caps_accident
                && !converted
                && mark != TokenMark::DeferredEnglish
                && has_thai(&d.corrected)
                && apply_lookback_boundary(&word, &word, &d.corrected, vk)
            {
                word.zeroize();
                return false;
            }
            let mut corrected = d.corrected.clone();
            // A name is replaced only on what the screen is verified to hold
            // (as a deferred word is): the Thai of a name often starts with a
            // vowel mark that an app such as Windows 11 Notepad drops, and a
            // blind delete of the keys typed would then eat the character
            // before the word. If the box cannot be confirmed the name stays
            // as typed. The Space goes through after the edit.
            let deferred = mark == TokenMark::DeferredEnglish || name_fix;
            let done = maybe_correct(&word, Some(vk), d, deferred);
            if done {
                let mut said =
                    righttype::i18n::trf(righttype::i18n::T::SayFixed, &[("word", &corrected)]);
                crate::overlay::announce(&said);
                said.zeroize();
            }
            if done && name_fix {
                STATE.with(|s| {
                    if let Some(u) = s.borrow_mut().undo.as_mut() {
                        u.kind = UndoKind::Name;
                    }
                });
                NAME_FIXED.with(|f| *f.borrow_mut() = word.clone());
            }
            if let (true, Some((wrong, right))) = (done, spelling.as_ref()) {
                STATE.with(|s| {
                    if let Some(u) = s.borrow_mut().undo.as_mut() {
                        u.kind = UndoKind::Spelling;
                    }
                });
                SPELLING_FIXED.with(|f| *f.borrow_mut() = wrong.clone());
                SPELLING_AT.with(|t| t.set(Some(Instant::now())));
                diag::note("common misspelling put right", &[]);
                crate::overlay::show_at(
                    &righttype::i18n::trf(
                        righttype::i18n::T::ToastSpellingFixed,
                        &[("wrong", wrong.as_str()), ("right", right.as_str())],
                    ),
                    crate::caret::hint_anchor(),
                );
            } else if done && !caps_accident && crate::caret::is_enabled() {
                // The first few fixes of a session show how to take one back.
                // `try_update` replaces `fetch_update` only on newer toolchains.
                #[allow(deprecated)]
                let tip_due = UNDO_TIPS_LEFT
                    .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                    .is_ok();
                if tip_due {
                    let keys = hotkeys().chord(Action::Flip).format();
                    crate::overlay::undo_tip_at_caret(
                        righttype::i18n::tr(righttype::i18n::T::TipShiftBackspace),
                        &keys,
                    );
                }
            }
            if done && caps_accident {
                inject::toggle_capslock();
                STATE.with(|s| {
                    if let Some(u) = s.borrow_mut().undo.as_mut() {
                        u.kind = UndoKind::CapsAccident;
                    }
                });
                diag::note("CapsLock on by accident: word put right, CapsLock off", &[]);
                crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastCapsOff));
            } else if done {
                if caps_on() && layout_of(&corrected) == policy::InputLayout::ThaiKedmanee {
                    inject::toggle_capslock();
                }
                // Shift+Backspace right after an automatic correction flips it
                // back — the undo gesture people reach for first. A name fix
                // never teaches either dictionary (`UndoKind::Name`), so keep it
                // marked non-converted in `recent` as well.
                remember_completed(&corrected, vk, !name_fix);
            }
            corrected.zeroize();
            if done && deferred {
                // The verified edit replaced only the word. Let the physical
                // separator through so Space, Enter and Tab happen once.
                if remembers_lines() && !seed_run && !is_replay_key {
                    if vk == VK_RETURN.0 {
                        line_finish_and_observe(mode_now, is_terminal_or_code);
                    } else if vk == VK_SPACE.0
                        && mode_now != Mode::Code
                        && !ctrl_down
                        && !alt_down
                        && !win_down
                        && offer_phrase(is_terminal_or_code, active_layout)
                    {
                        prev_completion.0 = None;
                    }
                }
                word.zeroize();
                return false;
            }
            done
        }
        (Mode::Suggest, Some(d)) => {
            // Show *what* would be written, not just that something would:
            // a hint you cannot read is a hint you cannot judge.
            let mut hint = if caps_accident {
                diag::note("CapsLock on by accident? offered the word as meant", &[]);
                format!("Caps: {}  ·  Tab", d.corrected)
            } else {
                format!("{}  ·  Tab", d.corrected)
            };
            let original = policy::shown_with_caps(&word, caps_on());
            feedback_offer(&original, &d.corrected);
            let mut offer = righttype::offers::Offer::new(
                original,
                d.corrected,
                GetForegroundWindow().0 as isize,
                crate::focus::generation(),
            );
            offer.caps = caps_accident;
            offer.boundary_vk = vk;
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.offers.expire(Instant::now());
                st.offers.push(offer);
            });
            crate::overlay::offer_at(&hint, crate::caret::hint_anchor());
            hint.zeroize();
            prev_completion.0 = None;
            false
        }
        _ => false,
    };
    if !swallow {
        if converted
            && mode_now == Mode::Auto
            && vk == VK_SPACE.0
            && has_thai(&word)
            && apply_lookback_boundary(&word, &word, &word, vk)
        {
            word.zeroize();
            return false;
        }
        // The first word after a number RightType wrote as digits: the layout
        // is English now, but a short Thai word (ปี, น.) may still be coming
        // from the typist's Thai keys.
        if !had_detection
            && !converted
            && !seed_run
            && mode_now == Mode::Auto
            && vk == VK_SPACE.0
            && mark == TokenMark::Plain
            && active_layout == Some(policy::InputLayout::UsQwerty)
            && apply_after_number_boundary(&word, vk)
        {
            word.zeroize();
            return false;
        }
        // Left as typed, and it may read another way that no rule may
        // choose: the other reading is held, the text is not changed.
        if !had_detection
            && !converted
            && !seed_run
            && vk == VK_SPACE.0
            && mark == TokenMark::Plain
            && matches!(mode_now, Mode::Auto | Mode::Suggest)
            && !crate::focus::completes_inline()
        {
            if let Some(layout) = active_layout {
                hold_other_reading(&word, layout, vk);
            }
        }
        if converted && caps_on() {
            inject::toggle_capslock();
        }
        remember_as_shown(&word, vk, converted);
    }
    if !swallow && vk == VK_SPACE.0 && prev_completion.0.is_some() {
        let has_tab_offer = STATE.with(|s| {
            s.borrow()
                .offers
                .newest()
                .is_some_and(|x| x.tab_takes(SUGGEST_TAB_WINDOW))
        });
        if has_tab_offer {
            prev_completion.0 = None;
        }
    }
    if remembers_lines() {
        if vk == VK_RETURN.0 {
            if !swallow && !seed_run && !is_replay_key {
                line_finish_and_observe(mode_now, is_terminal_or_code);
            } else {
                line_tracker_reset();
            }
        } else if vk == VK_SPACE.0
            && !swallow
            && !seed_run
            && !is_replay_key
            && mode_now != Mode::Code
            && !ctrl_down
            && !alt_down
            && !win_down
            && offer_phrase(is_terminal_or_code, active_layout)
        {
            prev_completion.0 = None;
        }
    }
    word.zeroize();
    swallow
}

/// Suggest mode, mid-word: when the keys typed so far clearly read as Thai
/// (the same bar Auto uses before it rewrites anything), show that reading
/// next to the cursor; Tab then flips the word. Nothing changes on screen
/// unless the typist asks.
fn show_live_hint() {
    let (run, guarding) = STATE.with(|s| {
        let st = s.borrow();
        (st.buf.current().to_string(), st.seed.guarding())
    });
    if guarding || run.is_empty() {
        return;
    }
    let reading = policy::live_reading(&run, false, dict::english(), dict::thai());
    if let policy::Reading::Thai(mut thai) = reading {
        let mut hint = format!("{thai}  ·  Tab");
        crate::overlay::show_at(&hint, crate::caret::hint_anchor());
        hint.zeroize();
        thai.zeroize();
        let here = LiveHint {
            hwnd: unsafe { GetForegroundWindow() }.0 as isize,
            focus_generation: crate::focus::generation(),
            created: Instant::now(),
        };
        STATE.with(|s| s.borrow_mut().live_hint = Some(here));
        LIVE_HINT_SHOWN.with(|c| c.set(true));
    } else if LIVE_HINT_SHOWN.with(|c| c.replace(false)) {
        // The reading died: take the hint (and its "Tab") off the screen.
        crate::overlay::dismiss();
    }
    let mut run = run;
    run.zeroize();
}

/// Auto, mid-word: where the keys are heading (`→ สวัสด`), next to the
/// cursor, before Auto is sure enough to rewrite anything
/// ([`policy::preview`]). Only at the Detailed feedback level.
fn show_preview() {
    if !crate::caret::shows_preview() {
        return;
    }
    let (run, guarding, owned) = STATE.with(|s| {
        let st = s.borrow();
        (
            st.buf.current().to_string(),
            st.seed.guarding(),
            st.owned.is_some(),
        )
    });
    let mut run = run;
    let thai = (!guarding && !owned)
        .then(|| policy::preview(&run, dict::english(), dict::thai()))
        .flatten();
    run.zeroize();
    match thai {
        Some(mut thai) => {
            // The cursor is looked up on the overlay worker, after a pause in
            // typing (this runs on every key, in the keyboard hook): it only
            // posts. No cursor found, no preview.
            let mut tag = format!("→ {thai}");
            // A key came: the one on screen is for the word as it was, and
            // is taken down at once; the next one waits for a pause.
            crate::overlay::dismiss_preview();
            crate::overlay::preview_at_caret(&tag);
            tag.zeroize();
            thai.zeroize();
            PREVIEW_SHOWN.with(|c| c.set(true));
        }
        None => take_down_preview(),
    }
}

fn take_down_preview() {
    if PREVIEW_SHOWN.with(|c| c.replace(false)) {
        // Only the preview: an offer or a tag that came since stays.
        crate::overlay::dismiss_preview();
    }
}

thread_local! {
    static FLIP_SHIFT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// An Auto preview is on screen.
    static PREVIEW_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A live hint is on screen (so it can be taken down when it no longer
    /// applies).
    static LIVE_HINT_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe fn apply_contextual_boundary(word: &str, vk: u16) -> bool {
    let Some(layout) = policy::supported_layout_id(layout_id(effective_layout())) else {
        return false;
    };
    let edit = STATE.with(|s| {
        let st = s.borrow();
        if st.seed.guarding() {
            return None;
        }
        let shown = st.owned.as_ref().map_or(word, |owned| owned.rendered.as_str());
        policy::contextual_reading(st.recent.context_words(), shown, dict::thai())
    });
    let Some(edit) = edit else {
        return false;
    };
    if SNIPPETS.read().ok().is_some_and(|snippets| {
        righttype::snippets::find(&snippets, word, layout).is_some()
    }) {
        return false;
    }
    let window = GetForegroundWindow().0 as isize;
    let generation = crate::focus::generation();
    let count = edit.before.chars().count();
    let Some(displayed) = crate::focus::text_before_caret_within(count, Duration::from_millis(25)) else {
        return false;
    };
    let Some(visible_count) = righttype::render::chars_on_screen(&edit.before, &displayed) else {
        return false;
    };
    let Some((start, _)) = displayed.char_indices().rev().nth(visible_count.saturating_sub(1)) else {
        return false;
    };
    let before = &displayed[start..];
    if before == edit.after.as_str() {
        return false;
    }
    match inject::apply_live(before, &edit.after, window, generation) {
        inject::LiveEdit::Untouched => false,
        inject::LiveEdit::Uncertain => {
            STATE.with(|s| s.borrow_mut().owned = None);
            forget_recent_text();
            true
        }
        inject::LiveEdit::Applied => {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.owned = None;
                st.seed.observe_candidate(word, edit.after.rsplit(' ').next());
                st.recent.replace_context(&edit.after, boundary_literal(vk));
            });
            if vk == VK_SPACE.0 {
                let restore = zeroize::Zeroizing::new(format!("{before} "));
                let expected = zeroize::Zeroizing::new(format!("{} ", edit.after.as_str()));
                set_undo(expected.chars().count(), &restore, UndoKind::Contextual);
                STATE.with(|s| {
                    if let Some(undo) = s.borrow_mut().undo.as_mut() {
                        undo.verified_suffix = Some(expected);
                    }
                });
            }
            crate::stats::record_auto();
            feedback_correction(before, &edit.after);
            take_down_preview();
            activate_layout(layout_of(&edit.after));
            true
        }
    }
}

/// What the look-back found for the word before the one just read as Thai.
enum Looked {
    /// Read it as Thai: both words replaced in one edit.
    Edit(String, policy::ContextEdit),
    /// No rule may read it: the word before and the Thai it could be, to offer.
    Offer(String, String),
}

/// Hold the other reading of a word (`policy::alternative_reading`): the text
/// stays as typed, the pill shows `original → reading`, and Tab (right after)
/// or the Accept hotkey takes it, also after more was typed. `after`:
/// characters on screen after the word once the key that ended the current
/// word is typed. Auto and Suggest; never in a password field.
unsafe fn hold_alternative(original: String, reading: String, vk: u16, after: usize, tab: bool) {
    let original = zeroize::Zeroizing::new(original);
    let reading = zeroize::Zeroizing::new(reading);
    if safety::is_password_field() || crate::focus::is_password_field() {
        return;
    }
    feedback_offer(&original, &reading);
    let mut offer = righttype::offers::Offer::new(
        original.as_str(),
        reading.as_str(),
        GetForegroundWindow().0 as isize,
        crate::focus::generation(),
    )
    .for_earlier_word(after);
    offer.boundary_vk = vk;
    if !tab {
        offer = offer.hotkey_only();
    }
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.offers.expire(Instant::now());
        st.offers.push(offer);
    });
    if tab {
        let mut hint = format!("{} → {}  ·  Tab", original.as_str(), reading.as_str());
        crate::overlay::offer_at(&hint, crate::caret::hint_anchor());
        hint.zeroize();
    } else {
        // Tab does not take it: the pill names the Accept hotkey instead.
        let mut hint = format!(
            "{} → {}  ·  {}",
            original.as_str(),
            reading.as_str(),
            hotkeys().chord(Action::Accept).format()
        );
        crate::overlay::offer_hotkey_at(&hint, crate::caret::hint_anchor());
        hint.zeroize();
    }
}

/// A word left as typed that may read another way no rule may choose
/// (`policy::alternative_reading`), at a Space: a lone number-row key or a
/// short Thai word whose keys are English, typed on the Thai layout between
/// words, or the word after a number written as digits, typed on the English
/// layout. The offer is for the word just ended, so only its boundary key
/// follows it.
unsafe fn hold_other_reading(word: &str, layout: policy::InputLayout, vk: u16) {
    use policy::OfferContext::{AfterNumber, AfterThaiWord, LoneDigit};
    // Cheap first: a number-row key or a pair of parentheses, a short Thai
    // word, or the word after a number are all short (nothing here runs for
    // an ordinary Thai word).
    let short = word.chars().count() <= 4;
    let parens = word.starts_with('๖') && word.ends_with('๗');
    if !(short || parens && layout == policy::InputLayout::ThaiKedmanee) {
        return;
    }
    let found = STATE.with(|s| {
        let st = s.borrow();
        if st.seed.guarding()
            || st
                .app_exe
                .as_deref()
                .is_some_and(righttype::code::is_code_editor)
        {
            return None;
        }
        let (previous, contexts): (Option<&str>, &[policy::OfferContext]) = match layout {
            policy::InputLayout::ThaiKedmanee => {
                (st.recent.previous_shown(), &[LoneDigit, AfterThaiWord])
            }
            policy::InputLayout::UsQwerty => (st.recent.number_before(), &[AfterNumber]),
        };
        let previous = previous?;
        if caps_on()
            || ENGINE.with(|engine| {
                engine.borrow().domain.current_domain() & righttype::domain::DOMAIN_TERMINAL != 0
            })
        {
            return None;
        }
        contexts.iter().find_map(|&context| {
            policy::alternative_reading(Some(previous), word, context, dict::english(), dict::thai())
                .map(|edit| (edit, context))
        })
    });
    if let Some((edit, context)) = found {
        // A dash, a slash or a digit key may be what the typist meant, and a
        // Thai word may be a Thai word: those are the Accept hotkey's only.
        let tab = context.tab_may_take();
        hold_alternative(edit.before.to_string(), edit.after.to_string(), vk, 1, tab);
    }
}

thread_local! {
    /// The earlier word of the last look-back, kept so that undoing it can
    /// teach the dictionary (`UndoKind::LookBack`).
    static LOOKBACK_PREV: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The look-back (`policy::lookback_reading`) at a Space: `word` was just
/// recognised as Thai typed on the English layout (`corrected`); the short
/// word before it, still as typed, may be Thai too. Both are replaced in one
/// edit, checked against the screen first, and the Space then passes through.
/// `shown` is how the current word looks on the screen now (the raw keys at a
/// boundary conversion, its Thai when it was already rewritten live).
/// Returns whether the boundary was handled (so the caller lets the key by).
///
/// Only at a Space (an Enter may send a chat message before anyone sees the
/// change), never in a field that completes inline, never under the seed
/// guard.
unsafe fn apply_lookback_boundary(word: &str, shown: &str, corrected: &str, vk: u16) -> bool {
    if vk != VK_SPACE.0 || caps_on() || crate::focus::completes_inline() {
        return false;
    }
    // (The layout is not asked: a word rewritten live has already switched it
    // to Thai. The earlier word is ASCII left as typed, so it was typed on
    // the English layout.)
    let found = STATE.with(|s| {
        let st = s.borrow();
        if st.seed.guarding() {
            return None;
        }
        let previous = st.recent.lookback_word()?;
        let read = policy::lookback_reading(previous, corrected, dict::english(), dict::thai());
        if let Some(edit) = read {
            return Some(Looked::Edit(previous.to_string(), edit));
        }
        // No rule may read it: when both readings are real words, the other
        // one is offered.
        policy::alternative_reading(
            Some(previous),
            corrected,
            policy::OfferContext::FirstWord,
            dict::english(),
            dict::thai(),
        )
        .map(|e| Looked::Offer(e.before.to_string(), e.after.to_string()))
    });
    let (previous, edit) = match found {
        Some(Looked::Edit(previous, edit)) => (previous, edit),
        Some(Looked::Offer(original, reading)) => {
            // The word before stays as typed. It has the current word (as it
            // will show once read as Thai), a space and the key that ended
            // that word after it. (`after` is not checked against the screen
            // here, as the look-back's edit is: if the Thai does not end up
            // as `corrected`, taking the offer finds no place that fits and
            // is dropped silently, never applied elsewhere.)
            // Auto only: in Suggest the Thai word is itself only offered, so
            // the word before is not (a known gap, listed in the report).
            let after = corrected.chars().count() + 2;
            hold_alternative(original, reading, vk, after, true);
            return false;
        }
        None => return false,
    };
    let on_screen = zeroize::Zeroizing::new(format!("{previous} {shown}"));
    let count = on_screen.chars().count();
    // One more character than the two words: it must be a space (or the
    // start of the field), or the "previous word" is the end of a longer one.
    let Some(displayed) =
        crate::focus::text_before_caret_within(count + 1, Duration::from_millis(25))
    else {
        return false;
    };
    let displayed = zeroize::Zeroizing::new(displayed);
    let Some((start, _)) = displayed.char_indices().rev().nth(count - 1) else {
        return false;
    };
    let (head, tail) = displayed.split_at(start);
    if tail != on_screen.as_str() || head.chars().last().is_some_and(|c| !c.is_whitespace()) {
        return false;
    }
    let window = GetForegroundWindow().0 as isize;
    let generation = crate::focus::generation();
    match inject::apply_live(&on_screen, &edit.after, window, generation) {
        inject::LiveEdit::Untouched => false,
        inject::LiveEdit::Uncertain => {
            STATE.with(|s| s.borrow_mut().owned = None);
            forget_recent_text();
            true
        }
        inject::LiveEdit::Applied => {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.owned = None;
                st.seed.observe_candidate(word, edit.after.rsplit(' ').next());
                st.recent.replace_context(&edit.after, boundary_literal(vk));
            });
            let restore = zeroize::Zeroizing::new(format!("{} ", on_screen.as_str()));
            let expected = zeroize::Zeroizing::new(format!("{} ", edit.after.as_str()));
            set_undo(expected.chars().count(), &restore, UndoKind::LookBack);
            STATE.with(|s| {
                if let Some(undo) = s.borrow_mut().undo.as_mut() {
                    undo.verified_suffix = Some(expected);
                }
            });
            LOOKBACK_PREV.with(|p| *p.borrow_mut() = Some(previous));
            crate::stats::record_auto();
            feedback_correction(&on_screen, &edit.after);
            take_down_preview();
            activate_layout(layout_of(&edit.after));
            true
        }
    }
}

thread_local! {
    /// The word of the last reading after a number, as typed, kept so that
    /// undoing it keeps it English (`UndoKind::AfterNumber`).
    static AFTER_NUMBER_WORD: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Is `word` the first word after a number RightType wrote as digits, and one
/// the reading after a number would put into Thai (see
/// [`apply_after_number_boundary`])?
fn reads_after_number(word: &str) -> bool {
    word.len() <= policy::AFTER_NUMBER_MAX_KEYS
        && STATE.with(|s| s.borrow().recent.number_before().is_some())
        && policy::after_number_reading(word, dict::english(), dict::thai()).is_some()
}

/// The reading after a number (`policy::after_number_reading`) at a Space:
/// the number RightType wrote as digits is right before, one plain space away
/// (`Recent::number_before`), and `word`, typed on the English layout and still
/// as typed, is one Thai word or abbreviation. The word is replaced (checked
/// against the screen first) and the Space then passes through.
/// Returns whether the boundary was handled (so the caller lets the key by).
///
/// Only at a Space, only the one word directly after the number, never in a
/// field that completes inline, never under the seed guard.
unsafe fn apply_after_number_boundary(word: &str, vk: u16) -> bool {
    if vk != VK_SPACE.0 || crate::focus::completes_inline() {
        return false;
    }
    let found = STATE.with(|s| {
        let st = s.borrow();
        if st.seed.guarding() {
            return None;
        }
        let number = st.recent.number_before()?;
        if caps_on() {
            return None;
        }
        policy::after_number_reading(word, dict::english(), dict::thai())
            .map(|reading| (number.to_string(), reading))
    });
    let Some((number, reading)) = found else {
        return false;
    };
    let reading = zeroize::Zeroizing::new(reading);
    let on_screen = zeroize::Zeroizing::new(format!("{number} {word}"));
    let count = on_screen.chars().count();
    // One more character than the number and the word: a space (or the start
    // of the field), or the number is the end of a longer word.
    let Some(displayed) =
        crate::focus::text_before_caret_within(count + 1, Duration::from_millis(25))
    else {
        return false;
    };
    let displayed = zeroize::Zeroizing::new(displayed);
    let Some((start, _)) = displayed.char_indices().rev().nth(count - 1) else {
        return false;
    };
    let (head, tail) = displayed.split_at(start);
    if tail != on_screen.as_str() || head.chars().last().is_some_and(|c| !c.is_whitespace()) {
        return false;
    }
    let window = GetForegroundWindow().0 as isize;
    let generation = crate::focus::generation();
    match inject::apply_live(word, &reading, window, generation) {
        inject::LiveEdit::Untouched => false,
        inject::LiveEdit::Uncertain => {
            STATE.with(|s| s.borrow_mut().owned = None);
            forget_recent_text();
            true
        }
        inject::LiveEdit::Applied => {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.owned = None;
                st.seed.observe_candidate(word, Some(&reading));
            });
            remember_completed(&reading, vk, true);
            let restore = zeroize::Zeroizing::new(format!("{word} "));
            let expected = zeroize::Zeroizing::new(format!("{} ", reading.as_str()));
            set_undo(expected.chars().count(), &restore, UndoKind::AfterNumber);
            STATE.with(|s| {
                if let Some(undo) = s.borrow_mut().undo.as_mut() {
                    undo.verified_suffix = Some(expected);
                }
            });
            AFTER_NUMBER_WORD.with(|p| *p.borrow_mut() = Some(word.to_string()));
            crate::stats::record_auto();
            feedback_correction(word, &reading);
            take_down_preview();
            activate_layout(layout_of(&reading));
            true
        }
    }
}

/// A seed phrase was just recognised: drop every copy of recently typed text
/// we still hold (Undo record, last word, pending Suggest hint), so the words
/// that came before the threshold do not outlive it in this process.
fn forget_recent_text() {
    manual::close_review();
    completion_clear();
    ghost_forget();
    if remembers_lines() {
        line_tracker_poison();
    }
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.undo = None;
        st.recent.clear();
        st.reversal_buffer.clear();
        st.offers.clear();
        st.live_hint = None;
    });
    crate::overlay::dismiss();
}

/// Keep the word a boundary just completed (as it is on screen), for
/// Shift+Backspace right after it.
/// [`remember_completed`] for a word the app shows as typed: with CapsLock
/// on, its letters are in the other case from the keys kept for it.
unsafe fn remember_as_shown(word: &str, boundary_vk: u16, converted: bool) {
    let mut shown = policy::shown_with_caps(word, caps_on());
    remember_completed(&shown, boundary_vk, converted);
    shown.zeroize();
}

fn remember_completed(word: &str, boundary_vk: u16, converted: bool) {
    let exe = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.recent
            .push(word, boundary_literal(boundary_vk), converted);
        st.app_exe.clone()
    });
    if let Some(exe) = exe {
        crate::habits::record_word(&exe, word);
    }
}

/// Switch the focused field to `layout` (the per-field habit, on focus).
///
/// # Safety
/// UI (hook) thread only.
pub unsafe fn switch_layout(layout: policy::InputLayout) {
    // A focus event can be delivered while the keyboard path is running on
    // this thread (it pumps messages while injecting); never re-enter it.
    if STATE.with(|s| s.try_borrow_mut().is_err()) || INJECTING.load(Ordering::Relaxed) {
        return;
    }
    let changed = policy::supported_layout_id(layout_id(effective_layout())) != Some(layout);
    activate_layout(layout);
    if changed {
        feedback_switch(|| unsafe { safety::is_password_field() });
    }
}

/// Keys that move the caret or change text other than by typing after it.
fn moves_or_edits(vk: u16) -> bool {
    [
        VK_BACK, VK_DELETE, VK_INSERT, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME,
        VK_END, VK_PRIOR, VK_NEXT,
    ]
    .iter()
    .any(|k| k.0 == vk)
}

/// Remember which English and which Thai keyboard the typist uses, from the
/// keyboard active now: text converted to the other language then follows
/// that keyboard's table (its punctuation, its letters).
fn note_keyboard(hkl: HKL) {
    if let Some(v) = policy::english_variant_of(layout_id(hkl)) {
        righttype::layout::set_english_variant(v);
    }
    if let Some(v) = policy::thai_variant_of(layout_id(hkl)) {
        righttype::layout::set_thai_variant(v);
    }
}

/// The foreground window's keyboard when RightType started.
static STARTUP_LAYOUT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Note the keyboard of the window in use, first thing at startup, before
/// any RightType window can take focus.
pub fn remember_startup_layout() {
    let hkl = unsafe { foreground_layout() };
    STARTUP_LAYOUT.store(hkl.0 as isize, std::sync::atomic::Ordering::Relaxed);
}

/// At startup: which table each installed keyboard follows, and the Thai and
/// English keyboards among the installed layouts. Only once: `install` also
/// runs on every hook reinstall (sleep, session change, hook loss), and by
/// then the keyboards actually used are known.
unsafe fn detect_keyboards() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let mut first = false;
    ONCE.call_once(|| first = true);
    if !first {
        return;
    }
    let facts = installed_keyboards();
    righttype::layout::registry::set_facts(facts.clone());
    // The keyboard in use when RightType started (read before any of its
    // windows, such as Welcome, could take focus) counts first; then the
    // first English keyboard installed, and of the Thai keyboards the one
    // used last (saved with the settings) rather than whichever Windows lists
    // first.
    let active = HKL(STARTUP_LAYOUT.load(std::sync::atomic::Ordering::Relaxed) as _);
    if !active.0.is_null() {
        note_keyboard(active);
    }
    let count = GetKeyboardLayoutList(None);
    if count <= 0 {
        return;
    }
    let mut list = vec![HKL::default(); count as usize];
    let got = GetKeyboardLayoutList(Some(&mut list)).max(0) as usize;
    let installed = &list[..got];
    if policy::english_variant_of(layout_id(active)).is_none() {
        if let Some(hkl) = installed
            .iter()
            .find(|h| policy::english_variant_of(layout_id(**h)).is_some())
        {
            note_keyboard(*hkl);
        }
    }
    if policy::thai_variant_of(layout_id(active)).is_none() {
        let thai: Vec<_> = installed
            .iter()
            .filter_map(|h| policy::thai_variant_of(layout_id(*h)))
            .collect();
        if let Some(v) =
            righttype::layout::registry::prefer(&thai, righttype::layout::thai_variant())
        {
            righttype::layout::set_thai_variant(v);
        }
    }
    let handles: Vec<u32> = installed.iter().map(|h| layout_id(*h)).collect();
    THAI_UNREADABLE.store(
        righttype::layout::registry::thai_unreadable(&handles, &facts),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Thai keyboards are installed but none is one RightType can read: nothing
/// is converted into Thai, since the table would be a guess.
static THAI_UNREADABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The Thai and English keyboards installed, by the high word of their
/// handle (`0xF000` + the registry's "Layout Id", or the keyboard's own
/// identifier), with the table each follows, told apart by the layout file
/// (see [`righttype::layout::registry::classify_layout_file`]). A keyboard
/// whose file cannot be read or is not known is left out: it is not guessed.
fn installed_keyboards() -> righttype::layout::registry::KeyboardFacts {
    use righttype::layout::registry::{classify_layout_file, KeyboardFacts, Language};
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    fn read(key: &str, value: &str) -> Option<String> {
        let key: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
        let value: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let mut buf = [0u16; 128];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                PCWSTR(value.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status.is_err() {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    // Windows' own Thai keyboards, and every other keyboard installed (a
    // keyboard installed from a file, such as Manoonchai, gets an
    // identifier like `A000041E`).
    let mut klids: Vec<String> = ["0001041E", "0002041E", "0003041E"]
        .iter()
        .map(|k| k.to_string())
        .collect();
    for k in installed_keyboard_ids() {
        if !klids.iter().any(|o| o.eq_ignore_ascii_case(&k)) {
            klids.push(k);
        }
    }
    let mut facts = KeyboardFacts::default();
    for klid in klids {
        if klid.len() != 8 {
            continue;
        }
        let language = match u32::from_str_radix(&klid[4..], 16).map(|l| l & 0x3FF) {
            Ok(0x1E) => Language::Thai,
            Ok(0x09) => Language::English,
            _ => continue,
        };
        let key = format!("SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\{klid}");
        let Some(file) = read(&key, "Layout File") else {
            continue;
        };
        let text = read(&key, "Layout Text").unwrap_or_default();
        let Some(table) = classify_layout_file(language, &file, &text) else {
            continue;
        };
        let list = match language {
            Language::Thai => &mut facts.thai,
            Language::English => &mut facts.english,
        };
        if let Some(id) =
            read(&key, "Layout Id").and_then(|id| u16::from_str_radix(id.trim(), 16).ok())
        {
            list.push((0xF000 | id, table));
        }
        // The keyboard's own identifier, as some handles carry it. Zero is
        // the language's default keyboard, which needs no entry.
        if let Ok(high) = u16::from_str_radix(&klid[..4], 16) {
            if high != 0 {
                list.push((high, table));
            }
        }
    }
    facts
}

/// The keyboard identifiers (`0000041E`, `A000041E`, …) Windows lists under
/// `Keyboard Layouts`.
fn installed_keyboard_ids() -> Vec<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };
    let path: Vec<u16> = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\0"
        .encode_utf16()
        .collect();
    let mut key = HKEY::default();
    let mut out = Vec::new();
    unsafe {
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(path.as_ptr()),
            0,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return out;
        }
        for i in 0..2048u32 {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(
                key,
                i,
                windows::core::PWSTR(name.as_mut_ptr()),
                &mut len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// The whole 32-bit handle: [`policy::supported_layout_id`] reads both the
/// language and the keyboard from it, since sharing a language does not make
/// two keyboards' physical-key mappings compatible.
fn layout_id(hkl: HKL) -> u32 {
    hkl.0 as usize as u32
}

/// Switch the foreground window to one exact layout supported by the v1 mapping
/// tables. No-op if that layout is not installed.
unsafe fn installed_layout(target: policy::InputLayout) -> Option<HKL> {
    let count = GetKeyboardLayoutList(None);
    if count <= 0 {
        return None;
    }
    let mut list = vec![HKL::default(); count as usize];
    let got = GetKeyboardLayoutList(Some(&mut list)).max(0) as usize;
    list.truncate(got);
    list.sort_by_key(|h| !policy::is_preferred_layout(layout_id(*h)));
    list.into_iter()
        .find(|hkl| policy::supported_layout_id(layout_id(*hkl)) == Some(target))
}

unsafe fn activate_layout(target: policy::InputLayout) {
    // Already there, or already on its way there.
    if policy::supported_layout_id(layout_id(effective_layout())) == Some(target) {
        return;
    }
    if let Some(hkl) = installed_layout(target) {
        request_hkl(hkl);
    }
}

/// Ask the foreground window to switch to exactly this keyboard. Returns
/// whether a switch was asked for (not when it is already there or on its way,
/// or the keyboard is not one RightType reads).
unsafe fn request_hkl(hkl: HKL) -> bool {
    let Some(layout) = policy::supported_layout_id(layout_id(hkl)) else {
        return false;
    };
    if effective_layout().0 == hkl.0 {
        return false;
    }
    let foreground = GetForegroundWindow();
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let thread_id = GetWindowThreadProcessId(foreground, None);
    let target = if GetGUIThreadInfo(thread_id, &mut gui).is_ok() && !gui.hwndFocus.0.is_null() {
        gui.hwndFocus
    } else {
        foreground
    };
    let _ = PostMessageW(
        target,
        WM_INPUTLANGCHANGEREQUEST,
        WPARAM(0),
        LPARAM(hkl.0 as isize),
    );
    // Some modern apps put focus on a custom child that does not pass
    // the request to DefWindowProc. Also notify the top-level window;
    // requesting the same explicit HKL twice is idempotent.
    if target != foreground {
        let _ = PostMessageW(
            foreground,
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(hkl.0 as isize),
        );
    }
    let root = GetAncestor(foreground, GA_ROOT);
    if !root.0.is_null() && root != target && root != foreground {
        let _ = PostMessageW(
            root,
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(hkl.0 as isize),
        );
    }
    // Record that we are waiting for this HKL to activate, and adopt it
    // as the context's layout now: this switch is ours, so it must not
    // read as the context change that drops the token in progress.
    let focus_generation = crate::focus::generation();
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.pending_hkl = Some(PendingLayout {
            hkl: hkl.0 as isize,
            since: Instant::now(),
            window: foreground.0 as isize,
            focus_generation,
        });
        st.last_hkl = hkl.0 as isize;
    });
    // No toast here: a layout switch happens on every ignition, which is
    // too frequent for a message. Just a small TH/EN tag at the caret,
    // where the eyes are (shown after this callback returns).
    // Keys typed while Windows is still switching the layout are NOT held
    // back and typed again by RightType ("key quenching", 2.7.0 draft): in
    // real apps that typed the first character twice (`nname@gmail.com`,
    // `1100`; e2e/mini_repro.py). They go to the app as typed, as in 2.6.8.
    crate::caret::layout_switched(layout);
    true
}

/// Take the newest held offer (the Tab key within its window, or the Accept
/// hotkey whenever it is still held). Offers end on a caret move, another
/// field, an edit of the word and after two minutes, before this can run.
///
/// Just made (the key that ended the word is the only text after it): the
/// word and that key are retyped, as a Suggest hint always was. After more
/// typing: first from the text the hook keeps before the caret
/// ([`accept_held`]), else by the manual worker, which finds the word in the
/// field; else the offer is dropped, silently.
unsafe fn accept_suggestion() {
    completion_clear();
    offer_taken_by_worker_apply();
    if hold_on() {
        // The one before is still being taken.
        return;
    }
    let taken = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.offers.expire(Instant::now());
        st.offers.take_newest()
    });
    let Some(offer) = taken else {
        return;
    };
    if offer.hwnd != GetForegroundWindow().0 as isize
        || offer.generation != crate::focus::generation()
    {
        return;
    }
    if offer.after == 1 {
        accept_just_made(offer);
    } else {
        accept_held(offer);
    }
}

/// What taking an offer leaves behind, wherever it was taken from.
fn offer_taken(offer: &righttype::offers::Offer) {
    crate::stats::record_manual();
    habit_correction(has_thai(&offer.original), has_thai(&offer.corrected));
}

unsafe fn accept_just_made(suggestion: righttype::offers::Offer) {
    let backspaces = suggestion.original.chars().count() + 1;
    let expected = zeroize::Zeroizing::new(format!(
        "{}{}",
        suggestion.original,
        boundary_literal(suggestion.boundary_vk)
    ));
    inject::expect_before_caret(&expected);
    if !inject::apply(
        backspaces,
        &suggestion.corrected,
        Some(suggestion.boundary_vk),
    ) {
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrSuggestInject));
        return;
    }

    let mut restore = format!(
        "{}{}",
        suggestion.original,
        boundary_literal(suggestion.boundary_vk)
    );
    set_undo(
        suggestion.corrected.chars().count() + 1,
        &restore,
        UndoKind::Manual,
    );
    restore.zeroize();
    if suggestion.caps && caps_on() {
        inject::toggle_capslock();
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastCapsOff));
    }
    offer_taken(&suggestion);

    activate_layout(layout_of(&suggestion.corrected));
}

/// An offer taken after more was typed (the Accept hotkey). The word and
/// everything after it are rewritten in one edit, as typed. The edit is the
/// manual worker's, not the hook's: a long retype and the screen checks can
/// take longer than Windows gives a keyboard hook (it then lets the key
/// through: CapsLock toggled by the Accept chord).
unsafe fn accept_held(offer: righttype::offers::Offer) {
    // 1. The word and what came after are still in the text kept before the
    //    caret: the worker deletes back to the word and writes the corrected
    //    word and what followed (checked against the screen first).
    let rest = GHOST_TYPED.with(|t| {
        let t = t.borrow();
        let tail = t.as_str();
        // The place of the word with exactly what was typed after it.
        tail.match_indices(offer.original.as_str())
            .map(|(i, m)| &tail[i + m.len()..])
            .find(|rest| rest.chars().count() == offer.after)
            .map(|rest| zeroize::Zeroizing::new(rest.to_string()))
    });
    let typed_after = rest.filter(|r| righttype::offers::retype_plan(&offer, r).is_some());
    let Some(guard) = take_hold_begin() else {
        return;
    };
    // 2. Otherwise (or when the screen does not show it) the worker looks for
    //    the last place the word is in the field and types over it.
    // 3. If it cannot, nothing is changed. What taking it leaves behind (the
    //    count, learning, Undo, the older offers) is done when the worker says
    //    it worked (`offer_taken_by_worker`).
    manual::request_take_offer(
        offer.hwnd,
        offer.generation,
        offer.original.clone(),
        offer.corrected.clone(),
        offer.after,
        offer.caps,
        typed_after,
        guard,
    );
}

use righttype::offers::WorkerTook;

/// Takes the manual worker finished, in order, for the hook thread.
static WORKER_TOOK: Mutex<Vec<WorkerTook>> = Mutex::new(Vec::new());
/// Fast atomic gate so `offer_taken_by_worker_apply` and `completion_blocked`
/// do not lock `WORKER_TOOK` on every keystroke when no take finished.
static WORKER_TOOK_PENDING: AtomicBool = AtomicBool::new(false);

/// Any thread: an offer was taken by the manual worker. Applied once, on the
/// hook thread, before the next key is handled (`offer_taken_by_worker_apply`).
pub fn offer_taken_by_worker(took: WorkerTook) {
    if let Ok(mut queue) = WORKER_TOOK.lock() {
        queue.push(took);
        WORKER_TOOK_PENDING.store(true, Ordering::Release);
    }
}

/// Hook thread: count and learn from the offers the worker took; for the
/// field they were taken in, also set Undo, forget the text kept before the
/// caret (the worker changed it), move the older offers' places by what the
/// edit changed, and switch to the language of the word.
fn offer_taken_by_worker_apply() {
    // Keys were typed again after a take: nothing followed per word is in
    // step any more. Forgotten, and no Undo for that take.
    let replayed = HELD_REPLAYED.swap(false, Ordering::SeqCst);
    if replayed {
        completion_clear();
        ghost_tail_forget();
        if remembers_lines() {
            line_tracker_reset();
        }
        STATE.with(|s| {
            if let Ok(mut st) = s.try_borrow_mut() {
                st.recent.clear();
                st.offers.clear();
                st.buf.clear();
                st.owned = None;
                st.mark = TokenMark::Plain;
            }
        });
    }
    if !WORKER_TOOK_PENDING.load(Ordering::Acquire) {
        return;
    }
    // Never waits: a key is being handled.
    let finished: Vec<WorkerTook> = match WORKER_TOOK.try_lock() {
        Ok(mut queue) => {
            WORKER_TOOK_PENDING.store(false, Ordering::Release);
            if queue.is_empty() {
                return;
            }
            queue.drain(..).collect()
        }
        _ => return,
    };
    let now = (
        unsafe { GetForegroundWindow() }.0 as isize,
        crate::focus::generation(),
    );
    // Decided now, not when the take ended: a key may have been held since.
    let in_play = righttype::offers::keys_in_play(replayed, hold_state());
    for took in finished {
        let plan = righttype::offers::apply_plan(&took, now, in_play);
        if plan.count {
            crate::stats::record_manual();
            habit_correction(has_thai(&took.original), has_thai(&took.corrected));
        }
        if !plan.here {
            continue;
        }
        let delta =
            took.corrected.chars().count() as isize - took.original.chars().count() as isize;
        ghost_tail_forget();
        if remembers_lines() {
            line_tracker_reset();
        }
        if let (true, Some(after)) = (plan.undo, took.retyped_after.as_deref()) {
            let restore = zeroize::Zeroizing::new(format!("{}{}", took.original.as_str(), after.as_str()));
            let shown = zeroize::Zeroizing::new(format!("{}{}", took.corrected.as_str(), after.as_str()));
            set_undo(shown.chars().count(), &restore, UndoKind::Manual);
            STATE.with(|s| {
                if let Some(undo) = s.borrow_mut().undo.as_mut() {
                    undo.verified_suffix = Some(shown);
                }
            });
        }
        STATE.with(|s| {
            if let Ok(mut st) = s.try_borrow_mut() {
                st.offers.shift_after(delta);
            }
        });
        unsafe { activate_layout(layout_of(&took.corrected)) };
    }
}

use righttype::offers::{GuardDrop, HoldSlot, HoldState, HoldVerdict};

/// The hold of the keys typed while an offer is being taken
/// (`righttype::offers::HoldSlot`: at most one, one per take, its rules are
/// tested without the OS). The hook swallows the typist's keys while it is
/// on; a replay thread types them again, in order, and ends it only when
/// nothing is left. The hook only ever `try_lock`s it, and never injects.
static HOLD: Mutex<HoldSlot> = Mutex::new(HoldSlot::new());
/// Fast atomic mirror of `HoldSlot::is_on()` so the hook thread skips mutex
/// locking and clock queries when no hold is active.
static HOLD_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Hold id that belongs to an in-flight post-"Fix this field" review give-back
/// (0 when none). Distinct from offer takes because `HoldSlot::next_id` starts
/// at 1 and never repeats.
static REVIEW_HOLD_ID: AtomicU64 = AtomicU64::new(0);
/// Set when a key other than the review's own navigation (Left/Right) arrives
/// during a review give-back hold, so `give_back_review` closes the review
/// before held keys replay to the app.
static REVIEW_HOLD_CLOSE: AtomicBool = AtomicBool::new(false);
/// Keys were typed again after a take: what the hook follows per word
/// (recent words, the text kept before the caret, older offers) is no longer
/// in step. The rule: all of it is forgotten, and that take sets no Undo (the
/// app's own Ctrl+Z is there).
static HELD_REPLAYED: AtomicBool = AtomicBool::new(false);

/// One take's claim on the hold; dropping it (the worker is done, failed,
/// timed out, the command never ran) hands the held keys to the replay. It
/// acts only on its own take's hold.
pub struct TakeGuard(u64);

impl TakeGuard {
    /// This take must stop: given up, or its hold was ended by the hook or
    /// is another take's.
    pub fn abandoned(&self) -> bool {
        match HOLD.lock() {
            Ok(slot) => slot.abandoned(self.0),
            Err(_) => true,
        }
    }
}

/// Start holding keys: a take was queued. `None` when a hold exists (a take
/// is in flight, or its keys are still being typed again): that Accept does
/// nothing.
pub fn take_hold_begin() -> Option<TakeGuard> {
    completion_clear();
    let mut slot = HOLD.lock().ok()?;
    let id = slot.begin(Instant::now())?;
    HOLD_ACTIVE.store(true, Ordering::Release);
    Some(TakeGuard(id))
}

/// Start holding keys for a post-"Fix this field" review give-back. Marks the
/// hold id so `hold_intercept` swallows repeated/held `Shift+Backspace` and
/// flags non-review keys to close the review before replay.
pub fn take_hold_begin_review() -> Option<TakeGuard> {
    completion_clear();
    let mut slot = HOLD.lock().ok()?;
    let id = slot.begin(Instant::now())?;
    REVIEW_HOLD_CLOSE.store(false, Ordering::Release);
    REVIEW_HOLD_ID.store(id, Ordering::Release);
    HOLD_ACTIVE.store(true, Ordering::Release);
    Some(TakeGuard(id))
}

/// Whether a non-review key (or Esc) arrived while a review give-back hold was
/// active, requiring the review to close before replaying held keys.
pub fn review_hold_wants_close() -> bool {
    REVIEW_HOLD_CLOSE.load(Ordering::Acquire)
}

/// Type the keys of hold `id` again on a thread of its own (the hook thread
/// never injects, and a hung manual worker cannot hold it up).
fn spawn_replay(id: u64) {
    let started = std::thread::Builder::new()
        .name("righttype-replay".into())
        .spawn(move || replay_loop(id));
    if started.is_err() {
        // No thread: the keyboard must not stay held. The keys are lost.
        if let Ok(mut slot) = HOLD.lock() {
            slot.end(id);
            HOLD_ACTIVE.store(slot.is_on(), Ordering::Release);
        }
        let _ = REVIEW_HOLD_ID.compare_exchange(id, 0, Ordering::Release, Ordering::Relaxed);
    }
}

/// However the replay thread ends (also by a panic): its own hold is ended
/// and any modifier it had pressed is released, so the keyboard is never left
/// held or with a key stuck down.
struct ReplayEnd(u64);

impl Drop for ReplayEnd {
    fn drop(&mut self) {
        crate::manual::release_replay_modifiers();
        let mut slot = HOLD.lock().unwrap_or_else(|e| e.into_inner());
        slot.end(self.0);
        HOLD_ACTIVE.store(slot.is_on(), Ordering::Release);
        let _ = REVIEW_HOLD_ID.compare_exchange(self.0, 0, Ordering::Release, Ordering::Relaxed);
    }
}

/// Drain the held keys and type them, in batches, until nothing is left; the
/// hold ends under the same lock that saw it empty, so no key is lost between
/// the last drain and the end, and none overtakes a held one.
fn replay_loop(id: u64) {
    let _end = ReplayEnd(id);
    loop {
        let mut keys = {
            let Ok(mut slot) = HOLD.lock() else {
                return;
            };
            match slot.next_to_type(id) {
                Some(keys) => keys,
                None => {
                    HOLD_ACTIVE.store(slot.is_on(), Ordering::Release);
                    return;
                }
            }
        };
        // Set first: the first key typed again is handled with this in mind.
        HELD_REPLAYED.store(true, Ordering::SeqCst);
        unsafe { crate::manual::type_held(&keys) };
        for k in &mut keys {
            if let righttype::offers::HeldKey::Char(c) = k {
                *c = '\0';
            }
        }
    }
}

impl Drop for TakeGuard {
    fn drop(&mut self) {
        let step = match HOLD.lock() {
            Ok(mut slot) => {
                let step = slot.guard_dropped(self.0);
                HOLD_ACTIVE.store(slot.is_on(), Ordering::Release);
                step
            }
            Err(_) => GuardDrop::Nothing,
        };
        if step == GuardDrop::Ended {
            let _ =
                REVIEW_HOLD_ID.compare_exchange(self.0, 0, Ordering::Release, Ordering::Relaxed);
        } else if step == GuardDrop::Replay {
            spawn_replay(self.0);
        }
    }
}

/// Whether keys are being held.
#[inline]
pub(crate) fn hold_on() -> bool {
    HOLD_ACTIVE.load(Ordering::Acquire)
}

/// What the hold looks like to the code deciding about Undo, without waiting.
fn hold_state() -> HoldState {
    if !HOLD_ACTIVE.load(Ordering::Acquire) {
        return HoldState::Off;
    }
    HOLD.try_lock()
        .map(|slot| slot.state())
        .unwrap_or(HoldState::Busy)
}

/// Hook thread, for every key of the typist's while a take may be in flight:
/// first the clock (a hung worker cannot keep the keyboard past
/// `HOLD_LONGEST`: the take is abandoned and the replay starts; a replay that
/// has been going twice as long is ended), then the key is kept in order. A
/// lone modifier passes. A character is resolved now (with the Shift and
/// CapsLock it is pressed with) and kept as the character; a chord or a key
/// with no character is kept as the key event. Returns whether to swallow it.
/// Never waits, never injects.
unsafe fn hold_intercept(kb: &KBDLLHOOKSTRUCT, msg: u32) -> bool {
    use righttype::offers::{to_held, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN};
    if !HOLD_ACTIVE.load(Ordering::Acquire) {
        return false;
    }
    let Ok(mut slot) = HOLD.try_lock() else {
        return false;
    };
    let now = Instant::now();
    let Some(hold) = slot.hold_mut() else {
        HOLD_ACTIVE.store(false, Ordering::Release);
        return false;
    };
    let id = hold.id();
    let is_review_hold = REVIEW_HOLD_ID.load(Ordering::Acquire) == id;
    if hold.stuck(now) {
        // The typing again does not end: let the keyboard go.
        slot.end(id);
        HOLD_ACTIVE.store(slot.is_on(), Ordering::Release);
        let _ = REVIEW_HOLD_ID.compare_exchange(id, 0, Ordering::Release, Ordering::Relaxed);
        return false;
    }
    let mut replay = false;
    if hold.expired(now) {
        hold.abandon();
        replay = hold.start_replay();
    }
    let vk = kb.vkCode as u16;
    let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if crate::inject::is_select_injecting() && matches!(vk, 0x10 | 0xA0 | 0xA1) {
        // While an offer take's edit is actively injecting (e.g. Shift+Left
        // selection on the worker thread), FLIP_SHIFT already recorded the
        // typist's physical Shift state above; swallow the raw Shift edge so
        // it cannot release the injector's selection mid-batch.
        drop(slot);
        if replay {
            spawn_replay(id);
        }
        return true;
    }
    let win = is_down(VIRTUAL_KEY(0x5B)) || is_down(VIRTUAL_KEY(0x5C));
    let shift_held = FLIP_SHIFT.with(|h| h.get() != 0);
    let mods = (if is_down(VK_CONTROL) { MOD_CTRL } else { 0 })
        | (if is_down(VK_MENU) { MOD_ALT } else { 0 })
        | (if shift_held { MOD_SHIFT } else { 0 })
        | (if win { MOD_WIN } else { 0 });
    // While a review give-back is in flight, deliberately swallow any held
    // auto-repeat or second Shift+Backspace instead of queueing it in `HOLD`:
    // replaying Shift+Backspace later would either misfire `Action::Flip` once
    // the review closes, or be lost against the still-occupied hold slot.
    // Leaving `VK_BACK` out of `hold` keeps key-up routed through `process()`
    // so `REVIEW_BACK_HELD` and `HELD_KEY` reset cleanly on release.
    if is_review_hold
        && !up
        && vk == VK_BACK.0
        && (mods == MOD_SHIFT || REVIEW_BACK_HELD.with(|b| b.get()))
    {
        REVIEW_BACK_HELD.with(|b| b.set(true));
        HELD_KEY.store(VK_BACK.0, Ordering::Relaxed);
        drop(slot);
        if replay {
            spawn_replay(id);
        }
        return true;
    }
    // Plain Esc while the review has not yet been ended by another held key
    // closes the review and is swallowed rather than leaking Esc to the app.
    if is_review_hold
        && !up
        && vk == VK_ESCAPE.0
        && (mods & (MOD_CTRL | MOD_ALT | MOD_WIN) == 0)
        && !REVIEW_HOLD_CLOSE.load(Ordering::Acquire)
    {
        REVIEW_HOLD_CLOSE.store(true, Ordering::Release);
        drop(slot);
        if replay {
            spawn_replay(id);
        }
        return true;
    }
    // The end of a press that began before the hold went on is not ours.
    let wanted = !(up && !hold.has_down(vk));
    let ch = if wanted && !up && mods & (MOD_CTRL | MOD_ALT | MOD_WIN) == 0 {
        match classify(vk, kb.scanCode as u16, effective_layout()) {
            Some(Key::Char(c)) => Some(c),
            Some(Key::Boundary) if vk == VK_SPACE.0 => Some(' '),
            _ => None,
        }
    } else {
        None
    };
    let held = if wanted {
        to_held(vk, kb.scanCode as u16, kb.flags.0 & 1 != 0, up, mods, ch)
    } else {
        None
    };
    let swallow = match held {
        None => false,
        Some(key) => {
            if is_review_hold && !up {
                let is_review_nav = matches!(
                    &key,
                    righttype::offers::HeldKey::Raw {
                        vk,
                        up: false,
                        mods: 0,
                        ..
                    } if *vk == VK_LEFT.0 || *vk == VK_RIGHT.0
                );
                if !is_review_nav {
                    REVIEW_HOLD_CLOSE.store(true, Ordering::Release);
                }
            }
            match hold.push(key, now) {
                HoldVerdict::Held => {
                    // Sixty-four held: type them again now (the take is given up).
                    if hold.overdue(now) {
                        replay = hold.start_replay() || replay;
                    }
                    true
                }
                HoldVerdict::Release => false,
            }
        }
    };
    drop(slot);
    if replay {
        spawn_replay(id);
    }
    swallow
}

/// CapsLock is on now (for the manual worker).
pub fn caps_is_on() -> bool {
    unsafe { caps_on() }
}

/// Follows what a key did to the text after each held word.
fn offers_track(key: Key) {
    STATE.with(|s| {
        if let Ok(mut st) = s.try_borrow_mut() {
            // Offers end after two minutes, at the next key at the latest.
            st.offers.expire(Instant::now());
            match key {
                Key::Char(_) | Key::Boundary => st.offers.typed(),
                Key::Backspace => st.offers.backspaced(),
                Key::Reset => st.offers.clear(),
            }
        }
    });
}

/// An offer is held for the Accept key: a soft tick, when sounds and the
/// offer sound are on. Never for a secret-shaped word or a password field.
#[inline]
fn feedback_offer(original: &str, corrected: &str) {
    if !(righttype::feedback::audio_click() && righttype::feedback::offer_sound()) {
        return;
    }
    let pw = unsafe { safety::is_password_field() };
    righttype::feedback::dispatch(
        righttype::feedback::FeedbackKind::Offer,
        original,
        corrected,
        pw,
    );
}

/// A counted word in this app changed language (see `habits`).
fn habit_correction(was_thai: bool, now_thai: bool) {
    if let Some(exe) = STATE.with(|s| s.borrow().app_exe.clone()) {
        crate::habits::correct_word(&exe, was_thai, now_thai);
    }
}

fn has_thai(text: &str) -> bool {
    text.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
}

/// Shift+Backspace with no word in progress: flip one more of the recent
/// words back to the other layout (see [`Recent`]). The whole span from that
/// word to the caret is retyped in one injection, and it is one Undo step.
unsafe fn flip_back_recent() {
    // Right after a CapsLock fix, Shift+Backspace is its way back (flipping
    // `Hello` to Thai would be no use).
    if STATE.with(|s| {
        s.borrow().undo.as_ref().is_some_and(|u| {
            matches!(
                u.kind,
                UndoKind::CapsAccident
                    | UndoKind::Spelling
                    | UndoKind::Snippet
                    | UndoKind::Contextual
                    | UndoKind::LookBack
                    | UndoKind::AfterNumber
                    | UndoKind::Name
            )
        })
    }) {
        undo_last_correction();
        return;
    }
    let conv = shown_converter();
    let Some(step) = STATE.with(|s| s.borrow().recent.next_step(conv)) else {
        e2e_trace("flip back: no recent word".to_string());
        diag::note("Shift+Backspace: nothing to flip", &[]);
        // Say so: a press that does nothing looks like one that failed.
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastNothingToFlip));
        return;
    };
    if step.insert.chars().count() + 1 == step.backspaces
        && step.restore.strip_suffix(step.boundary) == Some(step.insert.as_str())
    {
        // Nothing changes on screen (a number, say): just move on to the
        // word before it on the next press.
        let conv = shown_converter();
        STATE.with(|s| s.borrow_mut().recent.commit(conv));
        return;
    }
    // The deleted characters, so a text box that has not caught up with
    // the last keys is not edited (CI, Windows 11 Notepad: the flip read
    // `l;ylfu ` before `8iy[ ` reached the box).
    inject::expect_before_caret(&step.restore);
    if !inject::apply(
        step.backspaces,
        &step.insert,
        Some(boundary_vk(step.boundary)),
    ) {
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
        STATE.with(|s| s.borrow_mut().recent.clear());
        return;
    }
    let conv = shown_converter();
    STATE.with(|s| s.borrow_mut().recent.commit(conv));
    set_undo(
        step.insert.chars().count() + 1,
        &step.restore,
        UndoKind::Manual,
    );
    crate::stats::record_manual();
    // Flipping back a word RightType converted by itself is the clearest
    // "that was a real word" there is.
    if let Some(word) = step.learn.as_deref() {
        if !righttype::safety::is_high_entropy_secret(word) {
            crate::learn::learn_now(word);
        }
        note_rejection();
    }
    habit_correction(step.was_thai, step.now_thai);
    activate_layout(layout_of(&step.newest));
    // Every press says how far back it reached, so the next press is never
    // a guess.
    let more = STATE.with(|s| s.borrow().recent.len()) > step.words;
    if step.reverts {
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastUndo));
    } else if step.words > 1 {
        crate::overlay::show(&righttype::i18n::trf(
            righttype::i18n::T::ToastFlippedWords,
            &[("n", &step.words.to_string())],
        ));
    } else {
        crate::overlay::show(righttype::i18n::tr(if more {
            righttype::i18n::T::ToastFlippedOneMore
        } else {
            righttype::i18n::T::ToastFlippedOneBack
        }));
    }
}

/// How long Shift+Backspace is held before the rest of the run is flipped.
const FLIP_HOLD: Duration = Duration::from_millis(400);

thread_local! {
    /// When Shift+Backspace went down, and whether holding it has acted.
    static FLIP_DOWN: std::cell::Cell<Option<(Instant, bool)>> =
        const { std::cell::Cell::new(None) };
    /// Backspace was swallowed by a review give-back; ignore auto-repeats
    /// until Backspace is released.
    static REVIEW_BACK_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A repeat of a held Shift+Backspace: once it has been held for
/// FLIP_HOLD, flip the rest of the run (once); otherwise nothing.
unsafe fn flip_held_repeat() {
    let held = FLIP_DOWN.with(|f| {
        f.get()
            .filter(|(at, done)| !done && at.elapsed() >= FLIP_HOLD)
            .is_some()
    });
    if held {
        FLIP_DOWN.with(|f| f.set(f.get().map(|(at, _)| (at, true))));
        flip_rest_of_run();
    }
}

/// Shift+Backspace held: flip every word of the run the presses have not
/// reached yet, in one step. Undo (or one more press) puts them back.
unsafe fn flip_rest_of_run() {
    if !STATE.with(|s| s.borrow().buf.current().is_empty()) {
        return;
    }
    let conv = shown_converter();
    let Some(step) = STATE.with(|s| s.borrow().recent.rest_step(conv)) else {
        return;
    };
    e2e_trace(format!("flip: held, {} words", step.words));
    // The deleted characters, so a text box that has not caught up with
    // the last keys is not edited (CI, Windows 11 Notepad: the flip read
    // `l;ylfu ` before `8iy[ ` reached the box).
    inject::expect_before_caret(&step.restore);
    if !inject::apply(
        step.backspaces,
        &step.insert,
        Some(boundary_vk(step.boundary)),
    ) {
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
        STATE.with(|s| s.borrow_mut().recent.clear());
        return;
    }
    let conv = shown_converter();
    STATE.with(|s| s.borrow_mut().recent.commit_rest(conv));
    set_undo(
        step.insert.chars().count() + 1,
        &step.restore,
        UndoKind::Manual,
    );
    crate::stats::record_manual();
    habit_correction(step.was_thai, step.now_thai);
    activate_layout(layout_of(&step.newest));
    crate::overlay::show(&righttype::i18n::trf(
        righttype::i18n::T::ToastFlippedWords,
        &[("n", &step.words.to_string())],
    ));
}

/// The recent words (oldest first, as on screen) and where each is before
/// the caret, for the palette's list. The caller wipes the words.
pub fn recent_words() -> (Vec<String>, Vec<(usize, usize)>) {
    STATE.with(|s| {
        let st = s.borrow();
        (st.recent.words(), st.recent.spans())
    })
}

/// A word as it would be after a flip (the palette shows it).
pub fn flipped(word: &str) -> String {
    shown_converter()(word)
}

/// The palette's "flip these": flip the recent words at `picked` (oldest
/// first) and leave the others, in the window they were typed in.
///
/// # Safety
/// UI (hook) thread.
pub unsafe fn flip_picked(picked: &[usize]) {
    use righttype::i18n::{tr, trf, T};
    let same_window = STATE.with(|s| s.borrow().last_hwnd) == GetForegroundWindow().0 as isize;
    let conv = shown_converter();
    let step = STATE.with(|s| s.borrow().recent.flip_picked(picked, conv));
    let Some(step) = step.filter(|_| same_window) else {
        crate::overlay::show(tr(T::ToastNothingToFlip));
        return;
    };
    // The deleted characters, so a text box that has not caught up with
    // the last keys is not edited (CI, Windows 11 Notepad: the flip read
    // `l;ylfu ` before `8iy[ ` reached the box).
    inject::expect_before_caret(&step.restore);
    if !inject::apply(
        step.backspaces,
        &step.insert,
        Some(boundary_vk(step.boundary)),
    ) {
        crate::overlay::show(tr(T::ErrCorrectionInject));
        STATE.with(|s| s.borrow_mut().recent.clear());
        return;
    }
    // The words on screen are no longer the ones recorded: start afresh.
    STATE.with(|s| s.borrow_mut().recent.clear());
    set_undo(
        step.insert.chars().count() + 1,
        &step.restore,
        UndoKind::Manual,
    );
    crate::stats::record_manual();
    if let Some(word) = step.learn.as_deref() {
        if !righttype::safety::is_high_entropy_secret(word) {
            crate::learn::learn_now(word);
        }
        note_rejection();
    }
    activate_layout(layout_of(&step.newest));
    diag::note(
        "palette: picked recent words flipped",
        &[("words", step.words.into())],
    );
    crate::overlay::show(&trf(
        T::ToastFlippedWords,
        &[("n", &step.words.to_string())],
    ));
}

/// The layout the focused window is typing in, as the conversion layer names it.
unsafe fn current_layout_id() -> Option<LayoutId> {
    policy::flip_layout_id(layout_id(effective_layout()))
}

/// Flip a word as the app shows it. With CapsLock on, English on screen is in
/// the other case from its keys (`L;YLFU` is สวัสดี), and English put back
/// is shown that way too. CapsLock clears the recent words, so its state now
/// is the one they were typed with.
fn convert_shown(word: &str, layout: Option<LayoutId>) -> String {
    let caps = unsafe { caps_on() };
    let keys = policy::shown_with_caps(word, caps);
    policy::shown_with_caps(&auto_convert_with_layout(&keys, layout), caps)
}

/// [`convert_shown`] for the layout in use now. Take it *before* borrowing
/// the recent words: finding the layout reads `STATE`, which they are part
/// of, so asking from inside their callback panics ("already mutably
/// borrowed"), as the e2e run showed.
fn shown_converter() -> impl Fn(&str) -> String + Copy {
    let layout = unsafe { current_layout_id() };
    move |word| convert_shown(word, layout)
}

/// Manual: flip the layout of the word currently in the buffer, in place. A no-op
/// when the buffer is empty (e.g. an auto-repeat after the word was already
/// converted) — the caller swallows the key either way.
unsafe fn convert_last_word() {
    let mut word = STATE.with(|s| s.borrow().buf.current().to_string());
    if word.is_empty() {
        // Right after a boundary: flip the word before it — and, pressed
        // again, the word before that one too (up to `Recent::CAP`).
        flip_back_recent();
        return;
    }

    let backspaces = word.chars().count();
    // The buffer keeps the keys as if CapsLock were off; the app shows them
    // with it.
    let layout = current_layout_id();
    let mut converted = auto_convert_with_layout(&word, layout);
    let changed = converted != word;
    if changed {
        let mut shown = policy::shown_with_caps(&converted, caps_on());
        inject::expect_before_caret(&policy::shown_with_caps(&word, caps_on()));
        let injected = inject::apply(backspaces, &shown, None);
        shown.zeroize();
        if !injected {
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
            word.zeroize();
            converted.zeroize();
            return;
        }
        // The token stays open: the buffer now describes the flipped text, so
        // the typist can carry on and the boundary still sees the whole word.
        // It is theirs now — Auto will not reinterpret it.
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            let learn = st.mark == TokenMark::Converted;
            st.buf.replace(&converted);
            st.mark = TokenMark::Decided { learn };
        });
        let mut shown = policy::shown_with_caps(&word, caps_on());
        set_undo(converted.chars().count(), &shown, UndoKind::Manual);
        shown.zeroize();
        crate::stats::record_manual();
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastFlippedOne));

        // Switch language layout to the one of the converted word
        activate_layout(layout_of(&converted));
    }
    word.zeroize();
    converted.zeroize();
}

/// Zero-Latency Instant Buffer Reversal: batch delete mistyped run with
/// backspaces and atomically re-inject the converted Unicode text across layouts.
unsafe fn execute_instant_buffer_reversal() {
    let action = STATE.with(|s| s.borrow().reversal_buffer.plan_reversal());
    if let Some(action) = action {
        let text = action.text_to_inject;
        let bs = action.backspaces_to_send;
        if bs > 0 || !text.is_empty() {
            crate::inject::inject_reversal(bs, &text);
            activate_layout(layout_of(&text));
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastFlippedOne));
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.reversal_buffer.clear();
                st.buf.clear();
                st.mark = TokenMark::Plain;
                st.owned = None;
                st.undo = None;
            });
            if remembers_lines() {
                line_tracker_reset();
            }
        }
    }
}

/// Put the raw keystrokes back and stop owning the run. Returns `true` if we
/// were owning anything (and therefore handled the key).
unsafe fn withdraw_owned_run() -> bool {
    let run = STATE.with(|s| s.borrow().buf.current().to_string());
    withdraw_owned_run_to(&run)
}

/// The run we own ends in ซ or ฦ where its keys ended in `:` or `?`
/// ([`policy::closing_mark_for_live_run`]): write the mark.
unsafe fn close_live_run_with_mark(word: &str) {
    let Some((old, new)) = STATE.with(|s| {
        let st = s.borrow();
        let owned = st.owned.as_ref()?;
        let new = policy::closing_mark_for_live_run(word, &owned.rendered, dict::thai())?;
        Some((owned.rendered.clone(), new))
    }) else {
        return;
    };
    let delta = render::delta(&old, &new);
    let applied = if delta.is_empty() {
        true
    } else {
        inject::expect_before_caret(&old);
        inject::apply(delta.backspaces, &delta.insert, None)
    };
    if applied {
        STATE.with(|s| {
            if let Some(owned) = s.borrow_mut().owned.as_mut() {
                owned.rendered = new;
            }
        });
    }
}

/// Put `run` (the keys as typed) back in place of the run we own.
unsafe fn withdraw_owned_run_to(run: &str) -> bool {
    let Some(owned) = STATE.with(|s| s.borrow_mut().owned.take()) else {
        return false;
    };
    let shown = policy::shown_with_caps(run, caps_on());
    let delta = render::delta(&owned.rendered, &shown);
    if !delta.is_empty() {
        inject::expect_before_caret(&owned.rendered);
        if !inject::apply(delta.backspaces, &delta.insert, None) {
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
        }
    }
    true
}

/// A run we own has reached a word boundary: keep what is on screen, record it
/// for Undo, and let the Thai layout carry the rest of the sentence. Returns
/// the text now on screen for the run.
///
/// The boundary key itself passes through to the app after this, so the Undo
/// record covers it too — otherwise Undo would delete the boundary plus the
/// last rendered character and leave the first one behind.
unsafe fn anchor_owned_run(run: &str, boundary_vk: u16) -> Option<String> {
    let owned = STATE.with(|s| s.borrow_mut().owned.take())?;
    let mut restore = format!(
        "{}{}",
        policy::shown_with_caps(run, caps_on()),
        boundary_literal(boundary_vk)
    );
    set_undo(
        owned.rendered.chars().count() + 1,
        &restore,
        UndoKind::AutoWord,
    );
    restore.zeroize();
    if caps_on() {
        inject::toggle_capslock();
    }
    crate::stats::record_auto();
    feedback_correction(run, &owned.rendered);
    ledger_rewrite(
        Path::LiveKept,
        Direction::EnglishToThai,
        ending_of(Some(boundary_vk)),
        owned.rendered.chars().count(),
    );
    activate_layout(policy::InputLayout::ThaiKedmanee);
    Some(owned.rendered.clone())
}

/// The layout a piece of text ends in, for switching to after a correction or flip.
fn layout_of(text: &str) -> policy::InputLayout {
    let trailing_thai = text
        .chars()
        .rev()
        .find(|c| !c.is_ascii_punctuation())
        .is_some_and(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
    if trailing_thai {
        policy::InputLayout::ThaiKedmanee
    } else {
        policy::InputLayout::UsQwerty
    }
}

/// Move the screen to the current run's best reading, taking ownership of the
/// run's characters if the reading is not simply "as typed".
///
/// Returns `true` when the triggering key was consumed (we rendered the run
/// ourselves and the key must not also reach the app).
unsafe fn reconcile_run() -> bool {
    reconcile_run_with(|backspaces, text, trailing_vk| inject::apply(backspaces, text, trailing_vk))
}

/// [`reconcile_run`] with the injector supplied, so the partial-failure seam
/// can be exercised without Win32.
unsafe fn reconcile_run_with<F>(apply: F) -> bool
where
    F: FnOnce(usize, &str, Option<u16>) -> bool,
{
    let (run, poisoned, holding) = STATE.with(|s| {
        let st = s.borrow();
        (
            st.buf.current().to_string(),
            st.buf.is_poisoned(),
            st.owned.is_some(),
        )
    });

    // An over-long token is dropped unanalysed; we cannot describe the screen
    // any more, so let go of it rather than editing text we cannot account for.
    if poisoned {
        if holding {
            STATE.with(|s| s.borrow_mut().owned = None);
        }
        return false;
    }
    if !holding && run.is_empty() {
        return false;
    }

    let mut reading = policy::live_reading(&run, holding, dict::english(), dict::thai());

    // The seed-phrase stream guard outranks any reading. Mid-word this only
    // asks whether a seed phrase could be in progress; the completed token is
    // counted once, at its boundary.
    if matches!(reading, policy::Reading::Thai(_)) && STATE.with(|s| s.borrow().seed.guarding()) {
        reading = policy::Reading::AsTyped;
    }
    // A snippet's trigger being typed stays as typed, to be found at its
    // boundary (`;today` spells Thai keys).
    if matches!(reading, policy::Reading::Thai(_)) && !holding {
        let starts = policy::supported_layout_id(layout_id(effective_layout())).is_some_and(|l| {
            SNIPPETS
                .read()
                .is_ok_and(|list| righttype::snippets::starts_a_trigger(&list, &run, l))
        });
        if starts {
            reading = policy::Reading::AsTyped;
        }
    }
    e2e_trace(format!(
        "reconcile run={run:?} holding={holding} -> {reading:?}"
    ));
    match (&reading, holding) {
        (policy::Reading::Thai(_), false) => diag::note(
            "mid-word: shown as Thai",
            &[("typed", Shape::of(&run).into())],
        ),
        (policy::Reading::AsTyped, true) => diag::note(
            "mid-word: back to the keys",
            &[("typed", Shape::of(&run).into())],
        ),
        _ => {}
    }

    let target = match &reading {
        policy::Reading::AsTyped => policy::shown_with_caps(&run, caps_on()),
        policy::Reading::Thai(thai) => thai.clone(),
    };

    // What the app is showing right now. Before we own the run the current key
    // has not reached the app yet, so the screen holds the run minus that key.
    let on_screen = if holding {
        STATE.with(|s| {
            s.borrow()
                .owned
                .as_ref()
                .map(|o| o.rendered.clone())
                .unwrap_or_default()
        })
    } else {
        if matches!(reading, policy::Reading::AsTyped) {
            // Nothing to do and nothing to own: let the key through untouched.
            return false;
        }
        run.chars()
            .take(run.chars().count().saturating_sub(1))
            .collect()
    };

    let delta = render::delta(&on_screen, &target);
    if !delta.is_empty() {
        // Before we own the run the app shows the keys as CapsLock shows them.
        inject::expect_before_caret(&if holding {
            on_screen.clone()
        } else {
            policy::shown_with_caps(&on_screen, caps_on())
        });
        let ok = apply(delta.backspaces, &delta.insert, None);
        inject::clear_expected_before_caret();
        if !ok {
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
            STATE.with(|s| s.borrow_mut().owned = None);
            return false;
        }
    }

    match reading {
        policy::Reading::AsTyped => {
            // The reading was withdrawn: the screen again equals the keystrokes,
            // so the app owns the run once more.
            STATE.with(|s| s.borrow_mut().owned = None);
        }
        policy::Reading::Thai(_) => {
            let anchor = STATE.with(|s| {
                let mut st = s.borrow_mut();
                let stable = st.owned.as_ref().map(|o| o.stable).unwrap_or(0) + 1;
                st.owned = Some(OwnedRun {
                    rendered: target.clone(),
                    stable,
                });
                stable >= policy::COMMIT_HORIZON
            });
            if anchor {
                // Stable long enough to stop second-guessing: hand the rest of
                // the sentence to the Thai layout and release the run.
                //
                // D-009: release the *run*, not the *token*. The buffer is
                // rewritten to what is now on screen, and the native Thai
                // keystrokes that follow extend it, so the boundary still sees
                // the whole word. Clearing it here is what used to leave
                // `กรดดำrent`: the boundary judged only the tail.
                let mut shown = policy::shown_with_caps(&run, caps_on());
                set_undo(target.chars().count(), &shown, UndoKind::AutoMidToken);
                shown.zeroize();
                crate::stats::record_auto();
                feedback_correction(&run, &target);
                ledger_rewrite(
                    Path::LiveKept,
                    Direction::EnglishToThai,
                    Ending::None,
                    target.chars().count(),
                );
                STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    st.owned = None;
                    st.buf.replace(&target);
                    st.mark = TokenMark::Converted;
                });
                activate_layout(policy::InputLayout::ThaiKedmanee);
            }
        }
    }
    true
}

/// The newest key is still in the hook. If the English reading is decisive,
/// replace just the displayed prefix and consume that key exactly once.
unsafe fn correct_live_english() -> bool {
    let candidate = STATE.with(|s| {
        let st = s.borrow();
        if st.mark != TokenMark::Plain || st.seed.guarding() {
            return None;
        }
        let raw = st.buf.current();
        let corrected =
            zeroize::Zeroizing::new(policy::live_english(raw, dict::english(), dict::thai())?);
        let snippet = SNIPPETS.read().ok()?;
        if righttype::snippets::starts_a_trigger(&snippet, raw, policy::InputLayout::ThaiKedmanee) {
            return None;
        }
        Some((
            zeroize::Zeroizing::new(raw.to_string()),
            corrected,
            st.last_hwnd,
            st.last_focus_generation,
        ))
    });
    let Some((raw, corrected, window, generation)) = candidate else {
        return false;
    };
    if installed_layout(policy::InputLayout::UsQwerty).is_none() {
        return false;
    }
    if !commit_live_english_with(&raw, &corrected, |prefix, text| {
        #[cfg(debug_assertions)]
        if std::env::var_os("RIGHTTYPE_E2E_DEFER_LIVE_ENGLISH").is_some() {
            return inject::LiveEdit::Untouched;
        }
        inject::apply_live(prefix, text, window, generation)
    }) {
        return false;
    }
    crate::stats::record_auto();
    feedback_correction(&raw, &corrected);
    e2e_trace("live English committed".to_string());
    activate_layout(policy::InputLayout::UsQwerty);
    true
}

fn commit_live_english_with(
    raw: &str,
    corrected: &str,
    apply: impl FnOnce(&str, &str) -> inject::LiveEdit,
) -> bool {
    let Some((last, _)) = raw.char_indices().next_back() else {
        return false;
    };
    let prefix = &raw[..last];
    match apply(prefix, corrected) {
        inject::LiveEdit::Applied => {}
        inject::LiveEdit::Untouched => {
            STATE.with(|s| s.borrow_mut().mark = TokenMark::DeferredEnglish);
            return false;
        }
        inject::LiveEdit::Uncertain => {
            // The screen might already have changed. Never replay an edit
            // based on these keystrokes.
            STATE.with(|s| s.borrow_mut().buf.discard_token());
            ghost_forget();
            return false;
        }
    }
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.buf.replace(corrected);
        st.mark = TokenMark::LiveEnglish;
    });
    set_undo(corrected.chars().count(), raw, UndoKind::AutoMidToken);
    true
}

/// Inject a completed `word` after the caller's stream and detection guards pass.
/// `boundary_vk` is the separator that completed the word, re-emitted after the
/// correction. Since D-008 the in-flight path renders through
/// [`reconcile_run`] instead, so this is the boundary path only. Returns `true`
/// if a correction was injected (caller swallows the triggering key).
unsafe fn maybe_correct(
    word: &str,
    boundary_vk: Option<u16>,
    d: righttype::detect::Detection,
    verify_text: bool,
) -> bool {
    let (window, generation) = STATE.with(|s| {
        let st = s.borrow();
        (st.last_hwnd, st.last_focus_generation)
    });
    maybe_correct_with(word, boundary_vk, d, |backspaces, text, trailing_vk| {
        let shown = zeroize::Zeroizing::new(policy::shown_with_caps(word, caps_on()));
        if verify_text {
            inject::apply_live(&shown, text, window, generation) == inject::LiveEdit::Applied
        } else {
            if trailing_vk.is_some() {
                inject::expect_before_caret(&shown);
            } else {
                inject::clear_expected_before_caret();
            }
            inject::apply(backspaces, text, trailing_vk)
        }
    })
}

unsafe fn maybe_correct_with<F>(
    word: &str,
    boundary_vk: Option<u16>,
    d: righttype::detect::Detection,
    apply: F,
) -> bool
where
    F: FnOnce(usize, &str, Option<u16>) -> bool,
{
    // Every token character reached the app (the separator itself was
    // swallowed), so delete exactly `word.len()`. The `None` case is kept for
    // callers that swallowed the triggering character before it landed.
    let backspaces = word.chars().count() - usize::from(boundary_vk.is_none());
    let mut corrected = d.corrected;
    if !apply(backspaces, &corrected, boundary_vk) {
        crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ErrCorrectionInject));
        corrected.zeroize();
        return false;
    }

    // Undo target: retype the original word plus the boundary it would have
    // gotten anyway (the boundary keystroke itself never reached the app).
    // With CapsLock on the app showed the keys in the other case.
    let mut shown = policy::shown_with_caps(word, caps_on());
    let mut restore = match boundary_vk {
        Some(vk) => format!("{shown}{}", boundary_literal(vk)),
        None => shown.clone(),
    };
    shown.zeroize();
    set_undo(
        corrected.chars().count() + usize::from(boundary_vk.is_some()),
        &restore,
        UndoKind::AutoWord,
    );
    crate::stats::record_auto();
    feedback_correction(word, &corrected);
    ledger_rewrite(
        Path::Boundary,
        if has_thai(&corrected) {
            Direction::EnglishToThai
        } else {
            Direction::ThaiToEnglish
        },
        ending_of(boundary_vk),
        word.chars().count(),
    );
    restore.zeroize();

    // Switch to whichever language the word ends in, so the rest of the sentence
    // types natively — same idea as the live Thai path, now for the EN direction.
    let next_layout = layout_of(&corrected);
    corrected.zeroize();
    activate_layout(next_layout);
    true
}

/// Translate a raw key into a [`Key`] for the buffer, or `None` to ignore it.
unsafe fn classify(vk: u16, scan: u16, layout: HKL) -> Option<Key> {
    if is_modifier(vk) {
        return None;
    }
    // Any Ctrl/Alt chord is a command, not text: drop the in-progress word.
    if is_down(VK_CONTROL) || is_down(VK_MENU) {
        return Some(Key::Reset);
    }
    if vk == VK_BACK.0 {
        return Some(Key::Backspace);
    }
    // Characters sent as Unicode packets (remote tools, test drivers): taken
    // only for RightType's own windows. Elsewhere they are what a password
    // manager's auto-type looks like.
    if vk == VK_PACKET.0 && (debug_e2e_accepts_injected() || foreground_is_own()) {
        return char::from_u32(scan as u32).map(Key::Char);
    }
    if vk == VK_SPACE.0 || vk == VK_RETURN.0 || vk == VK_TAB.0 {
        return Some(Key::Boundary);
    }
    // Navigation / editing keys move the caret: the buffered word is no longer
    // contiguous with what we'd correct, so discard it.
    if matches!(
        vk,
        v if v == VK_ESCAPE.0
            || v == VK_LEFT.0
            || v == VK_RIGHT.0
            || v == VK_UP.0
            || v == VK_DOWN.0
            || v == VK_HOME.0
            || v == VK_END.0
            || v == VK_PRIOR.0
            || v == VK_NEXT.0
            || v == VK_DELETE.0
            || v == VK_INSERT.0
    ) {
        return Some(Key::Reset);
    }
    translate_in_layout(vk, scan, layout).map(Key::Char)
}

/// The character the keystroke means, using the foreground layout and the
/// live Shift state — as if CapsLock were off. With CapsLock left on the
/// English layout shows `L;YLFU`, but the keys are the ones for สวัสดี; text
/// put back "as typed" is shown with CapsLock again
/// ([`policy::shown_with_caps`]).
unsafe fn translate(vk: u16, scan: u16) -> Option<char> {
    translate_in_layout(vk, scan, effective_layout())
}

unsafe fn translate_in_layout(vk: u16, scan: u16, hkl: HKL) -> Option<char> {
    let mut state = [0u8; 256];
    let shift = if HOLD_ACTIVE.load(Ordering::Acquire) || INJECTING.load(Ordering::Acquire) {
        FLIP_SHIFT.with(|h| h.get() != 0)
    } else {
        is_down(VK_SHIFT)
    };
    if shift {
        state[VK_SHIFT.0 as usize] = 0x80;
    }

    let mut out = [0u16; 8];
    let n = ToUnicodeEx(vk as u32, scan as u32, &state, &mut out, 0, hkl);
    if n == 1 {
        char::from_u32(out[0] as u32).filter(|c| !c.is_control())
    } else {
        // 0 = no mapping (e.g. F-keys / modifiers), -1 = dead key, >1 = ligature.
        None
    }
}

/// Drop the buffered word if the focused window or keyboard layout changed since
/// the previous key — the buffer only describes one editing context at a time.
unsafe fn sync_context() -> (zeroize::Zeroizing<Vec<char>>, HKL) {
    let hwnd = GetForegroundWindow();
    let tid = GetWindowThreadProcessId(hwnd, None);
    let hwnd_i = hwnd.0 as isize;

    // A layout-switch request is asynchronous. Never wait for it inside the
    // global low-level hook: a slow target window used to add up to 50 ms of
    // latency to the next physical key. While our own request is in flight the
    // context is already on the requested layout (see `effective_layout`);
    // once it lands it is confirmed, and if the app ignores it past the grace
    // period we resync `last_hkl` to the real layout without treating it as a
    // manual user layout switch that would wipe the current token buffer.
    let actual = GetKeyboardLayout(tid).0 as isize;
    let focus_generation = crate::focus::generation();
    let mut queued = zeroize::Zeroizing::new(Vec::new());
    let hkl_i = STATE.with(|s| {
        let mut st = s.borrow_mut();
        match st.pending_hkl {
            Some(p) if !p.belongs_to(hwnd_i, focus_generation) => {
                st.pending_hkl = None;
                ENGINE.with(|engine| engine.borrow_mut().quenching.cancel());
                actual
            }
            Some(p) => {
                if p.hkl == actual {
                    *queued = ENGINE.with(|e| e.borrow_mut().quenching.acknowledge_os_layout());
                } else {
                    let expired = ENGINE.with(|e| e.borrow_mut().quenching.check_timeout());
                    if let Some(raw) = expired {
                        *queued = raw;
                    } else if p.since.elapsed() < PENDING_LAYOUT_GRACE {
                        return p.hkl;
                    }
                }
                st.pending_hkl = None;
                if p.hkl != actual && st.last_hkl == p.hkl {
                    st.last_hkl = actual;
                }
                actual
            }
            None => actual,
        }
    });

    let mut undo_switch = None;
    let (window_changed, focus_moved, context_changed) = STATE.with(|s| {
        let mut st = s.borrow_mut();
        let changed = st.last_hwnd != hwnd_i;
        let lang_changed = st.last_hkl != hkl_i;
        // A switch the typist did not mean: it came with a shortcut
        // (Ctrl/Alt + Shift + a key), not on its own, and was not ours.
        if lang_changed && st.pending_hkl.is_none() && st.last_hwnd == hwnd_i && guards_switch() {
            let came_with = SHORTCUT.with(|c| c.get()).filter(|(at, before)| {
                at.elapsed() < SHORTCUT_SWITCH_WINDOW && *before == st.last_hkl
            });
            if let Some((_, before)) = came_with {
                undo_switch = Some(HKL(before as *mut _));
            }
        }
        let mut focus_changed = st.last_focus_generation != focus_generation;
        // A slow app can answer the focus question long after the move (CI:
        // 15 s). When the context was already reset after the move happened
        // (the window or keyboard changed since), the keys typed since are
        // in the new field: dropping them then stranded the first letter
        // (`lวัสดี`).
        if focus_changed
            && !changed
            && !lang_changed
            && crate::focus::moved_at().is_some_and(|at| at < st.context_since)
        {
            e2e_trace("focus answer came late: the run already started after the move".into());
            st.last_focus_generation = focus_generation;
            focus_changed = false;
        }
        let context_changed = changed || lang_changed || focus_changed;
        if context_changed {
            e2e_trace(format!(
                "context changed: window={changed} layout={lang_changed} ({:X} -> {hkl_i:X}) focus={focus_changed}",
                st.last_hkl
            ));
            // A layout switch alone must NOT drop the pending Undo: it is
            // usually our own correction switching the layout, and the very
            // next keypress (e.g. the Undo hotkey itself) would otherwise
            // erase the record it is about to use. Window/focus changes are
            // genuine context loss.
            diag::note(
                "context changed",
                &[
                    ("window", changed.into()),
                    ("layout", lang_changed.into()),
                    ("layout_id", ((hkl_i as u64 & 0xFFFF) as i64).into()),
                    ("field", focus_changed.into()),
                ],
            );
            if changed || focus_changed {
                st.undo = None;
                // A CapsLock press that began elsewhere is not this field's.
                caps_reset();
                if remembers_lines() {
                    line_tracker_reset();
                }
            }
            st.buf.clear();
            st.owned = None;
            st.mark = TokenMark::Plain;
            st.seed.reset();
            st.recent.clear();
            st.offers.clear();
            st.live_hint = None;
            st.bracket_tracker.reset();
            st.reversal_buffer.clear();
            ghost_tail_forget();
            st.last_hwnd = hwnd_i;
            st.last_hkl = hkl_i;
            st.last_focus_generation = focus_generation;
            st.context_since = Instant::now();
        }
        (changed, focus_changed, context_changed)
    });
    if context_changed {
        completion_clear();
    }
    if let Some(before) = undo_switch {
        // The exact keyboard that was left, not just its language: Kedmanee
        // to Pattachote, or US to Dvorak, is a switch within one language.
        if request_hkl(before) {
            trace_note("language switch with a shortcut: undone");
            crate::overlay::show(righttype::i18n::tr(righttype::i18n::T::ToastSwitchUndone));
        }
    }
    // Re-evaluate the (heavier) app blacklist only when the window changed.
    if window_changed {
        let exe = safety::foreground_exe(hwnd);
        // Unknown process identity is not evidence that a context is safe.
        let blacklisted = exe.as_deref().map_or(true, safety::is_blacklisted_name);
        if let Some(exe) = exe.as_deref() {
            crate::apps::note_typing_in(exe);
        }
        diag::note_app(
            exe.as_deref().unwrap_or("?"),
            crate::habits::focused_class().as_deref().unwrap_or("?"),
        );
        if blacklisted {
            diag::note("app is protected: RightType stays out", &[]);
        }
        let title = {
            let mut buf = [0u16; 512];
            let len = windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, &mut buf);
            if len > 0 {
                String::from_utf16_lossy(&buf[..len as usize])
            } else {
                String::new()
            }
        };
        let is_sheets = righttype::compat::is_google_sheets(&title);
        ENGINE.with(|e| {
            e.borrow_mut().domain.update_focus_l1_l2(exe.as_deref().unwrap_or(""), &title);
        });
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.sensitive_app = blacklisted;
            st.app_exe = exe;
            st.google_sheets = is_sheets;
        });
    } else if focus_moved {
        let title = {
            let mut buf = [0u16; 512];
            let len = windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, &mut buf);
            if len > 0 {
                String::from_utf16_lossy(&buf[..len as usize])
            } else {
                String::new()
            }
        };
        let is_sheets = righttype::compat::is_google_sheets(&title);
        let exe = STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.google_sheets = is_sheets;
            st.app_exe.clone()
        });
        ENGINE.with(|e| {
            e.borrow_mut()
                .domain
                .update_focus_l1_l2(exe.as_deref().unwrap_or(""), &title);
        });
    }
    (queued, HKL(hkl_i as _))
}

/// The layout the focused app is typing in *now*: our own switch request while
/// it is in flight, otherwise what Windows reports.
///
/// The target app handles the posted `WM_INPUTLANGCHANGEREQUEST` before the
/// next keystroke's input message (posted messages are retrieved first), so a
/// key pressed right after an anchor already produces Thai there, while
/// `GetKeyboardLayout` can still say English for a moment. Translating with
/// the stale answer put Latin letters in a buffer describing Thai text.
unsafe fn effective_layout() -> HKL {
    let hwnd = GetForegroundWindow();
    let actual = GetKeyboardLayout(GetWindowThreadProcessId(hwnd, None));
    let focus_generation = crate::focus::generation();
    match STATE.with(|s| s.borrow().pending_hkl) {
        Some(p)
            if p.belongs_to(hwnd.0 as isize, focus_generation)
                && p.hkl != actual.0 as isize
                && p.since.elapsed() < PENDING_LAYOUT_GRACE =>
        {
            HKL(p.hkl as _)
        }
        _ => actual,
    }
}

/// The keyboard layout (HKL) of whatever window currently has focus.
unsafe fn foreground_layout() -> HKL {
    let hwnd = GetForegroundWindow();
    let tid = GetWindowThreadProcessId(hwnd, None);
    GetKeyboardLayout(tid)
}

#[cfg(test)]
mod tests {
    use super::{
        caps_gate, caps_is_repeat, replay_unscheduled, shown_converter, skipped_release_ends_press,
        Mode, OwnedRun, STATE,
    };

    #[test]
    fn a_backspace_into_the_last_rewrite_is_counted_once() {
        use super::*;
        let word = |ending| {
            let c = ledger_cause(Path::Boundary, Direction::EnglishToThai, ending, 4);
            LAST_REWRITE.with(|l| l.set(Some((c, Instant::now()))));
            REWRITE_BS_SKIP.with(|s| s.set(u8::from(ending != Ending::None)));
            c
        };
        // Ended by a Space: the first Backspace only takes the Space off.
        let c = word(Ending::Space);
        assert_eq!(watch_rewrite(Key::Backspace), None);
        assert_eq!(watch_rewrite(Key::Backspace), Some(c));
        assert_eq!(watch_rewrite(Key::Backspace), None, "once per rewrite");
        // Typing in between closes the watch.
        word(Ending::Space);
        assert_eq!(watch_rewrite(Key::Backspace), None);
        assert_eq!(watch_rewrite(Key::Char('a')), None);
        assert_eq!(watch_rewrite(Key::Backspace), None);
        // No ending to take off: the first Backspace is already inside.
        let c = word(Ending::None);
        assert_eq!(watch_rewrite(Key::Backspace), Some(c));
        // Too late (past the Undo window).
        let c = word(Ending::None);
        LAST_REWRITE.with(|l| {
            l.set(Some((c, Instant::now() - Duration::from_secs(31))));
        });
        assert_eq!(watch_rewrite(Key::Backspace), None);
    }

    use righttype::detect::{Confidence, Detection, Evidence};

    #[test]
    fn a_pending_layout_belongs_only_to_the_field_that_requested_it() {
        let request = super::PendingLayout {
            hkl: 1,
            since: std::time::Instant::now(),
            window: 42,
            focus_generation: 7,
        };
        assert!(request.belongs_to(42, 7));
        assert!(!request.belongs_to(42, 8));
        assert!(!request.belongs_to(43, 7));
    }

    #[test]
    fn live_english_replaces_only_the_landed_prefix_and_arms_mid_token_undo() {
        let committed =
            super::commit_live_english_with("้ำสสน", "hello", |prefix, text| {
                assert_eq!(prefix, "้ำสส");
                assert_eq!(text, "hello");
                crate::inject::LiveEdit::Applied
            });
        assert!(committed);
        STATE.with(|state| {
            let state = state.borrow();
            assert_eq!(state.buf.current(), "hello");
            assert!(state.mark == super::TokenMark::LiveEnglish);
            let undo = state.undo.as_ref().unwrap();
            assert_eq!(undo.injected_len, 5);
            assert_eq!(undo.restore_text, "้ำสสน");
            assert!(matches!(undo.kind, super::UndoKind::AutoMidToken));
        });
    }

    #[test]
    fn live_english_boundary_promotes_mid_token_undo_to_auto_word() {
        let committed =
            super::commit_live_english_with("แนพพำแะ", "correct", |prefix, text| {
                assert_eq!(prefix, "แนพพำแ");
                assert_eq!(text, "correct");
                crate::inject::LiveEdit::Applied
            });
        assert!(committed);
        STATE.with(|state| {
            let state = state.borrow();
            assert!(state.mark == super::TokenMark::LiveEnglish);
            assert!(state
                .undo
                .as_ref()
                .is_some_and(|u| u.kind == super::UndoKind::AutoMidToken));
        });
        super::promote_live_english_undo_on_boundary(super::VK_SPACE.0);
        STATE.with(|state| {
            let state = state.borrow();
            let undo = state.undo.as_ref().unwrap();
            assert_eq!(undo.injected_len, 8);
            assert_eq!(undo.restore_text, "แนพพำแะ ");
            assert!(matches!(undo.kind, super::UndoKind::AutoWord));
        });
    }

    #[test]
    fn untouched_live_english_attempt_keeps_the_word_for_its_boundary() {
        use righttype::buffer::Key;
        STATE.with(|state| state.borrow_mut().buf.replace("้ำสสน"));
        assert!(!super::commit_live_english_with(
            "้ำสสน",
            "hello",
            |_, _| crate::inject::LiveEdit::Untouched
        ));
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            assert!(state.mark == super::TokenMark::DeferredEnglish);
            assert_eq!(state.buf.observe(Key::Boundary).as_deref(), Some("้ำสสน"));
        });
    }

    #[test]
    fn uncertain_live_english_edit_disarms_the_entire_token() {
        let committed = super::commit_live_english_with("้ำสสน", "hello", |_, _| {
            crate::inject::LiveEdit::Uncertain
        });
        assert!(!committed);
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            assert!(state.undo.is_none());
            assert!(state.pending_hkl.is_none());
            assert!(state.buf.is_poisoned());
            state.buf.observe(righttype::buffer::Key::Char('น'));
            assert!(state
                .buf
                .observe(righttype::buffer::Key::Boundary)
                .is_none());
            assert!(!state.buf.is_poisoned());
        });
    }

    #[test]
    fn caps_down_is_a_repeat_only_while_a_press_is_going() {
        assert!(caps_is_repeat(true, true, true)); // held, machine pressed
        assert!(!caps_is_repeat(false, true, true)); // first down
        assert!(!caps_is_repeat(false, true, false));
        // Held flag stuck from a release the hook never saw, machine idle:
        // the down is a fresh press.
        assert!(!caps_is_repeat(true, true, false));
        assert!(!caps_is_repeat(true, false, true)); // a release
    }

    #[test]
    fn a_skipped_capslock_release_ends_the_press() {
        // A release that read as ours (sent while we were sending keys)
        // during a press: forget it, so the hold timer does not fire.
        assert!(skipped_release_ends_press(0x14, true, false, true));
        // Our own tagged CapsLock (the hold's toggle) does not.
        assert!(!skipped_release_ends_press(0x14, true, true, true));
        assert!(!skipped_release_ends_press(0x14, false, false, true)); // a down
        assert!(!skipped_release_ends_press(0x14, true, false, false)); // no press
        assert!(!skipped_release_ends_press(0x4B, true, false, true)); // not Caps
    }

    #[test]
    fn capslock_with_ctrl_alt_or_win_is_never_the_language_key() {
        assert!(caps_gate(true, true, false, false, true, false));
        assert!(!caps_gate(true, true, false, false, true, true)); // chord
        assert!(!caps_gate(false, true, false, false, true, false)); // disabled
        assert!(!caps_gate(true, false, false, false, true, false)); // mode off
        assert!(!caps_gate(true, true, true, false, true, false)); // blocked app
        assert!(!caps_gate(true, true, false, true, true, false)); // full screen
        assert!(!caps_gate(true, true, false, false, false, false)); // off in app
    }

    /// Without a timer the rolled-over keys come out at once, in order, and
    /// nothing stays queued (a queued key makes the hook swallow every key).
    #[test]
    fn replay_queue_without_a_timer_is_emptied_at_once() {
        let mut q = vec![(0x4B, false), (0x4A, true)];
        assert_eq!(
            replay_unscheduled(&mut q, 0),
            vec![(0x4B, false), (0x4A, true)]
        );
        assert!(q.is_empty());
        let mut q = vec![(0x4B, false)];
        assert!(replay_unscheduled(&mut q, 7).is_empty());
        assert_eq!(q, vec![(0x4B, false)]);
    }

    /// The recent words call the converter while `STATE` is borrowed for
    /// writing. It must not read `STATE` itself: it did, and the app died with
    /// "already mutably borrowed" (the e2e run on PR #26).
    #[test]
    fn the_flip_converter_does_not_touch_state_while_it_is_borrowed() {
        let convert = shown_converter();
        STATE.with(|s| {
            let _held = s.borrow_mut();
            let _ = convert("l;ylfu");
            let _ = convert(".");
        });
    }

    #[test]
    fn mode_cycle_is_manual_auto_suggest() {
        assert_eq!(Mode::Manual.next(), Mode::Auto);
        assert_eq!(Mode::Auto.next(), Mode::Suggest);
        assert_eq!(Mode::Suggest.next(), Mode::Manual);
    }

    /// A failed injection while we own a run must let go of it. Keeping
    /// ownership would leave the next keystroke diffing against text we were
    /// never able to put on screen, and every edit after that would be
    /// computed from a screen state that does not exist.
    #[test]
    fn failed_reconcile_injection_releases_ownership() {
        use righttype::buffer::Key;

        STATE.with(|state| {
            let mut st = state.borrow_mut();
            st.buf.clear();
            for c in "l;ylfu".chars() {
                st.buf.observe(Key::Char(c));
            }
            // Own the run, but with nothing yet rendered, so the reconciler has
            // a non-empty delta and must call the injector.
            st.owned = Some(OwnedRun {
                rendered: String::new(),
                stable: 1,
            });
        });
        let stats_before = crate::stats::snapshot();

        let consumed = unsafe { super::reconcile_run_with(|_backspaces, _text, _vk| false) };

        assert!(!consumed, "a failed injection must not swallow the key");
        STATE.with(|state| {
            assert!(
                state.borrow().owned.is_none(),
                "ownership must be released when the screen could not be updated"
            );
        });
        assert_eq!(crate::stats::snapshot(), stats_before);
        STATE.with(|state| state.borrow_mut().buf.clear());
    }

    #[test]
    fn failed_auto_injection_has_no_success_side_effects() {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.undo = None;
            state.pending_hkl = None;
            state.owned = None;
        });
        let stats_before = crate::stats::snapshot();
        let detection = Detection {
            corrected: "สวัสดี".to_string(),
            confidence: Confidence::High,
            evidence: Evidence::ExactDictionary,
        };

        let committed = unsafe {
            super::maybe_correct_with(
                "l;ylfu",
                Some(0x20),
                detection,
                |_backspaces, _text, _vk| false,
            )
        };

        assert!(!committed);
        assert_eq!(crate::stats::snapshot(), stats_before);
        STATE.with(|state| {
            let state = state.borrow();
            assert!(state.undo.is_none());
            assert!(state.pending_hkl.is_none());
        });
    }

    #[test]
    fn auto_bracket_toggle_and_state_wiring() {
        super::set_auto_bracket(false);
        assert!(!super::auto_bracket());

        super::set_auto_bracket(true);
        assert!(super::auto_bracket());

        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.bracket_tracker.reset();
            assert_eq!(st.bracket_tracker.depth(), 0);
            let action = st.bracket_tracker.on_char('(');
            assert_eq!(action, righttype::bracket::BracketAction::InjectPair { close: ')' });
            assert_eq!(st.bracket_tracker.depth(), 1);
            st.bracket_tracker.reset();
            assert_eq!(st.bracket_tracker.depth(), 0);
        });

        super::set_auto_bracket(false);
    }

    #[test]
    fn reversal_buffer_state_wiring() {
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.reversal_buffer.clear();
            assert_eq!(st.reversal_buffer.len(), 0);
            st.reversal_buffer.push('a', righttype::reversal::Layout::English);
            assert_eq!(st.reversal_buffer.len(), 1);
            let plan = st.reversal_buffer.plan_reversal().unwrap();
            assert_eq!(plan.backspaces_to_send, 1);
            st.reversal_buffer.clear();
            assert_eq!(st.reversal_buffer.len(), 0);
        });
    }

    #[test]
    fn classify_modifiers_return_none_and_do_not_reset() {
        unsafe {
            assert_eq!(super::classify(windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None);
            assert_eq!(super::classify(0xA2, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None); // VK_LCONTROL
            assert_eq!(super::classify(0xA3, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None); // VK_RCONTROL
            assert_eq!(super::classify(windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU.0, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None);
            assert_eq!(super::classify(0xA4, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None); // VK_LMENU
            assert_eq!(super::classify(0xA5, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None); // VK_RMENU
            assert_eq!(super::classify(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None);
            assert_eq!(super::classify(0xA0, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None); // VK_LSHIFT
            assert_eq!(super::classify(0xA1, 0, windows::Win32::UI::Input::KeyboardAndMouse::HKL::default()), None); // VK_RSHIFT
        }
    }
    #[test]
    fn entropy_shield_quarantines_hook_state() {
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.buf.clear();
            st.reversal_buffer.clear();
            st.recent.clear();

            let secret = "w9#Xk$7mP!2zLq@8vB";
            for c in secret.chars() {
                st.buf.observe(righttype::buffer::Key::Char(c));
                let current = st.buf.current();
                if !current.is_empty() && righttype::safety::is_high_entropy_secret(current) {
                    st.buf.discard_token();
                    st.reversal_buffer.clear();
                    st.recent.clear();
                    st.undo = None;
                    st.offers.clear();
                    st.live_hint = None;
                    break;
                }
            }

            assert!(st.buf.is_poisoned());
            assert_eq!(st.buf.current(), "");
            assert_eq!(st.reversal_buffer.len(), 0);
            assert_eq!(st.recent.len(), 0);
            assert!(st.undo.is_none());

            let boundary_res = st.buf.observe(righttype::buffer::Key::Boundary);
            assert_eq!(boundary_res, None);
        });
    }

    #[test]
    fn per_key_completion_check_stays_small_when_no_completion() {
        use righttype::buffer::Key;
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        let _lock = super::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = righttype::dict::english().has_extension("warm");
        let _ = righttype::dict::thai().has_extension("warm");
        super::set_completes_thai(true);
        super::INJECTING.store(false, Ordering::SeqCst);
        super::HELD_REPLAYED.store(false, Ordering::SeqCst);
        super::WORKER_TOOK_PENDING.store(false, Ordering::SeqCst);
        super::completion_clear();
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.sensitive_app = false;
            st.app_exe = None;
            st.google_sheets = false;
            st.owned = None;
            st.live_hint = None;
            st.mark = super::TokenMark::Plain;
            st.buf.clear();
            for c in "xxxxxxxxxx".chars() {
                st.buf.observe(Key::Char(c));
            }
        });

        let started = Instant::now();
        for _ in 0..10_000 {
            super::offer_completion_step(
                Key::Char('x'),
                None,
                Some(righttype::policy::InputLayout::UsQwerty),
            );
        }
        let elapsed = started.elapsed();
        assert!(
            super::COMPLETION.with(|c| c.borrow().is_none()),
            "non-completing run must not offer a completion"
        );
        assert!(
            elapsed < Duration::from_millis(250),
            "10k per-key completion checks took {:?}",
            elapsed
        );
        STATE.with(|s| s.borrow_mut().buf.clear());
    }

    #[test]
    fn completion_does_not_run_while_hold_or_replay_or_injection_is_active() {
        use righttype::buffer::Key;
        use std::sync::atomic::Ordering;

        let _lock = super::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = righttype::dict::thai().has_extension("warm");
        super::set_completes_thai(true);
        super::INJECTING.store(false, Ordering::SeqCst);
        super::HELD_REPLAYED.store(false, Ordering::SeqCst);
        super::WORKER_TOOK_PENDING.store(false, Ordering::SeqCst);
        super::completion_clear();
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.sensitive_app = false;
            st.app_exe = None;
            st.google_sheets = false;
            st.owned = None;
            st.live_hint = None;
            st.mark = super::TokenMark::Plain;
            st.buf.clear();
            for c in "ประชาสัม".chars() {
                st.buf.observe(Key::Char(c));
            }
        });

        // Baseline: with no hold active, the prefix offers "พันธ์".
        super::offer_completion_step(
            Key::Char('ม'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert_eq!(
            super::COMPLETION.with(|c| c.borrow().as_ref().map(|o| o.rest.clone())).as_deref(),
            Some("พันธ์")
        );

        // Starting a hold clears any open completion and blocks new completion work.
        let guard = super::take_hold_begin().expect("hold begins");
        assert!(super::hold_on());
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));
        super::offer_completion_step(
            Key::Char('ม'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert!(
            super::COMPLETION.with(|c| c.borrow().is_none()),
            "nothing may run while a key hold is active"
        );
        drop(guard);
        assert!(!super::hold_on());

        // Also blocked while INJECTING, HELD_REPLAYED, or WORKER_TOOK_PENDING is active.
        super::INJECTING.store(true, Ordering::SeqCst);
        super::offer_completion_step(
            Key::Char('ม'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));
        super::INJECTING.store(false, Ordering::SeqCst);

        super::HELD_REPLAYED.store(true, Ordering::SeqCst);
        super::offer_completion_step(
            Key::Char('ม'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));
        super::HELD_REPLAYED.store(false, Ordering::SeqCst);

        super::WORKER_TOOK_PENDING.store(true, Ordering::SeqCst);
        super::offer_completion_step(
            Key::Char('ม'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));
        super::WORKER_TOOK_PENDING.store(false, Ordering::SeqCst);

        STATE.with(|s| s.borrow_mut().buf.clear());
    }

    #[test]
    fn completion_window_matches_offer_pill_visibility() {
        assert_eq!(
            super::COMPLETION_OPEN,
            std::time::Duration::from_millis(crate::overlay::OFFER_MS as u64)
        );
    }

    #[test]
    fn typing_on_below_five_chars_left_drops_completion() {
        use righttype::buffer::Key;
        use std::sync::atomic::Ordering;

        let _lock = super::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = righttype::dict::thai().has_extension("warm");
        super::set_completes_thai(true);
        super::INJECTING.store(false, Ordering::SeqCst);
        super::HELD_REPLAYED.store(false, Ordering::SeqCst);
        super::WORKER_TOOK_PENDING.store(false, Ordering::SeqCst);
        super::completion_clear();
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.sensitive_app = false;
            st.app_exe = None;
            st.google_sheets = false;
            st.owned = None;
            st.live_hint = None;
            st.mark = super::TokenMark::Plain;
            st.buf.clear();
            for c in "ประชาสั".chars() {
                st.buf.observe(Key::Char(c));
            }
        });

        // 6 chars left -> offers "มพันธ์".
        super::offer_completion_step(
            Key::Char('ั'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        let prev = super::COMPLETION.with(|c| c.borrow_mut().take());
        assert_eq!(prev.as_ref().map(|o| o.rest.as_str()), Some("มพันธ์"));

        // Typing 'ม' leaves 5 chars -> shrinks to "พันธ์".
        STATE.with(|s| s.borrow_mut().buf.observe(Key::Char('ม')));
        super::offer_completion_step(
            Key::Char('ม'),
            prev,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        let prev = super::COMPLETION.with(|c| c.borrow_mut().take());
        assert_eq!(prev.as_ref().map(|o| o.rest.as_str()), Some("พันธ์"));

        // Typing 'พ' leaves 4 chars (< 5) -> must drop the completion.
        STATE.with(|s| s.borrow_mut().buf.observe(Key::Char('พ')));
        super::offer_completion_step(
            Key::Char('พ'),
            prev,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert!(
            super::COMPLETION.with(|c| c.borrow().is_none()),
            "completion must drop once fewer than 5 characters remain"
        );

        STATE.with(|s| s.borrow_mut().buf.clear());
    }

    #[test]
    fn completion_guards_block_inline_apps_uppercase_and_contended_snippets() {
        use righttype::buffer::Key;
        use std::sync::atomic::Ordering;

        let _lock = super::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = righttype::dict::thai().has_extension("warm");
        let _ = righttype::dict::english().has_extension("warm");
        super::set_completes_thai(true);
        super::INJECTING.store(false, Ordering::SeqCst);
        super::HELD_REPLAYED.store(false, Ordering::SeqCst);
        super::WORKER_TOOK_PENDING.store(false, Ordering::SeqCst);
        super::completion_clear();

        let reset = |word: &str, exe: Option<&str>, sheets: bool| {
            super::completion_clear();
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.sensitive_app = false;
                st.app_exe = exe.map(str::to_string);
                st.google_sheets = sheets;
                st.owned = None;
                st.live_hint = None;
                st.mark = super::TokenMark::Plain;
                st.buf.clear();
                for c in word.chars() {
                    st.buf.observe(Key::Char(c));
                }
            });
        };

        // Excel and Google Sheets must never open completions.
        reset("ประชาสัม", Some("excel.exe"), false);
        super::offer_completion_step(
            Key::Char('ม'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));

        reset("ประชาสัม", Some("chrome.exe"), true);
        super::offer_completion_step(
            Key::Char('ม'),
            None,
            Some(righttype::policy::InputLayout::ThaiKedmanee),
        );
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));

        // Uppercase English runs must never open completions.
        reset("WANGCHAN", None, false);
        super::offer_completion_step(
            Key::Char('N'),
            None,
            Some(righttype::policy::InputLayout::UsQwerty),
        );
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));

        reset("Wangchan", None, false);
        super::offer_completion_step(
            Key::Char('n'),
            None,
            Some(righttype::policy::InputLayout::UsQwerty),
        );
        assert!(super::COMPLETION.with(|c| c.borrow().is_none()));

        // Contended SNIPPETS lock skips completion without blocking.
        reset("ประชาสัม", None, false);
        {
            let _guard = super::SNIPPETS.write().unwrap();
            super::offer_completion_step(
                Key::Char('ม'),
                None,
                Some(righttype::policy::InputLayout::ThaiKedmanee),
            );
            assert!(super::COMPLETION.with(|c| c.borrow().is_none()));
        }

        reset("", None, false);
    }

    #[test]
    fn completion_accept_shifts_held_offers_in_sync_with_ghost_tail() {
        use righttype::buffer::Key;
        use righttype::offers::Offer;

        super::ghost_tail_forget();
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.buf.clear();
            st.offers.clear();
            st.offers.push(Offer::new("l;ylfu", "สวัสดี", 1, 1));
        });
        for c in "l;ylfu ประชาสั".chars() {
            super::ghost_begin_key();
            if c == ' ' {
                super::ghost_track(Key::Boundary, super::VK_SPACE.0);
            } else {
                super::ghost_track(Key::Char(c), 0);
            }
            super::ghost_settle(false);
        }
        for c in "ประชาสั".chars() {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.buf.observe(Key::Char(c));
                st.offers.typed();
            });
        }
        // Simulate Tab taking completion "มพันธ์" (6 chars).
        let rest = "มพันธ์";
        super::ghost_begin_key();
        super::ghost_applied(0, rest, None);
        super::completion_accepted_state(rest.chars().count());
        super::ghost_settle(true);

        let tail = super::GHOST_TYPED.with(|t| t.borrow().as_str().to_string());
        assert_eq!(tail, "l;ylfu ประชาสัมพันธ์");
        let after = STATE.with(|s| s.borrow().offers.newest().map(|o| o.after));
        assert_eq!(after, Some(" ประชาสัมพันธ์".chars().count()));
        assert!(STATE.with(|s| s.borrow().buf.current().is_empty()));

        super::ghost_tail_forget();
        STATE.with(|s| s.borrow_mut().offers.clear());
    }

    #[test]
    fn remember_lines_is_off_by_default_and_clears_on_disable() {
        use std::sync::atomic::Ordering;

        let _lock = super::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let prev = super::remembers_lines();
        super::set_remembers_lines(false);
        assert!(!super::remembers_lines());

        // Turn on, feed a partial line and an in-memory candidate, then turn off.
        super::set_remembers_lines(true);
        super::LINE_TRACKER.with(|t| {
            let mut t = t.borrow_mut();
            t.reset();
            for c in "Thank you very much".chars() {
                t.typed(c);
            }
            assert_eq!(t.current(), "Thank you very much");
        });
        {
            let mut p = super::PHRASES.write().unwrap();
            p.clear();
            assert!(!p.observe("Candidate seen once only"));
            assert!(!p.observe("Candidate seen once only"));
        }
        super::HAS_REMEMBERED_PHRASES.store(false, Ordering::Release);

        super::set_remembers_lines(false);
        assert!(!super::remembers_lines());
        assert!(super::line_current_empty());
        // Candidate count was wiped when turned off, so a single new sighting does not promote.
        {
            let mut p = super::PHRASES.write().unwrap();
            assert!(!p.observe("Candidate seen once only"));
            p.clear();
        }
        super::set_remembers_lines(prev);
    }

    #[test]
    fn phrase_offer_respects_guards_and_priority() {
        use righttype::buffer::Key;
        use std::sync::atomic::Ordering;

        let _lock = super::COMPLETION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let prev_lines = super::remembers_lines();
        let prev_words = super::completes_thai();

        super::set_remembers_lines(true);
        super::set_completes_thai(true);
        super::INJECTING.store(false, Ordering::SeqCst);
        super::HELD_REPLAYED.store(false, Ordering::SeqCst);
        super::WORKER_TOOK_PENDING.store(false, Ordering::SeqCst);
        super::completion_clear();

        {
            let mut p = super::PHRASES.write().unwrap();
            p.clear();
            for _ in 0..3 {
                p.observe("Thanks for reaching out today");
            }
        }
        super::HAS_REMEMBERED_PHRASES.store(true, Ordering::Release);

        let reset_state = |typed: &str, exe: Option<&str>, sensitive: bool| {
            super::completion_clear();
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.sensitive_app = sensitive;
                st.app_exe = exe.map(str::to_string);
                st.google_sheets = false;
                st.owned = None;
                st.live_hint = None;
                st.offers.clear();
                st.mark = super::TokenMark::Plain;
                st.buf.clear();
                for c in typed.chars() {
                    st.buf.observe(Key::Char(c));
                }
            });
            super::LINE_TRACKER.with(|t| {
                let mut t = t.borrow_mut();
                t.reset();
                for c in typed.chars() {
                    t.typed(c);
                }
            });
        };

        // 6+ chars in a normal app opens a RememberedLine completion.
        reset_state("Thanks for", None, false);
        assert!(super::offer_phrase_step(
            false,
            Some(righttype::policy::InputLayout::UsQwerty),
        ));
        super::COMPLETION.with(|c| {
            let c = c.borrow();
            let offer = c.as_ref().expect("remembered line offer opened");
            assert!(offer.kind == super::CompletionKind::RememberedLine);
            assert_eq!(offer.rest, " reaching out today");
        });

        // Blocked in terminals, code editors, Excel, and sensitive apps.
        reset_state("Thanks for", None, false);
        assert!(!super::offer_phrase_step(
            true,
            Some(righttype::policy::InputLayout::UsQwerty),
        ));
        reset_state("Thanks for", Some("code.exe"), false);
        assert!(!super::offer_phrase_step(
            false,
            Some(righttype::policy::InputLayout::UsQwerty),
        ));
        reset_state("Thanks for", Some("excel.exe"), false);
        assert!(!super::offer_phrase_step(
            false,
            Some(righttype::policy::InputLayout::UsQwerty),
        ));
        reset_state("Thanks for", None, true);
        assert!(!super::offer_phrase_step(
            false,
            Some(righttype::policy::InputLayout::UsQwerty),
        ));

        // Clean up global state.
        super::completion_clear();
        super::line_tracker_reset();
        {
            let mut p = super::PHRASES.write().unwrap();
            p.clear();
        }
        super::HAS_REMEMBERED_PHRASES.store(false, Ordering::Release);
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.sensitive_app = false;
            st.app_exe = None;
            st.buf.clear();
        });
        super::set_remembers_lines(prev_lines);
        super::set_completes_thai(prev_words);
    }

    #[test]
    fn owned_box_mode_routing_handles_passthrough_and_sandboxes() {
        use super::{mode_for_own_hwnd, SandboxMode};
        let pass = [101_isize, 102];
        let sand = [(201_isize, SandboxMode::FollowSelected), (202, SandboxMode::AlwaysAuto)];

        assert_eq!(mode_for_own_hwnd(101, &pass, &sand, Mode::Auto, Some(Mode::Auto)), None);
        assert_eq!(mode_for_own_hwnd(201, &pass, &sand, Mode::Manual, Some(Mode::Auto)), Some(Mode::Manual));
        assert_eq!(mode_for_own_hwnd(202, &pass, &sand, Mode::Manual, Some(Mode::Manual)), Some(Mode::Auto));
        assert_eq!(mode_for_own_hwnd(999, &pass, &sand, Mode::Manual, Some(Mode::Suggest)), Some(Mode::Suggest));
        assert_eq!(mode_for_own_hwnd(0, &pass, &sand, Mode::Manual, Some(Mode::Auto)), Some(Mode::Auto));

        super::set_passthrough_hwnds(&[101]);
        assert!(super::is_passthrough_hwnd(101));
        assert!(!super::is_passthrough_hwnd(102));
        super::set_passthrough_hwnds(&[]);
        assert!(!super::is_passthrough_hwnd(101));
    }
}
