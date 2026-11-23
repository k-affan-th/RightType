//! Remembered lines typed often (2.7.0, spec 6.4) — **off by default.**
//!
//! Tracks complete lines typed in a single field (from its start or the last
//! Enter up to Enter, with no caret move in between; 10 to 120 characters).
//! A line becomes remembered after [`SIGHTINGS_TO_REMEMBER`] (3) sightings;
//! until then candidates stay in memory only (at most [`MAX_CANDIDATES`],
//! zeroized, gone at exit). At most [`MAX_REMEMBERED`] (200) remembered lines
//! are kept in `%APPDATA%\RightType\phrases.txt`.
//!
//! When at least [`MIN_OFFER_PREFIX`] (6) characters are typed at the start of
//! a line and **exactly one** remembered line starts with them, the rest is
//! offered for Tab.
//!
//! Privacy guards: nothing from a guarded field (password field, terminal,
//! wallet, code editor, inline-completing field, seed-phrase guard), no line
//! containing a secret-shaped token (`secret::is_secret_token`), and no line
//! containing a run of 4 or more digits in a row is ever kept.
//!
//! Pure logic, no OS calls: unit- and integration-testable without Win32.

use std::collections::VecDeque;
use std::path::Path;

use zeroize::Zeroize;

use crate::ghost::Then;
use crate::{code, safety, secret};

/// Minimum length (in Unicode scalar values) of a line to remember.
pub const MIN_LINE_CHARS: usize = 10;
/// Maximum length (in Unicode scalar values) tracked and remembered for a line.
pub const MAX_LINE_CHARS: usize = 120;
/// Minimum typed prefix length at the start of a line before an offer opens.
pub const MIN_OFFER_PREFIX: usize = 6;
/// Sightings required before an in-memory candidate becomes a remembered line.
pub const SIGHTINGS_TO_REMEMBER: u8 = 3;
/// Maximum in-memory candidates waiting to reach [`SIGHTINGS_TO_REMEMBER`].
pub const MAX_CANDIDATES: usize = 500;
/// Maximum remembered lines persisted in `phrases.txt`.
pub const MAX_REMEMBERED: usize = 200;
/// A run of this many or more digits in a row disqualifies a line.
pub const MAX_DIGIT_RUN: usize = 4;

/// Maximum UTF-8 bytes per Unicode scalar value (for fixed-capacity buffer).
const MAX_UTF8_BYTES: usize = 4;

/// Context guards checked before any keystroke reaches [`LineTracker`] or
/// [`Phrases`]. Shared between the Windows keyboard hook and pure tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldGuard {
    /// Foreground app is on the safety blacklist (password manager, terminal,
    /// crypto wallet, remote desktop / VM) or custom blacklist.
    pub sensitive_app: bool,
    /// Focused control is a password field (`ES_PASSWORD` or UIA
    /// `focus::is_password_field()`).
    pub password_field: bool,
    /// Active domain includes `DOMAIN_TERMINAL` or `DOMAIN_PROGRAMMING`, or
    /// the app is in Code mode.
    pub terminal_or_code: bool,
    /// Foreground app is a known code editor (`code::is_code_editor`).
    pub code_editor: bool,
    /// Focused field completes inline or uses Tab for cells (address bars,
    /// Excel, Google Sheets).
    pub completes_inline: bool,
    /// BIP39 seed-phrase stream guard is active (`SeedTracker::guarding()`).
    pub seed_guarding: bool,
    /// Full-screen game or presentation is in front.
    pub full_screen: bool,
}

impl FieldGuard {
    /// True when observing or offering remembered lines must be blocked.
    #[inline]
    pub const fn is_blocked(self) -> bool {
        self.sensitive_app
            || self.password_field
            || self.terminal_or_code
            || self.code_editor
            || self.completes_inline
            || self.seed_guarding
            || self.full_screen
    }
}

