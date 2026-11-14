use righttype::offer_pill::{
    compose, offer_origin, offer_origin_on_line, palette, Area, Contrast, Geometry, OfferStyle,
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
fn offer_origin_keeps_the_left_edge_at_the_word() {
    let (x, y) = offer_origin(400, 300, (120, 30), work());
    assert_eq!(x, 400, "the pill starts where the word starts");
    assert!(y + 30 <= 300, "it sits above the line: {y}");
}

#[test]
fn offer_origin_flips_below_when_there_is_no_room_above() {
    let (x, y) = offer_origin(400, 10, (120, 30), work());
    assert_eq!(x, 400);
    assert!(
        y > 10,
        "below the line when the top of the screen is too near: {y}"
    );
    let (_, y) = offer_origin_on_line(400, 10, 34, (120, 30), work());
    assert!(y >= 34, "below the line's bottom: {y}");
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
    assert_eq!(y, 100, "no room above or below: clamped into the work area");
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
    Geometry {
        w: 140,
        h: 46,
        pill: Area {
            left: 8,
            top: 6,
            right: 132,
            bottom: 36,
        },
        cap: Area {
            left: 90,
            top: 11,
            right: 126,
            bottom: 31,
        },
        cap_radius: 6,
        shadow_dy: 2,
        shadow_blur: 6,
    }
}

fn at(px: &[u8], g: Geometry, x: i32, y: i32) -> [u8; 4] {
    let i = ((y * g.w + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

#[test]
fn glow_is_a_dark_opaque_capsule_with_clear_corners() {
    let g = geometry();
    let p = palette(OfferStyle::Glow, true, (0x60, 0xCD, 0xFF), None);
    let px = compose(g, p, &vec![0; (g.w * g.h) as usize]);
    let mid = at(&px, g, 50, 21);
    assert!(mid[3] >= 245, "nearly opaque inside: {mid:?}");
    assert!(
        mid[0] < 0x30 && mid[1] < 0x30 && mid[2] < 0x30,
        "dark: {mid:?}"
    );
    assert_eq!(at(&px, g, 0, 0)[3], 0, "outside the shadow is clear");
    assert!(at(&px, g, 9, 6)[3] < 128, "the capsule's corner is rounded");
    let below = at(&px, g, 70, 38);
    assert!(below[3] > 0, "a soft shadow under the capsule: {below:?}");
}

#[test]
fn glass_is_light_and_translucent() {
    let g = geometry();
    let p = palette(OfferStyle::Glass, false, (0, 0, 0), None);
    let px = compose(g, p, &vec![0; (g.w * g.h) as usize]);
    let mid = at(&px, g, 50, 21);
    assert!(mid[3] > 100 && mid[3] < 220, "translucent: {mid:?}");
    assert!(mid[2] > 150, "light (premultiplied red): {mid:?}");
}

#[test]
fn text_and_the_key_cap_draw_in_their_ink() {
    let g = geometry();
    let mut mask = vec![0u8; (g.w * g.h) as usize];
    mask[(21 * g.w + 50) as usize] = 255;
    mask[(21 * g.w + 108) as usize] = 255;
    let p = palette(OfferStyle::Glow, true, (0x60, 0xCD, 0xFF), None);
    let px = compose(g, p, &mask);
    let text = at(&px, g, 50, 21);
    assert!(
        text[2] > 0xE0 && text[3] == 255,
        "light text on dark: {text:?}"
    );
    let cap = at(&px, g, 108, 21);
    assert!(cap[2] > 0xB0 && cap[3] == 255, "key cap ink: {cap:?}");
}

#[test]
fn high_contrast_uses_the_system_colours_and_no_shadow() {
    let g = geometry();
    let c = Contrast {
        window: (0, 0, 0),
        text: (255, 255, 0),
    };
    let p = palette(OfferStyle::Glass, false, (0, 0, 0), Some(c));
    assert_eq!(p.shadow, 0.0);
    assert_eq!(p.ink, (255, 255, 0));
    let px = compose(g, p, &vec![0; (g.w * g.h) as usize]);
    assert_eq!(
        at(&px, g, 50, 21),
        [0, 0, 0, 255],
        "an opaque window colour"
    );
}
