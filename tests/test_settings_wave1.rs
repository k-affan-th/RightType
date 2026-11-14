use righttype::i18n::{Lang, T};

#[test]
fn wave1_settings_have_english_and_thai_labels() {
    for (key, en, th) in [
        (
            T::OptLiquidInk,
            "Show corrections with an effect (Liquid-Ink)",
            "แสดงเอฟเฟกต์เมื่อแก้คำ (Liquid-Ink)",
        ),
        (T::OptInkStyle, "Effect style", "รูปแบบเอฟเฟกต์"),
        (T::InkStyleShine, "Light across the word", "แสงวิ่งผ่านคำ"),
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
