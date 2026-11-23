//! Manual hotkey actions — Windows only.
//!
//! "Convert selection" is the headline manual feature: select any text — a whole
//! sentence, with or without spaces — and one hotkey flips its layout. Unlike the
//! auto path it needs no word boundaries and no Thai segmentation, because a
//! layout flip is a reversible per-character remap of exactly the bytes selected.
//!
//! The selection is read from the app through UI Automation, never through
//! the clipboard: Windows may keep what is copied in its clipboard history,
//! sync it to the user's other devices (an Android phone), and any program
//! can watch the clipboard. Only when the app does not share its selection
//! that way, and the user has turned `selection_via_clipboard` on, does it
//! fall back to Ctrl+C: wait for the app to fill the clipboard, read it,
//! restore it. Either way the converted text is typed over the selection as
//! Unicode.
//!
//! It runs on its own thread because it is inherently asynchronous; the
//! per-keystroke hook just posts a [`Command`] and returns, so nothing
//! blocks the hot path.

use std::mem::size_of;
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use righttype::i18n::{tr, T};

use righttype::layout::auto_convert;
use zeroize::Zeroize;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_C, VK_CONTROL, VK_RIGHT, VK_Z,
};

use crate::hook::{held_modifiers, INJECTING, INJECT_TAG};
use crate::{clipboard, focus, overlay};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// A one-shot manual action requested by the hook.
pub enum Command {
    /// Flip the layout of the current selection.
    ConvertSelection {
        hwnd: isize,
        focus_generation: u64,
        requested_at: Instant,
    },
    /// Fix every wrong-layout word in the focused field (from the palette).
    FixField { hwnd: isize, requested_at: Instant },
    /// Rewrite the selection with `transform` (from the palette: Thai
    /// digits, letter case).
    Transform {
        hwnd: isize,
        requested_at: Instant,
        transform: fn(&str) -> String,
    },
    UndoSelection {
        hwnd: isize,
        focus_generation: u64,
        requested_at: Instant,
    },
    /// Fix the words of the review the palette showed: `keep` says which
    /// (by their place in it).
    ApplyReview {
        keep: Vec<bool>,
        requested_at: Instant,
    },
    /// Type `text` (a special character from the palette).
    TypeText {
        hwnd: isize,
        text: String,
        /// Wait for the palette to close and focus to come back first.
        wait: bool,
        requested_at: Instant,
    },
    /// Type the copied text key by key (remote desktops, VMs).
    TypeClipboard { hwnd: isize, requested_at: Instant },
    /// Take a held offer the text before the caret no longer shows: type
    /// `corrected` over the last place `original` is in the field.
    TakeOffer {
        hwnd: isize,
        focus_generation: u64,
        original: zeroize::Zeroizing<String>,
        corrected: zeroize::Zeroizing<String>,
        /// Characters typed after the word, to put the caret back after them.
        after: usize,
        /// The word was typed with CapsLock on by accident.
        caps: bool,
        /// What was typed after the word, when the hook still has it before
        /// the caret: retyped with the corrected word.
        typed_after: Option<zeroize::Zeroizing<String>>,
        /// Keys typed meanwhile are held until this is dropped.
        guard: crate::hook::TakeGuard,
        requested_at: Instant,
    },
    /// Run a macro's steps in `hwnd` (a snippet with steps; 2.4).
    RunMacro {
        hwnd: isize,
        steps: Vec<righttype::macros::Step>,
        /// Wait for the list at the cursor to close first.
        wait: bool,
        requested_at: Instant,
    },
    /// Give back the currently marked word of the active post-"Fix this field"
    /// review (spec 6.3).
    GiveBackReview {
        hwnd: isize,
        focus_generation: u64,
        /// Keys typed meanwhile are held until this is dropped.
        guard: crate::hook::TakeGuard,
        requested_at: Instant,
    },
}

/// The review the palette is showing: the field it is for, and each word
/// (as typed, fixed). Wiped when dropped.
struct Pending {
    hwnd: isize,
    pairs: Vec<(String, String)>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        for (a, b) in &mut self.pairs {
            a.zeroize();
            b.zeroize();
        }
    }
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// Active post-"Fix this field" review (spec 6.3): the words fixed, their
/// screen boxes (when the app shared them), and where each sits in the field.
/// All word text is zeroized on drop (`FixReview`'s `Drop` + `Zeroizing`).
struct ActiveReview {
    review: righttype::review::FixReview,
    boxes: Vec<Option<windows::Win32::Foundation::RECT>>,
    expected_text: zeroize::Zeroizing<String>,
    starts: Vec<usize>,
}

static REVIEW: Mutex<Option<ActiveReview>> = Mutex::new(None);
/// Fast atomic gate so the keyboard hook never locks `REVIEW` when none is up.
static REVIEW_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Set when a non-blocking close (hook thread) saw `REVIEW` contended;
/// honoured by `sync_review_ui`, `check_review_focus`, `give_back_review`, and
/// `review_key` as soon as the lock is next acquired.
static REVIEW_CLOSE_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// One-shot UI-thread timer that tears down the review tint/list at 6 s.
    static REVIEW_TIMER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub use righttype::review::ReviewKeyAction;

