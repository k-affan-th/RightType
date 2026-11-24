//! Pure OS-free design tokens, concentric radii, OKLCH accent templates, and
//! WCAG 2.2 contrast helpers shared across the UI and cursor overlays.

/// A colour as `0xRRGGBB`.
pub type Rgb = u32;

#[inline]
pub const fn rgb_bytes(rgb: Rgb) -> (u8, u8, u8) {
    (
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

#[inline]
pub const fn from_rgb(r: u8, g: u8, b: u8) -> Rgb {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Revision 3 concentric corner-radius tokens (96-DPI px).
///
/// Inner radii equal `outer - padding` so nested controls (capsule key cap,
/// segmented thumb) share the exact curvature centre with their container.
pub mod radii {
    /// Floating normal capsule (offers, notices, previews).
    pub const CAPSULE: i32 = 10;
    /// Padding from capsule inner bounds to the nested `[Tab]` key cap.
    pub const CAPSULE_KEYCAP_PAD: i32 = 5;
    /// Nested key cap inside a floating capsule (`CAPSULE - CAPSULE_KEYCAP_PAD`).
    pub const CAPSULE_KEYCAP: i32 = 5;
    /// Compact language tag (`ไทย` / `EN`) without a nested key cap.
    pub const TAG: i32 = 7;
    /// Windows, dialogs, popovers, corner messages, and figure bands.
    pub const SURFACE: i32 = 8;
    /// In-page controls: buttons, fields, nav items, segmented outer track, key caps.
    pub const CONTROL: i32 = 6;
    /// Padding inside a segmented control track around the selected thumb.
    pub const CONTROL_INNER_PAD: i32 = 2;
    /// Inner thumb inside a segmented control (`CONTROL - CONTROL_INNER_PAD`).
    pub const CONTROL_INNER: i32 = 4;

    /// Compute a concentric inner radius (`max(2, outer - pad)`).
    #[inline]
    pub const fn concentric(outer: i32, pad: i32) -> i32 {
        let r = outer - pad;
        if r < 2 {
            2
        } else {
            r
        }
    }
}

/// Revision 2/3 typography scale (96-DPI em heights) and text scaling bounds.
pub mod type_scale {
    pub const TITLE: i32 = 22;
    pub const SUBTITLE: i32 = 16;
    pub const BODY: i32 = 14;
    pub const CAPTION: i32 = 13;
    pub const MICRO: i32 = 12;

    pub const LINE_RATIO_BODY: f32 = 1.65;
    pub const LINE_RATIO_HEADING: f32 = 1.30;

    pub const TEXT_SCALE_MIN: u32 = 100;
    pub const TEXT_SCALE_MAX: u32 = 225;

    #[inline]
    pub const fn clamp_text_scale(pct: u32) -> u32 {
        if pct < TEXT_SCALE_MIN {
            TEXT_SCALE_MIN
        } else if pct > TEXT_SCALE_MAX {
            TEXT_SCALE_MAX
        } else {
            pct
        }
    }
}

/// Floating capsule and corner message neutral palette (Spec Section 11 & 12).
pub mod capsule {
    use super::Rgb;

    /// Neutral charcoal slate used on both light and dark underlying apps.
    pub const BG: Rgb = 0x5C5B63;
    /// Crisp white text on floating capsules and toasts.
    pub const TEXT: Rgb = 0xFFFFFF;
    pub const KEYCAP_TEXT: Rgb = 0xFFFFFF;
    pub const SOLID_ALPHA: f64 = 0.94;
    pub const SHEER_ALPHA: f64 = 0.86;
    pub const TOAST_ALPHA: f64 = 0.96;
    /// Default Indigo offer border accent.
    pub const INDIGO_OFFER_EDGE: Rgb = 0xC9D1FF;
}

/// Curated accent templates plus Windows accent mapping via OKLCH hue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AccentTemplate {
    /// RightType Indigo (คราม) — default.
    #[default]
    Indigo,
    /// Deep teal / sea glass.
    Teal,
    /// Botanical leaf green.
    Forest,
    /// Warm turmeric / amber.
    Amber,
    /// Vermilion / crimson.
    Crimson,
    /// Muted plum / mangosteen.
    Plum,
    /// Follow Windows' accent colour hue through the same OKLCH contrast solver.
    System,
}

impl AccentTemplate {
    pub const ALL: [AccentTemplate; 7] = [
        AccentTemplate::Indigo,
        AccentTemplate::Teal,
        AccentTemplate::Forest,
        AccentTemplate::Amber,
        AccentTemplate::Crimson,
        AccentTemplate::Plum,
        AccentTemplate::System,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            AccentTemplate::Indigo => "indigo",
            AccentTemplate::Teal => "teal",
            AccentTemplate::Forest => "forest",
            AccentTemplate::Amber => "amber",
            AccentTemplate::Crimson => "crimson",
            AccentTemplate::Plum => "plum",
            AccentTemplate::System => "system",
        }
    }

    pub fn parse(name: &str) -> AccentTemplate {
        let trimmed = name.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|t| t.name() == trimmed)
            .unwrap_or_default()
    }

    /// Reference OKLCH hue in degrees for preset templates (`None` for `System`).
    pub const fn preset_hue(self) -> Option<f64> {
        match self {
            AccentTemplate::Indigo => Some(265.0),
            AccentTemplate::Teal => Some(200.0),
            AccentTemplate::Forest => Some(150.0),
            AccentTemplate::Amber => Some(58.0),
            AccentTemplate::Crimson => Some(24.0),
            AccentTemplate::Plum => Some(315.0),
            AccentTemplate::System => None,
        }
    }
}

