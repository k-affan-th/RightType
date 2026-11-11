//! Zero-Latency Instant Buffer Reversal (`Ctrl+Alt+Backspace`) [RPI: 92.0].
//!
//! Tracks recently typed characters in a fixed-size (256-entry) circular ring buffer,
//! with zero heap allocations during recording. Allows instantaneous whole-sentence
//! layout reversal and re-injection in a single transaction without touching
//! the Windows clipboard.

/// Language layout associated with a recorded character in the reversal buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    English,
    Thai,
}

impl Layout {
    pub const fn is_thai(self) -> bool {
        matches!(self, Layout::Thai)
    }

    pub const fn is_english(self) -> bool {
        matches!(self, Layout::English)
    }
}

impl From<crate::layout::LayoutId> for Layout {
    fn from(id: crate::layout::LayoutId) -> Self {
        if id.is_thai() {
            Layout::Thai
        } else {
            Layout::English
        }
    }
}

impl From<crate::policy::InputLayout> for Layout {
    fn from(layout: crate::policy::InputLayout) -> Self {
        match layout {
            crate::policy::InputLayout::ThaiKedmanee => Layout::Thai,
            crate::policy::InputLayout::UsQwerty => Layout::English,
        }
    }
}

/// A recorded character and the active keyboard layout when it was typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferEntry {
    pub ch: char,
    pub layout: Layout,
}

const EMPTY_ENTRY: BufferEntry = BufferEntry {
    ch: '\0',
    layout: Layout::English,
};

/// Action to execute an instant sentence reversal: batch delete mistyped
/// characters with backspaces and re-inject converted Unicode text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReversalAction {
    pub backspaces_to_send: usize,
    pub text_to_inject: String,
}

/// Fixed-capacity (256-entry) circular ring buffer for zero-latency, zero-allocation
/// instant sentence reversal across keyboard layouts.
#[derive(Clone, Debug)]
pub struct ReversalBuffer {
    entries: [BufferEntry; Self::CAPACITY],
    head: usize,
    len: usize,
}

impl Default for ReversalBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl ReversalBuffer {
    /// Ring buffer capacity (256 characters covers long sentences while maintaining
    /// a sub-microsecond latency ceiling).
    pub const CAPACITY: usize = 256;

    /// Create an empty reversal buffer with zero dynamic allocations.
    pub const fn new() -> Self {
        Self {
            entries: [EMPTY_ENTRY; Self::CAPACITY],
            head: 0,
            len: 0,
        }
    }

    /// Record a typed character into the ring buffer with its layout.
    /// Exactly zero heap allocations.
    pub fn push(&mut self, ch: char, layout: Layout) {
        let entry = BufferEntry { ch, layout };
        if self.len < Self::CAPACITY {
            let idx = (self.head + self.len) % Self::CAPACITY;
            self.entries[idx] = entry;
            self.len += 1;
        } else {
            // Buffer full: overwrite oldest entry at head and advance head
            self.entries[self.head] = entry;
            self.head = (self.head + 1) % Self::CAPACITY;
        }
    }

    /// Record a string of characters into the buffer.
    pub fn push_str(&mut self, s: &str, layout: Layout) {
        for ch in s.chars() {
            self.push(ch, layout);
        }
    }

    /// Pop the most recently recorded character (e.g. on Backspace).
    pub fn pop(&mut self) -> Option<(char, Layout)> {
        if self.len == 0 {
            None
        } else {
            self.len -= 1;
            let idx = (self.head + self.len) % Self::CAPACITY;
            let entry = self.entries[idx];
            Some((entry.ch, entry.layout))
        }
    }

    /// Clear all recorded entries (e.g. on mouse clicks, focus blur, navigation keys, or Enter).
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Number of characters currently in the buffer.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the buffer contains any characters.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Plan the reversal transaction: produces backspaces to send and the converted text.
    /// Returns `None` if the buffer is empty.
    pub fn plan_reversal(&self) -> Option<ReversalAction> {
        if self.len == 0 {
            return None;
        }

        let mut typed = String::with_capacity(self.len * 3);
        let mut thai_count = 0;

        for i in 0..self.len {
            let entry = self.entries[(self.head + i) % Self::CAPACITY];
            typed.push(entry.ch);
            if entry.layout.is_thai() {
                thai_count += 1;
            }
        }

        let english_count = self.len - thai_count;
        let has_thai = typed.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
        let has_latin = typed.chars().any(|c| c.is_ascii_alphabetic());

        let text_to_inject = if has_thai && !has_latin {
            crate::layout::th_to_en(&typed)
        } else if has_latin && !has_thai {
            let th = crate::layout::en_to_th(&typed);
            crate::thai_text::heal_orthotactics(&th)
        } else if thai_count > english_count {
            crate::layout::th_to_en(&typed)
        } else {
            let th = crate::layout::en_to_th(&typed);
            crate::thai_text::heal_orthotactics(&th)
        };

        Some(ReversalAction {
            backspaces_to_send: self.len,
            text_to_inject,
        })
    }
}