/// Fast check for the keyboard hook: whether a post-"Fix this field" review is
/// currently open. One relaxed atomic load.
#[inline]
pub fn review_active() -> bool {
    REVIEW_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Hook thread (cheap fast path, non-blocking): decide how `vk` interacts with
/// an open post-"Fix this field" review. Never waits, never calls UIA.
#[allow(clippy::too_many_arguments)]
pub fn review_key(
    vk: u16,
    shift: bool,
    ctrl: bool,
    alt: bool,
    win: bool,
    repeat: bool,
    hwnd: isize,
    generation: u64,
) -> ReviewKeyAction {
    use std::sync::atomic::Ordering;
    if !REVIEW_ACTIVE.load(Ordering::Relaxed) {
        return ReviewKeyAction::Pass;
    }
    if REVIEW_CLOSE_PENDING.load(Ordering::Acquire) {
        REVIEW_ACTIVE.store(false, Ordering::Release);
        crate::tray::on_ui(crate::tray::UI_REVIEW_SYNC);
        return ReviewKeyAction::Pass;
    }
    // Pure modifiers (Shift before Shift+Backspace, Ctrl before Ctrl+Z) keep
    // the review open until the main key arrives.
    if righttype::offers::is_modifier_vk(vk) {
        return ReviewKeyAction::Pass;
    }
    let Ok(mut slot) = REVIEW.try_lock() else {
        // Contended while a non-modifier key is heading to the app: end the
        // review via the pending flag so no non-review key can reach the app
        // with a review left open.
        REVIEW_ACTIVE.store(false, Ordering::Release);
        REVIEW_CLOSE_PENDING.store(true, Ordering::Release);
        crate::tray::on_ui(crate::tray::UI_REVIEW_SYNC);
        return ReviewKeyAction::Pass;
    };
    let Some(active) = slot.as_mut() else {
        REVIEW_ACTIVE.store(false, Ordering::Release);
        return ReviewKeyAction::Pass;
    };
    let outcome = righttype::review::review_key_step(
        &mut active.review,
        vk,
        shift,
        ctrl,
        alt,
        win,
        repeat,
        hwnd,
        generation,
        Instant::now(),
    );
    if outcome.close {
        *slot = None;
        REVIEW_ACTIVE.store(false, Ordering::Release);
        REVIEW_CLOSE_PENDING.store(false, Ordering::Release);
    }
    drop(slot);
    if outcome.sync_ui {
        crate::tray::on_ui(crate::tray::UI_REVIEW_SYNC);
    }
    if let Some(note) = outcome.note {
        crate::hook::trace_note(note);
    }
    outcome.action
}

/// Ask the manual worker to give back the currently marked word of the active
/// review. Non-blocking.
pub fn request_review_give_back(
    hwnd: isize,
    focus_generation: u64,
    guard: crate::hook::TakeGuard,
) {
    let Some(tx) = SENDER.get() else {
        return;
    };
    let _ = tx.try_send(Command::GiveBackReview {
        hwnd,
        focus_generation,
        guard,
        requested_at: Instant::now(),
    });
}

/// Close any open field review without blocking (safe on the hook thread).
/// If `REVIEW` is contended right now, clears `REVIEW_ACTIVE`, raises
/// `REVIEW_CLOSE_PENDING`, and schedules `UI_REVIEW_SYNC` so the UI thread or
/// worker finishes clearing `REVIEW` as soon as the lock is free.
pub fn close_review() {
    use std::sync::atomic::Ordering;
    if !REVIEW_ACTIVE.load(Ordering::Relaxed)
        && !REVIEW_CLOSE_PENDING.load(Ordering::Relaxed)
    {
        return;
    }
    REVIEW_ACTIVE.store(false, Ordering::Release);
    if let Ok(mut slot) = REVIEW.try_lock() {
        *slot = None;
        REVIEW_CLOSE_PENDING.store(false, Ordering::Release);
        drop(slot);
    } else {
        REVIEW_CLOSE_PENDING.store(true, Ordering::Release);
    }
    crate::tray::on_ui(crate::tray::UI_REVIEW_SYNC);
}

/// Worker/replay/UI threads only (never the hook thread): synchronously clear
/// any active field review and schedule UI teardown.
fn close_review_blocking() {
    use std::sync::atomic::Ordering;
    if !REVIEW_ACTIVE.load(Ordering::Relaxed)
        && !REVIEW_CLOSE_PENDING.load(Ordering::Relaxed)
    {
        return;
    }
    REVIEW_ACTIVE.store(false, Ordering::Release);
    if let Ok(mut slot) = REVIEW.lock() {
        *slot = None;
        REVIEW_CLOSE_PENDING.store(false, Ordering::Release);
    } else {
        REVIEW_CLOSE_PENDING.store(true, Ordering::Release);
    }
    crate::tray::on_ui(crate::tray::UI_REVIEW_SYNC);
}

/// UI thread: close an open field review when focus moved to another window or
/// field. Locks `REVIEW` once to avoid TOCTOU races.
pub fn check_review_focus() {
    use std::sync::atomic::Ordering;
    if !REVIEW_ACTIVE.load(Ordering::Relaxed)
        && !REVIEW_CLOSE_PENDING.load(Ordering::Relaxed)
    {
        return;
    }
    let fg = unsafe { GetForegroundWindow() }.0 as isize;
    let gen = focus::generation();
    let closed = {
        let Ok(mut slot) = REVIEW.lock() else {
            return;
        };
        let close = REVIEW_CLOSE_PENDING.swap(false, Ordering::AcqRel)
            || slot
                .as_ref()
                .is_some_and(|a| !a.review.is_same_context(fg, gen));
        if close {
            *slot = None;
            REVIEW_ACTIVE.store(false, Ordering::Release);
            true
        } else {
            false
        }
    };
    if closed {
        sync_review_ui();
    }
}

fn review_timer_kill() {
    let id = REVIEW_TIMER.with(|t| t.replace(0));
    if id != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
        }
    }
}

unsafe extern "system" fn review_timer_fired(_: HWND, _: u32, id: usize, _: u32) {
    let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
    if REVIEW_TIMER.with(|t| t.get()) != id {
        return;
    }
    REVIEW_TIMER.with(|t| t.set(0));
    sync_review_ui();
}

/// UI thread: refresh or tear down the review's word tint / list fallback and
/// its 6-second expiry timer.
pub fn sync_review_ui() {
    use std::sync::atomic::Ordering;
    let fg = unsafe { GetForegroundWindow() }.0 as isize;
    let gen = focus::generation();
    let snapshot = {
        let Ok(mut slot) = REVIEW.lock() else {
            return;
        };
        let now = Instant::now();
        let open = !REVIEW_CLOSE_PENDING.swap(false, Ordering::AcqRel)
            && slot
                .as_ref()
                .is_some_and(|a| a.review.is_open(now) && a.review.is_same_context(fg, gen));
        if !open {
            *slot = None;
            REVIEW_ACTIVE.store(false, Ordering::Release);
            None
        } else {
            let active = slot.as_ref().unwrap();
            let marked_rect = active
                .boxes
                .get(active.review.marker())
                .copied()
                .flatten();
            let (lines, marked_pos) = if marked_rect.is_none() {
                active.review.list_window()
            } else {
                (Vec::new(), None)
            };
            let remain_ms = active.review.remaining_ms(now);
            Some((marked_rect, lines, marked_pos, remain_ms))
        }
    };
    match snapshot {
        None => {
            review_timer_kill();
            crate::marks::clear();
            overlay::dismiss_review();
        }
        Some((marked_rect, mut lines, marked_pos, remain_ms)) => {
            review_timer_kill();
            // Pad slightly past the 6 s boundary so SetTimer's ~15.6 ms tick
            // granularity does not wake a few ms early and re-show the overlay.
            let wait = remain_ms.saturating_add(25).max(50);
            let id = unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    None,
                    0,
                    wait,
                    Some(review_timer_fired),
                )
            };
            REVIEW_TIMER.with(|t| t.set(id));
            if let Some(rect) = marked_rect {
                overlay::dismiss_review();
                crate::marks::show(&[rect]);
            } else {
                crate::marks::clear();
                overlay::show_review_list(&lines, marked_pos);
            }
            for line in &mut lines {
                line.zeroize();
            }
        }
    }
}

static SENDER: OnceLock<Sender<Command>> = OnceLock::new();
/// See [`set_clipboard_fallback`].
static CLIPBOARD_FALLBACK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Let "convert selection" copy the selection (Ctrl+C) in apps that do not
/// share it through UI Automation. Off by default; see the module docs.
pub fn set_clipboard_fallback(on: bool) {
    CLIPBOARD_FALLBACK.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn clipboard_fallback() -> bool {
    CLIPBOARD_FALLBACK.load(std::sync::atomic::Ordering::Relaxed)
}
static SELECTION_UNDO: Mutex<Option<SelectionUndo>> = Mutex::new(None);

const MAX_COMMAND_AGE: Duration = Duration::from_secs(1);
const MAX_UNDO_AGE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
struct SelectionUndo {
    hwnd: isize,
    focus_generation: u64,
    completed_at: Instant,
}

/// Start the manual-action worker. Call once at startup.
pub fn spawn() -> JoinHandle<()> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let _ = SENDER.set(tx);
    thread::spawn(move || run(rx))
}

/// Ask the worker to convert the current selection. Non-blocking.
pub fn request_convert_selection(hwnd: isize, focus_generation: u64) {
    *SELECTION_UNDO.lock().unwrap() = None;
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(Command::ConvertSelection {
            hwnd,
            focus_generation,
            requested_at: Instant::now(),
        });
    }
}

/// Ask the worker to take a held offer by finding its word in the field
/// (`hwnd` and `focus_generation` are where it was made). Non-blocking;
/// returns whether the request was queued.
pub fn request_take_offer(
    hwnd: isize,
    focus_generation: u64,
    original: String,
    corrected: String,
    after: usize,
    caps: bool,
    typed_after: Option<zeroize::Zeroizing<String>>,
    guard: crate::hook::TakeGuard,
) {
    // No worker, a full queue or an old request: the command is dropped, and
    // its guard lets the held keys go.
    let Some(tx) = SENDER.get() else {
        return;
    };
    let _ = tx.try_send(Command::TakeOffer {
        hwnd,
        focus_generation,
        original: zeroize::Zeroizing::new(original),
        corrected: zeroize::Zeroizing::new(corrected),
        after,
        caps,
        typed_after,
        guard,
        requested_at: Instant::now(),
    });
}

/// Ask the worker to fix the whole focused field of `hwnd` (the palette's
/// "Fix this field"). Non-blocking.
pub fn request_fix_field(hwnd: isize) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(Command::FixField {
            hwnd,
            requested_at: Instant::now(),
        });
    }
}