/// True when `exe` is a blacklisted app (terminal, wallet, password manager,
/// remote desktop / VM) or a code editor.
pub fn is_guarded_app(exe: &str) -> bool {
    safety::is_blacklisted_name(exe) || code::is_code_editor(exe)
}

/// What the key currently being processed did to [`LineTracker`], so that text
/// RightType injects meanwhile lands before it and a swallowed key is undone
/// cleanly in [`LineTracker::settle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    Pushed(char),
    Popped(Option<char>),
}

/// Tracks the line currently being typed from the start of the line up to
/// Enter, bounded at [`MAX_LINE_CHARS`] characters and zeroized on reset,
/// finish, poisoning, and drop.
///
/// Allocates nothing until the first character is typed (`const fn new`), so
/// keeping one on the hook thread costs zero heap allocations while the
/// setting is off. Once active, it reserves fixed storage so `Zeroize` wipes
/// the only heap buffer ever used.
#[derive(Debug)]
pub struct LineTracker {
    buf: String,
    poisoned: bool,
    pending: Pending,
}

impl Default for LineTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LineTracker {
    fn drop(&mut self) {
        self.buf.zeroize();
    }
}

impl LineTracker {
    /// An empty tracker with zero heap allocation until used.
    pub const fn new() -> Self {
        Self {
            buf: String::new(),
            poisoned: false,
            pending: Pending::None,
        }
    }

    fn ensure_capacity(&mut self) {
        if self.buf.capacity() == 0 {
            self.buf.reserve((MAX_LINE_CHARS + 1) * MAX_UTF8_BYTES);
        }
    }

    /// The line typed so far, or `""` when empty or poisoned.
    pub fn current(&self) -> &str {
        if self.poisoned {
            ""
        } else {
            &self.buf
        }
    }

    /// Whether the current line exceeded [`MAX_LINE_CHARS`] or was poisoned by
    /// a secret/control event and will be ignored until [`reset`](Self::reset)
    /// or [`finish`](Self::finish).
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Start handling a new physical keystroke (no pending edit yet).
    pub fn begin_key(&mut self) {
        self.pending = Pending::None;
    }

    /// Record a typed character (`c`, including `' '`). Control characters or
    /// lines exceeding [`MAX_LINE_CHARS`] wipe and poison the current line.
    pub fn typed(&mut self, c: char) {
        if self.poisoned {
            return;
        }
        if c.is_control() {
            self.poison();
            return;
        }
        self.ensure_capacity();
        self.buf.push(c);
        if self.buf.chars().count() > MAX_LINE_CHARS {
            self.poison();
            return;
        }
        self.pending = Pending::Pushed(c);
    }

    /// Feed `c` only when `guard` allows observation; if guarded, wipe the
    /// buffer immediately and do not record `c`.
    pub fn typed_guarded(&mut self, c: char, guard: FieldGuard) {
        if guard.is_blocked() {
            self.reset();
            return;
        }
        self.typed(c);
    }

    /// Record Backspace, removing the last character from the current line.
    pub fn backspace(&mut self) {
        if self.poisoned {
            return;
        }
        self.pending = Pending::Popped(self.buf.pop());
    }

    /// Discard and zeroize the current line, ready for a fresh line.
    pub fn reset(&mut self) {
        self.buf.zeroize();
        self.buf.clear();
        self.poisoned = false;
        self.pending = Pending::None;
    }

    /// Discard and zeroize the current line, and ignore further input until
    /// [`reset`](Self::reset) or [`finish`](Self::finish).
    pub fn poison(&mut self) {
        self.buf.zeroize();
        self.buf.clear();
        self.poisoned = true;
        self.pending = Pending::None;
    }

