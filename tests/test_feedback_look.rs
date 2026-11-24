//! One look for everything that pops up: the clearance rules, the feedback
//! levels and the priority of capsules (pure; no screen).

use righttype::liquid_ink::{
    compose_still_frame, frame_time, InkStyle, LINGER_MS, MORPH_DURATION_MS, STILL_HOLD_MS,
};
use righttype::offer_pill::{
    capsule_layout, clearance_ok, cursor_approaches, cursor_approaches_from, enter_direction_sign,
    is_stale, keeps_pending, overlay_priority, place_pill, place_pill_in, quiet_check, scaled,
    waits_for_quiet, CapsuleSize, FeedbackLevel, OverlayKind, PillKind, Quiet, Rect,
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
fn clearance_keeps_six_pixels_under_or_above_the_line() {
    let c = caret(500, 400, 20);
    let pill = place_pill(420, c, (120, 30), work(), 96);
    assert!(pill.top >= c.bottom + 6, "at least 6 px below: {pill:?}");
    assert!(clearance_ok(pill, c, 96));
    assert_eq!(pill.left, 420, "the left edge is at the word");
    assert_eq!(enter_direction_sign(pill, c), -1, "below settles downward");
    // A capsule that sits closer than 6 px fails the check.
    let close = Rect {
        top: c.bottom + 5,
        bottom: c.bottom + 35,
        ..pill
    };
    assert!(!clearance_ok(close, c, 96), "5 px is too near");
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
fn pill_goes_beside_then_above_when_under_the_line_has_no_room() {
    // Near bottom of work area: no room under -> goes beside caret (+14 px).
    let c_bottom = caret(500, 1005, 20);
    let beside = place_pill(400, c_bottom, (120, 30), work(), 96);
    assert_eq!(beside.left, c_bottom.right + 14, "beside cursor on same line: {beside:?}");
    assert!(clearance_ok(beside, c_bottom, 96));
    assert_eq!(enter_direction_sign(beside, c_bottom), 0);

    // Near bottom AND near right edge: neither under nor beside-right fits -> goes above!
    let c_corner = caret(1850, 1005, 20);
    let above = place_pill(1750, c_corner, (120, 30), work(), 96);
    assert!(above.bottom <= c_corner.top - 6, "above when under & beside don't fit: {above:?}");
    assert!(clearance_ok(above, c_corner, 96));
    assert_eq!(enter_direction_sign(above, c_corner), 1, "above settles upward");
}

#[test]
fn cursor_approaches_within_eight_pixels_triggers_fast_exit() {
    let pill = Rect {
        left: 400,
        top: 430,
        right: 520,
        bottom: 460,
    };
    // Caret arrowed down near pill within 8 px margin -> triggers exit.
    assert!(cursor_approaches(pill, caret(420, 423, 20), 96));
    // Caret well away -> stays open.
    assert!(!cursor_approaches(pill, caret(420, 390, 20), 96));
}

#[test]
fn typing_along_anchor_line_at_resting_gap_does_not_dismiss_capsule() {
    let anchor = caret(400, 400, 24);
    let under_pill = place_pill(400, anchor, (90, 24), work(), 96);
    assert_eq!(under_pill.top, anchor.bottom + 6);

    // Typing horizontally along the same line stays at the 6 px resting gap -> keep open.
    assert!(!cursor_approaches_from(under_pill, anchor, caret(420, 400, 24), 96));
    // Moving onto the next line within 8 px -> exit quickly.
    assert!(cursor_approaches_from(under_pill, anchor, caret(420, 423, 24), 96));

    // Capsule placed beside the cursor exits when approached horizontally within 8 px.
    let corner_anchor = caret(500, 1005, 24);
    let beside = place_pill(460, corner_anchor, (90, 30), work(), 96);
    assert_eq!(enter_direction_sign(beside, corner_anchor), 0);
    assert!(cursor_approaches_from(
        beside,
        corner_anchor,
        caret(beside.left - 5, 1005, 24),
        96,
    ));
}

#[test]
fn place_pill_in_clamps_all_four_edges_on_negative_multimonitor_coords() {
    let left_mon = Rect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1040,
    };
    for c in [
        caret(-1935, -30, 20),
        caret(-10, -25, 20),
        caret(-50, 1025, 20),
        caret(-1915, 1020, 20),
    ] {
        let rc = place_pill_in(c.left - 80, c, (120, 30), left_mon, 96, None);
        assert!(
            rc.left >= left_mon.left
                && rc.right <= left_mon.right
                && rc.top >= left_mon.top
                && rc.bottom <= left_mon.bottom,
            "off-work-area caret {c:?} produced outside rect {rc:?}"
        );
    }
}

#[test]
fn a_line_at_the_top_of_the_field_gets_the_capsule_under_not_over_the_toolbar() {
    let c = caret(194, 131, 28);
    let field = Rect {
        left: 8,
        top: 97,
        right: 900,
        bottom: 700,
    };
    let p = place_pill_in(100, c, (56, 30), work(), 96, Some(field));
    assert!(p.top >= c.bottom + 6 && p.top >= field.top, "under line inside field: {p:?}");
    assert!(clearance_ok(p, c, 96));
    // When under and beside-right are blocked, above respects field.top rather than toolbar.
    let squeezed = caret(860, 131, 28);
    let tight_work = Rect {
        left: 0,
        top: 0,
        right: 900,
        bottom: 165,
    };
    let q = place_pill_in(800, squeezed, (56, 30), tight_work, 96, Some(field));
    assert!(q.top >= field.top || q.right <= squeezed.left - 14);
}

#[test]
fn gap_scales_with_dpi() {
    let mut last = 0;
    for dpi in DPIS {
        let c = caret(500, 400, scaled(20, dpi));
        let pill = place_pill(400, c, (scaled(120, dpi), scaled(30, dpi)), work(), dpi);
        let gap = pill.top - c.bottom;
        assert!(gap >= scaled(6, dpi), "dpi {dpi}: gap {gap}");
        assert!(gap > last, "a bigger scale keeps a bigger gap");
        assert!(clearance_ok(pill, c, dpi));
        last = gap;
    }
    assert_eq!(scaled(6, 96), 6);
    assert_eq!(scaled(6, 192), 12);
}

#[test]
fn key_cap_keeps_concentric_padding_and_radii() {
    for dpi in DPIS {
        let cap_w = scaled(36, dpi);
        let text_w = scaled(80, dpi);
        let cap = capsule_layout(text_w, Some(cap_w), CapsuleSize::Normal, dpi);
        let (g, t) = (cap.geometry, cap.text);
        assert!(g.pill.right - g.cap.right >= scaled(5, dpi), "right edge, dpi {dpi}");
        assert!(g.cap.top - g.pill.top >= scaled(5, dpi), "top edge, dpi {dpi}");
        assert!(g.pill.bottom - g.cap.bottom >= scaled(5, dpi), "bottom edge, dpi {dpi}");
        assert!(g.cap.left - t.right >= scaled(4, dpi), "text to cap, dpi {dpi}");
        assert_eq!(g.cap.right - g.cap.left, cap_w);
        assert_eq!(g.pill_radius, scaled(10, dpi));
        assert_eq!(
            g.cap_radius,
            (g.pill_radius - (g.cap.top - g.pill.top)).max(scaled(2, dpi)),
            "concentric inner radius, dpi {dpi}"
        );
        // The text is inside the capsule, and the bitmap holds the capsule.
        assert!(t.left >= g.pill.left && t.right <= g.cap.left);
        assert!(g.pill.left >= 0 && g.pill.right <= g.w && g.pill.bottom <= g.h);
    }
    // The small capsule (language tag) uses 7 px radius, has no key cap, and is shorter.
    let small = capsule_layout(40, None, CapsuleSize::Small, 96);
    let normal = capsule_layout(40, None, CapsuleSize::Normal, 96);
    assert_eq!(small.geometry.cap.right, small.geometry.cap.left);
    assert_eq!(small.geometry.pill_radius, 7);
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

#[test]
fn notices_show_at_every_level() {
    for level in FeedbackLevel::ALL {
        assert!(level.shows(OverlayKind::Notice), "{level:?}");
        assert!(level.shows(OverlayKind::Effect), "{level:?}");
    }
    // The tag still follows the level; a notice is not a tag.
    assert!(!FeedbackLevel::Minimal.shows(OverlayKind::LanguageTag));
}

#[test]
fn only_preview_waits_for_quiet_so_language_tag_and_notices_never_drop() {
    // Only the optional live preview waits for a 150 ms pause. Language tags,
    // notices, offers, and the correction effect are never dropped while typing.
    assert!(!waits_for_quiet(OverlayKind::LanguageTag));
    assert!(waits_for_quiet(OverlayKind::Preview));
    assert!(!waits_for_quiet(OverlayKind::Notice));
    assert!(!waits_for_quiet(OverlayKind::Offer));
    assert!(!waits_for_quiet(OverlayKind::Effect));
    // A key 40 ms later would drop a preview...
    assert_eq!(quiet_check(1000, 1040, 1045), Quiet::Drop);
}

#[test]
fn a_notice_outranks_a_tag_and_a_preview_but_not_an_offer() {
    use OfferKind::*;
    let p = |kinds: &[PillKind]| overlay_priority(kinds);
    assert_eq!(p(&[PillKind::LanguageTag, PillKind::Notice]), Some(1));
    assert_eq!(p(&[PillKind::Preview, PillKind::Notice]), Some(1));
    assert_eq!(p(&[PillKind::Notice, PillKind::Preview, PillKind::LanguageTag]), Some(0));
    assert_eq!(p(&[PillKind::Notice, PillKind::Offer(LongWord)]), Some(1));
    assert_eq!(
        p(&[PillKind::Preview, PillKind::LanguageTag, PillKind::Notice, PillKind::Offer(Symbol)]),
        Some(3)
    );
}

#[test]
fn a_waiting_request_that_outranks_the_new_one_is_kept() {
    use OverlayKind::*;
    // A preview asked after a tag does not replace the waiting tag.
    assert!(keeps_pending(LanguageTag, Preview));
    assert!(!keeps_pending(Preview, LanguageTag));
    assert!(!keeps_pending(LanguageTag, LanguageTag), "the newest of equals wins");
    assert!(keeps_pending(Notice, LanguageTag));
    assert!(!keeps_pending(LanguageTag, Notice));
}

#[test]
fn a_request_older_than_the_current_generation_is_dropped() {
    assert!(!is_stale(5, 5));
    assert!(is_stale(5, 6));
    assert!(!is_stale(6, 5));
}

#[test]
fn preview_posted_then_dismissed_then_pumped_is_dropped() {
    // The overlay's generations, as the UI thread sees them.
    let mut preview_gen = 7u64;
    let key_gen = 40u64;
    // 1. a preview is asked for and posted to the UI thread.
    let (asked_preview, asked_key) = (preview_gen, key_gen);
    // 2. the word ends: dismiss_preview bumps the preview generation.
    preview_gen += 1;
    // 3. the UI thread pumps the post.
    let stale = is_stale(asked_preview, preview_gen) || is_stale(asked_key, key_gen);
    assert!(stale, "the late preview must not be drawn");
    // And a key before the pump drops a tag the same way.
    assert!(is_stale(asked_key, key_gen + 1));
    // With nothing in between it is shown.
    assert!(!is_stale(preview_gen, preview_gen) && !is_stale(key_gen, key_gen));
}

#[test]
fn with_animation_off_every_style_draws_one_still_frame_and_nothing_before_it() {
    assert_eq!(InkStyle::ALL.len(), 7);
    for style in InkStyle::ALL {
        let first = frame_time(style, 0, true);
        assert_eq!(first, Some(style.still_ms()), "{style:?}: the first frame is the still one");
        // No intermediate frames: every moment of its life draws the same one.
        for ms in (0..style.still_hold_ms()).step_by(7) {
            assert_eq!(frame_time(style, ms, true), first, "{style:?} at {ms} ms");
        }
        // And it is gone after the hold, with no fade frames.
        assert_eq!(frame_time(style, style.still_hold_ms(), true), None, "{style:?}");
        assert_eq!(frame_time(style, style.still_hold_ms() + 500, true), None);
        if style != InkStyle::Chip {
            assert_eq!(style.still_hold_ms(), STILL_HOLD_MS);
        }
    }
    // The chip's one frame is the fully morphed chip, held for its linger time.
    assert_eq!(frame_time(InkStyle::Chip, 0, true), Some(MORPH_DURATION_MS));
    assert_eq!(InkStyle::Chip.still_hold_ms(), LINGER_MS);

    let still_bmp = compose_still_frame(120, 28, (0x2F, 0x45, 0xB5)).unwrap();
    let mid_alpha = still_bmp.pixels[(14 * 120 + 60) as usize] >> 24;
    assert!((72..=82).contains(&mid_alpha), "still frame marker at ~0.30 alpha: {mid_alpha}");
}

#[test]
fn with_animation_on_the_frames_follow_the_clock() {
    for style in InkStyle::ALL {
        assert_eq!(frame_time(style, 0, false), Some(0), "{style:?} starts at its beginning");
        assert_eq!(frame_time(style, 100, false), Some(100));
        assert_eq!(frame_time(style, style.duration_ms(), false), None, "{style:?}");
    }
}
