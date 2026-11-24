use righttype::theme::{
    capsule, composite_over, contrast_ratio, derive_accent_for_hue, radii, srgb_to_oklch, tokens,
    AccentTemplate,
};

#[test]
fn indigo_matches_spec_light_and_dark_values() {
    let light = tokens(AccentTemplate::Indigo, false, None);
    assert_eq!(light.bg, 0xF5F4F1);
    assert_eq!(light.surface, 0xFFFFFF);
    assert_eq!(light.ink, 0x2F45B5);
    assert_eq!(light.ink_hover, 0x3A52C4);
    assert_eq!(light.ink_pressed, 0x263A9C);
    assert_eq!(light.wash, 0xE9ECFA);
    assert_eq!(light.on_ink, 0xFFFFFF);
    assert_eq!(light.offer_edge, 0xC9D1FF);

    let dark = tokens(AccentTemplate::Indigo, true, None);
    assert_eq!(dark.bg, 0x18181A);
    assert_eq!(dark.surface, 0x202023);
    assert_eq!(dark.ink, 0xAAB8FF);
    assert_eq!(dark.ink_hover, 0xBCC7FF);
    assert_eq!(dark.ink_pressed, 0x95A5F2);
    assert_eq!(dark.wash, 0x2A2F4F);
    assert_eq!(dark.on_ink, 0x10163A);
    assert_eq!(dark.offer_edge, 0xC9D1FF);
}

fn assert_tokens_pass_wcag(label: &str, t: righttype::theme::ThemeTokens) {
    let pairs = [
        ("text on surface", t.text, t.surface, 4.5),
        ("text on bg", t.text, t.bg, 4.5),
        ("text2 on surface", t.text2, t.surface, 4.5),
        ("text2 on bg", t.text2, t.bg, 4.5),
        ("text2 on hover", t.text2, t.hover, 4.5),
        ("ink on surface", t.ink, t.surface, 4.5),
        ("ink on bg", t.ink, t.bg, 4.5),
        ("ink on wash", t.ink, t.wash, 4.5),
        ("on_ink on ink", t.on_ink, t.ink, 4.5),
        ("on_ink on ink_hover", t.on_ink, t.ink_hover, 4.5),
        ("on_ink on ink_pressed", t.on_ink, t.ink_pressed, 4.5),
        ("border on surface", t.border, t.surface, 3.0),
        ("border on bg", t.border, t.bg, 3.0),
        ("attention on surface", t.attention, t.surface, 4.5),
        (
            "attention on attention_fill",
            t.attention,
            t.attention_fill,
            4.5,
        ),
        ("danger on surface", t.danger, t.surface, 4.5),
        ("danger on danger_fill", t.danger, t.danger_fill, 4.5),
        ("success on surface", t.success, t.surface, 4.5),
        ("success on success_fill", t.success, t.success_fill, 4.5),
    ];
    for (name, fg, bg, min_ratio) in pairs {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= min_ratio,
            "{label} [{name}]: fg={fg:#08X} bg={bg:#08X} contrast={ratio:.2} < {min_ratio:.1}"
        );
    }
}

#[test]
fn all_accent_templates_and_system_samples_pass_wcag_contrast() {
    let system_samples = [
        None,
        Some(0xFFE600), // extreme bright yellow
        Some(0x001040), // deep navy
        Some(0x00FF00), // neon green
        Some(0xFF2050), // vibrant magenta-red
        Some(0x808080), // neutral grey -> falls back to Indigo
    ];

    for dark in [false, true] {
        for tmpl in AccentTemplate::ALL {
            if tmpl == AccentTemplate::System {
                for sys in system_samples {
                    let t = tokens(tmpl, dark, sys);
                    assert_tokens_pass_wcag(&format!("{tmpl:?} dark={dark} sys={sys:?}"), t);
                }
            } else {
                let t = tokens(tmpl, dark, None);
                assert_tokens_pass_wcag(&format!("{tmpl:?} dark={dark}"), t);
            }
        }
    }
}

