//! The offer pill's look, as pure functions (no Windows calls): where it sits,
//! its two styles, and the pixels of the capsule and its `Tab` key cap.
//!
//! `overlay` measures the text, has GDI draw the glyphs into a coverage mask,
//! and hands both to [`compose`], which returns the premultiplied BGRA bitmap
//! `UpdateLayeredWindow` wants. Keeping this apart from the window code lets
//! the tests check the geometry and the colours without a screen.

/// How an offer looks. The user picks one in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OfferStyle {
    /// A dark capsule with a thin lit edge: readable on any background.
    #[default]
    Glow,
    /// A translucent light capsule with a thin light edge.
    Glass,
}

impl OfferStyle {
    /// Every style, in the order Settings offers them.
    pub const ALL: [OfferStyle; 2] = [OfferStyle::Glow, OfferStyle::Glass];

    /// The name kept in the settings file.
    pub const fn name(self) -> &'static str {
        match self {
            OfferStyle::Glow => "glow",
            OfferStyle::Glass => "glass",
        }
    }

    /// The style a settings file names; anything else is the default (Glow).
    pub fn parse(name: &str) -> OfferStyle {
        Self::ALL
            .into_iter()
            .find(|s| s.name() == name.trim().to_ascii_lowercase())
            .unwrap_or_default()
    }
}

/// A rectangle in screen or bitmap pixels (the same fields as Win32's RECT).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The gap kept between the pill and the line it is about, for a pill `h`
/// pixels tall.
fn gap_for(h: i32) -> i32 {
    (h / 6).max(2)
}

/// Top-left of a `pill` (w, h) for a word starting at `word_left` on a line
/// spanning `line_top..line_bottom`: its left edge at the word, above the
/// line, below it when there is no room above, and always inside `work`.
pub fn offer_origin_on_line(
    word_left: i32,
    line_top: i32,
    line_bottom: i32,
    pill: (i32, i32),
    work: Area,
) -> (i32, i32) {
    let (w, h) = pill;
    let gap = gap_for(h);
    let above = line_top - gap - h;
    let y = if above >= work.top {
        above
    } else {
        line_bottom + gap
    };
    (
        word_left.clamp(work.left, (work.right - w).max(work.left)),
        y.clamp(work.top, (work.bottom - h).max(work.top)),
    )
}

/// [`offer_origin_on_line`] for a caller that knows only where the line
/// starts: the line is taken to be one pill high.
pub fn offer_origin(word_left: i32, caret_top: i32, pill: (i32, i32), work: Area) -> (i32, i32) {
    offer_origin_on_line(word_left, caret_top, caret_top + pill.1, pill, work)
}

/// Colours of a pill: RGB and an opacity from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint(pub (u8, u8, u8), pub f32);

/// Everything the pill is painted with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub fill: Tint,
    pub edge: Tint,
    pub ink: (u8, u8, u8),
    pub cap_fill: Tint,
    pub cap_edge: Tint,
    pub cap_ink: (u8, u8, u8),
    /// Opacity of the shadow under the capsule (0 for none).
    pub shadow: f32,
}

/// Windows' High Contrast colours: the window colour, and the text colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contrast {
    pub window: (u8, u8, u8),
    pub text: (u8, u8, u8),
}

/// The colours for `style` over a text box that is `dark_box` (or not), with
/// `accent` the lit edge Glow wears for that box.
pub fn palette(
    style: OfferStyle,
    dark_box: bool,
    accent: (u8, u8, u8),
    contrast: Option<Contrast>,
) -> Palette {
    if let Some(c) = contrast {
        return Palette {
            fill: Tint(c.window, 1.0),
            edge: Tint(c.text, 1.0),
            ink: c.text,
            cap_fill: Tint(c.window, 1.0),
            cap_edge: Tint(c.text, 1.0),
            cap_ink: c.text,
            shadow: 0.0,
        };
    }
    match style {
        OfferStyle::Glow => Palette {
            fill: Tint((0x14, 0x15, 0x1a), 0.97),
            edge: Tint(accent, 0.9),
            ink: (0xF2, 0xF4, 0xF8),
            cap_fill: Tint((0xFF, 0xFF, 0xFF), 0.12),
            cap_edge: Tint((0xFF, 0xFF, 0xFF), 0.28),
            cap_ink: (0xC9, 0xCE, 0xD8),
            shadow: 0.5,
        },
        OfferStyle::Glass => Palette {
            fill: Tint((0xFA, 0xFB, 0xFD), 0.74),
            edge: if dark_box {
                Tint((0xFF, 0xFF, 0xFF), 0.8)
            } else {
                Tint((0x00, 0x00, 0x00), 0.16)
            },
            ink: (0x1C, 0x1E, 0x24),
            cap_fill: Tint((0x00, 0x00, 0x00), 0.07),
            cap_edge: Tint((0x00, 0x00, 0x00), 0.2),
            cap_ink: (0x3C, 0x40, 0x48),
            shadow: 0.2,
        },
    }
}