    /// Complete the line on Enter, returning it when its length is within
    /// `10..=120` characters and non-blank. Always zeroizes and resets the
    /// internal buffer.
    pub fn finish(&mut self) -> Option<String> {
        let out = if !self.poisoned {
            let trimmed = self.buf.trim();
            let count = trimmed.chars().count();
            if (MIN_LINE_CHARS..=MAX_LINE_CHARS).contains(&count) {
                Some(trimmed.to_string())
            } else {
                None
            }
        } else {
            None
        };
        self.reset();
        out
    }

    fn undo_pending(&mut self) {
        match self.pending {
            Pending::Pushed(c) if self.buf.ends_with(c) => {
                self.buf.pop();
            }
            Pending::Popped(Some(c)) => {
                self.ensure_capacity();
                self.buf.push(c);
            }
            _ => {}
        }
    }

    fn redo_pending(&mut self) {
        match self.pending {
            Pending::Pushed(c) => {
                self.ensure_capacity();
                self.buf.push(c);
                if self.buf.chars().count() > MAX_LINE_CHARS {
                    self.poison();
                }
            }
            Pending::Popped(_) => {
                self.pending = Pending::Popped(self.buf.pop());
            }
            Pending::None => {}
        }
    }

    /// Synchronize with an edit RightType injected (`backspaces` removed, then
    /// `text` written, then `then`), matching [`crate::ghost::Tail::written`].
    pub fn written(&mut self, backspaces: usize, text: &str, then: Then) {
        if self.poisoned {
            if then == Then::Other {
                self.reset();
            }
            return;
        }
        self.undo_pending();
        if backspaces > self.buf.chars().count() {
            if then == Then::Other {
                self.reset();
            } else {
                self.poison();
            }
            return;
        }
        for _ in 0..backspaces {
            self.buf.pop();
        }
        for c in text.chars() {
            if c.is_control() {
                if then == Then::Other {
                    self.reset();
                } else {
                    self.poison();
                }
                return;
            }
            self.ensure_capacity();
            self.buf.push(c);
            if self.buf.chars().count() > MAX_LINE_CHARS {
                if then == Then::Other {
                    self.reset();
                } else {
                    self.poison();
                }
                return;
            }
        }
        match then {
            Then::Nothing => {}
            Then::Space => {
                self.ensure_capacity();
                self.buf.push(' ');
                if self.buf.chars().count() > MAX_LINE_CHARS {
                    self.poison();
                    return;
                }
            }
            Then::Other => {
                self.reset();
                return;
            }
        }
        self.redo_pending();
    }

    /// Finalize the current keystroke: if it was swallowed by the hook, undo
    /// its pending effect on the buffer.
    pub fn settle(&mut self, kept_from_app: bool) {
        if !self.poisoned && kept_from_app {
            self.undo_pending();
        }
        self.pending = Pending::None;
    }
}

/// An in-memory candidate line that has not yet reached [`SIGHTINGS_TO_REMEMBER`].
#[derive(Debug)]
struct Candidate {
    line: String,
    count: u8,
}

impl Drop for Candidate {
    fn drop(&mut self) {
        self.line.zeroize();
    }
}

/// Remembered lines store: promotes lines after 3 sightings (up to 500
/// in-memory candidates, up to 200 persisted remembered lines) and offers a
/// completion once 6+ characters uniquely match one remembered line.
#[derive(Debug, Default)]
pub struct Phrases {
    remembered: Vec<String>,
    candidates: VecDeque<Candidate>,
}

impl Drop for Phrases {
    fn drop(&mut self) {
        for line in &mut self.remembered {
            line.zeroize();
        }
    }
}

impl Phrases {
    /// An empty store (zero heap allocation until used).
    pub const fn new() -> Self {
        Self {
            remembered: Vec::new(),
            candidates: VecDeque::new(),
        }
    }

    /// Number of remembered lines currently kept.
    pub fn len(&self) -> usize {
        self.remembered.len()
    }

    /// True when no remembered lines are kept.
    pub fn is_empty(&self) -> bool {
        self.remembered.is_empty()
    }

