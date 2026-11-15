//! Where the text cursor is, and what is drawn next to it — Windows only.
//!
//! When RightType switches the keyboard layout (after fixing a word, or after
//! a flip) a small `TH` / `EN` tag flashes above the text cursor, where the
//! eyes already are, instead of only in the taskbar. The Suggest hint is
//! shown there too. Only the layout name or the suggested word is drawn —
//! never the text around the cursor — and nothing is recorded.
//!
//! The position comes from the system caret (`GetGUIThreadInfo`), which
//! classic Win32 controls and Office keep up to date, and otherwise from UI
//! Automation's text pattern (Chrome, Windows 11 Notepad and Electron apps
//! draw their own cursor and have no system caret). Both are looked up on a
//! worker thread, never in the keyboard hook ([`overlay_anchor`]). Where
//! neither says, nothing is drawn at the cursor (the taskbar still shows the
//! language) and an offer or message goes to the screen corner.
//!
//! How much is drawn is the feedback level ([`level`]); a tag or preview
//! waits for a pause in typing ([`ask`]).

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};

use righttype::offer_pill::{
    keeps_pending, quiet_check, waits_for_quiet, FeedbackLevel, OverlayKind, Quiet,
};
use righttype::policy::InputLayout;

use crate::overlay::{self, Anchor};

/// How much is put at the text cursor (Settings → General → Feedback level),
/// as an index into [`FeedbackLevel::ALL`]. Normal until a setting says
/// otherwise.
static LEVEL: AtomicU8 = AtomicU8::new(1);

/// The feedback level.
pub fn level() -> FeedbackLevel {
    FeedbackLevel::ALL[LEVEL.load(Ordering::Relaxed) as usize % FeedbackLevel::ALL.len()]
}

/// Choose the feedback level.
pub fn set_level(level: FeedbackLevel) {
    let at = FeedbackLevel::ALL
        .iter()
        .position(|l| *l == level)
        .unwrap_or(1);
    LEVEL.store(at as u8, Ordering::Relaxed);
}

/// Whether the language tag is shown (Normal and Detailed).
pub fn is_enabled() -> bool {
    level().shows(OverlayKind::LanguageTag)
}

/// Whether the preview of the word being typed is shown (Detailed).
pub fn shows_preview() -> bool {
    level().shows(OverlayKind::Preview)
}

/// Milliseconds on the clock the key stamps use.
pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// When the typist's last key went down (see [`note_key`]).
static LAST_KEY_MS: AtomicU64 = AtomicU64::new(0);

/// A key of the typist's went down. One atomic store: the keyboard hook
/// calls this on every key.
#[inline]
pub fn note_key() {
    LAST_KEY_MS.store(now_ms(), Ordering::Relaxed);
    overlay::note_key();
}

/// When the typist's last key went down, on the [`now_ms`] clock.
pub fn last_key_ms() -> u64 {
    LAST_KEY_MS.load(Ordering::Relaxed)
}

/// The text cursor of the foreground window, in screen pixels.
pub fn caret_rect() -> Option<RECT> {
    unsafe {
        let foreground = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(foreground, None);
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread, &mut gui).is_err() || gui.hwndCaret.0.is_null() {
            return None;
        }
        let rc = gui.rcCaret;
        if rc.bottom <= rc.top {
            return None;
        }
        let mut top_left = POINT {
            x: rc.left,
            y: rc.top,
        };
        let mut bottom_right = POINT {
            x: rc.right,
            y: rc.bottom,
        };
        if !ClientToScreen(gui.hwndCaret, &mut top_left).as_bool()
            || !ClientToScreen(gui.hwndCaret, &mut bottom_right).as_bool()
        {
            return None;
        }
        Some(RECT {
            left: top_left.x,
            top: top_left.y,
            right: bottom_right.x.max(top_left.x + 1),
            bottom: bottom_right.y,
        })
    }
}

/// The window the text cursor is in (the text box), in screen pixels: what
/// an effect on the text must stay inside.
pub fn caret_box() -> Option<RECT> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let foreground = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(foreground, None);
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread, &mut gui).is_err() || gui.hwndCaret.0.is_null() {
            return None;
        }
        let mut rc = RECT::default();
        GetWindowRect(gui.hwndCaret, &mut rc).ok()?;
        Some(rc)
    }
}

/// The text cursor from the system caret or, failing that, UI Automation
/// (asked off the UI thread, waited for at most [`UIA_WAIT`]: the keyboard
/// hook runs on the UI thread, and a key it does not answer in time goes to
/// the app unseen). UI thread, outside the keyboard hook.
pub fn find_caret() -> Option<RECT> {
    let started = Instant::now();
    let found = caret_rect()
        .or_else(|| crate::focus::uia_caret_rect_within(crate::hook::budget_left(UIA_WAIT)));
    crate::hook::e2e_trace(format!(
        "caret lookup in {} ms (found={})",
        started.elapsed().as_millis(),
        found.is_some()
    ));
    found
}

/// How long [`find_caret`] waits for UI Automation: well inside the time
/// Windows gives a low-level keyboard hook.
const UIA_WAIT: Duration = Duration::from_millis(80);

/// How long the overlay worker waits for UI Automation (spec rule 6).
const OVERLAY_UIA_WAIT: Duration = Duration::from_millis(60);

/// Where the text cursor is, for something drawn next to it: the system
/// caret, then UI Automation (at most 60 ms). Never the keyboard hook: the
/// overlay worker and the effect's thread call this.
pub fn overlay_anchor() -> Option<RECT> {
    let started = Instant::now();
    let found = caret_rect().or_else(|| crate::focus::overlay_caret_rect_within(OVERLAY_UIA_WAIT));
    crate::hook::e2e_trace(format!(
        "overlay anchor in {} ms (found={})",
        started.elapsed().as_millis(),
        found.is_some()
    ));
    found
}