/// Complete colour role table matching UI Spec Sections 5.1, 11, and 12.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeTokens {
    pub bg: Rgb,
    pub surface: Rgb,
    pub hover: Rgb,
    pub hairline: Rgb,
    pub border: Rgb,
    pub text: Rgb,
    pub text2: Rgb,
    pub disabled: Rgb,
    pub ink: Rgb,
    pub ink_hover: Rgb,
    pub ink_pressed: Rgb,
    pub wash: Rgb,
    pub on_ink: Rgb,
    pub attention: Rgb,
    pub attention_fill: Rgb,
    pub danger: Rgb,
    pub danger_fill: Rgb,
    pub success: Rgb,
    pub success_fill: Rgb,
    pub seg_track: Rgb,
    pub seg_thumb: Rgb,
    pub keycap: Rgb,
    pub offer_edge: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentRamp {
    pub ink: Rgb,
    pub ink_hover: Rgb,
    pub ink_pressed: Rgb,
    pub wash: Rgb,
    pub on_ink: Rgb,
    pub offer_edge: Rgb,
}

const LIGHT_BG: Rgb = 0xF5F4F1;
const LIGHT_SURFACE: Rgb = 0xFFFFFF;
const LIGHT_HOVER: Rgb = 0xF0EFEB;
const LIGHT_HAIRLINE: Rgb = 0xE4E2DC;
const LIGHT_BORDER: Rgb = 0x8A877F;
const LIGHT_TEXT: Rgb = 0x1B1B1F;
const LIGHT_TEXT2: Rgb = 0x5C5B63;
const LIGHT_DISABLED: Rgb = 0x9A99A0;
const LIGHT_ATTENTION: Rgb = 0x8A5200;
const LIGHT_ATTENTION_FILL: Rgb = 0xFBF0D9;
const LIGHT_DANGER: Rgb = 0xB3261E;
const LIGHT_DANGER_FILL: Rgb = 0xFBE9E7;
const LIGHT_SUCCESS: Rgb = 0x1B6E3A;
const LIGHT_SUCCESS_FILL: Rgb = 0xE9F6EE;
const LIGHT_SEG_TRACK: Rgb = 0xECEAE5;
const LIGHT_SEG_THUMB: Rgb = 0xFFFFFF;
const LIGHT_KEYCAP: Rgb = 0xF7F6F3;

