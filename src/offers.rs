//! Held offers (2.7.0, spec 6.2): a Suggest-mode hint outlives its four-second
//! Tab window. Up to three are kept, newest first, for two minutes; the Accept
//! hotkey takes the newest later, even after the typist kept typing.
//!
//! Pure logic, no OS calls: the keyboard hook owns the queue and does the
//! editing. Every offer is zeroized when dropped.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use zeroize::Zeroize;

/// How many offers are kept (the newest).
pub const MAX_HELD: usize = 3;

/// How long an offer is kept.
pub const HELD_FOR: Duration = Duration::from_secs(120);

/// A wrong-layout word offered as `corrected`, still on screen as `original`.
#[derive(Debug)]
pub struct Offer {
    /// The word as it is on screen.
    pub original: String,
    /// What taking the offer writes.
    pub corrected: String,
    /// When it was made.
    pub at: Instant,
    /// The window it was made in.
    pub hwnd: isize,
    /// The focus generation it was made in (a new field is a new generation).
    pub generation: u64,
    /// A word typed with CapsLock on by accident: taking it also turns
    /// CapsLock off.
    pub caps: bool,
    /// The key that ended the word (it is on screen right after it).
    pub boundary_vk: u16,
    /// Characters on screen after the word, the key that ended it included.
    pub after: usize,
}

impl Offer {
    /// An offer made now, with the boundary key as its only text after it.
    pub fn new(
        original: impl Into<String>,
        corrected: impl Into<String>,
        hwnd: isize,
        generation: u64,
    ) -> Self {
        Self {
            original: original.into(),
            corrected: corrected.into(),
            at: Instant::now(),
            hwnd,
            generation,
            caps: false,
            boundary_vk: 0,
            after: 1,
        }
    }
}

impl Drop for Offer {
    fn drop(&mut self) {
        self.original.zeroize();
        self.corrected.zeroize();
    }
}

/// The held offers, newest first.
#[derive(Debug, Default)]
pub struct OfferQueue {
    held: VecDeque<Offer>,
}

impl OfferQueue {
    pub const fn new() -> Self {
        Self {
            held: VecDeque::new(),
        }
    }

    /// Hold `offer` as the newest; the oldest beyond [`MAX_HELD`] is dropped.
    pub fn push(&mut self, offer: Offer) {
        self.held.push_front(offer);
        self.held.truncate(MAX_HELD);
    }

    pub fn newest(&self) -> Option<&Offer> {
        self.held.front()
    }

    pub fn take_newest(&mut self) -> Option<Offer> {
        self.held.pop_front()
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }

    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Drop the offers older than [`HELD_FOR`].
    pub fn expire(&mut self, now: Instant) {
        self.held
            .retain(|o| now.saturating_duration_since(o.at) < HELD_FOR);
    }

    /// A character, a space, Enter or Tab went in after every held word.
    pub fn typed(&mut self) {
        for o in &mut self.held {
            o.after += 1;
        }
    }

    /// Backspace: an offer whose word it would reach is ended, the others
    /// have one character less after them.
    pub fn backspaced(&mut self) {
        self.held.retain(|o| o.after > 0);
        for o in &mut self.held {
            o.after -= 1;
        }
    }

    /// The newest offer was taken and its text changed length by `delta`:
    /// what is on screen after the older words moved with it.
    pub fn shift_after(&mut self, delta: isize) {
        for o in &mut self.held {
            o.after = o.after.saturating_add_signed(delta);
        }
    }
}

/// How to take `offer` when `typed_after` (the boundary key and everything
/// typed since) is on screen after the word: delete the word and what
/// followed, and write the corrected word and what followed again. Returns the
/// number of backspaces and the text. `None` when the word and its tail no
/// longer fit what the hook keeps before the caret ([`crate::ghost::TAIL`]).
pub fn retype_plan(offer: &Offer, typed_after: &str) -> Option<(usize, String)> {
    let word = offer.original.chars().count();
    let after = typed_after.chars().count();
    if word == 0 || after > crate::ghost::TAIL.saturating_sub(word) {
        return None;
    }
    let mut text = String::with_capacity(offer.corrected.len() + typed_after.len());
    text.push_str(&offer.corrected);
    text.push_str(typed_after);
    Some((word + after, text))
}

/// The kinds of offer that can ask for the one pill, most important first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OfferKind {
    Snippet,
    /// A symbol for what was typed (`->` for an arrow).
    Symbol,
    /// The word as meant on the other layout.
    WrongLayout,
    RememberedLine,
    LongWord,
}

/// Which of the offers asking for the pill shows: one at a time, in the order
/// snippet, symbol, wrong layout, remembered line, long word.
pub fn winner(asking: &[OfferKind]) -> Option<OfferKind> {
    asking.iter().copied().min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_offer_shows_at_a_time_in_the_agreed_order() {
        use OfferKind::*;
        assert_eq!(winner(&[]), None);
        assert_eq!(winner(&[LongWord]), Some(LongWord));
        assert_eq!(
            winner(&[LongWord, RememberedLine, WrongLayout, Symbol, Snippet]),
            Some(Snippet)
        );
        assert_eq!(
            winner(&[LongWord, RememberedLine, WrongLayout, Symbol]),
            Some(Symbol)
        );
        assert_eq!(
            winner(&[LongWord, RememberedLine, WrongLayout]),
            Some(WrongLayout)
        );
        assert_eq!(winner(&[LongWord, RememberedLine]), Some(RememberedLine));
        assert_eq!(winner(&[RememberedLine, Symbol]), Some(Symbol));
    }
}