    /// Observe a finished line. Returns `true` when this sighting promotes the
    /// line into the remembered list (after [`SIGHTINGS_TO_REMEMBER`] sightings),
    /// signalling the caller that the persisted file changed.
    ///
    /// Rejects lines outside `10..=120` chars, lines with control characters,
    /// lines containing any `secret::is_secret_token` (or high-entropy secret),
    /// and lines containing 4 or more digits in a row.
    pub fn observe(&mut self, line: &str) -> bool {
        let line = line.trim();
        if !is_eligible_line(line) {
            return false;
        }
        if self.remembered.iter().any(|existing| existing == line) {
            return false;
        }
        if let Some(pos) = self.candidates.iter().position(|c| c.line == line) {
            let count = self.candidates[pos].count.saturating_add(1);
            self.candidates[pos].count = count;
            if count >= SIGHTINGS_TO_REMEMBER {
                let mut promoted = String::new();
                if let Some(mut cand) = self.candidates.remove(pos) {
                    std::mem::swap(&mut promoted, &mut cand.line);
                }
                if self.remembered.len() >= MAX_REMEMBERED {
                    let mut oldest = self.remembered.remove(0);
                    oldest.zeroize();
                }
                self.remembered.push(promoted);
                return true;
            }
            return false;
        }
        if self.candidates.len() >= MAX_CANDIDATES {
            self.candidates.pop_front();
        }
        self.candidates.push_back(Candidate {
            line: line.to_string(),
            count: 1,
        });
        false
    }

    /// Return the remaining suffix to complete `typed` when at least
    /// [`MIN_OFFER_PREFIX`] (6) characters have been typed at the start of a
    /// line and **exactly one** remembered line starts with `typed` (with at
    /// least one character still remaining).
    pub fn complete(&self, typed: &str) -> Option<String> {
        if self.remembered.is_empty() || typed.len() < MIN_OFFER_PREFIX {
            return None;
        }
        if typed.chars().count() < MIN_OFFER_PREFIX {
            return None;
        }
        let mut matched: Option<&str> = None;
        for line in &self.remembered {
            if let Some(rest) = line.strip_prefix(typed) {
                if matched.is_some() {
                    return None;
                }
                matched = Some(rest);
            }
        }
        matched.filter(|rest| !rest.is_empty()).map(str::to_string)
    }

    /// All remembered lines, in order, for display in Settings.
    pub fn list(&self) -> Vec<String> {
        self.remembered.clone()
    }

    /// Remove the remembered line at index `i` (no-op if out of bounds).
    pub fn remove(&mut self, i: usize) {
        if i < self.remembered.len() {
            let mut removed = self.remembered.remove(i);
            removed.zeroize();
        }
    }

    /// Forget every remembered line and every in-memory candidate (zeroized).
    pub fn clear(&mut self) {
        for line in &mut self.remembered {
            line.zeroize();
        }
        self.remembered.clear();
        self.candidates.clear();
    }

    /// Wipe in-memory candidates only (e.g. when the setting is turned off).
    pub fn clear_candidates(&mut self) {
        self.candidates.clear();
    }

