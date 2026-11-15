//! One look for everything that pops up: the clearance rules, the feedback
//! levels and the priority of capsules (pure; no screen).

use righttype::offer_pill::{
    capsule_layout, clearance_ok, overlay_priority, place_pill, place_pill_in, quiet_check, scaled, CapsuleSize,
    FeedbackLevel, OverlayKind, PillKind, Quiet, Rect,
};
use righttype::offers::OfferKind;

fn work() -> Rect {
    Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

/// A text cursor: 2 px wide, `h` tall, at (x, y).
fn caret(x: i32, y: i32, h: i32) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + 2,
        bottom: y + h,
    }
}

const DPIS: [u32; 5] = [96, 120, 144, 192, 240];

#[test]
fn clearance_keeps_eight_pixels_above_the_line() {
    let c = caret(500, 400, 20);
    let pill = place_pill(420, c, (120, 30), work(), 96);
    assert!(pill.bottom <= c.top - 8, "at least 8 px above: {pill:?}");
    assert!(clearance_ok(pill, c, 96));
    assert_eq!(pill.left, 420, "the left edge is at the word");
    // A capsule that sits closer than that fails the check.
    let close = Rect {
        top: c.top - 7 - 30,
        bottom: c.top - 7,
        ..pill
    };
    assert!(!clearance_ok(close, c, 96), "7 px is too near");
}

#[test]
fn pill_never_overlaps_the_caret_grown_by_four() {
    // Whatever the anchor: word start left of, at, or right of the cursor,
    // on every line of the screen, at every scale.
    for dpi in DPIS {
        let grow = scaled(4, dpi);
        for y in [0, 5, 30, 200, 600, 1000, 1030] {
            for word_left in [-40, 0, 300, 500, 505, 900, 1900] {
                let c = caret(500, y, scaled(20, dpi));
                let pill = place_pill(word_left, c, (scaled(120, dpi), scaled(30, dpi)), work(), dpi);
                let g = Rect {
                    left: c.left - grow,
                    top: c.top - grow,
                    right: c.right + grow,
                    bottom: c.bottom + grow,
                };
                let overlap = pill.left < g.right
                    && g.left < pill.right
                    && pill.top < g.bottom
                    && g.top < pill.bottom;
                assert!(!overlap, "dpi {dpi} y {y} word {word_left}: {pill:?} on {g:?}");
                assert!(pill.left >= 0 && pill.right <= 1920 && pill.top >= 0 && pill.bottom <= 1040);
            }
        }
    }
}

#[test]
fn pill_moves_below_with_the_same_gap_when_no_room_above() {
    let above = place_pill(400, caret(500, 400, 20), (120, 30), work(), 96);
    let c = caret(500, 12, 20);
    let below = place_pill(400, c, (120, 30), work(), 96);
    assert!(below.top >= c.bottom + 8, "below the line: {below:?}");
    assert!(clearance_ok(below, c, 96));
    let gap_above = 400 - above.bottom;
    let gap_below = below.top - c.bottom;
    assert_eq!(gap_above, gap_below, "the same gap on either side");
}

#[test]
fn a_line_at_the_top_of_the_field_gets_the_capsule_below_not_over_the_toolbar() {
    // Chrome: the page starts at y=97; the line's top is at y=131, so
    // "above" (131 - 8 - 30 = 93) would sit on the toolbar.
    let c = caret(194, 131, 28);
    let field = Rect {
        left: 8,
        top: 97,
        right: 900,
        bottom: 700,
    };
    let old = place_pill(100, c, (56, 30), work(), 96);
    assert!(old.top < field.top, "without the field it floats above it");
    let p = place_pill_in(100, c, (56, 30), work(), 96, Some(field));
    assert!(p.top >= field.top, "inside the field: {p:?}");
    assert!(clearance_ok(p, c, 96));
    // With room above inside the field it stays above, with the same gap.
    let low = caret(194, 300, 28);
    let q = place_pill_in(100, low, (56, 30), work(), 96, Some(field));
    assert!(low.top - q.bottom >= 8);
    assert_eq!(p.top - c.bottom, low.top - q.bottom, "the same gap below");
    // No field known: the old rule.
    assert_eq!(place_pill_in(100, low, (56, 30), work(), 96, None), q);
}

#[test]
fn gap_scales_with_dpi() {
    let mut last = 0;
    for dpi in DPIS {
        let c = caret(500, 500, scaled(20, dpi));
        let pill = place_pill(400, c, (scaled(120, dpi), scaled(30, dpi)), work(), dpi);
        let gap = c.top - pill.bottom;
        assert!(gap >= scaled(8, dpi), "dpi {dpi}: gap {gap}");
        assert!(gap > last, "a bigger scale keeps a bigger gap");
        assert!(clearance_ok(pill, c, dpi));
        last = gap;
    }
    assert_eq!(scaled(8, 96), 8);
    assert_eq!(scaled(8, 192), 16);
}

