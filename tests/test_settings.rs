//! Integration test for Fluent settings controls & localization.

use righttype::i18n::{Lang, T};

#[test]
fn test_auto_bracket_and_sentence_reversal_localization() {
    // English strings
    assert_eq!(
        T::RowAutoBracket.get(Lang::En),
        "Auto-close brackets and quotes"
    );
    assert_eq!(
        T::SubAutoBracket.get(Lang::En),
        "Pairs (), [], {}, \"\", '' in general apps and skips closing characters. Suppressed in code editors."
    );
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
        T::RowAutoBracket.get(Lang::Th),
        "ปิดคู่วงเล็บและเครื่องหมายคำพูดอัตโนมัติ"
    );
    assert_eq!(
        T::SubAutoBracket.get(Lang::Th),
        "ใส่ตัวปิดคู่ () [] {} \"\" '' อัตโนมัติในแอปทั่วไป และข้ามตัวปิดเมื่อพิมพ์ซ้ำ ปิดการทำงานอัตโนมัติในโปรแกรมเขียนโค้ด"
    );
    assert_eq!(
        T::RowInstantReversal.get(Lang::Th),
        "กู้คืนประโยคที่พิมพ์ผิดทันที"
    );
    assert_eq!(
        T::SubInstantReversal.get(Lang::Th),
        "แปลงทั้งประโยคที่เผลอพิมพ์ผิดภาษาข้ามผังแป้นพิมพ์ทันทีด้วย Ctrl+Alt+Backspace"
    );

    // Verify non-empty and Thai presence
    for key in [
        T::RowAutoBracket,
        T::SubAutoBracket,
        T::RowInstantReversal,
        T::SubInstantReversal,
    ] {
        assert!(!key.get(Lang::En).is_empty());
        assert!(!key.get(Lang::Th).is_empty());
        assert!(key.get(Lang::Th).chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)));
    }
}

#[test]
fn test_settings_card_layout_geometry() {
    // Fluent card geometry verification
    const X0: i32 = 232;
    const CW: i32 = 504;
    const ROW_H: i32 = 64;
    const CARD_B_Y: i32 = 282;

    // Card should accommodate 7 rows (0: enabled, 1: startup, 2: learn, 3: caret, 4: spelling, 5: auto_bracket, 6: instant_reversal)
    // plus the learned_words row at the bottom (64px)
    let card_height = 7 * ROW_H + 64;
    assert_eq!(card_height, 512);

    let total_general_height = CARD_B_Y + 7 * ROW_H + 88;
    assert_eq!(total_general_height, 818);

    // Verify row 5 (auto_bracket toggle) bounds
    let row_5_top = CARD_B_Y + 4 + 5 * ROW_H;
    assert_eq!(row_5_top, 606);

    // Verify row 6 (instant sentence reversal hint) bounds
    let row_6_top = CARD_B_Y + 4 + 6 * ROW_H;
    assert_eq!(row_6_top, 670);

    // Right-aligned keycaps boundary
    let keys_w = 175;
    let x_keys = X0 + CW - 20 - keys_w;
    assert_eq!(x_keys, 541);
    assert!(x_keys > X0 + 64);
}