/// Where things sit in the bitmap, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// Bitmap size: the pill plus room for the shadow on every side.
    pub w: i32,
    pub h: i32,
    /// The capsule (corner radius is half its height).
    pub pill: Area,
    /// The `Tab` key cap inside it.
    pub cap: Area,
    /// Corner radius of the key cap.
    pub cap_radius: i32,
    /// How far the shadow is pushed down, and how far it spreads.
    pub shadow_dy: i32,
    pub shadow_blur: i32,
}

/// Distance from (`x`, `y`) to the rounded rectangle `rc` with corner radius
/// `r`: negative inside, positive outside.
fn sdf(x: f32, y: f32, rc: Area, r: f32) -> f32 {
    let cx = (rc.left + rc.right) as f32 / 2.0;
    let cy = (rc.top + rc.bottom) as f32 / 2.0;
    let hx = (rc.right - rc.left) as f32 / 2.0;
    let hy = (rc.bottom - rc.top) as f32 / 2.0;
    let r = r.min(hx).min(hy);
    let qx = (x - cx).abs() - (hx - r);
    let qy = (y - cy).abs() - (hy - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// How much of a pixel at signed distance `d` is inside: a one-pixel ramp.
fn cover(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Premultiplied float pixel: r, g, b, a.
type Px = [f32; 4];

fn over(dst: &mut Px, rgb: (u8, u8, u8), alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    let keep = 1.0 - a;
    dst[0] = dst[0] * keep + rgb.0 as f32 * a;
    dst[1] = dst[1] * keep + rgb.1 as f32 * a;
    dst[2] = dst[2] * keep + rgb.2 as f32 * a;
    dst[3] = dst[3] * keep + 255.0 * a;
}

/// Compose the pill into premultiplied BGRA, `geometry.w` × `geometry.h`.
/// `mask` is the glyph coverage (0 to 255, same size): the offered text, and
/// the word `Tab` inside the key cap, drawn white on black.
pub fn compose(geometry: Geometry, palette: Palette, mask: &[u8]) -> Vec<u8> {
    let (w, h) = (geometry.w.max(0), geometry.h.max(0));
    let mut out = vec![0u8; (w * h * 4) as usize];
    let radius = (geometry.pill.bottom - geometry.pill.top) as f32 / 2.0;
    let shifted = Area {
        top: geometry.pill.top + geometry.shadow_dy,
        bottom: geometry.pill.bottom + geometry.shadow_dy,
        ..geometry.pill
    };
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = sdf(fx, fy, geometry.pill, radius);
            let inside = cover(d);
            let mut px: Px = [0.0; 4];
            // Shadow: only outside the capsule, fading out over the blur.
            if palette.shadow > 0.0 && geometry.shadow_blur > 0 {
                let ds = sdf(fx, fy, shifted, radius);
                let t = (1.0 - ds / geometry.shadow_blur as f32).clamp(0.0, 1.0);
                over(&mut px, (0, 0, 0), palette.shadow * t * t * (1.0 - inside));
            }
            if inside > 0.0 {
                over(&mut px, palette.fill.0, palette.fill.1 * inside);
                // The key cap.
                let dc = sdf(fx, fy, geometry.cap, geometry.cap_radius as f32);
                let cap = cover(dc);
                over(
                    &mut px,
                    palette.cap_fill.0,
                    palette.cap_fill.1 * cap * inside,
                );
                let cap_edge = (cap - cover(dc + 1.0)).max(0.0);
                over(
                    &mut px,
                    palette.cap_edge.0,
                    palette.cap_edge.1 * cap_edge * inside,
                );
                // The lit edge: the outermost pixel of the capsule.
                let edge = (inside - cover(d + 1.0)).max(0.0);
                over(&mut px, palette.edge.0, palette.edge.1 * edge);
                // Glyphs.
                let t = mask
                    .get((y * w + x) as usize)
                    .map_or(0.0, |m| *m as f32 / 255.0);
                if t > 0.0 {
                    let in_cap = x >= geometry.cap.left
                        && x < geometry.cap.right
                        && y >= geometry.cap.top
                        && y < geometry.cap.bottom;
                    let ink = if in_cap { palette.cap_ink } else { palette.ink };
                    over(&mut px, ink, t * inside);
                }
            }
            let i = ((y * w + x) * 4) as usize;
            out[i] = px[2].round().clamp(0.0, 255.0) as u8;
            out[i + 1] = px[1].round().clamp(0.0, 255.0) as u8;
            out[i + 2] = px[0].round().clamp(0.0, 255.0) as u8;
            out[i + 3] = px[3].round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}