const DARK_BG: Rgb = 0x18181A;
const DARK_SURFACE: Rgb = 0x202023;
const DARK_HOVER: Rgb = 0x2A2A2E;
const DARK_HAIRLINE: Rgb = 0x34343A;
const DARK_BORDER: Rgb = 0x8E8E96;
const DARK_TEXT: Rgb = 0xF1F0EE;
const DARK_TEXT2: Rgb = 0xA8A7AD;
const DARK_DISABLED: Rgb = 0x6B6A70;
const DARK_ATTENTION: Rgb = 0xF0B95B;
const DARK_ATTENTION_FILL: Rgb = 0x3A2E14;
const DARK_DANGER: Rgb = 0xFF9C8F;
const DARK_DANGER_FILL: Rgb = 0x40201C;
const DARK_SUCCESS: Rgb = 0x7EDBA0;
const DARK_SUCCESS_FILL: Rgb = 0x1D3527;
const DARK_SEG_TRACK: Rgb = 0x141416;
const DARK_SEG_THUMB: Rgb = 0x34343A;
const DARK_KEYCAP: Rgb = 0x2A2A2E;

const INDIGO_LIGHT_RAMP: AccentRamp = AccentRamp {
    ink: 0x2F45B5,
    ink_hover: 0x3A52C4,
    ink_pressed: 0x263A9C,
    wash: 0xE9ECFA,
    on_ink: 0xFFFFFF,
    offer_edge: capsule::INDIGO_OFFER_EDGE,
};

const INDIGO_DARK_RAMP: AccentRamp = AccentRamp {
    ink: 0xAAB8FF,
    ink_hover: 0xBCC7FF,
    ink_pressed: 0x95A5F2,
    wash: 0x2A2F4F,
    on_ink: 0x10163A,
    offer_edge: capsule::INDIGO_OFFER_EDGE,
};

/// Build the full token set for `template` in Light or Dark mode.
///
/// When `template` is [`AccentTemplate::System`], `system_accent`'s OKLCH hue
/// drives the same contrast-guaranteed solver, falling back to Indigo if no
/// chromatic system accent is available.
pub fn tokens(template: AccentTemplate, dark: bool, system_accent: Option<Rgb>) -> ThemeTokens {
    let ramp = match template {
        AccentTemplate::Indigo => {
            if dark {
                INDIGO_DARK_RAMP
            } else {
                INDIGO_LIGHT_RAMP
            }
        }
        AccentTemplate::System => {
            let hue = system_accent.and_then(|rgb| {
                let (_, c, h) = srgb_to_oklch(rgb);
                (c >= 0.03).then_some(h)
            });
            match hue {
                Some(h) => derive_accent_for_hue(h, dark),
                None if dark => INDIGO_DARK_RAMP,
                None => INDIGO_LIGHT_RAMP,
            }
        }
        other => derive_accent_for_hue(other.preset_hue().unwrap_or(265.0), dark),
    };

    if dark {
        ThemeTokens {
            bg: DARK_BG,
            surface: DARK_SURFACE,
            hover: DARK_HOVER,
            hairline: DARK_HAIRLINE,
            border: DARK_BORDER,
            text: DARK_TEXT,
            text2: DARK_TEXT2,
            disabled: DARK_DISABLED,
            ink: ramp.ink,
            ink_hover: ramp.ink_hover,
            ink_pressed: ramp.ink_pressed,
            wash: ramp.wash,
            on_ink: ramp.on_ink,
            attention: DARK_ATTENTION,
            attention_fill: DARK_ATTENTION_FILL,
            danger: DARK_DANGER,
            danger_fill: DARK_DANGER_FILL,
            success: DARK_SUCCESS,
            success_fill: DARK_SUCCESS_FILL,
            seg_track: DARK_SEG_TRACK,
            seg_thumb: DARK_SEG_THUMB,
            keycap: DARK_KEYCAP,
            offer_edge: ramp.offer_edge,
        }
    } else {
        ThemeTokens {
            bg: LIGHT_BG,
            surface: LIGHT_SURFACE,
            hover: LIGHT_HOVER,
            hairline: LIGHT_HAIRLINE,
            border: LIGHT_BORDER,
            text: LIGHT_TEXT,
            text2: LIGHT_TEXT2,
            disabled: LIGHT_DISABLED,
            ink: ramp.ink,
            ink_hover: ramp.ink_hover,
            ink_pressed: ramp.ink_pressed,
            wash: ramp.wash,
            on_ink: ramp.on_ink,
            attention: LIGHT_ATTENTION,
            attention_fill: LIGHT_ATTENTION_FILL,
            danger: LIGHT_DANGER,
            danger_fill: LIGHT_DANGER_FILL,
            success: LIGHT_SUCCESS,
            success_fill: LIGHT_SUCCESS_FILL,
            seg_track: LIGHT_SEG_TRACK,
            seg_thumb: LIGHT_SEG_THUMB,
            keycap: LIGHT_KEYCAP,
            offer_edge: ramp.offer_edge,
        }
    }
}

