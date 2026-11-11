use righttype::reversal::{Layout, ReversalAction, ReversalBuffer};

#[test]
fn test_empty_buffer_returns_none() {
    let buf = ReversalBuffer::new();
    assert_eq!(buf.len(), 0);
    assert!(buf.is_empty());
    assert!(buf.plan_reversal().is_none());
}

#[test]
fn test_thai_to_english_reversal() {
    let mut buf = ReversalBuffer::new();
    let input = "สวัสดี";
    for ch in input.chars() {
        buf.push(ch, Layout::Thai);
    }
    assert_eq!(buf.len(), 6);
    let plan: ReversalAction = buf.plan_reversal().expect("should produce reversal action");
    assert_eq!(plan.backspaces_to_send, 6);
    assert_eq!(plan.text_to_inject, "l;ylfu");
}

#[test]
fn test_english_to_thai_sentence_reversal() {
    let mut buf = ReversalBuffer::new();
    // Typing "เดินทางด้วยรถโดยสาร" while accidentally in English layout (Kedmanee equivalent)
    let typed = righttype::layout::th_to_en("เดินทางด้วยรถโดยสาร");
    for ch in typed.chars() {
        buf.push(ch, Layout::English);
    }
    assert_eq!(buf.len(), typed.chars().count());
    let plan: ReversalAction = buf.plan_reversal().expect("should produce reversal action");
    assert_eq!(plan.backspaces_to_send, typed.chars().count());
    assert_eq!(plan.text_to_inject, "เดินทางด้วยรถโดยสาร");
}

#[test]
fn test_brief_sentence_example_matching_char_count() {
    let mut buf = ReversalBuffer::new();
    let brief_input = "g-hk,o5ujd8iy[;o8iy[";
    for ch in brief_input.chars() {
        buf.push(ch, Layout::English);
    }
    let char_count = brief_input.chars().count();
    assert_eq!(buf.len(), char_count);

    let plan: ReversalAction = buf.plan_reversal().expect("should produce reversal action");
    // Backspaces must strictly match the character count recorded in the ring buffer
    assert_eq!(plan.backspaces_to_send, char_count);
    // Converted string must match auto_convert / en_to_th healed orthotactics
    let expected = righttype::thai_text::heal_orthotactics(&righttype::layout::en_to_th(brief_input));
    assert_eq!(plan.text_to_inject, expected);
}

#[test]
fn test_clear_and_reset_on_boundary() {
    let mut buf = ReversalBuffer::new();
    for ch in "typing a full sentence".chars() {
        buf.push(ch, Layout::English);
    }
    assert!(!buf.is_empty());
    assert_eq!(buf.len(), 22);

    buf.clear();
    assert!(buf.is_empty());
    assert_eq!(buf.len(), 0);
    assert!(buf.plan_reversal().is_none());
}

#[test]
fn test_ring_buffer_capacity_ceiling_256() {
    let mut buf = ReversalBuffer::new();
    // Push 300 characters to verify circular ring buffer bounds and zero-panic behavior
    for i in 0..300 {
        let ch = char::from_u32('a' as u32 + (i % 26)).unwrap();
        buf.push(ch, Layout::English);
    }
    assert_eq!(buf.len(), 256);

    let plan: ReversalAction = buf.plan_reversal().expect("should produce reversal action");
    assert_eq!(plan.backspaces_to_send, 256);
    assert_eq!(plan.text_to_inject.chars().count(), 256);
}

#[test]
fn test_backspace_pop_sync() {
    let mut buf = ReversalBuffer::new();
    for ch in "helllo".chars() {
        buf.push(ch, Layout::English);
    }
    assert_eq!(buf.len(), 6);

    // Typist pressed Backspace to fix typo
    let popped = buf.pop();
    assert_eq!(popped, Some(('o', Layout::English)));
    assert_eq!(buf.len(), 5);

    let popped = buf.pop();
    assert_eq!(popped, Some(('l', Layout::English)));
    assert_eq!(buf.len(), 4);

    // Typist types 'p' -> "help"
    buf.push('p', Layout::English);
    assert_eq!(buf.len(), 5);

    let plan: ReversalAction = buf.plan_reversal().expect("should produce reversal action");
    assert_eq!(plan.backspaces_to_send, 5);
}

// =========================================================================
// End-to-End Hook Pipeline Integration Tests (Findings 1, 2, 3 verification)
// =========================================================================

