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

/// A character that is part of a word: a letter or digit, or a mark that
/// joins the letter before it (Thai vowel and tone marks, combining accents).
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            c,
            '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' | '\u{0300}'..='\u{036F}'
        )
}

/// Which place of `word` in `text` an offer was made for, counted the way
/// UI Automation's `FindText` counts them (each search starts where the last
/// hit ended, so hits never overlap; `select_in_field(word, nth)` takes this
/// number). The place is the last one that is a whole word (no letter or
/// mark against an edge that is itself a letter) and has exactly `after`
/// characters after it, as the offer's own place had. `None` when there is
/// no such place: the offer is then dropped.
pub fn find_place(text: &str, word: &str, after: usize) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let first_word = word.chars().next().is_some_and(is_word_char);
    let last_word = word.chars().next_back().is_some_and(is_word_char);
    let mut found = None;
    for (nth, (at, hit)) in text.match_indices(word).enumerate() {
        let before = text[..at].chars().next_back();
        let rest = &text[at + hit.len()..];
        let whole = !(first_word && before.is_some_and(is_word_char))
            && !(last_word && rest.chars().next().is_some_and(is_word_char));
        if whole {
            found = Some((nth, rest.chars().count()));
        }
    }
    found
        .filter(|&(_, following)| following == after)
        .map(|(nth, _)| nth)
}

/// What the manual worker did when it took an offer, handed back to the hook
/// thread together with where it was queued. Wiped when dropped.
pub struct WorkerTook {
    pub original: zeroize::Zeroizing<String>,
    pub corrected: zeroize::Zeroizing<String>,
    /// The text after the word, when it was rewritten with it (Undo).
    pub retyped_after: Option<zeroize::Zeroizing<String>>,
    /// The window and focus generation the take was queued in.
    pub hwnd: isize,
    pub generation: u64,
}

/// What of a finished take still applies where the hook is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplyPlan {
    /// The count and learning: they happened, wherever the focus is now.
    pub count: bool,
    /// The older offers' places, Undo and the keyboard language: only for the
    /// field the take was made in.
    pub here: bool,
}

/// Decide what applies for `took`, given the window and focus generation now.
pub fn apply_plan(took: &WorkerTook, now: (isize, u64)) -> ApplyPlan {
    ApplyPlan {
        count: true,
        here: (took.hwnd, took.generation) == now,
    }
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

    fn took(hwnd: isize, generation: u64, tag: &str) -> WorkerTook {
        WorkerTook {
            original: zeroize::Zeroizing::new(tag.into()),
            corrected: zeroize::Zeroizing::new("c".into()),
            retyped_after: None,
            hwnd,
            generation,
        }
    }

    #[test]
    fn a_take_from_another_field_counts_but_does_not_touch_this_one() {
        let t = took(10, 3, "a");
        assert_eq!(apply_plan(&t, (10, 3)), ApplyPlan { count: true, here: true });
        assert_eq!(apply_plan(&t, (10, 4)), ApplyPlan { count: true, here: false });
        assert_eq!(apply_plan(&t, (11, 3)), ApplyPlan { count: true, here: false });
    }

    #[test]
    fn finished_takes_are_applied_in_the_order_they_finished() {
        let mut queue: Vec<WorkerTook> = vec![took(1, 1, "first"), took(1, 1, "second")];
        let order: Vec<String> = queue.drain(..).map(|t| t.original.to_string()).collect();
        assert_eq!(order, ["first", "second"]);
    }

    #[test]
    fn find_place_wants_a_whole_word() {
        assert_eq!(find_place("the other", "the", 6), Some(0));
        assert_eq!(find_place("x other", "the", 3), None, "the inside other");
        assert_eq!(find_place("big data", "a", 3), None, "a inside data");
        assert_eq!(find_place("big a ", "a", 1), Some(0));
        // The last whole word, counted over every hit (UIA counts them all).
        assert_eq!(find_place("vd other vd the vd", "vd", 0), Some(2));
        assert_eq!(find_place("vd vd end", "vd", 4), Some(1));
        assert_eq!(find_place("abab ab", "ab", 0), Some(2), "hits do not overlap");
        // The text after the word must be what was typed after it.
        assert_eq!(find_place("vd vd", "vd", 9), None);
        assert_eq!(find_place("vd ", "vd", 4), None);
    }

    #[test]
    fn find_place_with_thai_marks() {
        assert_eq!(find_place("เรา สวัสดี ", "สวัสดี", 1), Some(0));
        assert_eq!(find_place("สวัสดีครับ ", "สวัสดี", 1), None, "a longer word");
        assert_eq!(find_place("ก็ ", "ก", 1), None, "a mark joins the letter");
        assert_eq!(find_place("l;ylfu  ", "l;ylfu", 2), Some(0));
    }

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
