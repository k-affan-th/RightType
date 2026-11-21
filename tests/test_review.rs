use righttype::review::{
    cluster_count, cluster_span_before_caret, review_key_step, verified_match_at, FixReview,
    ReviewKeyAction, MAX_LIST_LINES, REVIEW_FOR,
};
use std::time::{Duration, Instant};

fn sample_pairs() -> Vec<(String, String)> {
    vec![
        ("l;ylfu".into(), "สวัสดี".into()),
        ("8iy[".into(), "ครับ".into()),
        ("giupo".into(), "เรียน".into()),
    ]
}

#[test]
fn marker_moves_and_wraps() {
    let mut r = FixReview::new(sample_pairs(), 10, 2);
    // Starts at the last fixed word.
    assert_eq!(r.marker(), 2);
    r.move_marker(-1);
    assert_eq!(r.marker(), 1);
    r.move_marker(-1);
    assert_eq!(r.marker(), 0);
    // Wraps from first to last.
    r.move_marker(-1);
    assert_eq!(r.marker(), 2);
    // Wraps from last to first.
    r.move_marker(1);
    assert_eq!(r.marker(), 0);
    r.move_marker(1);
    assert_eq!(r.marker(), 1);
}

#[test]
fn give_back_returns_the_pair_and_keeps_the_others() {
    let mut r = FixReview::new(sample_pairs(), 10, 2);
    // Move to middle word and give it back.
    r.move_marker(-1);
    assert_eq!(
        r.give_back(),
        Some((1, "ครับ".to_string(), "8iy[".to_string()))
    );
    assert!(r.is_given_back(1));
    assert!(!r.is_given_back(0));
    assert!(!r.is_given_back(2));
    assert_eq!(r.remaining_len(), 2);
    assert_eq!(
        r.list_lines(),
        vec!["l;ylfu → สวัสดี".to_string(), "giupo → เรียน".to_string()]
    );
    // Moving wraps across only the remaining words (skipping index 1).
    assert_eq!(r.marker(), 0);
    r.move_marker(1);
    assert_eq!(r.marker(), 2);
    r.move_marker(1);
    assert_eq!(r.marker(), 0);
    // Give back the remaining two; once all are given back the review closes.
    assert_eq!(
        r.give_back(),
        Some((0, "สวัสดี".to_string(), "l;ylfu".to_string()))
    );
    assert_eq!(r.marker(), 2);
    assert_eq!(
        r.give_back(),
        Some((2, "เรียน".to_string(), "giupo".to_string()))
    );
    assert_eq!(r.give_back(), None);
    assert!(!r.is_open(Instant::now()));
}

#[test]
fn review_closes_after_six_seconds() {
    let t0 = Instant::now();
    let mut r = FixReview::new_at(sample_pairs(), 10, 2, t0);
    assert_eq!(REVIEW_FOR, Duration::from_secs(6));
    assert!(r.is_open(t0));
    assert!(r.is_open(t0 + Duration::from_secs(5)));
    assert!(r.is_open(t0 + Duration::from_millis(5999)));
    assert!(!r.is_open(t0 + Duration::from_secs(6)));
    assert!(!r.is_open(t0 + Duration::from_secs(7)));
    // Moving the marker restarts the 6-second window.
    let t1 = t0 + Duration::from_secs(5);
    r.move_marker_at(-1, t1);
    assert!(r.is_open(t0 + Duration::from_secs(10)));
    assert!(!r.is_open(t0 + Duration::from_secs(11)));
    // An empty review is never open.
    let empty = FixReview::new_at(Vec::new(), 10, 2, t0);
    assert!(!empty.is_open(t0));
}

