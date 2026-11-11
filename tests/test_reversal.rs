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