/// Derive a complete accent ramp for any OKLCH `hue_deg` with WCAG 2.2 >= 4.5:1
/// contrast guaranteed across every interactive and text pairing.
pub fn derive_accent_for_hue(hue_deg: f64, dark: bool) -> AccentRamp {
    if !hue_deg.is_finite() {
        return derive_accent_for_hue(262.0, dark);
    }
    let hue = hue_deg.rem_euclid(360.0);
    let offer_edge = oklch_to_srgb_clamped(0.86, 0.085, hue);

    if dark {
        let wash = oklch_to_srgb_clamped(0.28, 0.045, hue);
        let chroma = 0.115;
        let mut l = 0.76;
        let mut ink = oklch_to_srgb_clamped(l, chroma, hue);
        while l < 0.94 {
            ink = oklch_to_srgb_clamped(l, chroma, hue);
            if contrast_ratio(ink, DARK_SURFACE) >= 7.5
                && contrast_ratio(ink, DARK_BG) >= 8.2
                && contrast_ratio(ink, wash) >= 6.0
            {
                break;
            }
            l += 0.005;
        }

        let ink_hover = oklch_to_srgb_clamped((l + 0.05).min(0.95), 0.105, hue);

        let mut l_press = (l - 0.055).max(0.60);
        let mut ink_pressed = oklch_to_srgb_clamped(l_press, 0.125, hue);
        while l_press < l
            && (contrast_ratio(ink_pressed, DARK_SURFACE) < 5.5
                || contrast_ratio(ink_pressed, wash) < 4.8)
        {
            l_press += 0.005;
            ink_pressed = oklch_to_srgb_clamped(l_press, 0.125, hue);
        }

        let mut l_on = 0.20;
        let mut on_ink = oklch_to_srgb_clamped(l_on, 0.05, hue);
        while l_on > 0.0 {
            on_ink = oklch_to_srgb_clamped(l_on, 0.05, hue);
            if contrast_ratio(on_ink, ink) >= 5.5
                && contrast_ratio(on_ink, ink_hover) >= 5.5
                && contrast_ratio(on_ink, ink_pressed) >= 5.0
            {
                break;
            }
            l_on = (l_on - 0.01).max(0.0);
            if l_on == 0.0 {
                on_ink = 0x000000;
            }
        }

        AccentRamp {
            ink,
            ink_hover,
            ink_pressed,
            wash,
            on_ink,
            offer_edge,
        }
    } else {
        let wash = oklch_to_srgb_clamped(0.945, 0.025, hue);
        let on_ink = 0xFFFFFF;
        let chroma = 0.155;
        let mut l = 0.50;
        let mut ink = oklch_to_srgb_clamped(l, chroma, hue);
        while l > 0.20 {
            ink = oklch_to_srgb_clamped(l, chroma, hue);
            if contrast_ratio(ink, LIGHT_SURFACE) >= 5.6
                && contrast_ratio(ink, LIGHT_BG) >= 5.0
                && contrast_ratio(ink, wash) >= 4.7
            {
                break;
            }
            l -= 0.005;
        }

        let mut l_hover = (l + 0.04).min(0.56);
        let mut ink_hover = oklch_to_srgb_clamped(l_hover, chroma, hue);
        while l_hover > l
            && (contrast_ratio(ink_hover, on_ink) < 4.65 || contrast_ratio(ink_hover, wash) < 4.55)
        {
            l_hover -= 0.005;
            ink_hover = oklch_to_srgb_clamped(l_hover, chroma, hue);
        }
        if contrast_ratio(ink_hover, on_ink) < 4.65 || contrast_ratio(ink_hover, wash) < 4.55 {
            ink_hover = ink;
        }

        let ink_pressed = oklch_to_srgb_clamped((l - 0.06).max(0.18), chroma, hue);

        AccentRamp {
            ink,
            ink_hover,
            ink_pressed,
            wash,
            on_ink,
            offer_edge,
        }
    }
}

// ------------------------------------------------------------ WCAG 2.2 contrast

