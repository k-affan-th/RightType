//! Pure-Rust, zero-allocation state machine for Smart Auto-Brackets and Paired Delimiters.
//!
//! Provides deterministic delimiter pairing, smart overtyping (skip-over),
//! apostrophe protection for English contractions, Thai cross-layout physical key
//! overtyping, and symmetric backspace deletion without heap allocations.

pub const VK_0: u16 = 0x30;
pub const VK_OEM_3: u16 = 0xC0; // ` ~
pub const VK_OEM_6: u16 = 0xDD; // ] }
pub const VK_OEM_7: u16 = 0xDE; // ' "

/// An active delimiter frame tracking an open pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BracketFrame {
    pub open: char,
    pub close: char,
    pub is_empty: bool,
}

/// Action to be taken by the hook when a character is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BracketAction {
    /// No bracket action; pass key through normally.
    None,
    /// Opening bracket typed; inject the matching closing bracket and step caret back.
    InjectPair { close: char },
    /// Expected closing bracket typed; swallow key and step caret forward.
    SkipOver,
}

/// Inactivity timeout duration (15.0 seconds) after which open bracket frames auto-reset.
pub const BRACKET_INACTIVITY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(15_000);

/// Zero-allocation finite state machine tracking nested bracket pairs (up to depth 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BracketTracker {
    frames: [BracketFrame; 4],
    depth: usize,
    last_char: Option<char>,
    last_injected_at: Option<std::time::Instant>,
}

impl BracketTracker {
    /// Creates a new empty `BracketTracker`.
    pub const fn new() -> Self {
        const EMPTY_FRAME: BracketFrame = BracketFrame {
            open: '\0',
            close: '\0',
            is_empty: false,
        };
        Self {
            frames: [EMPTY_FRAME; 4],
            depth: 0,
            last_char: None,
            last_injected_at: None,
        }
    }

    /// Checks if the inactivity timeout (15.0s) has elapsed since the last pair injection.
    /// If expired, automatically resets the tracker.
    pub fn check_timeout(&mut self) {
        if let Some(injected_at) = self.last_injected_at {
            if injected_at.elapsed() >= BRACKET_INACTIVITY_TIMEOUT {
                self.reset();
            }
        }
    }

    /// Checks timeout against a specific `now` instant (useful for testing without wall-clock sleep).
    pub fn check_timeout_at(&mut self, now: std::time::Instant) {
        if let Some(injected_at) = self.last_injected_at {
            if now.saturating_duration_since(injected_at) >= BRACKET_INACTIVITY_TIMEOUT {
                self.reset();
            }
        }
    }

    /// Processes an incoming typed character `c`.
    pub fn on_char(&mut self, c: char) -> BracketAction {
        self.check_timeout();

        // 1. Smart Overtype: if c matches expected closing delimiter of the top frame.
        if self.depth > 0 && self.frames[self.depth - 1].close == c {
            self.depth -= 1;
            for frame in &mut self.frames[..self.depth] {
                frame.is_empty = false;
            }
            if self.depth == 0 {
                self.last_injected_at = None;
            }
            self.last_char = Some(c);
            return BracketAction::SkipOver;
        }

        // 2. Open Delimiter: check if c is an opening delimiter.
        if let Some(close) = is_opening_char(c, self.last_char) {
            if self.depth < 4 {
                self.frames[self.depth] = BracketFrame {
                    open: c,
                    close,
                    is_empty: true,
                };
                self.depth += 1;
                self.last_char = Some(c);
                self.last_injected_at = Some(std::time::Instant::now());
                return BracketAction::InjectPair { close };
            }
        }

        // 3. Regular character typed inside or outside delimiters.
        for frame in &mut self.frames[..self.depth] {
            frame.is_empty = false;
        }
        self.last_char = Some(c);
        BracketAction::None
    }

    /// Handles a backspace press.
    ///
    /// Returns `true` if an empty pair was present and popped (triggering symmetric delete),
    /// or `false` if not empty or no pairs exist.
    pub fn on_backspace(&mut self) -> bool {
        self.check_timeout();
        if self.is_empty_pair() {
            self.depth -= 1;
            self.last_char = None;
            if self.depth == 0 {
                self.last_injected_at = None;
            }
            true
        } else {
            false
        }
    }

    /// Cross-layout physical key overtype detection.
    ///
    /// Allows typing the closing delimiter on alternate layouts (such as Thai Kedmanee)
    /// using physical virtual keycodes, while strictly protecting Thai vocabulary
    /// (e.g. unshifted VK_0 'จ' in `(จริง)` or unshifted VK_OEM_6 'ล' in `[ลอง]`).
    pub fn on_physical_overtype(&mut self, vk: u16, shift: bool) -> Option<char> {
        self.check_timeout();
        if self.depth == 0 {
            return None;
        }
        let top = &self.frames[self.depth - 1];
        let matched = match top.close {
            ')' => vk == VK_0 && shift,
            ']' => vk == VK_OEM_6 && !shift && top.is_empty,
            '}' => vk == VK_OEM_6 && shift,
            '"' => vk == VK_OEM_7 && shift,
            '\'' => vk == VK_OEM_7 && !shift && top.is_empty,
            '`' => vk == VK_OEM_3 && !shift,
            _ => false,
        };

        if matched {
            let close = top.close;
            self.depth -= 1;
            for frame in &mut self.frames[..self.depth] {
                frame.is_empty = false;
            }
            if self.depth == 0 {
                self.last_injected_at = None;
            }
            Some(close)
        } else {
            None
        }
    }

    /// Clears all active delimiter frames and state.
    pub fn reset(&mut self) {
        self.depth = 0;
        self.last_char = None;
        self.last_injected_at = None;
        self.frames = [BracketFrame::default(); 4];
    }

    /// Returns the current nesting depth (0..=4).
    #[inline]
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Returns `true` if the top frame is an empty pair `(|)`.
    #[inline]
    pub fn is_empty_pair(&self) -> bool {
        self.depth > 0 && self.frames[self.depth - 1].is_empty
    }

    /// Returns the active frames slice.
    #[inline]
    pub fn frames(&self) -> &[BracketFrame] {
        &self.frames[..self.depth]
    }

    /// Returns the timestamp of the last pair injection, if any.
    #[inline]
    pub fn last_injected_at(&self) -> Option<std::time::Instant> {
        self.last_injected_at
    }

    /// Overrides `last_injected_at` for testing timeout scenarios.
    #[inline]
    pub fn set_last_injected_at(&mut self, instant: Option<std::time::Instant>) {
        self.last_injected_at = instant;
    }
}

impl Default for BracketTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Determines whether character `c` can open a paired delimiter, respecting
/// the Apostrophe Guard and Quote Guard heuristics.
fn is_opening_char(c: char, last_char: Option<char>) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '`' => Some('`'),
        '"' => {
            // Quote guard: do not pair if preceded by an alphanumeric character
            if let Some(prev) = last_char {
                if prev.is_alphanumeric() {
                    return None;
                }
            }
            Some('"')
        }
        '\'' => {
            // Apostrophe guard: never auto-close if preceded by an alphanumeric character
            // (e.g. English contractions: don't, it's, user's).
            if let Some(prev) = last_char {
                if prev.is_alphanumeric() {
                    return None;
                }
            }
            Some('\'')
        }
        _ => None,
    }
}