/// Ask the worker to fix the reviewed words `keep` says yes to.
pub fn request_apply_review(keep: Vec<bool>) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(Command::ApplyReview {
            keep,
            requested_at: Instant::now(),
        });
    }
}

/// Ask the worker to type `text` into `hwnd` (once the palette has closed
/// and focus is back, when `wait`).
pub fn request_type(hwnd: isize, text: String, wait: bool) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(Command::TypeText {
            hwnd,
            text,
            wait,
            requested_at: Instant::now(),
        });
    }
}

/// Ask the worker to run a macro's steps in `hwnd`.
pub fn request_macro(hwnd: isize, steps: Vec<righttype::macros::Step>, wait: bool) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(Command::RunMacro {
            hwnd,
            steps,
            wait,
            requested_at: Instant::now(),
        });
    }
}

/// Ask the worker to type the copied text into `hwnd`, key by key.
pub fn request_type_clipboard(hwnd: isize) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(Command::TypeClipboard {
            hwnd,
            requested_at: Instant::now(),
        });
    }
}

/// Ask the worker to rewrite the selection of `hwnd` with `transform`.
pub fn request_transform(hwnd: isize, transform: fn(&str) -> String) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.try_send(Command::Transform {
            hwnd,
            requested_at: Instant::now(),
            transform,
        });
    }
}

/// Longest field "Fix this field" retypes (characters).
const MAX_FIELD_CHARS: usize = 4000;

/// Read the whole field from the app (UI Automation or the text box itself
/// — never the clipboard, and without selecting it), find the words in the
/// wrong layout (as the Fix text window does), and show them in the palette,
/// ticked and tinted in the field, to fix with Enter ([`apply_review`]).
/// Many words are fixed at once instead. An app that does not share its
/// text gets the Fix text window.
unsafe fn fix_field(hwnd: isize) {
    // The palette has just closed: let focus land back in the field.
    thread::sleep(Duration::from_millis(200));
    if GetForegroundWindow().0 as isize != hwnd {
        return;
    }
    let Some(text) = focus::field_text(MAX_FIELD_CHARS) else {
        crate::hook::trace_note("fix field: the app does not share its text");
        // Google Docs shares it once its screen-reader support is on.
        if righttype::compat::is_google_docs(&window_title(hwnd)) {
            overlay::show(tr(T::ToastGoogleDocsTip));
            return;
        }
        crate::tray::on_ui(crate::tray::UI_FIX_WINDOW);
        overlay::show(tr(T::ToastOpenedFixWindow));
        return;
    };
    if text.chars().count() > MAX_FIELD_CHARS {
        overlay::show(tr(T::ErrFieldTooLong));
        return;
    }
    let mut repaired =
        righttype::repair::repair(&text, righttype::dict::english(), righttype::dict::thai());
    if repaired.changes.is_empty() {
        overlay::show(tr(T::ToastNothingToFix));
    } else {
        // Apply the fixes directly in one clean pass without an awkward second
        // review popup interrupting the keyboard flow. Ctrl+Z undoes it.
        let pairs = pairs_of(&repaired);
        *PENDING.lock().unwrap() = Some(Pending { hwnd, pairs });
        apply_review(vec![true; repaired.changes.len()]);
    }
    repaired.text.zeroize();
    for c in &mut repaired.changes {
        c.original.zeroize();
        c.fixed.zeroize();
    }
}