    /// Format remembered lines into `phrases.txt` content inside a zeroizing
    /// buffer so callers can release locks before writing to disk.
    pub fn format_lines(&self) -> zeroize::Zeroizing<String> {
        let cap: usize = self.remembered.iter().map(|l| l.len() + 1).sum();
        let mut text = zeroize::Zeroizing::new(String::with_capacity(cap));
        for line in &self.remembered {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// Write remembered lines to `path`, one per line. Never writes in-memory
    /// candidates.
    pub fn save(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let text = self.format_lines();
        write_atomic(path, &text)
    }

    /// Load remembered lines from `path`. Missing or unreadable files yield an
    /// empty store; every loaded line is re-validated against length, secret,
    /// and digit-run guards and capped at [`MAX_REMEMBERED`].
    pub fn load(path: impl AsRef<Path>) -> Self {
        let mut phrases = Self::new();
        let Ok(mut raw) = std::fs::read_to_string(path.as_ref()) else {
            return phrases;
        };
        for line in raw.lines() {
            let trimmed = line.trim();
            if phrases.remembered.len() >= MAX_REMEMBERED {
                break;
            }
            if is_eligible_line(trimmed) && !phrases.remembered.iter().any(|r| r == trimmed) {
                phrases.remembered.push(trimmed.to_string());
            }
        }
        raw.zeroize();
        phrases
    }
}

/// Atomically write `content` to `path` via a sibling temporary file and
/// rename, avoiding truncated files on crash.
pub fn write_atomic(path: impl AsRef<Path>, content: &str) -> std::io::Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp = path.with_extension("txt.tmp");
    if let Err(e) = std::fs::write(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// True when `line` satisfies every length, character, digit-run, and secret
/// guard for being observed or kept.
pub fn is_eligible_line(line: &str) -> bool {
    if line.is_empty() || line.chars().any(char::is_control) {
        return false;
    }
    let len = line.chars().count();
    if !(MIN_LINE_CHARS..=MAX_LINE_CHARS).contains(&len) {
        return false;
    }
    if has_digit_run(line) {
        return false;
    }
    if has_secret_token(line) {
        return false;
    }
    if has_seed_phrase(line) {
        return false;
    }
    true
}

fn has_seed_phrase(line: &str) -> bool {
    let mut words = 0usize;
    let mut run = 0usize;
    let mut max_run = 0usize;
    let mut all_bip39 = true;
    for raw in line.split_whitespace() {
        let tok = raw.trim_matches(|c: char| !c.is_alphanumeric());
        if tok.is_empty() || (tok.len() <= 2 && tok.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        words += 1;
        let hit = if secret::is_bip39_word(tok) {
            true
        } else if !tok.is_ascii() {
            let en = zeroize::Zeroizing::new(crate::layout::th_to_en(tok));
            secret::is_bip39_word(&en)
        } else {
            false
        };
        if hit {
            run += 1;
            max_run = max_run.max(run);
        } else {
            run = 0;
            all_bip39 = false;
        }
    }
    max_run >= 6 || (words >= secret::SEED_MIN_RUN && all_bip39)
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('\u{0E50}'..='\u{0E59}').contains(&c)
}

fn has_digit_run(line: &str) -> bool {
    let mut run = 0usize;
    for c in line.chars() {
        if is_digit(c) {
            run += 1;
            if run >= MAX_DIGIT_RUN {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

fn token_is_secret(tok: &str) -> bool {
    if tok.is_empty() {
        return false;
    }
    if secret::is_secret_token(tok) || safety::is_high_entropy_secret(tok) {
        return true;
    }
    let trimmed = tok.trim_matches(|c: char| !c.is_alphanumeric());
    if trimmed != tok
        && !trimmed.is_empty()
        && (secret::is_secret_token(trimmed) || safety::is_high_entropy_secret(trimmed))
    {
        return true;
    }
    false
}

fn has_secret_token(line: &str) -> bool {
    for word in line.split_whitespace() {
        if token_is_secret(word) {
            return true;
        }
        if word.contains(['=', ':']) {
            for part in word.split(['=', ':']) {
                if token_is_secret(part) {
                    return true;
                }
            }
        }
        if !word.is_ascii() {
            let mut start: Option<usize> = None;
            for (idx, ch) in word.char_indices() {
                if ch.is_ascii() && !ch.is_ascii_whitespace() {
                    if start.is_none() {
                        start = Some(idx);
                    }
                } else if let Some(s) = start.take() {
                    if token_is_secret(&word[s..idx]) {
                        return true;
                    }
                }
            }
            if let Some(s) = start {
                if token_is_secret(&word[s..]) {
                    return true;
                }
            }
        }
    }
    false
}
