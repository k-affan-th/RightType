use righttype::bracket::{BracketAction, BracketFrame, BracketTracker, VK_0, VK_OEM_6};

#[test]
fn test_opening_brackets_inject_pair() {
    let mut tracker = BracketTracker::new();

    // '(' -> ')'
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    tracker.reset();

    // '[' -> ']'
    assert_eq!(tracker.on_char('['), BracketAction::InjectPair { close: ']' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    tracker.reset();

    // '{' -> '}'
    assert_eq!(tracker.on_char('{'), BracketAction::InjectPair { close: '}' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    tracker.reset();

    // '"' -> '"'
    assert_eq!(tracker.on_char('"'), BracketAction::InjectPair { close: '"' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    tracker.reset();

    // '`' -> '`'
    assert_eq!(tracker.on_char('`'), BracketAction::InjectPair { close: '`' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    tracker.reset();

    // '\'' -> '\'' when fresh (last_char is None)
    assert_eq!(tracker.on_char('\''), BracketAction::InjectPair { close: '\'' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());
    assert_eq!(
        tracker.frames(),
        &[BracketFrame {
            open: '\'',
            close: '\'',
            is_empty: true,
        }]
    );
}

#[test]
fn test_apostrophe_guard() {
    let mut tracker = BracketTracker::new();

    // English contraction "don't"
    for c in "don".chars() {
        assert_eq!(tracker.on_char(c), BracketAction::None);
    }
    // Typing '\'' after alphanumeric 'n' must NOT pair!
    assert_eq!(tracker.on_char('\''), BracketAction::None);
    assert_eq!(tracker.depth(), 0);
    assert_eq!(tracker.on_char('t'), BracketAction::None);

    tracker.reset();

    // English contraction "it's"
    for c in "it".chars() {
        assert_eq!(tracker.on_char(c), BracketAction::None);
    }
    assert_eq!(tracker.on_char('\''), BracketAction::None);
    assert_eq!(tracker.depth(), 0);
    assert_eq!(tracker.on_char('s'), BracketAction::None);

    tracker.reset();

    // English contraction "user's"
    for c in "user".chars() {
        assert_eq!(tracker.on_char(c), BracketAction::None);
    }
    assert_eq!(tracker.on_char('\''), BracketAction::None);
    assert_eq!(tracker.depth(), 0);
    assert_eq!(tracker.on_char('s'), BracketAction::None);

    tracker.reset();

    // After whitespace: ' ' followed by '\'' should pair
    assert_eq!(tracker.on_char(' '), BracketAction::None);
    assert_eq!(tracker.on_char('\''), BracketAction::InjectPair { close: '\'' });
    assert_eq!(tracker.depth(), 1);

    tracker.reset();

    // After punctuation: '(' followed by '\'' should pair
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.on_char('\''), BracketAction::InjectPair { close: '\'' });
    assert_eq!(tracker.depth(), 2);
}

#[test]
fn test_smart_overtype() {
    let mut tracker = BracketTracker::new();

    // Immediate overtype on empty pair: ()
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.depth(), 1);
    assert_eq!(tracker.on_char(')'), BracketAction::SkipOver);
    assert_eq!(tracker.depth(), 0);

    // Overtype after text typed inside: (hello)
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    for c in "hello".chars() {
        assert_eq!(tracker.on_char(c), BracketAction::None);
    }
    assert!(!tracker.is_empty_pair());
    assert_eq!(tracker.on_char(')'), BracketAction::SkipOver);
    assert_eq!(tracker.depth(), 0);

    // Unmatched closing char does not skip over
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.on_char(']'), BracketAction::None);
    assert_eq!(tracker.depth(), 1);

    // Quote overtype: 'hello'
    tracker.reset();
    assert_eq!(tracker.on_char('\''), BracketAction::InjectPair { close: '\'' });
    for c in "hello".chars() {
        assert_eq!(tracker.on_char(c), BracketAction::None);
    }
    assert_eq!(tracker.on_char('\''), BracketAction::SkipOver);
    assert_eq!(tracker.depth(), 0);
}

#[test]
fn test_physical_cross_layout_overtype() {
    let mut tracker = BracketTracker::new();

    // Open '(' expecting ')'
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.depth(), 1);

    // Unshifted VK_0 (0x30, Kedmanee 'จ') must NOT overtype to protect Thai words like "(จริง)"
    assert_eq!(tracker.on_physical_overtype(VK_0, false), None);
    assert_eq!(tracker.depth(), 1);

    // Shifted VK_0 (0x30, Shift + VK_0 = '๗' on Kedmanee / ')' on QWERTY) overtypes and pops
    assert_eq!(tracker.on_physical_overtype(VK_0, true), Some(')'));
    assert_eq!(tracker.depth(), 0);

    // Overtyping on empty tracker returns None
    assert_eq!(tracker.on_physical_overtype(VK_0, true), None);

    // Open '[' expecting ']'
    assert_eq!(tracker.on_char('['), BracketAction::InjectPair { close: ']' });
    // Empty pair: unshifted VK_OEM_6 overtypes
    assert_eq!(tracker.on_physical_overtype(VK_OEM_6, false), Some(']'));
    assert_eq!(tracker.depth(), 0);

    // Open '[' with Thai text inside: '[ลอง]'
    assert_eq!(tracker.on_char('['), BracketAction::InjectPair { close: ']' });
    for c in "ลอง".chars() {
        assert_eq!(tracker.on_char(c), BracketAction::None);
    }
    assert!(!tracker.is_empty_pair());
    // With text inside, unshifted VK_OEM_6 must NOT overtype (protects Thai 'ล')
    assert_eq!(tracker.on_physical_overtype(VK_OEM_6, false), None);
    assert_eq!(tracker.depth(), 1);
}

#[test]
fn test_symmetric_backspace() {
    let mut tracker = BracketTracker::new();

    // Empty pair (|): on_backspace returns true and pops frame
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert!(tracker.is_empty_pair());
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.on_backspace());
    assert_eq!(tracker.depth(), 0);
    assert!(!tracker.is_empty_pair());

    // Backspace on empty tracker returns false
    assert!(!tracker.on_backspace());

    // Pair with text inside (a|): on_backspace returns false and does not pop frame
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.on_char('a'), BracketAction::None);
    assert!(!tracker.is_empty_pair());
    assert!(!tracker.on_backspace());
    assert_eq!(tracker.depth(), 1);
}

#[test]
fn test_nested_brackets_and_restoration() {
    let mut tracker = BracketTracker::new();

    // Nested: ( [ { " up to depth 4
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    assert_eq!(tracker.on_char('['), BracketAction::InjectPair { close: ']' });
    assert_eq!(tracker.depth(), 2);
    assert!(tracker.is_empty_pair());

    assert_eq!(tracker.on_char('{'), BracketAction::InjectPair { close: '}' });
    assert_eq!(tracker.depth(), 3);
    assert!(tracker.is_empty_pair());

    assert_eq!(tracker.on_char('"'), BracketAction::InjectPair { close: '"' });
    assert_eq!(tracker.depth(), 4);
    assert!(tracker.is_empty_pair());

    // Exceeding depth 4 should not panic and return BracketAction::None
    assert_eq!(tracker.on_char('('), BracketAction::None);
    assert_eq!(tracker.depth(), 4);

    // Overtyping inner to outer: " } ] )
    assert_eq!(tracker.on_char('"'), BracketAction::SkipOver);
    assert_eq!(tracker.depth(), 3);

    assert_eq!(tracker.on_char('}'), BracketAction::SkipOver);
    assert_eq!(tracker.depth(), 2);

    assert_eq!(tracker.on_char(']'), BracketAction::SkipOver);
    assert_eq!(tracker.depth(), 1);

    assert_eq!(tracker.on_char(')'), BracketAction::SkipOver);
    assert_eq!(tracker.depth(), 0);

    // Nested symmetric backspace: ([|])
    tracker.reset();
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    assert_eq!(tracker.on_char('['), BracketAction::InjectPair { close: ']' });
    assert_eq!(tracker.depth(), 2);
    assert!(tracker.is_empty_pair());

    // Backspace pops inner '[' and restores outer '(' as empty pair
    assert!(tracker.on_backspace());
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.is_empty_pair());

    // Backspace pops outer '('
    assert!(tracker.on_backspace());
    assert_eq!(tracker.depth(), 0);
    assert!(!tracker.is_empty_pair());
}

#[test]
fn test_reset() {
    let mut tracker = BracketTracker::new();
    tracker.on_char('(');
    tracker.on_char('[');
    assert_eq!(tracker.depth(), 2);

    tracker.reset();
    assert_eq!(tracker.depth(), 0);
    assert!(!tracker.is_empty_pair());
    assert_eq!(tracker.on_backspace(), false);
}

#[test]
fn test_inactivity_timeout() {
    let mut tracker = BracketTracker::new();
    assert_eq!(tracker.on_char('('), BracketAction::InjectPair { close: ')' });
    assert_eq!(tracker.depth(), 1);
    assert!(tracker.last_injected_at().is_some());

    // Within timeout (e.g. 5 seconds after injection), overtype works normally
    let five_sec_later = tracker.last_injected_at().unwrap() + std::time::Duration::from_secs(5);
    tracker.check_timeout_at(five_sec_later);
    assert_eq!(tracker.depth(), 1);

    // After 15 seconds of inactivity, tracker automatically resets
    let now = std::time::Instant::now();
    tracker.set_last_injected_at(Some(now));
    tracker.check_timeout_at(now + std::time::Duration::from_secs(16));
    assert_eq!(tracker.depth(), 0);
    assert!(tracker.last_injected_at().is_none());

    // Verify on_char triggers timeout auto-reset when last_injected_at is expired
    let _ = tracker.on_char('(');
    assert_eq!(tracker.depth(), 1);
    if let Some(past) = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(16)) {
        tracker.set_last_injected_at(Some(past));
        let action = tracker.on_char(')');
        // Stale bracket was cleared by timeout, does not skip over
        assert_eq!(action, BracketAction::None);
        assert_eq!(tracker.depth(), 0);
    }
}