/// A window's title (only looked at, never kept).
fn window_title(hwnd: isize) -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(HWND(hwnd as *mut _), &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

/// Each change as (typed, fixed).
fn pairs_of(r: &righttype::repair::Repaired) -> Vec<(String, String)> {
    r.changes
        .iter()
        .map(|c| (c.original.clone(), c.fixed.clone()))
        .collect()
}

/// Fix the reviewed words `keep` says yes to: select the whole field, read
/// it again, and — only if it still has the same words to fix — type it
/// back with those words fixed. Ctrl+Z in the app undoes it, like a
/// selection conversion.
unsafe fn apply_review(keep: Vec<bool>) {
    let Some(pending) = PENDING.lock().unwrap().take() else {
        return;
    };
    let hwnd = pending.hwnd;
    let n = keep.iter().filter(|&&k| k).count();
    if n == 0 {
        return;
    }
    // The palette has just closed: let focus land back in the field.
    thread::sleep(Duration::from_millis(200));
    if GetForegroundWindow().0 as isize != hwnd || !release_modifiers() {
        return;
    }
    let generation = focus::generation();
    // A standard text box is read itself: its positions are what it is told.
    let text_box = focus::TextBox::focused().ok();
    let text = match &text_box {
        Some(tb) => tb.text(),
        None => focus::field_text(MAX_FIELD_CHARS),
    };
    let Some(text) = text else {
        overlay::show(tr(T::ErrSelectionNotShared));
        return;
    };
    let mut repaired =
        righttype::repair::repair(&text, righttype::dict::english(), righttype::dict::thai());
    let mut now = pairs_of(&repaired);
    if now != pending.pairs {
        crate::hook::trace_note("fix field: the text changed since it was checked");
        overlay::show(tr(T::ToastFieldChanged));
    } else {
        // Only the words picked, each found by its text and typed over on
        // its own, from the last one back so the places of the others stay
        // put. Never the whole field: retyping it all loses an editor's
        // formatting and lets its AutoFormat rewrite every quote (Word).
        let places = repaired.places_in(&text);
        let starts = repaired.starts_in(&text);
        let mut applied = vec![false; repaired.changes.len()];
        let mut fixed = 0usize;
        for (i, change) in repaired.changes.iter().enumerate().rev() {
            if !keep.get(i).copied().unwrap_or(false) {
                continue;
            }
            if !same_context(hwnd, generation) {
                break;
            }
            let done = match &text_box {
                // A standard text box is told to replace the word itself,
                // where it is (UTF-16 positions), once it still holds it.
                Some(tb) => {
                    let from: usize = text.chars().take(starts[i]).map(char::len_utf16).sum();
                    let to = from + change.original.encode_utf16().count();
                    tb.replace_range(from, to, &change.original, &change.fixed)
                }
                // Elsewhere, found by its text and selected; typed over only
                // once the app says the selection is that word (a browser
                // moves it a moment later: CI typed one word at the end).
                // A browser rebuilds what it shares a moment after an edit:
                // the next word, found and selected too soon, was not (CI:
                // the selection stayed empty), so it is asked again.
                None => {
                    let selected = (0..3).any(|attempt| {
                        if attempt > 0 {
                            thread::sleep(Duration::from_millis(150));
                        }
                        focus::select_in_field(&change.original, places[i])
                            && selection_is(&change.original)
                    });
                    selected
                        && same_context(hwnd, generation)
                        && crate::inject::apply(0, &change.fixed, None)
                }
            };
            if !done {
                crate::hook::trace_note("fix field: a word could not be found to fix");
                break;
            }
            applied[i] = true;
            fixed += 1;
        }
        if fixed > 0 {
            let expected_text = zeroize::Zeroizing::new(repaired.with_only(&applied));
            let mut shift: isize = 0;
            let mut review_pairs: Vec<(String, String)> = Vec::with_capacity(fixed);
            let mut review_starts: Vec<usize> = Vec::with_capacity(fixed);
            for (i, change) in repaired.changes.iter().enumerate() {
                let at = (change.start as isize + shift).max(0) as usize;
                if applied[i] {
                    review_pairs.push((change.original.clone(), change.fixed.clone()));
                    review_starts.push(at);
                } else {
                    shift += change.original.chars().count() as isize
                        - change.fixed.chars().count() as isize;
                }
            }
            let has_box = open_post_fix_review(
                hwnd,
                generation,
                text_box.as_ref(),
                review_pairs,
                review_starts,
                expected_text,
            );
            crate::stats::record_manual();
            crate::hook::trace_note("fix field: words typed over one by one");
            if has_box {
                overlay::show(&righttype::i18n::trf(
                    T::ToastFixedWords,
                    &[("n", &fixed.to_string())],
                ));
            }
        } else {
            // The app cannot find its own text: the Fix text window, where
            // nothing is typed into the app.
            crate::tray::on_ui(crate::tray::UI_FIX_WINDOW);
            overlay::show(tr(T::ToastOpenedFixWindow));
        }
    }
    for (a, b) in &mut now {
        a.zeroize();
        b.zeroize();
    }
    repaired.text.zeroize();
    for c in &mut repaired.changes {
        c.original.zeroize();
        c.fixed.zeroize();
    }
}

/// RAII guard so every plaintext `(typed, fixed)` word pair is zeroized even
/// on early returns in [`open_post_fix_review`].
struct SecretPairs(Vec<(String, String)>);

impl Drop for SecretPairs {
    fn drop(&mut self) {
        for (a, b) in &mut self.0 {
            a.zeroize();
            b.zeroize();
        }
    }
}

/// After `apply_review` fixed `pairs`: place the caret after the last fixed
/// word (so every fixed word sits before the caret for
/// `focus::verified_boxes_before_caret_within`), look up word rectangles, and
/// open the 6-second review. Returns whether the initially marked word has a
/// rectangle (false => the caret list fallback will show instead).
unsafe fn open_post_fix_review(
    hwnd: isize,
    generation: u64,
    text_box: Option<&focus::TextBox>,
    pairs: Vec<(String, String)>,
    starts: Vec<usize>,
    expected_text: zeroize::Zeroizing<String>,
) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
    let mut pairs = SecretPairs(pairs);
    if pairs.0.is_empty() || !same_context(hwnd, generation) {
        return false;
    }
    let last_idx = pairs.0.len() - 1;
    let last_start = starts[last_idx];
    let last_fixed = &pairs.0[last_idx].1;
    let last_end_chars = last_start + last_fixed.chars().count();
    // `apply_review` replaces from last word back, leaving the caret after the
    // first fixed word when more than one changed. Move it after the last
    // fixed word so every fixed word sits before the caret.
    if pairs.0.len() > 1 {
        match text_box {
            Some(tb) => {
                let end_utf16: usize = expected_text
                    .chars()
                    .take(last_end_chars)
                    .map(char::len_utf16)
                    .sum();
                let _ = tb.set_caret(end_utf16);
            }
            None => {
                if let Some(last_nth) =
                    righttype::review::verified_match_at(&expected_text, last_start, last_fixed)
                {
                    let placed = (0..3).any(|attempt| {
                        if attempt > 0 {
                            thread::sleep(Duration::from_millis(100));
                        }
                        same_context(hwnd, generation)
                            && focus::place_caret_after_in_field(last_fixed, last_nth)
                    });
                    let confirmed = placed
                        && focus::text_before_caret_up_to(MAX_FIELD_CHARS)
                            .is_some_and(|b| b.chars().count() >= last_end_chars);
                    if !confirmed
                        && same_context(hwnd, generation)
                        && focus::select_in_field(last_fixed, last_nth)
                        && selection_is(last_fixed)
                        && same_context(hwnd, generation)
                    {
                        let mut down = key(VK_RIGHT.0, false);
                        down.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
                        let mut up = key(VK_RIGHT.0, true);
                        up.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
                        let inputs = [down, up];
                        INJECTING.store(true, std::sync::atomic::Ordering::SeqCst);
                        SendInput(&inputs, size_of::<INPUT>() as i32);
                        INJECTING.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            }
        }
    }
    if !same_context(hwnd, generation) {
        return false;
    }
    let boxes = if let Some(before) = focus::text_before_caret_up_to(MAX_FIELD_CHARS) {
        let caret_chars = before.chars().count();
        if expected_text.starts_with(before.as_str()) {
            // Try grapheme-cluster offsets first (Chrome/Word count Thai base +
            // marks as one UIA TextUnit_Character), then Rust char offsets
            // (RichEdit/Notepad); focus verifies GetText(-1) == fixed_word so a
            // wrong span is never tinted.
            let items: Vec<(Vec<(usize, usize)>, zeroize::Zeroizing<String>)> = starts
                .iter()
                .zip(&pairs.0)
                .map(|(&start, (_, fixed_word))| {
                    let wlen = fixed_word.chars().count();
                    let mut candidates = Vec::with_capacity(2);
                    if let Some(cluster_span) =
                        righttype::review::cluster_span_before_caret(&before, start, wlen)
                    {
                        candidates.push(cluster_span);
                    }
                    if wlen > 0 && start + wlen <= caret_chars {
                        let char_span = (caret_chars - start, wlen);
                        if !candidates.contains(&char_span) {
                            candidates.push(char_span);
                        }
                    }
                    (candidates, zeroize::Zeroizing::new(fixed_word.clone()))
                })
                .collect();
            let got = focus::verified_boxes_before_caret_within(items, Duration::from_millis(200));
            if got.len() == pairs.0.len() {
                got
            } else {
                vec![None; pairs.0.len()]
            }
        } else {
            vec![None; pairs.0.len()]
        }
    } else {
        vec![None; pairs.0.len()]
    };
    let review = righttype::review::FixReview::new(std::mem::take(&mut pairs.0), hwnd, generation);
    let has_box = boxes.get(review.marker()).copied().flatten().is_some();
    if let Ok(mut slot) = REVIEW.lock() {
        *slot = Some(ActiveReview {
            review,
            boxes,
            expected_text,
            starts,
        });
        REVIEW_CLOSE_PENDING.store(false, std::sync::atomic::Ordering::Release);
        REVIEW_ACTIVE.store(true, std::sync::atomic::Ordering::Release);
    }
    crate::tray::on_ui(crate::tray::UI_REVIEW_SYNC);
    has_box
}

/// Worker thread: give back the currently marked word of the active review by
/// applying `apply_review`'s per-word replace in reverse, only after confirming
/// the field still matches `expected_text` and holds the fixed word as a whole
/// word at that place. Never teaches the dictionary or ledger.
unsafe fn give_back_review(
    hwnd: isize,
    focus_generation: u64,
    guard: crate::hook::TakeGuard,
) {
    use std::sync::atomic::Ordering;
    let target = (|| {
        if !same_context(hwnd, focus_generation)
            || guard.abandoned()
            || REVIEW_CLOSE_PENDING.load(Ordering::Acquire)
        {
            return None;
        }
        if !release_modifiers()
            || !same_context(hwnd, focus_generation)
            || guard.abandoned()
            || REVIEW_CLOSE_PENDING.load(Ordering::Acquire)
        {
            return None;
        }
        let slot = REVIEW.lock().ok()?;
        if REVIEW_CLOSE_PENDING.load(Ordering::Acquire) {
            return None;
        }
        let active = slot.as_ref()?;
        if !active.review.is_open(Instant::now())
            || !active.review.is_same_context(hwnd, focus_generation)
        {
            return None;
        }
        let (idx, fixed, original) = active.review.marked()?;
        let start = *active.starts.get(idx)?;
        Some((
            idx,
            start,
            zeroize::Zeroizing::new(fixed.to_string()),
            zeroize::Zeroizing::new(original.to_string()),
            active.expected_text.clone(),
        ))
    })();
    let Some((idx, start_char, fixed, original, expected)) = target else {
        close_review_blocking();
        drop(guard);
        return;
    };
    let text_box = focus::TextBox::focused().ok();
    let field_now = match &text_box {
        Some(tb) => tb.text(),
        None => focus::field_text(MAX_FIELD_CHARS),
    };
    let verified = field_now
        .as_deref()
        .filter(|t| t.chars().count() <= MAX_FIELD_CHARS && t.as_str() == expected.as_str())
        .and_then(|t| {
            righttype::review::verified_match_at(t, start_char, &fixed).map(|nth| (t, nth))
        });
    let done = match (verified, &text_box) {
        (Some((field_str, _)), Some(tb)) => {
            let from: usize = field_str
                .chars()
                .take(start_char)
                .map(char::len_utf16)
                .sum();
            let to = from + fixed.encode_utf16().count();
            !guard.abandoned()
                && same_context(hwnd, focus_generation)
                && tb.replace_range(from, to, &fixed, &original)
        }
        (Some((_, nth)), None) => {
            let selected = (0..3).any(|attempt| {
                if attempt > 0 {
                    thread::sleep(Duration::from_millis(150));
                }
                !guard.abandoned()
                    && same_context(hwnd, focus_generation)
                    && focus::select_in_field(&fixed, nth)
                    && same_context(hwnd, focus_generation)
                    && selection_is(&fixed)
            });
            if selected && guard.abandoned() {
                if same_context(hwnd, focus_generation) {
                    send_extended_right(1);
                }
                false
            } else {
                let applied = selected
                    && !guard.abandoned()
                    && same_context(hwnd, focus_generation)
                    && crate::inject::apply(0, &original, None);
                if selected
                    && !applied
                    && same_context(hwnd, focus_generation)
                    && focus::selected_text().is_some_and(|s| s.as_str() == fixed.as_str())
                {
                    send_extended_right(1);
                }
                applied
            }
        }
        (None, _) => {
            crate::hook::trace_note("review: field changed or word no longer intact, left alone");
            false
        }
    };
    drop(field_now);
    drop(expected);
    let close_for_held = crate::hook::review_hold_wants_close();
    if done {
        crate::hook::trace_note("review: gave back one fixed word");
        if let Ok(mut slot) = REVIEW.lock() {
            if REVIEW_CLOSE_PENDING.swap(false, Ordering::AcqRel) || close_for_held {
                *slot = None;
                REVIEW_ACTIVE.store(false, Ordering::Release);
            } else if let Some(active) = slot.as_mut() {
                if active.review.is_same_context(hwnd, focus_generation)
                    && active.review.marker() == idx
                {
                    if let Some((given_idx, mut f, mut o)) = active.review.give_back() {
                        f.zeroize();
                        o.zeroize();
                        let mut chars: Vec<char> = active.expected_text.chars().collect();
                        let old_len = fixed.chars().count();
                        let new_len = original.chars().count();
                        let end = (start_char + old_len).min(chars.len());
                        if start_char <= end {
                            chars.splice(start_char..end, original.chars());
                            active.expected_text.zeroize();
                            active.expected_text.extend(chars.iter().copied());
                        }
                        chars.iter_mut().for_each(|c| *c = '\0');
                        let delta = new_len as isize - old_len as isize;
                        for s in active.starts.iter_mut().skip(given_idx + 1) {
                            *s = (*s as isize + delta).max(0) as usize;
                        }
                        for b in active.boxes.iter_mut().skip(given_idx) {
                            *b = None;
                        }
                    }
                    if !active.review.is_open(Instant::now()) {
                        *slot = None;
                        REVIEW_ACTIVE.store(false, Ordering::Release);
                    }
                }
            }
        }
    } else if let Ok(mut slot) = REVIEW.lock() {
        *slot = None;
        REVIEW_ACTIVE.store(false, Ordering::Release);
        REVIEW_CLOSE_PENDING.store(false, Ordering::Release);
    }
    crate::tray::on_ui(crate::tray::UI_REVIEW_SYNC);
    drop(guard);
}

/// Release any held modifiers and send `steps` extended `VK_RIGHT` key
/// presses so arrow keys cannot act as `Shift+Right` / `Ctrl+Right` or
/// Numpad-6.
unsafe fn send_extended_right(steps: usize) {
    if steps == 0 {
        return;
    }
    let mut inputs: Vec<INPUT> = Vec::with_capacity(steps * 2 + 8);
    crate::inject::release_held(&mut inputs);
    let mut down = key(VK_RIGHT.0, false);
    down.Anonymous.ki.dwFlags |=
        windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
    let mut up = key(VK_RIGHT.0, true);
    up.Anonymous.ki.dwFlags |= windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
    for _ in 0..steps {
        inputs.push(down);
        inputs.push(up);
    }
    INJECTING.store(true, std::sync::atomic::Ordering::SeqCst);
    SendInput(&inputs, size_of::<INPUT>() as i32);
    INJECTING.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// How many times Right moves the caret past `text`: one per character, but a
/// Thai vowel or tone mark joins the letter before it.
fn cursor_steps(text: &str) -> usize {
    text.chars()
        .filter(|c| !matches!(*c, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}'))
        .count()
}

/// A held offer whose word is no longer within what the hook keeps before the
/// caret (spec 6.2, step 2): find the last place `original` is in the field
/// (UI Automation, text only: apps that do not share theirs end here), type
/// `corrected` over it, and put the caret back after what was typed. Any doubt
/// and the field is left as it is.
unsafe fn take_offer(
    hwnd: isize,
    focus_generation: u64,
    original: zeroize::Zeroizing<String>,
    corrected: zeroize::Zeroizing<String>,
    after: usize,
    caps: bool,
    typed_after: Option<zeroize::Zeroizing<String>>,
    guard: crate::hook::TakeGuard,
) {
    // Some(true): rewritten with what followed it; Some(false): typed over
    // the word found in the field; None: not taken.
    let done = (|| {
        // The Accept chord is usually still held.
        if !same_context(hwnd, focus_generation) || !release_modifiers() {
            return None;
        }
        if !same_context(hwnd, focus_generation) {
            return None;
        }
        // First, what the hook still has before the caret: the word and what
        // followed are deleted and written again, after the screen is checked.
        if guard.abandoned() {
            return None;
        }
        if let Some(rest) = typed_after.as_ref() {
            if let Some((_, text)) = righttype::offers::retype_plan(
                &righttype::offers::Offer::new(original.as_str(), corrected.as_str(), 0, 0),
                rest,
            ) {
                let text = zeroize::Zeroizing::new(text);
                if guard.abandoned() {
                    return None;
                }
                let on_screen = zeroize::Zeroizing::new(format!("{}{}", *original, **rest));
                match crate::inject::apply_live(&on_screen, &text, hwnd, focus_generation) {
                    crate::inject::LiveEdit::Applied => return Some(true),
                    // Focus moved or part of it may have landed: leave it.
                    crate::inject::LiveEdit::Uncertain => return None,
                    crate::inject::LiveEdit::Untouched => {}
                }
            }
        }
        let Some(text) = focus::field_text(MAX_FIELD_CHARS) else {
            crate::hook::trace_note("offer: the app does not share its text");
            return None;
        };
        // A field longer than what was read may hold a later place.
        if original.is_empty() || text.chars().count() > MAX_FIELD_CHARS {
            return None;
        }
        // The place the offer was made for: a whole word with exactly what
        // was typed after it following it.
        let Some(nth) = righttype::offers::find_place(&text, &original, after) else {
            crate::hook::trace_note("offer: the word is not where it was typed");
            return None;
        };
        let tail = zeroize::Zeroizing::new(
            text.match_indices(original.as_str())
                .nth(nth)
                .map(|(i, m)| text[i + m.len()..].chars().take(after).collect::<String>())
                .unwrap_or_default(),
        );
        let selected = (0..3).any(|attempt| {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(150));
            }
            !guard.abandoned()
                && same_context(hwnd, focus_generation)
                && focus::select_in_field(&original, nth)
                && same_context(hwnd, focus_generation)
                && selection_is(&original)
        });
        if !selected {
            return None;
        }
        if !same_context(hwnd, focus_generation) || guard.abandoned() {
            if same_context(hwnd, focus_generation) {
                send_extended_right(1 + cursor_steps(&tail));
            }
            return None;
        }
        if !crate::inject::apply(0, &corrected, None) {
            if same_context(hwnd, focus_generation)
                && focus::selected_text().is_some_and(|s| s.as_str() == original.as_str())
            {
                send_extended_right(1 + cursor_steps(&tail));
            }
            return None;
        }
        // The caret is after the new word now; the text typed after it is
        // still there, so the caret goes back to its end.
        if !same_context(hwnd, focus_generation) {
            return Some(false);
        }
        send_extended_right(cursor_steps(&tail));
        crate::hook::trace_note("offer: typed over the word found in the field");
        Some(false)
    })();
    if let Some(retyped) = done {
        // A word typed with CapsLock on by accident: now it is put right.
        if caps && crate::hook::caps_is_on() {
            crate::inject::toggle_capslock();
        }
        // Learning, the count and the places of the older offers are the
        // hook thread's: handed back, once.
        crate::hook::offer_taken_by_worker(righttype::offers::WorkerTook {
            original: original.clone(),
            corrected: corrected.clone(),
            retyped_after: if retyped { typed_after.clone() } else { None },
            hwnd,
            generation: focus_generation,
        });
    } else {
        crate::hook::trace_note("offer: dropped, the word could not be taken");
    }
    // The keys typed meanwhile go in now, in order.
    drop(guard);
}

/// Most events in one `SendInput`.
const REPLAY_BATCH: usize = 16;

/// The modifiers (bits of `offers::MOD_*`) the replay has pressed and not yet
/// released, so that a stopped replay can let them go.
static REPLAY_PRESSED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn mod_bit(vk: u16) -> u8 {
    use righttype::offers::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN};
    match vk {
        0x11 => MOD_CTRL,
        0x12 => MOD_ALT,
        0x10 => MOD_SHIFT,
        0x5B => MOD_WIN,
        _ => 0,
    }
}

/// Release every modifier the replay pressed and has not released (a replay
/// that panicked or stopped half way). Never presses anything.
pub fn release_replay_modifiers() {
    use std::sync::atomic::Ordering;
    let pressed = REPLAY_PRESSED.swap(0, Ordering::SeqCst);
    if pressed == 0 {
        return;
    }
    let mut inputs: Vec<INPUT> = Vec::new();
    for vk in [0x11u16, 0x12, 0x10, 0x5B] {
        if pressed & mod_bit(vk) != 0 {
            let mut input = key(vk, true);
            input.Anonymous.ki.dwExtraInfo = righttype::offers::HOLD_REPLAY_TAG;
            inputs.push(input);
        }
    }
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// Type again the keys the hook held during a take (on the replay thread):
/// the events come from `offers::replay_events` (balanced: every modifier the
/// replay presses it releases), sent in batches of at most [`REPLAY_BATCH`].
/// A character is typed as that character (Unicode, whatever keyboard is on
/// now, no Shift events); key events carry the replay tag so the hook handles
/// them as the typist's own.
pub unsafe fn type_held(keys: &[righttype::offers::HeldKey]) {
    use righttype::offers::ReplayEvent;
    use std::sync::atomic::Ordering;
    use windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
    let events = righttype::offers::replay_events(keys);
    let mut i = 0;
    while i < events.len() {
        let unicode = matches!(events[i], ReplayEvent::Unicode { .. });
        let mut inputs: Vec<INPUT> = Vec::new();
        while let Some(event) = events.get(i) {
            if matches!(event, ReplayEvent::Unicode { .. }) != unicode {
                break;
            }
            i += 1;
            match event {
                ReplayEvent::Unicode { ch, up } => {
                    let mut units = [0u16; 2];
                    for unit in ch.encode_utf16(&mut units).iter() {
                        inputs.push(INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 {
                                ki: KEYBDINPUT {
                                    wVk: VIRTUAL_KEY(0),
                                    wScan: *unit,
                                    dwFlags: if *up {
                                        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                                    } else {
                                        KEYEVENTF_UNICODE
                                    },
                                    time: 0,
                                    dwExtraInfo: INJECT_TAG,
                                },
                            },
                        });
                    }
                }
                ReplayEvent::Key {
                    vk,
                    scan,
                    extended,
                    up,
                } => {
                    let mut input = key(*vk, *up);
                    input.Anonymous.ki.wScan = *scan;
                    input.Anonymous.ki.dwExtraInfo = righttype::offers::HOLD_REPLAY_TAG;
                    if *extended {
                        input.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
                    }
                    inputs.push(input);
                }
                ReplayEvent::Mod { vk, up } => {
                    // Noted before it is sent, so a stop in between releases it.
                    if *up {
                        REPLAY_PRESSED.fetch_and(!mod_bit(*vk), Ordering::SeqCst);
                    } else {
                        REPLAY_PRESSED.fetch_or(mod_bit(*vk), Ordering::SeqCst);
                    }
                    let mut input = key(*vk, *up);
                    input.Anonymous.ki.dwExtraInfo = righttype::offers::HOLD_REPLAY_TAG;
                    inputs.push(input);
                }
            }
        }
        if unicode {
            // Replayed printable characters carry INJECT_TAG and bypass
            // `review_key`; close any open review before they reach the app so
            // offsets never desync and a following Left is never swallowed.
            close_review_blocking();
        }
        for batch in inputs.chunks(REPLAY_BATCH) {
            if unicode {
                INJECTING.store(true, Ordering::SeqCst);
            }
            SendInput(batch, size_of::<INPUT>() as i32);
            if unicode {
                INJECTING.store(false, Ordering::SeqCst);
            }
        }
    }
}

/// Whether the app's selection is `word`, asked for a short while (an app
/// may move it a moment after being told to).
fn selection_is(word: &str) -> bool {
    let until = Instant::now() + Duration::from_millis(400);
    loop {
        if focus::selected_text().is_some_and(|s| s.as_str() == word) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

/// Type `text` into `hwnd` (once the palette has closed and focus is back,
/// when `wait`).
unsafe fn type_text(hwnd: isize, text: &str, wait: bool) {
    if wait {
        thread::sleep(Duration::from_millis(200));
    }
    if GetForegroundWindow().0 as isize != hwnd || !release_modifiers() {
        return;
    }
    if !crate::inject::apply(0, text, None) {
        overlay::show(tr(T::ErrInjectConversion));
    }
}

/// Run a macro's steps in `hwnd`, one after another. Esc, or another app
/// coming to the front, stops it; a step that cannot run stops it with a
/// note saying which. Dates are filled in as it runs; the copied text is
/// read only for a `{clipboard}` step, and wiped after.
unsafe fn run_macro(hwnd: isize, steps: Vec<righttype::macros::Step>, wait: bool) {
    use righttype::macros::Step;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    if wait {
        thread::sleep(Duration::from_millis(200));
    }
    if GetForegroundWindow().0 as isize != hwnd || !release_modifiers() {
        return;
    }
    let pid = |h: HWND| {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        pid
    };
    let app = pid(HWND(hwnd as *mut _));
    let now = crate::hook::snippet_now();
    let press = |keys: &str| {
        righttype::shortcuts::virtual_keys(keys).is_some_and(|vks| crate::inject::press_chord(&vks))
    };
    let mut commands: Option<Vec<righttype::atcaret::Command>> = None;
    crate::hook::trace_note("macro: started");
    for step in steps {
        // A dialog the macro opened is still the app; another app is not.
        // Text is never typed into a password field (the focus may have
        // moved there).
        if GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0
            || pid(GetForegroundWindow()) != app
            || crate::safety::is_password_field()
            || focus::is_password_field()
        {
            crate::hook::trace_note("macro: stopped");
            overlay::show(tr(T::ToastMacroStopped));
            return;
        }
        let done = match &step {
            Step::Text(text) => {
                let filled = zeroize::Zeroizing::new(righttype::snippets::fill(text, &now));
                crate::inject::apply(0, &filled, None)
            }
            Step::Keys(keys) => press(keys),
            Step::Wait(ms) => {
                thread::sleep(Duration::from_millis(u64::from(*ms)));
                true
            }
            Step::Command(name) => {
                let list = commands
                    .get_or_insert_with(|| crate::sheet::app_commands(GetForegroundWindow()));
                let wanted = name.trim().to_lowercase();
                let found = list
                    .iter()
                    .find(|c| c.name.to_lowercase() == wanted || c.other.to_lowercase() == wanted)
                    .or_else(|| {
                        list.iter()
                            .find(|c| c.name.to_lowercase().starts_with(&wanted))
                    })
                    .map(|c| c.keys.clone());
                match found {
                    Some(keys) => press(&keys),
                    None => {
                        overlay::show(&righttype::i18n::trf(
                            T::ToastMacroNoCommand,
                            &[("name", name)],
                        ));
                        return;
                    }
                }
            }
            Step::Style(name) => {
                // Word's Apply Styles box: its name field has the focus.
                press("Ctrl+Shift+S") && {
                    thread::sleep(Duration::from_millis(400));
                    press("Ctrl+A") && crate::inject::apply(0, name, None) && press("Enter")
                }
            }
            Step::Clipboard => match clipboard::get_text() {
                Some(mut text) => {
                    let mut lines = text.replace("\r\n", "\n");
                    text.zeroize();
                    let done = crate::inject::apply(0, &lines, None);
                    lines.zeroize();
                    done
                }
                None => true,
            },
        };
        if !done {
            overlay::show(tr(T::ErrInjectConversion));
            return;
        }
        // A moment for the app to take each step in.
        thread::sleep(Duration::from_millis(40));
    }
    crate::hook::trace_note("macro: finished");
}

/// Longest copied text typed key by key (characters).
const MAX_TYPED_CHARS: usize = 2000;

/// Type the copied text into `hwnd` as key presses, for places that take
/// no paste and no Unicode input: remote desktops, virtual machine
/// consoles, some web forms. Each character is the key that types it on
/// the keyboard layout in use (with Shift if needed); a character that
/// layout has no key for goes as Unicode. Esc, or focus moving away,
/// stops it. The clipboard is read only now, because it was asked for,
/// and the text is wiped after.
unsafe fn type_clipboard(hwnd: isize) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyboardLayout, MapVirtualKeyExW, VkKeyScanExW, MAPVK_VK_TO_VSC,
        VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_TAB,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    thread::sleep(Duration::from_millis(200));
    if GetForegroundWindow().0 as isize != hwnd || !release_modifiers() {
        return;
    }
    let Some(mut text) = clipboard::get_text().filter(|t| !t.is_empty()) else {
        overlay::show(tr(T::ErrClipboardEmpty));
        return;
    };
    let mut chars: Vec<char> = text.replace("\r\n", "\n").chars().collect();
    text.zeroize();
    if chars.len() > MAX_TYPED_CHARS {
        chars.iter_mut().for_each(|c| *c = '\0');
        overlay::show(&righttype::i18n::trf(
            T::ErrClipboardTooLong,
            &[("n", &MAX_TYPED_CHARS.to_string())],
        ));
        return;
    }
    overlay::show(&righttype::i18n::trf(
        T::ToastTyping,
        &[("n", &chars.len().to_string())],
    ));
    let hkl = GetKeyboardLayout(GetWindowThreadProcessId(HWND(hwnd as *mut _), None));
    let tap = |vk: u16, shift: bool| {
        let scan = MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, hkl) as u16;
        let mut inputs = Vec::with_capacity(4);
        if shift {
            inputs.push(key(VK_SHIFT.0, false));
        }
        let mut down = key(vk, false);
        down.Anonymous.ki.wScan = scan;
        let mut up = key(vk, true);
        up.Anonymous.ki.wScan = scan;
        inputs.push(down);
        inputs.push(up);
        if shift {
            inputs.push(key(VK_SHIFT.0, true));
        }
        SendInput(&inputs, size_of::<INPUT>() as i32) as usize == inputs.len()
    };
    let mut stopped = false;
    for &c in &chars {
        if GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0 || GetForegroundWindow().0 as isize != hwnd {
            stopped = true;
            break;
        }
        let ok = match c {
            '\n' | '\r' => tap(VK_RETURN.0, false),
            '\t' => tap(VK_TAB.0, false),
            _ => {
                let scan = VkKeyScanExW(c as u16 as _, hkl);
                // Low byte: the key; high byte: 1 Shift, 2 Ctrl, 4 Alt.
                let (vk, mods) = ((scan & 0xFF) as u16, (scan >> 8) & 0xFF);
                if c as u32 <= 0xFFFF && scan != -1 && mods & !1 == 0 {
                    tap(vk, mods & 1 != 0)
                } else {
                    let mut s = [0u8; 4];
                    crate::inject::apply(0, c.encode_utf8(&mut s), None)
                }
            }
        };
        if !ok {
            stopped = true;
            break;
        }
        // Slow enough for a remote or virtual machine to keep up.
        thread::sleep(Duration::from_millis(8));
    }
    chars.iter_mut().for_each(|c| *c = '\0');
    if stopped {
        overlay::show(tr(T::ToastTypingStopped));
    }
}

/// Queue app-native Ctrl+Z for the most recent selection paste, if it still
/// belongs to the same focused control. Returns whether a command was queued.
pub fn request_undo_selection(hwnd: isize, focus_generation: u64) -> bool {
    let mut undo = SELECTION_UNDO.lock().unwrap();
    let Some(record) = *undo else {
        return false;
    };
    if record.hwnd != hwnd
        || record.focus_generation != focus_generation
        || record.completed_at.elapsed() > MAX_UNDO_AGE
    {
        *undo = None;
        return false;
    }
    let Some(tx) = SENDER.get() else {
        return false;
    };
    if tx
        .try_send(Command::UndoSelection {
            hwnd,
            focus_generation,
            requested_at: Instant::now(),
        })
        .is_ok()
    {
        *undo = None;
        true
    } else {
        false
    }
}

fn run(rx: Receiver<Command>) {
    for cmd in rx.iter() {
        match cmd {
            Command::ConvertSelection {
                hwnd,
                focus_generation,
                requested_at,
            } if requested_at.elapsed() <= MAX_COMMAND_AGE => unsafe {
                convert_selection(hwnd, focus_generation, auto_convert)
            },
            Command::UndoSelection {
                hwnd,
                focus_generation,
                requested_at,
            } if requested_at.elapsed() <= MAX_COMMAND_AGE => unsafe {
                undo_selection(hwnd, focus_generation)
            },
            Command::FixField { hwnd, requested_at }
                if requested_at.elapsed() <= Duration::from_secs(3) =>
            unsafe { fix_field(hwnd) },
            Command::ApplyReview { keep, requested_at }
                if requested_at.elapsed() <= Duration::from_secs(3) =>
            unsafe { apply_review(keep) },
            Command::TypeText {
                hwnd,
                text,
                wait,
                requested_at,
            } if requested_at.elapsed() <= Duration::from_secs(3) => unsafe {
                type_text(hwnd, &text, wait)
            },
            Command::TypeClipboard { hwnd, requested_at }
                if requested_at.elapsed() <= Duration::from_secs(3) =>
            unsafe { type_clipboard(hwnd) },
            Command::RunMacro {
                hwnd,
                steps,
                wait,
                requested_at,
            } if requested_at.elapsed() <= Duration::from_secs(3) => unsafe {
                run_macro(hwnd, steps, wait)
            },
            Command::GiveBackReview {
                hwnd,
                focus_generation,
                guard,
                requested_at,
            } if requested_at.elapsed() <= Duration::from_secs(3) => unsafe {
                give_back_review(hwnd, focus_generation, guard)
            },
            Command::TakeOffer {
                hwnd,
                focus_generation,
                original,
                corrected,
                after,
                caps,
                typed_after,
                guard,
                requested_at,
            } if requested_at.elapsed() <= Duration::from_secs(3) => unsafe {
                take_offer(hwnd, focus_generation, original, corrected, after, caps, typed_after, guard)
            },
            Command::Transform {
                hwnd,
                requested_at,
                transform,
            } if requested_at.elapsed() <= Duration::from_secs(3) => unsafe {
                // The palette has just closed: let focus land back first.
                thread::sleep(Duration::from_millis(200));
                if GetForegroundWindow().0 as isize == hwnd {
                    convert_selection(hwnd, focus::generation(), transform)
                }
            },
            _ => {}
        }
    }
}

unsafe fn convert_selection(hwnd: isize, focus_generation: u64, convert: fn(&str) -> String) {
    if !same_context(hwnd, focus_generation) {
        return;
    }

    if let Some(selection) = focus::selected_text() {
        crate::hook::trace_note("selection: read through UI Automation");
        let mut converted = convert(&selection);
        if converted == *selection {
            crate::hook::trace_note("selection: conversion was a no-op");
            overlay::show(tr(T::ToastNothingToChange));
        } else if !release_modifiers() {
            crate::hook::trace_note("selection: could not release held modifiers");
            overlay::show(tr(T::ErrModifiers));
        } else if same_context(hwnd, focus_generation) {
            type_over_selection(hwnd, focus_generation, &converted);
        }
        converted.zeroize();
        return;
    }
    if !clipboard_fallback() {
        crate::hook::trace_note("selection: not shared by the app; clipboard not used");
        overlay::show(tr(T::ErrSelectionNotShared));
        return;
    }

    let original = match clipboard::snapshot_plain_text() {
        Ok(snapshot) => snapshot,
        Err(clipboard::SnapshotError::Busy) => {
            crate::hook::trace_note("selection: clipboard is busy");
            overlay::show(tr(T::ErrClipboardBusy));
            return;
        }
        Err(clipboard::SnapshotError::NotPlainText) => {
            crate::hook::trace_note("selection: selection conversion needs a plain-text clipboard");
            overlay::show(tr(T::ErrClipboardNotPlain));
            return;
        }
    };

    // The hotkey chord (Shift+CapsLock) may still be physically held; release any
    // modifiers so the injected Ctrl+C/V isn't polluted by them.
    if !release_modifiers() {
        crate::hook::trace_note("selection: could not release held modifiers");
        overlay::show(tr(T::ErrModifiers));
        return;
    }
    if !same_context(hwnd, focus_generation) {
        return;
    }

    let before = clipboard::sequence();
    if !send_chord(VK_C.0) {
        let _ = clipboard::restore_snapshot(&original);
        crate::hook::trace_note("selection: could not copy the selection");
        overlay::show(tr(T::ErrCopy));
        return;
    }
    // Wait for the focused app to answer the copy.
    let deadline = Instant::now() + Duration::from_millis(600);
    while clipboard::sequence() == before && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(8));
    }

    if clipboard::sequence() == before {
        let _ = clipboard::restore_snapshot(&original);
        crate::hook::trace_note("selection: no text selection was copied");
        overlay::show(tr(T::ErrNothingCopied));
        return;
    }

    // A clipboard sequence change only means the owner announced new data; apps
    // such as modern Notepad may render CF_UNICODETEXT a few milliseconds later.
    // Retry the actual read within the same bounded window instead of treating
    // that normal delay as a non-Unicode selection.
    let mut copied_text = None;
    while Instant::now() < deadline && same_context(hwnd, focus_generation) {
        if let Some(text) = clipboard::get_text() {
            copied_text = Some(text);
            break;
        }
        thread::sleep(Duration::from_millis(8));
    }
    let Some(mut selection) = copied_text else {
        let _ = clipboard::restore_snapshot(&original);
        crate::hook::trace_note("selection: selection is not Unicode text");
        overlay::show(tr(T::ErrNotUnicode));
        return;
    };
    if selection.is_empty() {
        crate::hook::trace_note("selection: copied selection was empty");
        let _ = clipboard::restore_snapshot(&original);
        return;
    }

    let mut converted = convert(&selection);
    if converted == selection {
        crate::hook::trace_note("selection: conversion was a no-op");
        // Nothing to flip (e.g. selection already in the right script).
        let _ = clipboard::restore_snapshot(&original);
        selection.zeroize();
        converted.zeroize();
        return;
    }
    if !same_context(hwnd, focus_generation) {
        let _ = clipboard::restore_snapshot(&original);
        selection.zeroize();
        converted.zeroize();
        return;
    }
    // Restore the user's clipboard before changing the document. Unicode input
    // replaces the active selection directly, so there is no asynchronous paste
    // racing a fixed-delay clipboard restore (notably in Word and browsers).
    if !clipboard::restore_snapshot(&original) {
        crate::hook::trace_note("selection: could not restore the clipboard");
        overlay::show(tr(T::ErrRestoreClipboard));
        selection.zeroize();
        converted.zeroize();
        return;
    }
    if !same_context(hwnd, focus_generation) {
        selection.zeroize();
        converted.zeroize();
        return;
    }
    type_over_selection(hwnd, focus_generation, &converted);
    selection.zeroize();
    converted.zeroize();
}