#[inline]
fn srgb_channel_to_linear(c: u8) -> f64 {
    let v = c as f64 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb_channel(lin: f64) -> u8 {
    let v = lin.clamp(0.0, 1.0);
    let enc = if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (enc * 255.0).round().clamp(0.0, 255.0) as u8
}

/// WCAG 2.2 relative luminance in `[0.0, 1.0]`.
pub fn relative_luminance(rgb: Rgb) -> f64 {
    let (r, g, b) = rgb_bytes(rgb);
    0.2126 * srgb_channel_to_linear(r)
        + 0.7152 * srgb_channel_to_linear(g)
        + 0.0722 * srgb_channel_to_linear(b)
}

/// WCAG 2.2 contrast ratio between two opaque sRGB colours (`1.0..=21.0`).
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Alpha-composite `fg` (with opacity `alpha` in `0.0..=1.0`) over opaque `bg`
/// in sRGB space (matching DWM/layered window premultiplied blending).
pub fn composite_over(fg: Rgb, alpha: f64, bg: Rgb) -> Rgb {
    let a = alpha.clamp(0.0, 1.0);
    let (fr, fg_c, fb) = rgb_bytes(fg);
    let (br, bg_c, bb) = rgb_bytes(bg);
    let mix = |f: u8, b: u8| -> u8 {
        (f as f64 * a + b as f64 * (1.0 - a))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    from_rgb(mix(fr, br), mix(fg_c, bg_c), mix(fb, bb))
}

// ------------------------------------------------------------ OKLab / OKLCH

/// Convert sRGB `0xRRGGBB` into OKLCH `(L, C, H_deg)`.
pub fn srgb_to_oklch(rgb: Rgb) -> (f64, f64, f64) {
    let (r8, g8, b8) = rgb_bytes(rgb);
    let (r, g, b) = (
        srgb_channel_to_linear(r8),
        srgb_channel_to_linear(g8),
        srgb_channel_to_linear(b8),
    );
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();

    let big_l = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
    let b_ok = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;

    let c = (a * a + b_ok * b_ok).sqrt();
    let h = b_ok.atan2(a).to_degrees().rem_euclid(360.0);
    (big_l, c, h)
}

#[inline]
fn oklch_to_linear_srgb(l_ok: f64, c: f64, h_rad: f64) -> (f64, f64, f64) {
    let a = c * h_rad.cos();
    let b_ok = c * h_rad.sin();

    let l_ = l_ok + 0.3963377774 * a + 0.2158037573 * b_ok;
    let m_ = l_ok - 0.1055613458 * a - 0.0638541728 * b_ok;
    let s_ = l_ok - 0.0894841775 * a - 1.2914855480 * b_ok;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    (
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    )
}

#[inline]
fn in_srgb_gamut(r: f64, g: f64, b: f64) -> bool {
    const EPS: f64 = 1e-6;
    (-EPS..=1.0 + EPS).contains(&r)
        && (-EPS..=1.0 + EPS).contains(&g)
        && (-EPS..=1.0 + EPS).contains(&b)
}

/// Convert OKLCH `(L, C, H_deg)` into an in-gamut sRGB `0xRRGGBB`, keeping
/// lightness `L` and hue `H_deg` fixed and reducing chroma if outside sRGB.
pub fn oklch_to_srgb_clamped(l: f64, c: f64, h_deg: f64) -> Rgb {
    let l_ok = l.clamp(0.0, 1.0);
    let c_max = c.max(0.0);
    let h_rad = h_deg.rem_euclid(360.0).to_radians();

    let (r, g, b) = oklch_to_linear_srgb(l_ok, c_max, h_rad);
    let (rf, gf, bf) = if in_srgb_gamut(r, g, b) {
        (r, g, b)
    } else {
        let mut lo = 0.0;
        let mut hi = c_max;
        for _ in 0..20 {
            let mid = 0.5 * (lo + hi);
            let (rm, gm, bm) = oklch_to_linear_srgb(l_ok, mid, h_rad);
            if in_srgb_gamut(rm, gm, bm) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        oklch_to_linear_srgb(l_ok, lo, h_rad)
    };

    from_rgb(
        linear_to_srgb_channel(rf),
        linear_to_srgb_channel(gf),
        linear_to_srgb_channel(bf),
    )
}
