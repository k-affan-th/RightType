use righttype::ghost::TAIL;
use righttype::offers::{retype_plan, Offer, OfferQueue, HELD_FOR, MAX_HELD};
use std::time::{Duration, Instant};

fn offer(word: &str) -> Offer {
    Offer::new(word, format!("fixed-{word}"), 1, 1)
}

#[test]
fn queue_keeps_the_three_newest() {
    let mut q = OfferQueue::new();
    for w in ["a", "b", "c", "d"] {
        q.push(offer(w));
    }
    assert_eq!(MAX_HELD, 3);
    assert_eq!(q.len(), 3);
    assert_eq!(q.newest().unwrap().original, "d");
    assert_eq!(q.take_newest().unwrap().original, "d");
    assert_eq!(q.take_newest().unwrap().original, "c");
    assert_eq!(q.take_newest().unwrap().original, "b");
    assert!(q.take_newest().is_none(), "the oldest was dropped");
}

#[test]
fn expired_offers_are_dropped() {
    let mut q = OfferQueue::new();
    let mut old = offer("old");
    old.at = Instant::now() - HELD_FOR - Duration::from_secs(1);
    let mut nearly = offer("nearly");
    nearly.at = Instant::now() - HELD_FOR + Duration::from_secs(30);
    q.push(old);
    q.push(nearly);
    q.push(offer("new"));
    q.expire(Instant::now());
    assert_eq!(q.len(), 2);
    assert!(q.take_newest().is_some_and(|o| o.original == "new"));
    assert!(q.take_newest().is_some_and(|o| o.original == "nearly"));
    assert!(q.is_empty());
}

#[test]
fn retype_plan_after_1_10_and_60_more_characters() {
    let o = offer("l;ylfu");
    let (bs, text) = retype_plan(&o, " ").unwrap();
    assert_eq!((bs, text.as_str()), (7, "fixed-l;ylfu "));
    let ten = format!(" {}", "x".repeat(10));
    let (bs, text) = retype_plan(&o, &ten).unwrap();
    assert_eq!(bs, 6 + 11);
    assert_eq!(text, format!("fixed-l;ylfu{ten}"));
    let sixty = format!(" {}", "x".repeat(60));
    assert!(retype_plan(&o, &sixty).is_none(), "past the {TAIL} kept");
    // The edge: word and tail together exactly fill what is kept.
    let edge = "y".repeat(TAIL - 6);
    assert!(retype_plan(&o, &edge).is_some());
    assert!(retype_plan(&o, &format!("{edge}y")).is_none());
}

#[test]
fn retype_plan_leaves_the_text_typed_after_untouched() {
    let o = offer("abc");
    let after = " ก็ได้ 12,3 \u{1F600}x";
    let (bs, text) = retype_plan(&o, after).unwrap();
    assert_eq!(bs, 3 + after.chars().count());
    assert!(text.starts_with("fixed-abc"));
    assert!(text.ends_with(after));
    assert_eq!(text.chars().count(), "fixed-abc".chars().count() + after.chars().count());
}

#[test]
fn typing_and_backspace_follow_the_text_after_each_word() {
    let mut q = OfferQueue::new();
    q.push(offer("a"));
    q.typed();
    q.typed();
    assert_eq!(q.newest().unwrap().after, 3);
    q.push(offer("b"));
    q.typed();
    assert_eq!(q.newest().unwrap().after, 2);
    q.backspaced();
    q.backspaced();
    // "b" is at its word's end: one more Backspace edits it and ends it.
    assert_eq!(q.newest().unwrap().after, 0);
    q.backspaced();
    assert_eq!(q.len(), 1);
    assert_eq!(q.newest().unwrap().original, "a");
}

#[test]
fn tab_takes_an_offer_only_while_nothing_was_typed_and_never_a_hotkey_only_one() {
    let window = Duration::from_secs(4);
    let mut tab = offer("a").for_earlier_word(5);
    assert!(tab.tab_takes(window));
    // Typed after it: Tab is Tab again.
    tab.after += 1;
    assert!(!tab.tab_takes(window));
    // Past the window.
    let mut old = offer("b");
    old.at = Instant::now() - Duration::from_secs(5);
    assert!(!old.tab_takes(window));
    // A hotkey-only offer: Tab passes through untouched, whatever the timing.
    let hot = offer("c").hotkey_only();
    assert!(!hot.tab_takes(window));
}

#[test]
fn the_accept_hotkey_takes_a_hotkey_only_offer() {
    let mut q = OfferQueue::new();
    q.push(offer("-").hotkey_only());
    assert!(!q.newest().unwrap().tab_takes(Duration::from_secs(4)));
    // The Accept hotkey takes the newest, Tab allowed or not.
    let taken = q.take_newest().unwrap();
    assert_eq!(taken.original, "-");
    assert!(q.is_empty());
}