/// Type `converted` over the active selection, which replaces it, and keep
/// the app's own Undo (Ctrl+Z) for it.
unsafe fn type_over_selection(hwnd: isize, focus_generation: u64, converted: &str) {
    if !crate::inject::apply(0, converted, None) {
        overlay::show(tr(T::ErrInjectConversion));
        return;
    }
    crate::stats::record_manual();
    *SELECTION_UNDO.lock().unwrap() = Some(SelectionUndo {
        hwnd,
        focus_generation,
        completed_at: Instant::now(),
    });
}

unsafe fn undo_selection(hwnd: isize, focus_generation: u64) {
    if !same_context(hwnd, focus_generation) {
        return;
    }
    if !release_modifiers() || !same_context(hwnd, focus_generation) {
        return;
    }
    if send_chord(VK_Z.0) {
        overlay::show(tr(T::ToastUndo));
    } else {
        overlay::show(tr(T::ErrSelectionUndo));
    }
}

unsafe fn same_context(hwnd: isize, focus_generation: u64) -> bool {
    let fg = GetForegroundWindow().0 as isize;
    let gen = focus::generation();
    let ok = fg == hwnd && gen == focus_generation;
    if !ok {
        crate::hook::e2e_trace(format!(
            "selection: context lost (hwnd {hwnd:#x} -> {fg:#x}, generation {focus_generation} -> {gen})"
        ));
    }
    ok
}