/// Virtual key constants matching Win32 definitions.
const VK_BACK: u16 = 0x08;
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12; // Alt key
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_DELETE: u16 = 0x2E;
const VK_LCONTROL: u16 = 0xA2;
const VK_LMENU: u16 = 0xA4;

/// Simulated hook pipeline modeling RightType's keyboard hook state machine.
/// Implements `classify()`, modifier tracking, character recording, and
/// `Ctrl+Alt+Backspace` interception without clipboard interaction.
pub struct ReversalHookPipeline {
    pub reversal_buffer: ReversalBuffer,
    pub bracket_tracker: righttype::bracket::BracketTracker,
    pub active_layout: Layout,
    pub ctrl_down: bool,
    pub alt_down: bool,
    pub shift_down: bool,
    pub reversals_executed: usize,
}

impl ReversalHookPipeline {
    pub fn new() -> Self {
        Self {
            reversal_buffer: ReversalBuffer::new(),
            bracket_tracker: righttype::bracket::BracketTracker::new(),
            active_layout: Layout::English,
            ctrl_down: false,
            alt_down: false,
            shift_down: false,
            reversals_executed: 0,
        }
    }

    fn is_modifier(vk: u16) -> bool {
        matches!(
            vk,
            VK_SHIFT | 0xA0 | 0xA1
                | VK_CONTROL | VK_LCONTROL | 0xA3
                | VK_MENU | VK_LMENU | 0xA5
        )
    }

    /// Process a key event according to hook `process()` and `classify()` rules.
    /// Returns `(swallowed, Option<ReversalAction>)`.
    pub fn on_key(&mut self, vk: u16, down: bool) -> (bool, Option<ReversalAction>) {
        // Track modifier physical state
        if vk == VK_CONTROL || vk == VK_LCONTROL || vk == 0xA3 {
            self.ctrl_down = down;
        } else if vk == VK_MENU || vk == VK_LMENU || vk == 0xA5 {
            self.alt_down = down;
        } else if vk == VK_SHIFT || vk == 0xA0 || vk == 0xA1 {
            self.shift_down = down;
        }

        if !down {
            return (false, None);
        }

        // Intercept Ctrl+Alt+Backspace: checked BEFORE general classifier
        if vk == VK_BACK && self.ctrl_down && self.alt_down && !self.shift_down {
            let action = self.reversal_buffer.plan_reversal();
            if let Some(ref act) = action {
                self.reversals_executed += 1;
                // Switch layout to match converted text
                let has_thai = act.text_to_inject.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
                self.active_layout = if has_thai {
                    Layout::Thai
                } else {
                    Layout::English
                };
                self.reversal_buffer.clear();
            }
            return (true, action); // Keystroke swallowed unconditionally
        }

        // Lone modifier check (Finding 2): Lone modifiers must NOT classify as Key::Reset!
        if Self::is_modifier(vk) {
            return (false, None);
        }

        // Ctrl or Alt chords (other than Ctrl+Alt+Backspace) reset the buffer
        if self.ctrl_down || self.alt_down {
            self.reversal_buffer.clear();
            return (false, None);
        }

        // Navigation and editing keys move caret: reset reversal buffer
        if matches!(vk, VK_ESCAPE | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | 0x21..=0x24 | VK_DELETE) {
            self.reversal_buffer.clear();
            return (false, None);
        }

        // Enter key boundary: ends current run, resets reversal buffer
        if vk == VK_RETURN {
            self.reversal_buffer.clear();
            return (false, None);
        }

        // Backspace key: pops from reversal buffer
        if vk == VK_BACK {
            self.reversal_buffer.pop();
            return (false, None);
        }

        // Space / Tab boundaries: recorded into reversal buffer
        if vk == VK_SPACE {
            self.reversal_buffer.push(' ', self.active_layout);
            return (false, None);
        }
        if vk == VK_TAB {
            self.reversal_buffer.push('\t', self.active_layout);
            return (false, None);
        }

        (false, None)
    }

    /// Record printable character as typed through the hook.
    pub fn on_char(&mut self, ch: char) {
        self.reversal_buffer.push(ch, self.active_layout);
    }

