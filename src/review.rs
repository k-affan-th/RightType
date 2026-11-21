//! Post-fix field review (2.7.0, spec 6.3): after "Fix this field" fixes every
//! wrong-layout word at once, the fixed words stay open for six seconds so the
//! typist can move a marker with Left/Right and give back any single word with
//! Shift+Backspace without undoing the others.
//!
//! Pure logic, no OS calls: every word pair is zeroized when dropped.

use std::time::{Duration, Instant};

use zeroize::Zeroize;

/// How long a review stays open without a key moving the marker.
pub const REVIEW_FOR: Duration = Duration::from_secs(6);

/// Most individual word lines shown in the list fallback before `+N`.
pub const MAX_LIST_LINES: usize = 8;

/// Active review state for one "Fix this field" pass.
///
/// `pairs` holds `(typed, fixed)` in document order; the marker starts on the
/// last fixed word so pressing Shift+Backspace straight away gives back the
/// last word changed.
#[derive(Debug)]
pub struct FixReview {
    pairs: Vec<(String, String)>,
    given_back: Vec<bool>,
    marker: usize,
    started: Instant,
    hwnd: isize,
    generation: u64,
}

impl FixReview {
    /// Start a review now for `pairs` (`(typed, fixed)`) in `(hwnd, generation)`.
    pub fn new(pairs: Vec<(String, String)>, hwnd: isize, generation: u64) -> Self {
        Self::new_at(pairs, hwnd, generation, Instant::now())
    }

    /// Start a review stamped at `started` (for deterministic tests).
    pub fn new_at(
        pairs: Vec<(String, String)>,
        hwnd: isize,
        generation: u64,
        started: Instant,
    ) -> Self {
        let len = pairs.len();
        Self {
            pairs,
            given_back: vec![false; len],
            marker: len.saturating_sub(1),
            started,
            hwnd,
            generation,
        }
    }

    /// Index into `pairs` currently marked.
    pub fn marker(&self) -> usize {
        self.marker
    }

    /// Window handle this review belongs to.
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Focus generation this review belongs to.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// When the current 6-second window began.
    pub fn started(&self) -> Instant {
        self.started
    }

    /// Every `(typed, fixed)` pair of this review, in document order.
    pub fn pairs(&self) -> &[(String, String)] {
        &self.pairs
    }

    /// Whether `(hwnd, generation)` is still the field this review was opened in.
    pub fn is_same_context(&self, hwnd: isize, generation: u64) -> bool {
        self.hwnd == hwnd && self.generation == generation
    }

    /// Whether the pair at `index` has already been given back.
    pub fn is_given_back(&self, index: usize) -> bool {
        self.given_back.get(index).copied().unwrap_or(true)
    }

    /// How many fixed words are still in the review (not yet given back).
    pub fn remaining_len(&self) -> usize {
        self.given_back.iter().filter(|&&g| !g).count()
    }

    /// The marked word as `(index, fixed, original)`, if one is still active.
    pub fn marked(&self) -> Option<(usize, &str, &str)> {
        if self.marker < self.pairs.len() && !self.given_back[self.marker] {
            let (original, fixed) = &self.pairs[self.marker];
            Some((self.marker, fixed.as_str(), original.as_str()))
        } else {
            None
        }
    }

    /// Position of the marked word among the still-remaining words (for the
    /// list fallback).
    pub fn active_marker_position(&self) -> Option<usize> {
        if self.marker >= self.pairs.len() || self.given_back[self.marker] {
            return None;
        }
        let pos = (0..self.marker).filter(|&i| !self.given_back[i]).count();
        Some(pos)
    }

    /// Move the marker by `delta` across remaining fixed words, wrapping at
    /// either end, and restart the 6-second window.
    pub fn move_marker(&mut self, delta: i32) {
        self.move_marker_at(delta, Instant::now());
    }

    /// [`Self::move_marker`] with an explicit clock reading.
    pub fn move_marker_at(&mut self, delta: i32, now: Instant) {
        let active: Vec<usize> = (0..self.pairs.len())
            .filter(|&i| !self.given_back[i])
            .collect();
        if active.is_empty() {
            return;
        }
        let pos = active
            .iter()
            .position(|&i| i == self.marker)
            .unwrap_or(active.len() - 1);
        let next = (pos as isize + delta as isize).rem_euclid(active.len() as isize) as usize;
        self.marker = active[next];
        self.started = now;
    }

    /// Mark the currently marked word as given back, returning
    /// `(index, fixed, original)`. Keeps the remaining words open and moves the
    /// marker to the nearest remaining word before it (or the last remaining
    /// word after it).
    pub fn give_back(&mut self) -> Option<(usize, String, String)> {
        self.give_back_at(Instant::now())
    }

