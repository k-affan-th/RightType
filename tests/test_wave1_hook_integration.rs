use righttype::audio::FeedbackSound;
use righttype::feedback::*;
use std::time::Instant;

#[test]
fn sound_choice_and_quarantine() {
    assert_eq!(choose_sound(FeedbackKind::Correction, false, true), Some(FeedbackSound::Correction));
    assert_eq!(choose_sound(FeedbackKind::LanguageSwitch, false, true), Some(FeedbackSound::LanguageSwitch));
    assert_eq!(choose_sound(FeedbackKind::Correction, true, true), Some(FeedbackSound::SecretQuarantine));
    assert_eq!(choose_sound(FeedbackKind::Correction, false, false), None);
    assert!(is_quarantined("anything", true));
    assert!(is_quarantined("aZ9xQ2mK7vB3nL5pR8tW1yC4", false));
    assert!(!is_quarantined("hello", false));
}

#[test]
fn morph_guard() {
    assert!(should_morph(true, false, Some((10, 20))));
    assert!(!should_morph(false, false, Some((10, 20))));
    assert!(!should_morph(true, true, Some((10, 20))));
    assert!(!should_morph(true, false, None));
    assert!(!should_morph(true, false, Some((0, 0))));
}

#[test]
fn toggles_and_burst_dispatch_nonblocking() {
    set_audio_click(true);
    set_liquid_ink(true);
    assert!(audio_click() && liquid_ink());
    let _rx = init_queue(8).expect("queue");
    let t = Instant::now();
    for _ in 0..10_000 {
        dispatch(FeedbackKind::Correction, "abc", "กขค", false);
    }
    assert!(t.elapsed().as_millis() < 500, "dispatch must not block");
    assert!(dropped() > 0, "full queue drops instead of blocking");
    set_audio_click(false);
    set_liquid_ink(false);
    assert!(!audio_click() && !liquid_ink());
}

#[test]
fn inline_text_truncates_on_char_boundary() {
    let t = InlineText::new(&"ก".repeat(30));
    assert!(t.as_str().chars().all(|c| c == 'ก'));
    assert!(t.as_str().len() <= 24);
}