#[test]
fn key_cap_keeps_its_padding() {
    for dpi in DPIS {
        let cap_w = scaled(36, dpi);
        let text_w = scaled(80, dpi);
        let cap = capsule_layout(text_w, Some(cap_w), CapsuleSize::Normal, dpi);
        let (g, t) = (cap.geometry, cap.text);
        assert!(g.pill.right - g.cap.right >= scaled(6, dpi), "right edge, dpi {dpi}");
        assert!(g.cap.top - g.pill.top >= scaled(6, dpi), "top edge, dpi {dpi}");
        assert!(g.pill.bottom - g.cap.bottom >= scaled(6, dpi), "bottom edge, dpi {dpi}");
        assert!(g.cap.left - t.right >= scaled(4, dpi), "text to cap, dpi {dpi}");
        assert_eq!(g.cap.right - g.cap.left, cap_w);
        // The text is inside the capsule, and the bitmap holds the capsule.
        assert!(t.left >= g.pill.left && t.right <= g.cap.left);
        assert!(g.pill.left >= 0 && g.pill.right <= g.w && g.pill.bottom <= g.h);
    }
    // The small capsule (language tag) has no key cap and is shorter.
    let small = capsule_layout(40, None, CapsuleSize::Small, 96);
    let normal = capsule_layout(40, None, CapsuleSize::Normal, 96);
    assert_eq!(small.geometry.cap.right, small.geometry.cap.left);
    assert!(small.geometry.pill.bottom - small.geometry.pill.top
        < normal.geometry.pill.bottom - normal.geometry.pill.top);
}

#[test]
fn level_minimal_shows_only_effect_and_offer() {
    let l = FeedbackLevel::Minimal;
    assert!(l.shows(OverlayKind::Effect));
    assert!(l.shows(OverlayKind::Offer));
    assert!(!l.shows(OverlayKind::LanguageTag));
    assert!(!l.shows(OverlayKind::Preview));
}

#[test]
fn level_normal_adds_the_language_tag() {
    let l = FeedbackLevel::Normal;
    assert!(l.shows(OverlayKind::Effect) && l.shows(OverlayKind::Offer));
    assert!(l.shows(OverlayKind::LanguageTag));
    assert!(!l.shows(OverlayKind::Preview));
    assert_eq!(FeedbackLevel::default(), FeedbackLevel::Normal);
    assert_eq!(FeedbackLevel::parse(""), FeedbackLevel::Normal);
}

#[test]
fn level_detailed_adds_the_preview() {
    let l = FeedbackLevel::Detailed;
    for kind in [
        OverlayKind::Effect,
        OverlayKind::Offer,
        OverlayKind::LanguageTag,
        OverlayKind::Preview,
    ] {
        assert!(l.shows(kind), "{kind:?}");
    }
    for level in FeedbackLevel::ALL {
        assert_eq!(FeedbackLevel::parse(level.name()), level);
    }
    assert_eq!(FeedbackLevel::Detailed.next(), FeedbackLevel::Minimal);
}

#[test]
fn old_hint_setting_maps_to_normal_and_minimal() {
    assert_eq!(FeedbackLevel::from_hints(true), FeedbackLevel::Normal);
    assert_eq!(FeedbackLevel::from_hints(false), FeedbackLevel::Minimal);
    // A file with only the old key.
    assert_eq!(FeedbackLevel::resolve("", true), FeedbackLevel::Normal);
    assert_eq!(FeedbackLevel::resolve("", false), FeedbackLevel::Minimal);
    // A file that names a level wins over the old key.
    assert_eq!(FeedbackLevel::resolve("detailed", false), FeedbackLevel::Detailed);
    assert_eq!(FeedbackLevel::resolve("Minimal", true), FeedbackLevel::Minimal);
}

#[test]
fn a_tag_is_not_shown_when_the_next_key_comes_within_150_ms() {
    // Asked for after the key at t = 1000.
    assert_eq!(quiet_check(1000, 1000, 1000), Quiet::Wait(150));
    assert_eq!(quiet_check(1000, 1000, 1100), Quiet::Wait(50));
    assert_eq!(quiet_check(1000, 1000, 1150), Quiet::Show);
    // The next key at 1100 comes within 150 ms: dropped, whenever asked.
    assert_eq!(quiet_check(1000, 1100, 1100), Quiet::Drop);
    assert_eq!(quiet_check(1000, 1100, 1400), Quiet::Drop);
    // A key long before the request does not matter.
    assert_eq!(quiet_check(1000, 1000, 5000), Quiet::Show);
}

#[test]
fn capsules_replace_one_another_in_the_order_of_the_spec() {
    use OfferKind::*;
    let p = |kinds: &[PillKind]| overlay_priority(kinds);
    assert_eq!(p(&[]), None);
    assert_eq!(p(&[PillKind::Preview, PillKind::LanguageTag]), Some(1));
    assert_eq!(p(&[PillKind::LanguageTag, PillKind::Preview]), Some(0));
    // An offer is never replaced by a tag or a preview.
    assert_eq!(
        p(&[PillKind::LanguageTag, PillKind::Offer(LongWord), PillKind::Preview]),
        Some(1)
    );
    // Among offers: snippet, symbol, wrong layout, remembered line, long word.
    assert_eq!(
        p(&[
            PillKind::Offer(LongWord),
            PillKind::Offer(RememberedLine),
            PillKind::Offer(WrongLayout),
            PillKind::Offer(Symbol),
            PillKind::Offer(Snippet),
        ]),
        Some(4)
    );
    assert_eq!(
        p(&[PillKind::Offer(WrongLayout), PillKind::Offer(RememberedLine)]),
        Some(0)
    );
}