    /// Simulate character input through hook auto-bracket pipeline.
    /// Returns `true` if key was swallowed (e.g. on SkipOver).
    pub fn on_auto_bracket_char(&mut self, c: char) -> bool {
        let action = self.bracket_tracker.on_char(c);
        match action {
            righttype::bracket::BracketAction::InjectPair { .. } => {
                self.reversal_buffer.push(c, self.active_layout);
                false
            }
            righttype::bracket::BracketAction::SkipOver => {
                let close_ch = c;
                self.reversal_buffer.push(close_ch, self.active_layout);
                true
            }
            righttype::bracket::BracketAction::None => {
                self.reversal_buffer.push(c, self.active_layout);
                false
            }
        }
    }

    /// Simulate physical cross-layout overtype through hook auto-bracket pipeline.
    /// Returns `true` if key was swallowed.
    pub fn on_physical_overtype(&mut self, vk: u16, shift: bool) -> bool {
        if let Some(close_ch) = self.bracket_tracker.on_physical_overtype(vk, shift) {
            self.reversal_buffer.push(close_ch, self.active_layout);
            true
        } else {
            false
        }
    }
}

#[test]
fn test_hook_chord_sequence_retains_buffer_and_triggers_reversal() {
    let mut pipeline = ReversalHookPipeline::new();

    // 1. User types sentence: "g-hk,o5ujd8iy[;o8iy["
    let input = "g-hk,o5ujd8iy[;o8iy[";
    for ch in input.chars() {
        pipeline.on_char(ch);
    }
    assert_eq!(pipeline.reversal_buffer.len(), 20);

    // 2. User presses VK_CONTROL down (Finding 2 fix verification)
    let (swallowed, action) = pipeline.on_key(VK_CONTROL, true);
    assert!(!swallowed);
    assert!(action.is_none());
    assert_eq!(
        pipeline.reversal_buffer.len(),
        20,
        "VK_CONTROL down must NOT clear the reversal buffer"
    );

    // 3. User presses VK_MENU (Alt) down (Finding 2 fix verification)
    let (swallowed, action) = pipeline.on_key(VK_MENU, true);
    assert!(!swallowed);
    assert!(action.is_none());
    assert_eq!(
        pipeline.reversal_buffer.len(),
        20,
        "VK_MENU down must NOT clear the reversal buffer"
    );

    // 4. User presses VK_BACK with Ctrl+Alt held down
    let (swallowed, action) = pipeline.on_key(VK_BACK, true);
    assert!(swallowed, "Ctrl+Alt+Backspace must be swallowed");
    assert!(action.is_some(), "Reversal action must be produced");

    let action = action.unwrap();
    assert_eq!(action.backspaces_to_send, 20);
    let expected = righttype::thai_text::heal_orthotactics(&righttype::layout::en_to_th(input));
    assert_eq!(action.text_to_inject, expected);

    // Buffer must be cleared after execution
    assert_eq!(pipeline.reversal_buffer.len(), 0);
    assert!(pipeline.reversal_buffer.is_empty());
    assert_eq!(pipeline.reversals_executed, 1);
    assert_eq!(pipeline.active_layout, Layout::Thai);
}

#[test]
fn test_hook_empty_buffer_reversal_safety() {
    let mut pipeline = ReversalHookPipeline::new();
    assert!(pipeline.reversal_buffer.is_empty());

    // Press Ctrl+Alt+Backspace on an empty buffer: must never crash or emit spurious backspaces
    pipeline.on_key(VK_CONTROL, true);
    pipeline.on_key(VK_MENU, true);
    let (swallowed, action) = pipeline.on_key(VK_BACK, true);

    assert!(swallowed, "Must swallow key to prevent OS backspace side effects");
    assert!(action.is_none(), "Must produce None on empty buffer");
    assert_eq!(pipeline.reversals_executed, 0);
}

#[test]
fn test_hook_navigation_keys_clear_reversal_buffer() {
    let mut pipeline = ReversalHookPipeline::new();
    pipeline.on_char('a');
    pipeline.on_char('b');
    assert_eq!(pipeline.reversal_buffer.len(), 2);

    // Press VK_LEFT (caret moved)
    pipeline.on_key(VK_LEFT, true);
    assert_eq!(pipeline.reversal_buffer.len(), 0);
    assert!(pipeline.reversal_buffer.is_empty());

    pipeline.on_char('x');
    assert_eq!(pipeline.reversal_buffer.len(), 1);

    // Press VK_ESCAPE
    pipeline.on_key(VK_ESCAPE, true);
    assert_eq!(pipeline.reversal_buffer.len(), 0);
}