/// The text field the cursor `at` is in: the system caret's window, or the
/// field UI Automation last found, when it holds the cursor. For keeping a
/// capsule inside the text instead of on the app's toolbar.
pub fn field_rect(at: RECT) -> Option<RECT> {
    let holds = |f: &RECT| {
        f.left <= at.left && f.top <= at.top && f.right >= at.right && f.bottom >= at.bottom
    };
    caret_box()
        .filter(holds)
        .or_else(|| crate::focus::uia_field_rect().filter(holds))
}

/// The last answer of the UI Automation poller, and when it was asked.
static UIA_SEEN: Mutex<Option<(Instant, Option<RECT>)>> = Mutex::new(None);

/// A thread that asks UI Automation for the cursor whenever it is kicked:
/// the effect's thread draws frames and must not wait on an app.
fn uia_poller() -> &'static SyncSender<()> {
    static POLLER: OnceLock<SyncSender<()>> = OnceLock::new();
    POLLER.get_or_init(|| {
        let (tx, rx) = sync_channel::<()>(1);
        let _ = std::thread::Builder::new()
            .name("caret-poll".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    let asked = Instant::now();
                    let at = crate::focus::overlay_caret_rect_within(OVERLAY_UIA_WAIT);
                    if let Ok(mut seen) = UIA_SEEN.lock() {
                        *seen = Some((asked, at));
                    }
                }
            });
        tx
    })
}

/// The cursor for the correction effect, without waiting: the system caret,
/// or (when `allow_uia`) the newest UI Automation answer asked for at or
/// after `not_before`, with the time it was asked. A poll is started when
/// none is running. `None` while there is no answer yet or no cursor.
pub fn effect_cursor(not_before: Instant, allow_uia: bool) -> Option<(RECT, Option<Instant>)> {
    if let Some(rc) = caret_rect() {
        return Some((rc, None));
    }
    if !allow_uia {
        return None;
    }
    let _ = uia_poller().try_send(());
    let (asked, at) = (*UIA_SEEN.lock().ok()?)?;
    if asked < not_before {
        return None;
    }
    at.map(|rc| (rc, Some(asked)))
}

/// Something to show at the cursor once it is found.
pub struct Ask {
    /// The overlay's generation when asked: a hide in between cancels it.
    pub generation: u64,
    /// Whether it is still wanted (the overlay's generation is this one).
    pub current: Box<dyn Fn(u64) -> bool + Send>,
    /// A tag or preview: waits for a pause in typing and is shown only at a
    /// level that has it. `None` for an offer or a message.
    pub soft: Option<OverlayKind>,
    /// The key it was asked after ([`last_key_ms`] when asked).
    pub key_ms: u64,
    /// Shows it; given the cursor, or `None` when there is none.
    pub show: Box<dyn FnOnce(Option<RECT>) + Send>,
}

/// Find the cursor on the overlay worker (never on the caller's thread,
/// which may be the keyboard hook) and then run `ask.show`.
pub fn ask(ask: Ask) {
    static WORKER: OnceLock<Sender<Ask>> = OnceLock::new();
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = channel::<Ask>();
        let _ = std::thread::Builder::new()
            .name("overlay-anchor".into())
            .spawn(move || overlay_worker(rx));
        tx
    });
    let _ = tx.send(ask);
}

fn overlay_worker(rx: std::sync::mpsc::Receiver<Ask>) {
    // One tag or preview waits at a time: a newer one replaces it. An offer
    // or a message never waits.
    let mut soft: Option<Ask> = None;
    loop {
        let wait = soft.as_ref().map(|a| match quiet_check(a.key_ms, last_key_ms(), now_ms()) {
            Quiet::Wait(ms) => Duration::from_millis(ms.max(1)),
            _ => Duration::ZERO,
        });
        let got = match wait {
            Some(d) => rx.recv_timeout(d),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(a) if a.soft.is_some_and(waits_for_quiet) => {
                // A request that outranks the waiting one does not replace it.
                let keep = match (&soft, a.soft) {
                    (Some(p), Some(new)) => p.soft.is_some_and(|k| keeps_pending(k, new)),
                    _ => false,
                };
                if !keep {
                    soft = Some(a);
                }
            }
            Ok(a) => resolve(a),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(a) = soft.take() {
            if !(a.current)(a.generation) {
                continue;
            }
            match quiet_check(a.key_ms, last_key_ms(), now_ms()) {
                Quiet::Drop => {}
                Quiet::Show => resolve(a),
                Quiet::Wait(_) => soft = Some(a),
            }
        }
    }
}

fn resolve(a: Ask) {
    if !(a.current)(a.generation) {
        return;
    }
    if let Some(kind) = a.soft {
        // Only where the level has it, and never at a password field.
        if !level().shows(kind) || crate::focus::is_password_field() {
            return;
        }
    }
    let at = overlay_anchor();
    if (a.current)(a.generation) {
        (a.show)(at);
    }
}

/// RightType just switched the layout to `layout`: flash its tag at the caret
/// (found on a worker, after a pause in typing; no caret, no tag).
pub fn layout_switched(layout: InputLayout) {
    if !is_enabled() {
        return;
    }
    overlay::badge_at_caret(match layout {
        InputLayout::ThaiKedmanee => "ไทย",
        InputLayout::UsQwerty => "ENG",
    });
}

/// Where the Suggest hint goes: next to the caret at every feedback level
/// (offers are shown at all of them), the corner when no cursor is found.
pub fn hint_anchor() -> Anchor {
    Anchor::Caret
}
