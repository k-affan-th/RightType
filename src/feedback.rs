//! Wave 1 feedback dispatch: pure decision logic plus a lock-free, bounded,
//! non-blocking queue the keyboard hook posts to. A worker thread (started by
//! the integration layer) plays the sound and drives Liquid-Ink; the hook only
//! does a few atomic operations and one `try_send` of a small `Copy` value.

use crate::audio::FeedbackSound;
use crate::liquid_ink::MorphMetrics;
use crate::safety::is_high_entropy_secret;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::OnceLock;

/// What happened, from the hook's point of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedbackKind {
    Correction,
    LanguageSwitch,
    /// An offer is held for the Accept key.
    Offer,
}

/// Is the word secret-like (entropy shield) or typed in a password field?
#[inline]
pub fn is_quarantined(word: &str, in_password_field: bool) -> bool {
    in_password_field || is_high_entropy_secret(word)
}

/// Which sound (if any) to play.
#[inline]
pub fn choose_sound(
    kind: FeedbackKind,
    quarantined: bool,
    audio_enabled: bool,
) -> Option<FeedbackSound> {
    if !audio_enabled {
        return None;
    }
    // A held offer says nothing about a secret: no sound at all.
    if kind == FeedbackKind::Offer {
        return (!quarantined).then_some(FeedbackSound::Offer);
    }
    Some(if quarantined {
        FeedbackSound::SecretQuarantine
    } else {
        match kind {
            FeedbackKind::Correction => FeedbackSound::Correction,
            FeedbackKind::LanguageSwitch => FeedbackSound::LanguageSwitch,
            FeedbackKind::Offer => FeedbackSound::Offer,
        }
    })
}

/// Should Liquid-Ink morph? Never for quarantined words, never without a
/// usable caret (unavailable or the (0,0) placeholder).
#[inline]
pub fn should_morph(ink_enabled: bool, quarantined: bool, caret: Option<(i32, i32)>) -> bool {
    ink_enabled && !quarantined && matches!(caret, Some((x, y)) if !(x == 0 && y == 0))
}

/// Room for a long Thai word (three bytes a letter): the effect measures it.
const TEXT_CAP: usize = 96;

/// Fixed inline text, truncated at a char boundary: no heap allocation.
#[derive(Clone, Copy)]
pub struct InlineText {
    len: u8,
    buf: [u8; TEXT_CAP],
}

impl InlineText {
    pub fn new(s: &str) -> Self {
        let mut n = s.len().min(TEXT_CAP);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        let mut buf = [0u8; TEXT_CAP];
        buf[..n].copy_from_slice(&s.as_bytes()[..n]);
        Self { len: n as u8, buf }
    }
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len as usize]).unwrap_or("")
    }
}

/// One queued event. Quarantined events carry no text at all.
#[derive(Clone, Copy)]
pub struct Event {
    pub kind: FeedbackKind,
    pub quarantined: bool,
    pub old: InlineText,
    pub new: InlineText,
}

static AUDIO_ON: AtomicBool = AtomicBool::new(false);
static INK_ON: AtomicBool = AtomicBool::new(false);
static OFFER_SOUND_ON: AtomicBool = AtomicBool::new(true);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static TX: OnceLock<SyncSender<Event>> = OnceLock::new();

pub fn set_audio_click(on: bool) {
    AUDIO_ON.store(on, Ordering::Relaxed);
}
pub fn audio_click() -> bool {
    AUDIO_ON.load(Ordering::Relaxed)
}
/// The sound for a held offer (on top of the audio click switch).
pub fn set_offer_sound(on: bool) {
    OFFER_SOUND_ON.store(on, Ordering::Relaxed);
}
pub fn offer_sound() -> bool {
    OFFER_SOUND_ON.load(Ordering::Relaxed)
}
pub fn set_liquid_ink(on: bool) {
    INK_ON.store(on, Ordering::Relaxed);
}
pub fn liquid_ink() -> bool {
    INK_ON.load(Ordering::Relaxed)
}
/// Events dropped because the queue was full (bursts never block).
pub fn dropped() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

/// Create the queue (once). The caller owns the returned receiver's worker.
pub fn init_queue(capacity: usize) -> Option<Receiver<Event>> {
    let (tx, rx) = sync_channel(capacity.max(1));
    TX.set(tx).ok()?;
    Some(rx)
}

/// Outcome of one dispatch attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispatched {
    Skipped,
    Queued,
    Dropped,
}

/// Injectable core of [`dispatch`]: non-blocking, no allocation, never panics.
pub fn dispatch_with(
    tx: Option<&SyncSender<Event>>,
    audio: bool,
    ink: bool,
    kind: FeedbackKind,
    old: &str,
    new: &str,
    in_password_field: bool,
) -> Dispatched {
    if !audio && !ink {
        return Dispatched::Skipped;
    }
    let Some(tx) = tx else { return Dispatched::Skipped };
    let quarantined = is_quarantined(new, in_password_field) || is_quarantined(old, false);
    let ev = Event {
        kind,
        quarantined,
        old: if quarantined { InlineText::new("") } else { InlineText::new(old) },
        new: if quarantined { InlineText::new("") } else { InlineText::new(new) },
    };
    match tx.try_send(ev) {
        Ok(()) => Dispatched::Queued,
        Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => Dispatched::Dropped,
    }
}

/// Hook-side entry point (process-global flags and queue).
#[inline]
pub fn dispatch(kind: FeedbackKind, old: &str, new: &str, in_password_field: bool) {
    let audio = AUDIO_ON.load(Ordering::Relaxed)
        && (kind != FeedbackKind::Offer || offer_sound());
    let r = dispatch_with(
        TX.get(),
        audio,
        INK_ON.load(Ordering::Relaxed),
        kind,
        old,
        new,
        in_password_field,
    );
    if r == Dispatched::Dropped {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Worker-side handling of one event. `caret` is looked up here, off the hook.
pub fn handle(
    ev: &Event,
    caret: impl FnOnce() -> Option<(i32, i32, f32)>,
    morph: impl FnOnce(&str, &str, MorphMetrics),
) {
    let audio = audio_click() && (ev.kind != FeedbackKind::Offer || offer_sound());
    handle_with(ev, audio, liquid_ink(), crate::audio::play, caret, morph)
}

/// Injectable core of [`handle`].
pub fn handle_with(
    ev: &Event,
    audio: bool,
    ink: bool,
    play: impl FnOnce(FeedbackSound),
    caret: impl FnOnce() -> Option<(i32, i32, f32)>,
    morph: impl FnOnce(&str, &str, MorphMetrics),
) {
    if let Some(s) = choose_sound(ev.kind, ev.quarantined, audio) {
        play(s);
    }
    if ev.kind == FeedbackKind::Correction && ink && !ev.quarantined {
        if let Some((x, y, h)) = caret() {
            if should_morph(true, false, Some((x, y))) {
                morph(ev.old.as_str(), ev.new.as_str(), MorphMetrics::new(x, y, h));
            }
        }
    }
}
