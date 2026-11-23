use righttype::offer_pill::{
    capsule_layout, offer_origin, offer_origin_on_line, palette, palette_for, Area, CapsuleSize,
    Contrast, Geometry, OfferStyle,
};

fn work() -> Area {
    Area {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

#[test]
fn offer_origin_keeps_the_left_edge_at_the_word_and_prefers_under_the_line() {
    let (x, y) = offer_origin(400, 300, (120, 30), work());
    assert_eq!(x, 400, "the pill starts where the word starts");
    assert!(y >= 330, "it sits under the line by default: {y}");
}

#[test]
fn offer_origin_flips_above_when_there_is_no_room_below() {
    let (x, y) = offer_origin(400, 1005, (120, 30), work());
    assert_eq!(x, 400);
    assert!(
        y + 30 <= 1005,
        "above the line when the bottom of the screen is too near: {y}"
    );
    let (_, y) = offer_origin_on_line(400, 990, 1015, (120, 30), work());
    assert!(y + 30 <= 990, "above the line's top: {y}");
}

#[test]
fn offer_origin_stays_inside_the_work_area() {
    let (x, _) = offer_origin(1900, 300, (120, 30), work());
    assert_eq!(x, 1800, "pushed in from the right edge");
    let (x, _) = offer_origin(-50, 300, (120, 30), work());
    assert_eq!(x, 0, "pushed in from the left edge");
    let tight = Area {
        left: 0,
        top: 100,
        right: 1920,
        bottom: 130,
    };
    let (_, y) = offer_origin_on_line(400, 105, 125, (120, 30), tight);
    assert_eq!(y, 100, "no room under or above: clamped into the work area");
}

#[test]
fn offer_style_parses_and_defaults_to_glow() {
    assert_eq!(OfferStyle::parse(""), OfferStyle::Glow);
    assert_eq!(OfferStyle::parse("nonsense"), OfferStyle::Glow);
    assert_eq!(OfferStyle::parse("glass"), OfferStyle::Glass);
    assert_eq!(OfferStyle::parse("glow"), OfferStyle::Glow);
    for s in OfferStyle::ALL {
        assert_eq!(OfferStyle::parse(s.name()), s);
    }
}

fn geometry() -> Geometry {
    capsule_layout(76, Some(36), CapsuleSize::Normal, 96).geometry
}

fn at(px: &[u8], g: Geometry, x: i32, y: i32) -> [u8; 4] {
    let i = ((y * g.w + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

#[test]
fn solid_is_neutral_charcoal_at_094_with_soft_shadow_and_concentric_corners() {
    let g = geometry();
    assert_eq!(g.pill_radius, 10);
    assert_eq!(g.cap_radius, 5);
    assert_eq!(g.cap.top - g.pill.top, 5);

    let p = palette(OfferStyle::Glow, true, (0xC9, 0xD1, 0xFF), None);
    let px = compose_or_sample(g, p);
    let cx = (g.pill.left + g.cap.left) / 2;
    let cy = (g.pill.top + g.pill.bottom) / 2;
    let mid = at(&px, g, cx, cy);
    // Neutral #5C5B63 at 0.94 alpha -> alpha ~ 240.
    assert!((235..=245).contains(&mid[3]), "Solid alpha ~0.94: {mid:?}");
    assert!(
        (mid[2] as i32 - mid[0] as i32).abs() <= 12,
        "neutral charcoal: {mid:?}"
    );
    assert_eq!(at(&px, g, 0, 0)[3], 0, "outside the shadow is clear");
    assert!(at(&px, g, g.pill.left, g.pill.top)[3] < 128, "concentric rounded corner");
    let below = at(&px, g, (g.pill.left + g.pill.right) / 2, g.pill.bottom + 2);
    assert!(below[3] > 0, "soft shadow under Solid capsule: {below:?}");

    // Actionable border carries the offer edge tint on the outer edge.
    let top_edge = at(&px, g, cx, g.pill.top);
    assert!(top_edge[0] > top_edge[2], "offer edge leans Indigo blue-white: {top_edge:?}");

    // Non-actionable capsule (preview/tag) uses neutral white hairline.
    let preview_pal = palette_for(OfferStyle::Glow, false, (0xC9, 0xD1, 0xFF), None);
    assert_eq!(preview_pal.edge.0, (0xFF, 0xFF, 0xFF));
    assert_eq!(preview_pal.edge_width, 1.0);
}

#[test]
fn sheer_is_neutral_translucent_with_brighter_edge_and_no_shadow() {
    let g = geometry();
    let p = palette(OfferStyle::Glass, false, (0xC9, 0xD1, 0xFF), None);
    assert_eq!(p.shadow, 0.0);
    let px = compose_or_sample(g, p);
    let cx = (g.pill.left + g.cap.left) / 2;
    let cy = (g.pill.top + g.pill.bottom) / 2;
    let mid = at(&px, g, cx, cy);
    // Neutral #5C5B63 at 0.86 alpha -> alpha ~ 219.
    assert!((212..=226).contains(&mid[3]), "Sheer alpha ~0.86: {mid:?}");
    let below = at(&px, g, (g.pill.left + g.pill.right) / 2, g.pill.bottom + 2);
    assert_eq!(below[3], 0, "no shadow under Sheer capsule: {below:?}");

    let non_actionable = palette_for(OfferStyle::Glass, false, (0xC9, 0xD1, 0xFF), None);
    assert_eq!(non_actionable.edge.1, 0.55);
}

#[test]
fn text_and_the_key_cap_draw_in_crisp_white() {
    let g = geometry();
    let mut mask = vec![0u8; (g.w * g.h) as usize];
    let text_x = g.pill.left + 16;
    let cy = (g.pill.top + g.pill.bottom) / 2;
    let cap_x = (g.cap.left + g.cap.right) / 2;
    mask[(cy * g.w + text_x) as usize] = 255;
    mask[(cy * g.w + cap_x) as usize] = 255;
    let p = palette(OfferStyle::Glow, true, (0xC9, 0xD1, 0xFF), None);
    let px = righttype::offer_pill::compose(g, p, &mask);
    let text = at(&px, g, text_x, cy);
    assert_eq!(text, [255, 255, 255, 255], "crisp white text: {text:?}");
    let cap = at(&px, g, cap_x, cy);
    assert_eq!(cap, [255, 255, 255, 255], "crisp white key cap text: {cap:?}");
}

#[test]
fn high_contrast_uses_the_system_colours_2px_edge_and_no_shadow() {
    let g = geometry();
    let c = Contrast {
        window: (0, 0, 0),
        text: (255, 255, 0),
    };
    let p = palette(OfferStyle::Glass, false, (0, 0, 0), Some(c));
    assert_eq!(p.shadow, 0.0);
    assert_eq!(p.edge_width, 2.0);
    assert_eq!(p.ink, (255, 255, 0));
    let px = compose_or_sample(g, p);
    let cx = (g.pill.left + g.cap.left) / 2;
    let cy = (g.pill.top + g.pill.bottom) / 2;
    assert_eq!(at(&px, g, cx, cy), [0, 0, 0, 255], "opaque window colour");
}

fn compose_or_sample(g: Geometry, p: righttype::offer_pill::Palette) -> Vec<u8> {
    righttype::offer_pill::compose(g, p, &vec![0; (g.w * g.h) as usize])
}