#[test]
fn test_hook_enter_key_clears_reversal_buffer() {
    let mut pipeline = ReversalHookPipeline::new();
    pipeline.on_char('h');
    pipeline.on_char('i');
    assert_eq!(pipeline.reversal_buffer.len(), 2);

    // Press Enter (end of sentence run)
    pipeline.on_key(VK_RETURN, true);
    assert_eq!(pipeline.reversal_buffer.len(), 0);
    assert!(pipeline.reversal_buffer.is_empty());
}

#[test]
fn test_hook_backspace_pops_from_reversal_buffer() {
    let mut pipeline = ReversalHookPipeline::new();
    pipeline.on_char('a');
    pipeline.on_char('b');
    pipeline.on_char('c');
    assert_eq!(pipeline.reversal_buffer.len(), 3);

    // Backspace pops 'c'
    pipeline.on_key(VK_BACK, true);
    assert_eq!(pipeline.reversal_buffer.len(), 2);

    // Type 'd' -> "abd"
    pipeline.on_char('d');
    assert_eq!(pipeline.reversal_buffer.len(), 3);

    // Execute reversal
    pipeline.on_key(VK_CONTROL, true);
    pipeline.on_key(VK_MENU, true);
    let (swallowed, action) = pipeline.on_key(VK_BACK, true);
    assert!(swallowed);
    assert_eq!(action.unwrap().backspaces_to_send, 3);
}

#[test]
fn test_auto_bracket_step_over_records_closing_delimiter_in_reversal_buffer() {
    let mut pipeline = ReversalHookPipeline::new();

    // 1. User types '(' -> InjectPair triggers, '(' is recorded in reversal_buffer
    let swallowed = pipeline.on_auto_bracket_char('(');
    assert!(!swallowed, "Opening key passes through to app");
    assert_eq!(pipeline.reversal_buffer.len(), 1);

    // 2. User types text inside: "test"
    for ch in "test".chars() {
        let swallowed = pipeline.on_auto_bracket_char(ch);
        assert!(!swallowed);
    }
    assert_eq!(pipeline.reversal_buffer.len(), 5);

    // 3. User types ')' -> SkipOver triggers!
    // Must record ')' in reversal_buffer and swallow key
    let swallowed = pipeline.on_auto_bracket_char(')');
    assert!(swallowed, "Closing key should be swallowed on SkipOver");
    assert_eq!(
        pipeline.reversal_buffer.len(),
        6,
        "ReversalBuffer must record closing delimiter on SkipOver"
    );

    // 4. Typist presses Ctrl+Alt+Backspace immediately after stepping over bracket
    pipeline.on_key(VK_CONTROL, true);
    pipeline.on_key(VK_MENU, true);
    let (swallowed, action) = pipeline.on_key(VK_BACK, true);
    assert!(swallowed);
    let act = action.expect("Reversal action should be planned");
    // Backspaces must delete the entire "(test)" run (6 chars), not undercount to 5!
    assert_eq!(
        act.backspaces_to_send, 6,
        "Backspaces must cover both opening and stepped-over closing delimiter"
    );
}

#[test]
fn test_auto_bracket_physical_overtype_records_closing_delimiter_in_reversal_buffer() {
    let mut pipeline = ReversalHookPipeline::new();

    // 1. User types '[' -> InjectPair triggers, '[' recorded
    let swallowed = pipeline.on_auto_bracket_char('[');
    assert!(!swallowed);
    assert_eq!(pipeline.reversal_buffer.len(), 1);

    // 2. Empty pair: User presses physical closing key VK_OEM_6 on alternate layout
    let swallowed = pipeline.on_physical_overtype(righttype::bracket::VK_OEM_6, false);
    assert!(swallowed, "Physical overtype should swallow key");
    assert_eq!(
        pipeline.reversal_buffer.len(),
        2,
        "ReversalBuffer must record closing delimiter on physical overtype"
    );

    // 3. User executes reversal
    pipeline.on_key(VK_CONTROL, true);
    pipeline.on_key(VK_MENU, true);
    let (swallowed, action) = pipeline.on_key(VK_BACK, true);
    assert!(swallowed);
    let act = action.expect("Reversal action should be planned");
    assert_eq!(
        act.backspaces_to_send, 2,
        "Backspaces must cover both opening and physically overtyped closing delimiter"
    );
}