    /// [`Self::give_back`] with an explicit clock reading.
    pub fn give_back_at(&mut self, now: Instant) -> Option<(usize, String, String)> {
        if self.marker >= self.pairs.len() || self.given_back[self.marker] {
            return None;
        }
        let idx = self.marker;
        self.given_back[idx] = true;
        let (original, fixed) = &self.pairs[idx];
        let result = (idx, fixed.clone(), original.clone());
        if let Some(next) = (0..idx)
            .rev()
            .find(|&i| !self.given_back[i])
            .or_else(|| (idx + 1..self.pairs.len()).rev().find(|&i| !self.given_back[i]))
        {
            self.marker = next;
        }
        self.started = now;
        Some(result)
    }

    /// Whether the review is still open at `now`: at least one fixed word
    /// remains and less than [`REVIEW_FOR`] (6 s) has elapsed since it opened
    /// or was last moved.
    pub fn is_open(&self, now: Instant) -> bool {
        self.given_back.iter().any(|&g| !g)
            && now.saturating_duration_since(self.started) < REVIEW_FOR
    }

    /// Milliseconds left before the 6-second window closes at `now` (0 if
    /// already closed).
    pub fn remaining_ms(&self, now: Instant) -> u32 {
        if !self.is_open(now) {
            return 0;
        }
        REVIEW_FOR
            .saturating_sub(now.saturating_duration_since(self.started))
            .as_millis()
            .min(u32::MAX as u128) as u32
    }

    /// Lines and marked row index for the caret list fallback: `typed → fixed`
    /// for up to [`MAX_LIST_LINES`] (8) remaining words, sliding to keep the
    /// marked word visible when more than 8 remain, followed by `+N` for the
    /// hidden count. The returned row index always points at the marked word
    /// itself (never at `+N`).
    pub fn list_window(&self) -> (Vec<String>, Option<usize>) {
        let active: Vec<usize> = (0..self.pairs.len())
            .filter(|&i| !self.given_back[i])
            .collect();
        if active.is_empty() {
            return (Vec::new(), None);
        }
        let pos = active.iter().position(|&i| i == self.marker);
        let total = active.len();
        let start = if total <= MAX_LIST_LINES {
            0
        } else {
            let p = pos.unwrap_or(total - 1);
            (p + 1)
                .saturating_sub(MAX_LIST_LINES)
                .min(total - MAX_LIST_LINES)
        };
        let end = (start + MAX_LIST_LINES).min(total);
        let mut out = Vec::with_capacity(end - start + usize::from(total > MAX_LIST_LINES));
        for &idx in &active[start..end] {
            let (typed, fixed) = &self.pairs[idx];
            out.push(format!("{typed} → {fixed}"));
        }
        let extra = total.saturating_sub(MAX_LIST_LINES);
        if extra > 0 {
            out.push(format!("+{extra}"));
        }
        let marked_row = pos.map(|p| p - start);
        (out, marked_row)
    }

    /// Lines for the caret list fallback: `typed → fixed` for each remaining
    /// word in the current window of up to [`MAX_LIST_LINES`] (8) entries,
    /// followed by `+N` when more remain.
    pub fn list_lines(&self) -> Vec<String> {
        self.list_window().0
    }
}

impl Drop for FixReview {
    fn drop(&mut self) {
        for (typed, fixed) in &mut self.pairs {
            typed.zeroize();
            fixed.zeroize();
        }
        self.pairs.clear();
    }
}

/// Whether `c` is a combining mark that joins the preceding base character into
/// a single grapheme cluster (Thai above/below vowels & tone marks, plus
/// Unicode combining diacritical marks).
pub fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' | '\u{0300}'..='\u{036F}'
    )
}

/// Count grapheme clusters in `text` (matching UIA `TextUnit_Character` in
/// Chrome/Word, where Thai base letters plus combining marks count as one).
pub fn cluster_count(text: &str) -> usize {
    text.chars().filter(|&c| !is_combining_mark(c)).count()
}

/// Convert a Rust `char` span `(char_start, char_len)` inside `before_caret`
/// into a `(clusters_back_from_caret, word_clusters)` span for UIA
/// `TextUnit_Character` stepping. Returns `None` when the span is empty or
/// lies past `before_caret`.
pub fn cluster_span_before_caret(
    before_caret: &str,
    char_start: usize,
    char_len: usize,
) -> Option<(usize, usize)> {
    if char_len == 0 {
        return None;
    }
    let byte_start = before_caret.char_indices().nth(char_start).map(|(b, _)| b)?;
    let byte_end = before_caret[byte_start..]
        .char_indices()
        .nth(char_len)
        .map(|(rel, _)| byte_start + rel)
        .or_else(|| {
            (before_caret[byte_start..].chars().count() == char_len).then_some(before_caret.len())
        })?;
    let total_clusters = cluster_count(before_caret);
    let prefix_clusters = cluster_count(&before_caret[..byte_start]);
    let word_clusters = cluster_count(&before_caret[byte_start..byte_end]);
    if word_clusters == 0 || prefix_clusters >= total_clusters {
        return None;
    }
    Some((total_clusters - prefix_clusters, word_clusters))
}

