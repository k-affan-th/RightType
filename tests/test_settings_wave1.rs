use righttype::i18n::{Lang, T};

#[test]
fn wave1_settings_have_english_and_thai_labels() {
    for (key, en, th) in [
        (
            T::OptLiquidInk,
            "Fluid Liquid-Ink glyph morphing",
            "ภาพเคลื่อนไหว Liquid-Ink ปรับตัวอักษรไหลลื่น",
        ),
        (
            T::OptAudioClick,
            "Tactile psychoacoustic micro-click",
            "เสียงตอบสนองสัมผัส Micro-Click ความหน่วงต่ำ",
        ),
    ] {
        assert_eq!(key.get(Lang::En), en);
        assert_eq!(key.get(Lang::Th), th);
    }
}
