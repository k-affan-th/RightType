use righttype::audio::FeedbackSound;
use righttype::feedback::*;
use std::sync::mpsc::sync_channel;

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
fn toggles_roundtrip() {
    set_audio_click(true);
    set_liquid_ink(true);
    assert!(audio_click() && liquid_ink());
    set_audio_click(false);
    set_liquid_ink(false);
    assert!(!audio_click() && !liquid_ink());
}

#[test]
fn burst_never_blocks_never_exceeds_capacity_and_counts_drops() {
    let cap = 8;
    let (tx, rx) = sync_channel::<Event>(cap);
    let (mut queued, mut dropped_n) = (0usize, 0usize);
    for _ in 0..10_000 {
        match dispatch_with(Some(&tx), true, true, FeedbackKind::Correction, "abc", "กขค", false) {
            Dispatched::Queued => queued += 1,
            Dispatched::Dropped => dropped_n += 1,
            Dispatched::Skipped => panic!("flags on and queue present must not skip"),
        }
    }
    assert_eq!(queued, cap, "queue accepts exactly its capacity with no consumer");
    assert_eq!(dropped_n, 10_000 - cap, "every overflow is counted as dropped");
    assert_eq!(rx.try_iter().count(), cap, "queue never holds more than capacity");
}

#[test]
fn quarantined_event_carries_no_text() {
    let (tx, rx) = sync_channel::<Event>(4);
    // password field
    assert_eq!(dispatch_with(Some(&tx), true, true, FeedbackKind::Correction, "abc", "กขค", true), Dispatched::Queued);
    // high-entropy secret in new, and in old
    let secret = "aZ9xQ2mK7vB3nL5pR8tW1yC4";
    assert_eq!(dispatch_with(Some(&tx), true, true, FeedbackKind::Correction, "abc", secret, false), Dispatched::Queued);
    assert_eq!(dispatch_with(Some(&tx), true, true, FeedbackKind::Correction, secret, "abc", false), Dispatched::Queued);
    let evs: Vec<Event> = rx.try_iter().collect();
    assert_eq!(evs.len(), 3);
    for ev in evs {
        assert!(ev.quarantined);
        assert_eq!(ev.old.as_str(), "");
        assert_eq!(ev.new.as_str(), "");
    }
    // a normal event keeps its text
    dispatch_with(Some(&tx), true, true, FeedbackKind::Correction, "abc", "กขค", false);
    let ev = rx.try_recv().unwrap();
    assert!(!ev.quarantined && ev.old.as_str() == "abc" && ev.new.as_str() == "กขค");
}

fn event(quarantined: bool) -> Event {
    let (tx, rx) = sync_channel::<Event>(1);
    let pw = quarantined;
    dispatch_with(Some(&tx), true, true, FeedbackKind::Correction, "abc", "กขค", pw);
    rx.try_recv().unwrap()
}

#[test]
fn handle_never_morphs_or_plays_normal_sound_when_quarantined() {
    let ev = event(true);
    let mut morphed = false;
    let mut played = None;
    handle_with(&ev, true, true, |s| played = Some(s), || Some((10, 20, 16.0)), |_, _, _| morphed = true);
    assert!(!morphed, "quarantined must not morph");
    assert_eq!(played, Some(FeedbackSound::SecretQuarantine), "only the neutral quarantine sound");
}

#[test]
fn handle_does_not_morph_without_usable_caret() {
    let ev = event(false);
    for caret in [None, Some((0, 0, 16.0))] {
        let mut morphed = false;
        handle_with(&ev, true, true, |_| {}, || caret, |_, _, _| morphed = true);
        assert!(!morphed, "caret {:?} must not morph", caret);
    }
    let mut morphed = false;
    handle_with(&ev, true, true, |_| {}, || Some((10, 20, 16.0)), |o, n, _| {
        assert_eq!((o, n), ("abc", "กขค"));
        morphed = true;
    });
    assert!(morphed, "good caret and normal event does morph");
}

#[test]
fn flags_off_queues_nothing() {
    let (tx, rx) = sync_channel::<Event>(4);
    for kind in [FeedbackKind::Correction, FeedbackKind::LanguageSwitch] {
        assert_eq!(dispatch_with(Some(&tx), false, false, kind, "abc", "กขค", false), Dispatched::Skipped);
    }
    assert!(rx.try_recv().is_err(), "nothing queued with both flags off");
    // no queue at all is also a no-op
    assert_eq!(dispatch_with(None, true, true, FeedbackKind::Correction, "a", "b", false), Dispatched::Skipped);
}

#[test]
fn inline_text_truncates_on_char_boundary() {
    // 96 bytes of room: 32 Thai letters, and never half of one.
    let t = InlineText::new(&"ก".repeat(40));
    assert!(t.as_str().chars().all(|c| c == 'ก'));
    assert_eq!(t.as_str().chars().count(), 32);
    // A long Thai word is kept whole (it used to be cut at 8 letters).
    assert_eq!(InlineText::new("ประชาสัมพันธ์").as_str(), "ประชาสัมพันธ์");
}