/// A character that belongs inside a word (letter, digit, or combining mark).
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}

/// If `text` holds `word` as a whole word starting at character offset
/// `char_start` (bounded on both sides by start/end of text, whitespace, or
/// punctuation — never a letter, digit, or combining mark), return which
/// non-overlapping match (0-based, matching UI Automation `FindText`) it is.
/// `None` when `word` is not at `char_start` or is only a prefix/substring of a
/// longer word.
pub fn verified_match_at(text: &str, char_start: usize, word: &str) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let byte_start = text.char_indices().nth(char_start).map(|(b, _)| b)?;
    if !text[byte_start..].starts_with(word) {
        return None;
    }
    let before = text[..byte_start].chars().next_back();
    let after = text[byte_start + word.len()..].chars().next();
    if before.is_some_and(is_word_char) || after.is_some_and(is_word_char) {
        return None;
    }
    text.match_indices(word)
        .enumerate()
        .find(|&(_, (at, _))| at == byte_start)
        .map(|(nth, _)| nth)
}

/// What the keyboard hook should do with a key-down while a field review may
/// be open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewKeyAction {
    /// No review is open (or it just closed on this key): handle normally.
    Pass,
    /// Handled by the review (Left, Right, Esc, or Shift+Backspace repeat):
    /// swallow the key.
    Swallow,
    /// Shift+Backspace while open: start a key hold and queue give-back.
    GiveBack,
}

/// Pure result of applying a key-down to an active [`FixReview`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyOutcome {
    pub action: ReviewKeyAction,
    /// Whether the review must now be closed and cleared.
    pub close: bool,
    /// Whether the UI tint / list / timer needs to refresh.
    pub sync_ui: bool,
    /// Optional diagnostic trace note (never contains typed text).
    pub note: Option<&'static str>,
}

/// Pure decision logic for `manual::review_key`: decide how a key-down `(vk,
/// modifiers, repeat)` interacts with an active `FixReview` at `now`.
#[allow(clippy::too_many_arguments)]
pub fn review_key_step(
    active: &mut FixReview,
    vk: u16,
    shift: bool,
    ctrl: bool,
    alt: bool,
    win: bool,
    repeat: bool,
    hwnd: isize,
    generation: u64,
    now: Instant,
) -> KeyOutcome {
    // Pure modifiers (Shift before Shift+Backspace, Ctrl before Ctrl+Z) keep
    // the review open until the main key arrives.
    if crate::offers::is_modifier_vk(vk) {
        return KeyOutcome {
            action: ReviewKeyAction::Pass,
            close: false,
            sync_ui: false,
            note: None,
        };
    }
    if !active.is_open(now) || !active.is_same_context(hwnd, generation) {
        return KeyOutcome {
            action: ReviewKeyAction::Pass,
            close: true,
            sync_ui: true,
            note: None,
        };
    }
    const VK_BACK_U16: u16 = 0x08;
    const VK_ESCAPE_U16: u16 = 0x1B;
    const VK_LEFT_U16: u16 = 0x25;
    const VK_RIGHT_U16: u16 = 0x27;
    let plain = !shift && !ctrl && !alt && !win;
    if vk == VK_LEFT_U16 && plain {
        active.move_marker_at(-1, now);
        return KeyOutcome {
            action: ReviewKeyAction::Swallow,
            close: false,
            sync_ui: true,
            note: Some("review: marker left"),
        };
    }
    if vk == VK_RIGHT_U16 && plain {
        active.move_marker_at(1, now);
        return KeyOutcome {
            action: ReviewKeyAction::Swallow,
            close: false,
            sync_ui: true,
            note: Some("review: marker right"),
        };
    }
    if vk == VK_BACK_U16 && shift && !ctrl && !alt && !win {
        return KeyOutcome {
            action: if repeat {
                ReviewKeyAction::Swallow
            } else {
                ReviewKeyAction::GiveBack
            },
            close: false,
            sync_ui: false,
            note: None,
        };
    }
    if vk == VK_ESCAPE_U16 && !ctrl && !alt && !win {
        return KeyOutcome {
            action: ReviewKeyAction::Swallow,
            close: true,
            sync_ui: true,
            note: Some("review: closed with Esc"),
        };
    }
    // Any other key ends the review and passes to the app unchanged.
    KeyOutcome {
        action: ReviewKeyAction::Pass,
        close: true,
        sync_ui: true,
        note: Some("review: closed by another key"),
    }
}