#[test]
fn full_oklch_hue_sweep_guarantees_wcag_compliance() {
    for dark in [false, true] {
        for step in 0..72 {
            let hue = (step * 5) as f64;
            let ramp = derive_accent_for_hue(hue, dark);
            let mut t = tokens(AccentTemplate::Indigo, dark, None);
            t.ink = ramp.ink;
            t.ink_hover = ramp.ink_hover;
            t.ink_pressed = ramp.ink_pressed;
            t.wash = ramp.wash;
            t.on_ink = ramp.on_ink;
            t.offer_edge = ramp.offer_edge;
            assert_tokens_pass_wcag(&format!("hue={hue} dark={dark}"), t);
        }
    }
}

#[test]
fn capsule_neutral_fill_keeps_contrast_over_light_and_dark_apps() {
    for bg_app in [0xFFFFFFu32, 0x1E1E1Eu32] {
        let solid = composite_over(capsule::BG, capsule::SOLID_ALPHA, bg_app);
        let solid_ratio = contrast_ratio(capsule::TEXT, solid);
        assert!(
            solid_ratio >= 4.5,
            "Solid capsule over {bg_app:#08X}: {solid_ratio:.2}"
        );

        let sheer = composite_over(capsule::BG, capsule::SHEER_ALPHA, bg_app);
        let sheer_ratio = contrast_ratio(capsule::TEXT, sheer);
        assert!(
            sheer_ratio >= 4.5,
            "Sheer capsule over {bg_app:#08X}: {sheer_ratio:.2}"
        );

        let toast = composite_over(capsule::BG, capsule::TOAST_ALPHA, bg_app);
        let toast_ratio = contrast_ratio(capsule::TEXT, toast);
        assert!(
            toast_ratio >= 4.5,
            "Toast over {bg_app:#08X}: {toast_ratio:.2}"
        );
    }
}

#[test]
fn capsule_keycap_keeps_wcag_aa_contrast_over_light_and_dark_apps() {
    use righttype::offer_pill::{palette_for, OfferStyle};
    let to_u32 = |(r, g, b): (u8, u8, u8)| ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
    for style in [OfferStyle::Glow, OfferStyle::Glass] {
        let pal = palette_for(style, true, (0xC9, 0xD1, 0xFF), None);
        for bg_app in [0xFFFFFFu32, 0x1E1E1Eu32] {
            let capsule_bg = composite_over(to_u32(pal.fill.0), pal.fill.1 as f64, bg_app);
            let cap_bg = composite_over(to_u32(pal.cap_fill.0), pal.cap_fill.1 as f64, capsule_bg);
            let ratio = contrast_ratio(to_u32(pal.cap_ink), cap_bg);
            assert!(
                ratio >= 4.5,
                "{style:?} keycap over {bg_app:#08X}: {ratio:.2} < 4.5"
            );
        }
    }
}

#[test]
fn concentric_radii_and_template_parsing_invariants() {
    assert_eq!(radii::CAPSULE - radii::CAPSULE_KEYCAP_PAD, radii::CAPSULE_KEYCAP);
    assert_eq!(radii::CONTROL - radii::CONTROL_INNER_PAD, radii::CONTROL_INNER);
    const _: () = assert!(radii::TAG < radii::CAPSULE);
    assert_eq!(radii::SURFACE, 8);
    assert_eq!(radii::concentric(10, 5), 5);
    assert_eq!(radii::concentric(6, 2), 4);
    assert_eq!(radii::concentric(2, 5), 2);

    for tmpl in AccentTemplate::ALL {
        assert_eq!(AccentTemplate::parse(tmpl.name()), tmpl);
        assert_eq!(
            AccentTemplate::parse(&format!("  {} ", tmpl.name().to_ascii_uppercase())),
            tmpl
        );
    }
    assert_eq!(AccentTemplate::parse(""), AccentTemplate::Indigo);
    assert_eq!(AccentTemplate::parse("nonsense"), AccentTemplate::Indigo);

    // Ensure srgb_to_oklch preserves hue ordering reasonably on primary Indigo.
    let (l, c, h) = srgb_to_oklch(0x2F45B5);
    assert!(l > 0.3 && l < 0.6 && c > 0.1 && (250.0..=280.0).contains(&h));
}