#[test]
fn list_lines_cuts_at_eight() {
    assert_eq!(MAX_LIST_LINES, 8);
    let make = |n: usize| -> Vec<(String, String)> {
        (0..n)
            .map(|i| (format!("typed{i}"), format!("fixed{i}")))
            .collect()
    };
    let r8 = FixReview::new(make(8), 1, 1);
    let (lines8, marked8) = r8.list_window();
    assert_eq!(lines8.len(), 8);
    assert_eq!(lines8[0], "typed0 → fixed0");
    assert_eq!(lines8[7], "typed7 → fixed7");
    assert_eq!(marked8, Some(7));

    // With >8 words, the window slides so the marked overflow word is shown
    // directly instead of clamping the marker onto "+N".
    let mut r11 = FixReview::new(make(11), 1, 1);
    // Initial marker is the last word (index 10).
    let (lines11, marked11) = r11.list_window();
    assert_eq!(lines11.len(), 9);
    assert_eq!(lines11[0], "typed3 → fixed3");
    assert_eq!(lines11[7], "typed10 → fixed10");
    assert_eq!(lines11[8], "+3");
    assert_eq!(marked11, Some(7));

    // Stepping Left to index 9 slides the window to include index 9.
    r11.move_marker(-1);
    let (lines9, marked9) = r11.list_window();
    assert_eq!(lines9[0], "typed2 → fixed2");
    assert_eq!(lines9[7], "typed9 → fixed9");
    assert_eq!(lines9[8], "+3");
    assert_eq!(marked9, Some(7));

    // Wrapping Right past the end to index 0 slides the window back to 0..8.
    r11.move_marker(2);
    let (lines0, marked0) = r11.list_window();
    assert_eq!(lines0.len(), 9);
    assert_eq!(lines0[0], "typed0 → fixed0");
    assert_eq!(lines0[7], "typed7 → fixed7");
    assert_eq!(lines0[8], "+3");
    assert_eq!(marked0, Some(0));
}

#[test]
fn thai_cluster_spans_match_uia_units() {
    let sentence = "สวัสดี ครับ เรียน";
    assert_eq!(sentence.chars().count(), 17);
    assert_eq!(cluster_count(sentence), 13);
    assert_eq!(cluster_count("ที่หนึ่ง"), 4);
    assert_eq!(cluster_count("hello world"), 11);

    // Caret at end of "สวัสดี ครับ เรียน": each word's (clusters_back, word_clusters).
    assert_eq!(cluster_span_before_caret(sentence, 0, 6), Some((13, 4)));
    assert_eq!(cluster_span_before_caret(sentence, 7, 4), Some((8, 3)));
    assert_eq!(cluster_span_before_caret(sentence, 12, 5), Some((4, 4)));

    // Caret after second word: first two words resolve, third is past the caret.
    let partial = "สวัสดี ครับ";
    assert_eq!(cluster_span_before_caret(partial, 0, 6), Some((8, 4)));
    assert_eq!(cluster_span_before_caret(partial, 7, 4), Some((3, 3)));
    assert_eq!(cluster_span_before_caret(partial, 12, 5), None);

    // ASCII and edge cases.
    assert_eq!(cluster_span_before_caret("hello world", 0, 5), Some((11, 5)));
    assert_eq!(cluster_span_before_caret("hello world", 6, 5), Some((5, 5)));
    assert_eq!(cluster_span_before_caret(sentence, 0, 0), None);
}

#[test]
fn verified_match_at_requires_word_boundaries() {
    let text = "สวัสดี ครับ เรียน";
    assert_eq!(verified_match_at(text, 0, "สวัสดี"), Some(0));
    assert_eq!(verified_match_at(text, 7, "ครับ"), Some(0));
    assert_eq!(verified_match_at(text, 12, "เรียน"), Some(0));

    // Whitespace, punctuation, and end-of-text boundaries are valid.
    assert_eq!(verified_match_at("สวัสดี, ครับ!", 0, "สวัสดี"), Some(0));
    assert_eq!(verified_match_at("สวัสดี, ครับ!", 8, "ครับ"), Some(0));
    assert_eq!(verified_match_at("(สวัสดี)\n", 1, "สวัสดี"), Some(0));

    // A word that became a prefix/substring of a longer word must be rejected.
    assert_eq!(verified_match_at("สวัสดีครับ", 0, "สวัสดี"), None);
    assert_eq!(verified_match_at("hello1", 0, "hello"), None);
    assert_eq!(verified_match_at("aสวัสดี", 1, "สวัสดี"), None);
    assert_eq!(verified_match_at("สวัสดี\u{0E31}", 0, "สวัสดี"), None);

    // Repeated words return the exact 0-based FindText occurrence index,
    // counting earlier substring hits the same way UIA FindText does.
    assert_eq!(verified_match_at("ครับ ครับ ครับ", 5, "ครับ"), Some(1));
    assert_eq!(verified_match_at("ครับ ครับ ครับ", 10, "ครับ"), Some(2));
    assert_eq!(verified_match_at("สวัสดีครับ สวัสดี", 11, "สวัสดี"), Some(1));

    // Empty word or mismatched offset.
    assert_eq!(verified_match_at(text, 0, ""), None);
    assert_eq!(verified_match_at(text, 1, "สวัสดี"), None);
    assert_eq!(verified_match_at(text, 99, "สวัสดี"), None);
}

