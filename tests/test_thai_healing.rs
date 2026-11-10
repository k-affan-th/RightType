use righttype::decoder::{DecodeAction, DualHypothesisDecoder};
use righttype::domain::DOMAIN_GENERAL;
use righttype::momentum::LanguageBias;
use righttype::thai_text;

#[test]
fn test_orthotactic_inversion_healing() {
    // Tone mark typed before upper vowel
    assert_eq!(thai_text::heal_orthotactics("ก้ี"), "กี้");
    assert_eq!(thai_text::heal_orthotactics("ป่ี"), "ปี่");

    // Tone mark typed before lower vowel
    assert_eq!(thai_text::heal_orthotactics("ผู้"), "ผู้");
    assert_eq!(thai_text::heal_orthotactics("กุ้ง"), "กุ้ง");
}

#[test]
fn test_sara_am_variations_healing() {
    // Consonant + Sara Am + Tone mark -> Consonant + Tone + Sara Am
    assert_eq!(thai_text::heal_orthotactics("นำ้"), "น้ำ");
    assert_eq!(thai_text::heal_orthotactics("ทำ่"), "ท่ำ");
    assert_eq!(thai_text::heal_orthotactics("ยำ้"), "ย้ำ");

    // Decomposed Nikhahit + Tone + Sara Aa -> Canonical
    assert_eq!(thai_text::heal_orthotactics("น\u{0E4D}\u{0E49}\u{0E32}"), "น้ำ");
    assert_eq!(thai_text::heal_orthotactics("น\u{0E49}\u{0E4D}\u{0E32}"), "น้ำ");
}

#[test]
fn test_chatter_mark_deduplication() {
    // Duplicate tone marks
    assert_eq!(thai_text::heal_orthotactics("ก้้"), "ก้");
    assert_eq!(thai_text::heal_orthotactics("ที่่"), "ที่");

    // Duplicate upper vowels
    assert_eq!(thai_text::heal_orthotactics("กีี"), "กี");
    assert_eq!(thai_text::heal_orthotactics("กัั"), "กั");

    // Duplicate lower vowels
    assert_eq!(thai_text::heal_orthotactics("ดูู"), "ดู");
}

#[test]
fn test_accidental_phinthu_and_nikhahit_healing() {
    // Phinthu (ฺ) on 'b' -> Sara I (ิ)
    assert_eq!(thai_text::heal_orthotactics("สฺนค้า"), "สินค้า");
    assert_eq!(thai_text::heal_orthotactics("กฺน"), "กิน");

    // Standalone Nikhahit (ํ) on 'y' -> Mai Han-Akat (ั)
    assert_eq!(thai_text::heal_orthotactics("วํน"), "วัน");
    assert_eq!(thai_text::heal_orthotactics("รํก"), "รัก");
}

#[test]
fn test_decoder_intra_thai_healing_never_converts_to_english() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_GENERAL;

    // These MUST heal to Thai, NEVER to English ("oeh", "dhu", "Ehu", "ddhh")!
    let thai_slips = [
        ("นำ้", "น้ำ"),
        ("ก้ี", "กี้"),
        ("ผู้", "ผู้"),
        ("กก้้", "กก้"),
        ("สฺนค้า", "สินค้า"),
        ("วํน", "วัน"),
    ];

    for (token, expected_healed) in thai_slips {
        let action = decoder.evaluate(token, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: token.chars().count(),
                insert: expected_healed.to_string(),
                target_layout_is_thai: true, // MUST remain in Thai!
            },
            "Intra-Thai slip '{token}' must heal to Thai '{expected_healed}', never to English!"
        );
    }
}

#[test]
fn test_decoder_cross_layout_english_tokens_still_convert_to_english() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_GENERAL;

    // True English-on-Thai slips MUST still trigger cross-layout English conversion!
    let english_slips = [
        ("แ้", "ch"),
        ("ะะ", "tt"),
        ("าา", "kk"),
        ("ไ้", "wh"),
        ("ีหำพ", "user"),
    ];

    for (token, expected_en) in english_slips {
        let action = decoder.evaluate(token, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: token.chars().count(),
                insert: expected_en.to_string(),
                target_layout_is_thai: false, // Switches to English!
            },
            "Cross-layout token '{token}' must convert to English '{expected_en}'"
        );
    }
}

#[test]
fn test_proper_nouns_and_sanskrit_words_remain_untouched() {
    let untouched = [
        "ณัฐภัทร", "กฤษฎา", "สุทธิ์", "พุทธศาสนา", "อัญชลี",
        "ป่า", "ป้า", "ป๋า", "คุณ", "คูณ", "สวัสดี", "ขอบคุณ"
    ];
    for word in untouched {
        assert_eq!(thai_text::heal_orthotactics(word), word, "Word '{word}' was incorrectly altered");
    }
}

#[test]
fn test_adversarial_orthotactic_stress_and_edge_cases() {
    // 1. Repeated consonants, digits, and punctuation (chat laughter, emphasis) must NEVER be altered
    let chat_expressions = [
        "55555", "๕๕๕๕๕", "๑๑๑", "มากๆๆๆ", "เร็วๆๆๆ",
        "มากกกก", "จริงงงง", "สวัสดีครับบบบ", "เฮ้ยยยย"
    ];
    for expr in chat_expressions {
        assert_eq!(thai_text::heal_orthotactics(expr), expr, "Chat expression '{expr}' must stay intact");
    }

    // 2. Mixed alphanumeric and technical code tokens must not panic or corrupt
    let tech_tokens = [
        "iOS17", "C++", "v2.7.0", "UTF-8", "API", "npm", "cargo"
    ];
    for token in tech_tokens {
        assert_eq!(thai_text::heal_orthotactics(token), token, "Technical token '{token}' must stay intact");
    }

    // 3. Already valid words with tones and vowels must be idempotent under repeated healing
    let valid_words = [
        "น้ำ", "ผู้", "กุ้ง", "สินค้า", "วัน", "ที่", "ปี่", "กี้"
    ];
    for word in valid_words {
        let once = thai_text::heal_orthotactics(word);
        let twice = thai_text::heal_orthotactics(&once);
        assert_eq!(once, word);
        assert_eq!(twice, word);
    }
}
