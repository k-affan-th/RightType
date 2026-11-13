use righttype::decoder::{DecodeAction, DualHypothesisDecoder};
use righttype::dict;
use righttype::layout::{self, EnglishVariant, ThaiVariant};
use righttype::momentum::LanguageBias;
use righttype::policy::InputLayout::{self, ThaiKedmanee, UsQwerty};
use righttype::policy::{detect_token, joined_technical_reading, live_english};
use righttype::sim::{key_for, Engine};
use std::sync::Mutex;

static LAYOUTS: Mutex<()> = Mutex::new(());

fn type_joined(
    text: &str,
    start: InputLayout,
    switch_manually: bool,
    enabled: bool,
) -> Engine<'static> {
    let mut engine = Engine::new(dict::english(), dict::thai(), start);
    engine.enabled = enabled;
    for ch in text.chars() {
        let (key, intended_layout) = key_for(ch).expect("fixture has a physical key");
        if switch_manually && engine.layout() != intended_layout {
            engine.switch_layout(intended_layout);
        }
        engine.key(key);
    }
    engine.boundary(' ');
    engine
}

#[test]
fn recovers_joined_terms_from_both_starting_layouts() {
    let _layouts = LAYOUTS.lock().unwrap();
    for text in ["กินKFCกัน", "แก้bug", "เปิดPRด่วน", "ต่อWi-Fiแล้ว"]
    {
        for start in [ThaiKedmanee, UsQwerty] {
            assert_eq!(
                type_joined(text, start, false, true).screen,
                format!("{text} "),
                "{start:?}: {text}"
            );
        }
    }
}

#[test]
fn preserves_correct_joined_text_and_standalone_terms() {
    let _layouts = LAYOUTS.lock().unwrap();
    for text in [
        "กินKFCกัน",
        "แก้bug",
        "เปิดPRด่วน",
        "เปิดprด่วน",
        "ต่อWi-Fiแล้ว",
        "ต่อWiFiแล้ว",
        "bug",
        "PR",
        "Wi-Fi",
    ] {
        assert_eq!(
            type_joined(text, ThaiKedmanee, true, true).screen,
            format!("{text} "),
            "{text}"
        );
    }
}

#[test]
fn leaves_wrong_layout_keys_untouched_when_disabled() {
    let _layouts = LAYOUTS.lock().unwrap();
    let engine = type_joined("แก้bug", UsQwerty, false, false);
    assert_eq!(engine.screen, "cdhbug ");
    assert_eq!(engine.layout(), UsQwerty);
    assert_eq!(engine.counters.boundary_corrections, 0);
}

#[test]
fn caret_navigation_releases_the_pending_token() {
    let _layouts = LAYOUTS.lock().unwrap();
    let mut engine = Engine::new(dict::english(), dict::thai(), UsQwerty);
    engine.live = false;
    for key in "cdhbug".chars() {
        engine.key(key);
    }
    engine.caret_moved();
    engine.boundary(' ');
    assert_eq!(engine.screen, "cdhbug ");
    assert_eq!(engine.counters.boundary_corrections, 0);
}

#[test]
fn joined_policy_rejects_protected_and_unbounded_inputs() {
    let _layouts = LAYOUTS.lock().unwrap();
    let overlong = format!("{}bug", "cdh".repeat(30));
    for text in [
        "bug",
        "PR",
        "Wi-Fi",
        "กินKFCกัน",
        "https://example.com/cdhbug",
        "cdhbugcdhbug",
        "user@cdhbug.example",
        "ghp_0123456789abcdefghijklmnop",
        &overlong,
    ] {
        assert!(
            joined_technical_reading(text, UsQwerty, dict::english(), dict::thai()).is_none(),
            "{text}"
        );
    }
}

#[test]
fn boundary_edit_is_bounded_and_replays_once_with_the_delimiter() {
    let _layouts = LAYOUTS.lock().unwrap();
    let mut engine = Engine::new(dict::english(), dict::thai(), UsQwerty);
    engine.live = false;
    for ch in "cdhbug".chars() {
        engine.key(ch);
    }
    engine.take_edit();
    engine.boundary('\n');
    let edit = engine.take_edit();
    assert_eq!(edit.backspaces, 6);
    assert!(edit.consumed);
    assert_eq!(edit.insert, "แก้bug\n");
    assert_eq!(engine.screen, "แก้bug\n");
    assert_eq!(engine.counters.boundary_corrections, 1);
    engine.boundary(' ');
    assert_eq!(engine.take_edit().backspaces, 0);
    assert_eq!(engine.screen, "แก้bug\n ");
}

#[test]
fn live_decoder_leaves_joined_keys_available_for_the_boundary() {
    let _layouts = LAYOUTS.lock().unwrap();
    let decoder = DualHypothesisDecoder::new();
    for text in ["กินKFCกัน", "แก้bug", "เปิดPRด่วน", "ต่อWi-Fiแล้ว"]
    {
        let on_thai = layout::en_to_th(text);
        for (offset, ch) in on_thai.char_indices() {
            let prefix = &on_thai[..offset + ch.len_utf8()];
            assert_eq!(
                decoder.evaluate(prefix, false, LanguageBias::default(), 0),
                DecodeAction::KeepAsIs,
                "{text}: {prefix}"
            );
            assert!(
                live_english(prefix, dict::english(), dict::thai()).is_none(),
                "{text}: {prefix}"
            );
        }
    }
}

#[test]
fn trailing_sentence_punctuation_survives_joined_recovery() {
    let _layouts = LAYOUTS.lock().unwrap_or_else(|error| error.into_inner());
    for text in ["แก้bug!", "ต่อWi-Fiแล้ว?"] {
        for layout in [UsQwerty, ThaiKedmanee] {
            assert_eq!(
                type_joined(text, layout, false, true).screen,
                format!("{text} "),
                "{layout:?}: {text}"
            );
        }
    }
}

#[test]
fn joined_policy_uses_the_active_layout_pair() {
    let _layouts = LAYOUTS.lock().unwrap();
    let mut results = Vec::new();
    for (thai, english) in [
        (ThaiVariant::Pattachote, EnglishVariant::Uk),
        (ThaiVariant::Manoonchai, EnglishVariant::Us),
        (ThaiVariant::Kedmanee, EnglishVariant::Dvorak),
        (ThaiVariant::Kedmanee, EnglishVariant::Colemak),
    ] {
        layout::set_thai_variant(thai);
        layout::set_english_variant(english);
        let expected = if english == EnglishVariant::Dvorak {
            "เปิดPRด่วน"
        } else {
            "แก้bug"
        };
        for (typed, input) in [
            (layout::en_to_th(expected), ThaiKedmanee),
            (layout::th_to_en(expected), UsQwerty),
        ] {
            let actual = detect_token(&typed, input, dict::english(), dict::thai())
                .map(|reading| reading.corrected);
            results.push((thai, english, expected, typed, actual));
        }
    }
    layout::set_thai_variant(ThaiVariant::Kedmanee);
    layout::set_english_variant(EnglishVariant::Us);
    for (thai, english, expected, typed, actual) in results {
        assert_eq!(
            actual.as_deref(),
            Some(expected),
            "{thai:?}/{english:?}: {typed}"
        );
    }
}