#[test]
fn review_key_step_handles_navigation_give_back_esc_and_close() {
    const VK_BACK: u16 = 0x08;
    const VK_SHIFT: u16 = 0x10;
    const VK_CONTROL: u16 = 0x11;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_LEFT: u16 = 0x25;
    const VK_RIGHT: u16 = 0x27;
    const VK_X: u16 = 0x58;

    let t0 = Instant::now();
    let mut r = FixReview::new_at(sample_pairs(), 10, 2, t0);

    // Pure modifiers keep the review open without swallowing.
    let m = review_key_step(&mut r, VK_SHIFT, true, false, false, false, false, 10, 2, t0);
    assert_eq!(m.action, ReviewKeyAction::Pass);
    assert!(!m.close);
    let m2 = review_key_step(
        &mut r, VK_CONTROL, false, true, false, false, false, 10, 2, t0,
    );
    assert_eq!(m2.action, ReviewKeyAction::Pass);
    assert!(!m2.close);

    // Plain Left / Right move the marker, refresh UI, and restart the 6 s clock.
    let t1 = t0 + Duration::from_secs(4);
    let left = review_key_step(&mut r, VK_LEFT, false, false, false, false, false, 10, 2, t1);
    assert_eq!(left.action, ReviewKeyAction::Swallow);
    assert!(!left.close);
    assert!(left.sync_ui);
    assert_eq!(r.marker(), 1);
    assert_eq!(r.started(), t1);

    let right = review_key_step(&mut r, VK_RIGHT, false, false, false, false, false, 10, 2, t1);
    assert_eq!(right.action, ReviewKeyAction::Swallow);
    assert!(!right.close);
    assert_eq!(r.marker(), 2);

    // Shift+Backspace triggers GiveBack on fresh press, Swallow on repeat.
    let gb = review_key_step(&mut r, VK_BACK, true, false, false, false, false, 10, 2, t1);
    assert_eq!(gb.action, ReviewKeyAction::GiveBack);
    assert!(!gb.close);
    let gb_rep = review_key_step(&mut r, VK_BACK, true, false, false, false, true, 10, 2, t1);
    assert_eq!(gb_rep.action, ReviewKeyAction::Swallow);
    assert!(!gb_rep.close);

    // Modified Left (e.g. Shift+Left to select) closes the review and passes.
    let sel_left = review_key_step(&mut r, VK_LEFT, true, false, false, false, false, 10, 2, t1);
    assert_eq!(sel_left.action, ReviewKeyAction::Pass);
    assert!(sel_left.close);
    assert!(sel_left.sync_ui);

    // Plain Backspace closes the review and passes.
    let bs = review_key_step(&mut r, VK_BACK, false, false, false, false, false, 10, 2, t1);
    assert_eq!(bs.action, ReviewKeyAction::Pass);
    assert!(bs.close);

    // Printable key closes the review and passes to the app.
    let x = review_key_step(&mut r, VK_X, false, false, false, false, false, 10, 2, t1);
    assert_eq!(x.action, ReviewKeyAction::Pass);
    assert!(x.close);
    assert!(x.sync_ui);

    // Esc closes the review and is swallowed; Ctrl+Esc closes and passes.
    let esc = review_key_step(&mut r, VK_ESCAPE, false, false, false, false, false, 10, 2, t1);
    assert_eq!(esc.action, ReviewKeyAction::Swallow);
    assert!(esc.close);
    assert!(esc.sync_ui);
    let ctrl_esc = review_key_step(&mut r, VK_ESCAPE, false, true, false, false, false, 10, 2, t1);
    assert_eq!(ctrl_esc.action, ReviewKeyAction::Pass);
    assert!(ctrl_esc.close);

    // Expired review or wrong window/generation closes and lets Left pass.
    let expired = review_key_step(
        &mut r,
        VK_LEFT,
        false,
        false,
        false,
        false,
        false,
        10,
        2,
        t1 + REVIEW_FOR,
    );
    assert_eq!(expired.action, ReviewKeyAction::Pass);
    assert!(expired.close);

    let wrong_hwnd = review_key_step(&mut r, VK_LEFT, false, false, false, false, false, 99, 2, t1);
    assert_eq!(wrong_hwnd.action, ReviewKeyAction::Pass);
    assert!(wrong_hwnd.close);

    let wrong_gen = review_key_step(&mut r, VK_LEFT, false, false, false, false, false, 10, 3, t1);
    assert_eq!(wrong_gen.action, ReviewKeyAction::Pass);
    assert!(wrong_gen.close);
}
