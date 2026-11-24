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
            "One neutral that reads on light and dark apps. Sheer lets more of the app show through.",
            "สีกลางสีเดียวที่อ่านออกทั้งบนแอปพื้นสว่างและพื้นมืด แบบโปร่งจะเห็นแอปด้านหลังมากขึ้น",
        ),
        (T::OfferStyleGlow, "Solid", "ทึบ"),
        (T::OfferStyleGlass, "Sheer", "โปร่ง"),
        (T::OfferStyleSample, "→ สวัสดี", "→ สวัสดี"),
        (T::OptOfferSound, "Offer sound", "เสียงข้อเสนอ"),
        (
            T::SubOfferSound,
            "A soft tick when an offer is held.",
            "เสียงติ๊กเบา ๆ เมื่อมีข้อเสนอรอรับ",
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

#[test]
fn rev3_accent_and_nav_have_english_and_thai_labels() {
    for (key, en, th) in [
        (
            T::BrandTagline,
            "Type without watching the language",
            "พิมพ์ไปเลย ไม่ต้องคอยดูภาษา",
        ),
        (T::OptAccentTheme, "Accent colour", "สีเน้นหลัก"),
        (T::AccentIndigo, "Indigo", "คราม"),
        (T::AccentTeal, "Teal", "เขียวน้ำทะเล"),
        (T::AccentForest, "Forest", "เขียวใบไม้"),
        (T::AccentAmber, "Amber", "อำพัน"),
        (T::AccentCrimson, "Crimson", "แดงชาด"),
        (T::AccentPlum, "Plum", "ม่วงมังคุด"),
        (T::AccentSystem, "Follow Windows", "ตามสี Windows"),
        (T::FxGroupStable, "Stable", "เสถียร"),
        (T::FxGroupLab, "Lab · experimental", "ทดลอง (Lab)"),
        (T::NavFixing, "Fixing words", "การแก้คำ"),
        (T::NavCursor, "At the cursor", "ข้างเคอร์เซอร์"),
        (T::NavKeyboardShortcuts, "Keyboard and shortcuts", "แป้นและปุ่มลัด"),
        (T::NavSwitching, "Switching language", "การสลับภาษา"),
        (T::NavWordsApps, "Your words and apps", "คำและแอปของคุณ"),
        (T::NavTools, "Tools", "เครื่องมือ"),
        (T::NavAbout, "Privacy", "ความเป็นส่วนตัว"),
        (T::NavHelpMessages, "Help and messages", "ช่วยเหลือและข้อความ"),
        (
            T::RowEffectOnWord,
            "Effect on the fixed word",
            "เอฟเฟกต์บนคำที่แก้",
        ),
        (T::RowSoftClick, "Soft click sound", "เสียงคลิกเบา ๆ"),
        (
            T::RowCloseBrackets,
            "Close brackets and quotes",
            "ปิดวงเล็บและเครื่องหมายคำพูดให้",
        ),
    ] {
        assert_eq!(key.get(Lang::En), en);
        assert_eq!(key.get(Lang::Th), th);
    }
}
