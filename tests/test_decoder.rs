use righttype::decoder::{DecodeAction, DualHypothesisDecoder};
use righttype::domain::{DOMAIN_CHAT, DOMAIN_GENERAL, DOMAIN_PROGRAMMING, DOMAIN_STATISTICS};
use righttype::momentum::LanguageBias;

#[test]
fn test_deferred_boundary_invariant_mid_word() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default(); // 50, 50
    let domain = DOMAIN_GENERAL;

    // Ambiguous English prefixes that could be words or could be on the way to words
    let ambiguous_en_prefixes = [
        "diffe", "th", "prog", "comm", "hel", "tran", "str", "aut", "wa", "in",
    ];
    for &prefix in &ambiguous_en_prefixes {
        let action = decoder.evaluate(prefix, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Prefix '{prefix}' must return KeepAsIs when at_boundary == false"
        );
    }

    // Ambiguous Thai prefixes (valid Thai characters that could grow into words)
    let ambiguous_th_prefixes = [
        "สว", "ประ", "ดก", "ความ", "การ", "กำลั", "เห็", "คน", "ท", "ก",
    ];
    for &prefix in &ambiguous_th_prefixes {
        let action = decoder.evaluate(prefix, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Prefix '{prefix}' must return KeepAsIs when at_boundary == false"
        );
    }

    // Typing Thai on English layout mid-word:
    // Before space, it must NOT flicker or commit mid-word!
    let in_flight_typos = ["g", "gT", "gTv", "l;", "l;y", "l;yl", "gsH", "gsHo"];
    for &typo in &in_flight_typos {
        let action = decoder.evaluate(typo, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "In-flight typo '{typo}' must defer conversion until boundary"
        );
    }
}

#[test]
fn test_hard_orthotactic_violation_immediate_correction() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_GENERAL;

    // 1. Double following vowels: 'ะะ', 'าา'
    let double_vowels = [
        ("ะะ", "tt"),
        ("าา", "kk"),
        ("กะะ", "dtt"),
        ("กาา", "dkk"),
    ];
    for (token, expected_insert) in double_vowels {
        let action = decoder.evaluate(token, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: token.chars().count(),
                insert: expected_insert.to_string(),
                target_layout_is_thai: false,
            },
            "Double vowel '{token}' must trigger ImmediateHardCorrection even mid-word"
        );
    }

    // 2. Floating tone marks without consonant base at start of token
    let floating_tones = [
        ("้", "h"),
        ("่", "j"),
        ("๊", "U"),
        ("๋", "J"),
    ];
    for (token, expected_insert) in floating_tones {
        let action = decoder.evaluate(token, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: token.chars().count(),
                insert: expected_insert.to_string(),
                target_layout_is_thai: false,
            },
            "Floating tone '{token}' must trigger ImmediateHardCorrection"
        );
    }

    // 3. Floating upper and lower vowels at start of token
    let floating_vowels = [
        ("ิ", "b"),
        ("ี", "u"),
        ("ึ", "7"),
        ("ื", "n"),
        ("ั", "y"),
        ("ุ", "6"),
        ("ู", "^"),
    ];
    for (token, expected_insert) in floating_vowels {
        let action = decoder.evaluate(token, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: token.chars().count(),
                insert: expected_insert.to_string(),
                target_layout_is_thai: false,
            },
            "Floating vowel '{token}' must trigger ImmediateHardCorrection"
        );
    }

    // 4. Leading vowel followed by tone mark or upper/lower vowel
    let illegal_leading_vowel_seqs = [
        ("โ่", "Fj"),
        ("แ้", "ch"),
        ("เิ", "gb"),
        ("เุ", "g6"),
        ("โะ", "Ft"),
    ];
    for (token, expected_insert) in illegal_leading_vowel_seqs {
        let action = decoder.evaluate(token, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: token.chars().count(),
                insert: expected_insert.to_string(),
                target_layout_is_thai: false,
            },
            "Illegal sequence '{token}' must trigger ImmediateHardCorrection"
        );
    }

    // 5. Duplicate tone marks are healed to valid Thai rather than switching to English
    let duplicate_tones = [
        ("กก้้", "กก้"),
        ("คน่่", "คน่"),
    ];
    for (token, expected_insert) in duplicate_tones {
        let action = decoder.evaluate(token, false, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ImmediateHardCorrection {
                replace_len: token.chars().count(),
                insert: expected_insert.to_string(),
                target_layout_is_thai: true,
            },
            "Duplicate tone '{token}' must heal to Thai '{expected_insert}'"
        );
    }
}

