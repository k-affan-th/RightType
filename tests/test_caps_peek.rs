use righttype::capskey::{Action, CapsKey};
use righttype::decoder::{DecodeAction, DualHypothesisDecoder};
use righttype::domain::DOMAIN_GENERAL;
use righttype::momentum::LanguageBias;
use righttype::policy::recover_asymmetric_delimiters;
use std::time::{Duration, Instant};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn test_capslock_tap_switches_layout() {
    let t0 = Instant::now();
    let mut k = CapsKey::new(500);

    // Tap (< 180ms, no other keys)
    assert_eq!(k.caps_down(t0, false), Action::None);
    assert!(k.is_pressed());
    assert_eq!(k.caps_up(t0 + ms(80)), Action::Switch);
    assert!(!k.is_pressed());
}

#[test]
fn test_capslock_long_hold_toggles_caps_lock() {
    let t0 = Instant::now();
    let mut k = CapsKey::new(500);

    // Long hold (>= 500ms, no other keys)
    assert_eq!(k.caps_down(t0, false), Action::None);
    assert_eq!(k.hold_elapsed(t0 + ms(500)), Action::ToggleCapsLock);
    assert_eq!(k.caps_up(t0 + ms(600)), Action::None);
}

#[test]
fn test_capslock_single_key_rollover_stays_in_new_layout() {
    let t0 = Instant::now();
    let mut k = CapsKey::new(500);

    // User presses CapsLock
    assert_eq!(k.caps_down(t0, false), Action::None);

    // User types single key while CapsLock is still held (fast typing rollover)
    assert_eq!(k.other_key_down(t0 + ms(40)), Action::SwitchThenReplay);

    // User releases CapsLock: single-key rollover keeps new layout!
    assert_eq!(k.caps_up(t0 + ms(100)), Action::None);
}

#[test]
fn test_capslock_language_peek_reverts_on_release() {
    let t0 = Instant::now();
    let mut k = CapsKey::new(500);

    // 1. User presses CapsLock down to peek language
    assert_eq!(k.caps_down(t0, false), Action::None);

    // 2. User types 1st key 'O'
    assert_eq!(k.other_key_down(t0 + ms(50)), Action::SwitchThenReplay);

    // 3. User types 2nd key 'K'
    assert_eq!(k.other_key_down(t0 + ms(120)), Action::None);

    // 4. User types 3rd key '!'
    assert_eq!(k.other_key_down(t0 + ms(180)), Action::None);

    // 5. User releases CapsLock: 3 keys were typed, so it was a Language Peek!
    // Must REVERT back to the layout before CapsLock was pressed!
    assert_eq!(k.caps_up(t0 + ms(250)), Action::Revert);
}

#[test]
fn test_smart_paired_delimiters_recovery() {
    let cases = [
        // Double quotes: mismatched closing '.' or 'ง' -> '"'
        ("\"OAuth.", "\"OAuth\""),
        ("\"OAuthง", "\"OAuth\""),
        ("\"API.", "\"API\""),

        // Single quotes: mismatched closing 'ง' -> '\''
        ("'OAuthง", "'OAuth'"),
        ("'tokenง", "'token'"),

        // Parentheses: mismatched closing 'จ' (Shift+0) or '๗' (Shift+7) -> ')'
        ("(Meetingจ", "(Meeting)"),
        ("(Meeting๗", "(Meeting)"),
        ("(OKจ", "(OK)"),

        // Square brackets: mismatched closing 'ล' (key ']') -> ']'
        ("[Releaseล", "[Release]"),
        ("[v2.7ล", "[v2.7]"),

        // Curly braces: mismatched closing 'ฅ' or 'ซ' -> '}'
        ("{Configฅ", "{Config}"),
        ("{Dataซ", "{Data}"),

        // Angle brackets: mismatched closing 'ฒ' -> '>'
        ("<Typeฒ", "<Type>"),
        ("<Genericฒ", "<Generic>"),
    ];

    for (input, expected) in cases {
        assert_eq!(
            recover_asymmetric_delimiters(input).as_deref(),
            Some(expected),
            "Asymmetric delimiter in '{input}' must recover to '{expected}'"
        );
    }

    // Already balanced delimiters must remain untouched
    let balanced = [
        "\"OAuth\"", "'token'", "(Meeting)", "[Release]", "{Config}", "<Type>",
        "(ม.ค.)", "(กทม.)", "(พ.ศ.)"
    ];
    for b in balanced {
        assert_eq!(
            recover_asymmetric_delimiters(b),
            None,
            "Already balanced token '{b}' must return None"
        );
    }
}

#[test]
fn test_decoder_asymmetric_delimiters_immediate_correction() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_GENERAL;

    let slips = [
        ("\"OAuth.", "\"OAuth\""),
        ("(Meetingจ", "(Meeting)"),
        ("[Releaseล", "[Release]"),
        ("{Configฅ", "{Config}"),
    ];

    for (input, expected) in slips {
        let action = decoder.evaluate(input, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: input.chars().count(),
                insert: expected.to_string(),
                target_layout_is_thai: false,
            },
            "Decoder must immediately correct '{input}' to '{expected}'"
        );
    }
}

#[test]
fn test_adversarial_capslock_and_delimiter_stress() {
    let mut k = CapsKey::new(500);
    let mut t = Instant::now();

    // 1. Rapid chatter/bouncing on CapsLock
    for _ in 0..10 {
        assert_eq!(k.caps_down(t, false), Action::None);
        t += ms(10);
        assert_eq!(k.caps_up(t), Action::Switch);
        t += ms(5);
    }

    // 2. CapsLock held for > 2 seconds while typing: peek timeout prevents stale revert
    assert_eq!(k.caps_down(t, false), Action::None);
    assert_eq!(k.other_key_down(t + ms(50)), Action::SwitchThenReplay);
    assert_eq!(k.other_key_down(t + ms(100)), Action::None);
    // Release after 2500ms: peek window expired, so no stale revert
    assert_eq!(k.caps_up(t + ms(2500)), Action::None);

    // 3. Short tokens with punctuation that are legitimate Thai
    let valid_short = ["-1", "+2", "5%", "ม.", "ค."];
    for s in valid_short {
        assert_eq!(recover_asymmetric_delimiters(s), None);
    }
}