/// Inject Ctrl+`vk` (down Ctrl, tap key, up Ctrl) as one tagged batch.
unsafe fn send_chord(vk: u16) -> bool {
    let inputs = [
        key(VK_CONTROL.0, false),
        key(vk, false),
        key(vk, true),
        key(VK_CONTROL.0, true),
    ];
    INJECTING.store(true, std::sync::atomic::Ordering::SeqCst);
    let sent = SendInput(&inputs, size_of::<INPUT>() as i32);
    INJECTING.store(false, std::sync::atomic::Ordering::SeqCst);
    sent as usize == inputs.len()
}

/// Make sure no modifier is down before this worker injects a chord.
///
/// The hotkey that asked for this work (Ctrl+Shift+CapsLock, Shift+CapsLock)
/// is usually still being released as the worker starts. Injecting a fake
/// key-up and then our own Ctrl+Z races the typist's real key-ups: a physical
/// Ctrl-up landing between our Ctrl-down and Z turned Undo into a typed `z`,
/// and a still-held Shift turns Ctrl+Z into Ctrl+Shift+Z (redo). So first wait
/// — this is the worker thread, not the hook — for the hands to come off, and
/// only then release whatever is still held.
unsafe fn release_modifiers() -> bool {
    let deadline = Instant::now() + Duration::from_millis(1500);
    while !held_modifiers().is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    let mut ups: Vec<INPUT> = Vec::new();
    crate::inject::release_held(&mut ups);
    if !ups.is_empty() {
        return SendInput(&ups, size_of::<INPUT>() as i32) as usize == ups.len();
    }
    true
}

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