#[test]
fn test_protected_tokens() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_GENERAL;

    // Mathematical and statistical labels: 'ร = 5', 'ก = 1', etc.
    let protected = [
        "ร = 5",
        "ก = 1",
        "ร = 10",
        "ก = 0",
        "ข = 2",
        "ร < 5",
        "ก >= 1",
        "ร == 0",
    ];

    for &label in &protected {
        // At boundary or mid-word, protected labels MUST stay as-is
        let action_mid = decoder.evaluate(label, false, bias, domain);
        assert_eq!(
            action_mid,
            DecodeAction::KeepAsIs,
            "Protected label '{label}' must be KeepAsIs mid-word"
        );

        let action_boundary = decoder.evaluate(label, true, bias, domain);
        assert_eq!(
            action_boundary,
            DecodeAction::KeepAsIs,
            "Protected label '{label}' must be KeepAsIs at boundary"
        );
    }
}

#[test]
fn test_boundary_conversion_full_words() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_GENERAL;

    // 1. English keystrokes that form genuine Thai words -> convert to Thai at boundary
    let en_to_th_cases = [
        ("gTv", "เธอ"),
        ("gsHo", "เห็น"),
        ("l;ylfu", "สวัสดี"),
    ];
    for (token, expected_th) in en_to_th_cases {
        let action = decoder.evaluate(token, true, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ConvertBoundary {
                before: token.to_string(),
                after: expected_th.to_string(),
                target_layout_is_thai: true,
            },
            "Token '{token}' should convert to Thai '{expected_th}' at boundary"
        );
    }

    // 2. Thai keystrokes that form genuine English words / technical terms -> convert to English at boundary
    let th_to_en_cases = [
        ("ฟยร", "api"),
        ("้ำสสน", "hello"),
        ("แนกำ", "code"),
    ];
    for (token, expected_en) in th_to_en_cases {
        let action = decoder.evaluate(token, true, bias, domain);
        assert_eq!(
            action,
            DecodeAction::ConvertBoundary {
                before: token.to_string(),
                after: expected_en.to_string(),
                target_layout_is_thai: false,
            },
            "Token '{token}' should convert to English '{expected_en}' at boundary"
        );
    }

    // 3. Already correct English tokens -> KeepAsIs
    let correct_en = ["hello", "world", "programming", "docker", "git", "api"];
    for &token in &correct_en {
        let action = decoder.evaluate(token, true, bias, domain);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Correct English token '{token}' must stay as-is"
        );
    }

    // 4. Already correct Thai tokens -> KeepAsIs
    let correct_th = ["สวัสดี", "คน", "เห็น", "ทำงาน", "วันนี้"];
    for &token in &correct_th {
        let action = decoder.evaluate(token, true, bias, domain);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Correct Thai token '{token}' must stay as-is"
        );
    }
}

#[test]
fn test_boundary_scoring_domain_and_bias_sd_vs_hok() {
    let decoder = DualHypothesisDecoder::new();

    // 1. In DOMAIN_STATISTICS with neutral bias, 'sd' is favored over 'หก'
    let neutral_bias = LanguageBias { th_weight: 50, en_weight: 50 };
    
    // When typed as 'หก' on Thai layout in statistics domain, should convert to 'sd'
    let action = decoder.evaluate("หก", true, neutral_bias, DOMAIN_STATISTICS);
    assert_eq!(
        action,
        DecodeAction::ConvertBoundary {
            before: "หก".to_string(),
            after: "sd".to_string(),
            target_layout_is_thai: false,
        },
        "In DOMAIN_STATISTICS, 'หก' should convert to 'sd'"
    );

    // When typed as 'sd' on English layout in statistics domain, should stay as 'sd'
    let action = decoder.evaluate("sd", true, neutral_bias, DOMAIN_STATISTICS);
    assert_eq!(
        action,
        DecodeAction::KeepAsIs,
        "In DOMAIN_STATISTICS, 'sd' should stay as 'sd'"
    );

    // 2. In DOMAIN_GENERAL with neutral bias, 'หก' is kept as Thai (as in 'นั่งทำจนหกโมงเย็น')
    let action = decoder.evaluate("หก", true, neutral_bias, DOMAIN_GENERAL);
    assert_eq!(
        action,
        DecodeAction::KeepAsIs,
        "In DOMAIN_GENERAL, 'หก' should stay as Thai 'หก'"
    );

    // In DOMAIN_GENERAL, 'sd' typed on English layout converts to Thai 'หก'
    let action = decoder.evaluate("sd", true, neutral_bias, DOMAIN_GENERAL);
    assert_eq!(
        action,
        DecodeAction::ConvertBoundary {
            before: "sd".to_string(),
            after: "หก".to_string(),
            target_layout_is_thai: true,
        },
        "In DOMAIN_GENERAL, 'sd' should convert to 'หก'"
    );

    // 3. Anti-overfitting: In DOMAIN_STATISTICS, if typist has strong Thai momentum (e.g. 'นั่งทำจนหกโมงเย็น'),
    // 'หก' must NOT convert to 'sd'!
    let thai_momentum_bias = LanguageBias { th_weight: 85, en_weight: 15 };
    let action = decoder.evaluate("หก", true, thai_momentum_bias, DOMAIN_STATISTICS);
    assert_eq!(
        action,
        DecodeAction::KeepAsIs,
        "With strong Thai momentum in DOMAIN_STATISTICS, 'หก' must stay as Thai 'หก'"
    );
}

