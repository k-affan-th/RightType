//! Integration test for Fluent settings controls & localization.

use righttype::i18n::{Lang, T};

#[test]
fn test_sentence_reversal_localization() {
    // English strings
    assert_eq!(
        T::RowInstantReversal.get(Lang::En),
        "Instant sentence reversal"
    );
    assert_eq!(
        T::SubInstantReversal.get(Lang::En),
        "Replaces an entire mistyped sentence across layouts with Ctrl+Alt+Backspace."
    );

    // Thai strings
    assert_eq!(
        T::RowInstantReversal.get(Lang::Th),
        "กู้คืนประโยคที่พิมพ์ผิดทันที"
    );
    assert_eq!(
        T::SubInstantReversal.get(Lang::Th),
        "แปลงทั้งประโยคที่เผลอพิมพ์ผิดภาษาข้ามผังแป้นพิมพ์ทันทีด้วย Ctrl+Alt+Backspace"
    );

    // Verify non-empty and Thai presence
    for key in [T::RowInstantReversal, T::SubInstantReversal] {
        assert!(!key.get(Lang::En).is_empty());
        assert!(!key.get(Lang::Th).is_empty());
        assert!(key
            .get(Lang::Th)
            .chars()
            .any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)));
    }
}
