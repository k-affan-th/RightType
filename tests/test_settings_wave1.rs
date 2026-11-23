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

#[test]
fn wave3_offers_settings_have_english_and_thai_labels() {
    for (key, en, th) in [
        (T::HeadOffers, "Offers", "ข้อเสนอ"),
        (T::OptOfferStyle, "Offer style", "รูปแบบข้อเสนอ"),
        (
            T::SubOfferStyle,
            "How a suggestion for Tab looks",
            "หน้าตาของคำแนะนำที่กด Tab รับ",
        ),
        (T::OfferStyleGlow, "Glow", "เรืองแสง"),
        (T::OfferStyleGlass, "Glass", "กระจกใส"),
        (T::OfferStyleSample, "→ สวัสดี", "→ สวัสดี"),
        (T::OptOfferSound, "Offer sound", "เสียงข้อเสนอ"),
        (
            T::SubOfferSound,
            "A soft tick when an offer is held (uses the micro-click switch).",
            "เสียงติ๊กเบา ๆ เมื่อมีข้อเสนอรอรับ (ใช้ร่วมกับเสียง Micro-Click)",
        ),
        (T::RowComplete, "Finish long words", "เติมคำยาว"),
        (
            T::SubCompleteShort,
            "Shows the rest of a long word; Tab takes it.",
            "แสดงส่วนที่เหลือของคำยาว กด Tab เพื่อเติม",
        ),
        (
            T::RowRememberLines,
            "Remember lines I type often",
            "จำบรรทัดที่พิมพ์บ่อย",
        ),
        (
            T::SubRememberLinesShort,
            "Offers the rest of a line you type often; Tab takes it.",
            "เสนอส่วนที่เหลือของบรรทัดที่พิมพ์บ่อย กด Tab เพื่อเติม",
        ),
        (T::HeadRememberedLines, "Remembered lines", "บรรทัดที่จำไว้"),
        (
            T::RememberedLinesCount,
            "Remembered lines: {n}",
            "บรรทัดที่จำไว้: {n}",
        ),
        (T::BtnViewRememberedLines, "View list…", "ดูรายการ…"),
    ] {
        assert_eq!(key.get(Lang::En), en);
        assert_eq!(key.get(Lang::Th), th);
    }
}