#[test]
fn test_zero_jitter_fuzzing_500k_keystrokes() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domains = [
        DOMAIN_GENERAL,
        DOMAIN_PROGRAMMING,
        DOMAIN_STATISTICS,
        DOMAIN_CHAT,
    ];

    // Candidate stream of typical English and Thai words to simulate in-flight typing
    let stream_sources = [
        "specification", "implementation", "autonomous", "architecture", "momentum",
        "สวัสดีชาวโลก", "เครื่องยนต์การพิมพ์", "ระบบปฏิบัติการ", "ความน่าจะเป็น", "วิเคราะห์ข้อมูล",
        "kubernetes", "docker", "dataframe", "confidence", "hypothesis",
    ];

    let mut total_keystroke_evaluations = 0usize;
    const TARGET_EVALUATIONS: usize = 500_000;

    while total_keystroke_evaluations < TARGET_EVALUATIONS {
        for &word in &stream_sources {
            let chars: Vec<char> = word.chars().collect();
            // Simulate prefix growth character by character
            for len in 1..chars.len() {
                let prefix: String = chars[..len].iter().collect();
                let domain = domains[total_keystroke_evaluations % domains.len()];

                // In-flight evaluation: at_boundary == false
                let action = decoder.evaluate(&prefix, false, bias, domain);

                // Zero-jitter invariant: NEVER convert boundary or fire hard correction on valid prefixes!
                assert_eq!(
                    action,
                    DecodeAction::KeepAsIs,
                    "Zero-jitter violation: in-flight prefix '{prefix}' caused mid-word action {action:?}"
                );

                total_keystroke_evaluations += 1;
                if total_keystroke_evaluations >= TARGET_EVALUATIONS {
                    break;
                }
            }
            if total_keystroke_evaluations >= TARGET_EVALUATIONS {
                break;
            }
        }
    }

    assert!(
        total_keystroke_evaluations >= TARGET_EVALUATIONS,
        "Completed {total_keystroke_evaluations} keystroke evaluations with 0 mid-word flickering!"
    );
}

#[test]
fn test_edge_cases_and_non_letter_tokens() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();
    let domain = DOMAIN_GENERAL;

    // Empty token
    assert_eq!(decoder.evaluate("", false, bias, domain), DecodeAction::KeepAsIs);
    assert_eq!(decoder.evaluate("", true, bias, domain), DecodeAction::KeepAsIs);

    // Pure numeric
    assert_eq!(decoder.evaluate("12345", false, bias, domain), DecodeAction::KeepAsIs);
    assert_eq!(decoder.evaluate("12345", true, bias, domain), DecodeAction::KeepAsIs);

    // Pure punctuation
    assert_eq!(decoder.evaluate("...", false, bias, domain), DecodeAction::KeepAsIs);
    assert_eq!(decoder.evaluate("...", true, bias, domain), DecodeAction::KeepAsIs);
    assert_eq!(decoder.evaluate("!@#$%", true, bias, domain), DecodeAction::KeepAsIs);

    // Mixed script already
    assert_eq!(decoder.evaluate("test123", true, bias, domain), DecodeAction::KeepAsIs);
    assert_eq!(decoder.evaluate("ข้อ1", true, bias, domain), DecodeAction::KeepAsIs);
}

#[test]
fn test_domain_programming_tokens() {
    let decoder = DualHypothesisDecoder::new();
    let bias = LanguageBias::default();

    // In DOMAIN_PROGRAMMING, programming keywords stay as English
    let code_tokens = ["fn", "let", "mut", "pub", "struct", "impl", "docker", "git"];
    for &token in &code_tokens {
        let action = decoder.evaluate(token, true, bias, DOMAIN_PROGRAMMING);
        assert_eq!(
            action,
            DecodeAction::KeepAsIs,
            "Programming keyword '{token}' should stay as-is in DOMAIN_PROGRAMMING"
        );
    }
}

#[test]
fn test_default_trait_implementation() {
    let decoder = DualHypothesisDecoder::default();
    let action = decoder.evaluate("hello", true, LanguageBias::default(), DOMAIN_GENERAL);
    assert_eq!(action, DecodeAction::KeepAsIs);
}

