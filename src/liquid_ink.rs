//! Liquid-Ink: show a correction as it happens, next to the text cursor.
//!
//! When RightType puts a word right, a small chip appears just above the
//! cursor: the word as typed fades out (drifting up 2 px) while the corrected
//! word fades in (settling 2 px), over [`MORPH_DURATION_MS`]. The corrected
//! word then stays for [`LINGER_MS`] and fades away.
//!
//! It is drawn beside the text, not over it: RightType cannot know the app's
//! font, colours or background, so it cannot repaint the word in place.
//!
//! # How it is drawn
//! - A click-through, never-focused, topmost layered window
//!   (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`),
//!   created when a morph starts and destroyed when it ends, so no window
//!   sits idle without a message loop.
//! - Each frame is composed in memory (GDI text, per-pixel alpha) by
//!   [`compose_morph_frame`] and shown with `UpdateLayeredWindow`; frames are
//!   paced by `DwmFlush`.
//! - The thread that calls [`LiquidInkController::trigger_morph`] must also
//!   call [`LiquidInkController::drive`] until it returns `false`.
//! - Positions are clamped to the virtual screen; a cursor that jumps more
//!   than [`CARET_JUMP_THRESHOLD_PX`] cancels the morph.

use std::sync::atomic::{AtomicBool as StillFlag, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use zeroize::Zeroize;

/// Extended Win32 window styles of the click-through overlay.
pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
pub const WS_EX_NOREDIRECTIONBITMAP: u32 = 0x0020_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;

/// Combined Win32 extended flags for the overlay window.
///
/// Not `WS_EX_NOREDIRECTIONBITMAP`: `UpdateLayeredWindow` needs the window's
/// redirection surface, and with that style nothing is shown.
pub const LIQUID_INK_WINDOW_EX_FLAGS: u32 = WS_EX_LAYERED
    | WS_EX_TRANSPARENT
    | WS_EX_TOOLWINDOW
    | WS_EX_NOACTIVATE
    | WS_EX_TOPMOST;

/// Maximum allowable caret displacement in pixels before in-flight morph is cancelled.
pub const CARET_JUMP_THRESHOLD_PX: f32 = 50.0;

/// Default morph animation duration in milliseconds.
pub const MORPH_DURATION_MS: u64 = 65;

/// How long the corrected word stays after the morph, in milliseconds.
pub const LINGER_MS: u64 = 420;

/// The last part of [`LINGER_MS`] over which the chip fades away.
pub const FADE_OUT_MS: u64 = crate::offer_pill::FADE_MS as u64;

/// One composed frame: `width * height` pixels, each `0xAARRGGBB` with the
/// colour already multiplied by alpha (what `UpdateLayeredWindow` takes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MorphBitmap {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

/// Compose the frame at `progress` (0.0 to 1.0) for `old_text` turning into
/// `new_text`, sized from the cursor's `line_height`. `None` when there is
/// nothing to draw or the platform cannot draw (not Windows, no GDI).
pub fn compose_morph_frame(
    progress: f32,
    old_text: &str,
    new_text: &str,
    line_height: f32,
) -> Option<MorphBitmap> {
    platform::compose(
        old_text,
        new_text,
        line_height,
        morph_animation_frame(progress),
    )
}

/// Spatial metrics for anchoring the morph overlay to the active text field Caret.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphMetrics {
    /// Caret X coordinate in virtual screen space.
    pub caret_x: i32,
    /// Caret Y coordinate in virtual screen space.
    pub caret_y: i32,
    /// Height of the current text line in logical points/pixels.
    pub line_height: f32,
}

impl MorphMetrics {
    /// Creates a new `MorphMetrics` instance.
    #[inline]
    pub const fn new(caret_x: i32, caret_y: i32, line_height: f32) -> Self {
        Self {
            caret_x,
            caret_y,
            line_height,
        }
    }

    /// Calculates Euclidean distance to another metrics position.
    #[inline]
    pub fn distance_to(&self, other: &Self) -> f32 {
        let dx = (self.caret_x - other.caret_x) as f32;
        let dy = (self.caret_y - other.caret_y) as f32;
        (dx * dx + dy * dy).sqrt()
    }
}

/// Lifecycle status of the Liquid-Ink morphing animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MorphStatus {
    /// No animation in flight; overlay is hidden.
    Idle,
    /// Morph animation currently rendering or ready to render.
    Active,
    /// Morph was interrupted (e.g. Caret jumped or focus lost) and cancelled.
    Cancelled,
}

/// Clamped cubic Bezier ease-out interpolation curve.
///
/// Maps normalized time $t \in [0.0, 1.0]$ to a smooth ease-out value:
/// $f(t) = 1.0 - (1.0 - t)^3$.
/// Monotonically increasing from $0.0$ at $t=0.0$ to $1.0$ at $t=1.0$,
/// reaching $\approx 0.875$ at midpoint $t=0.5$.
#[inline]
pub fn cubic_bezier_ease_out(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    let inv = 1.0 - clamped;
    1.0 - inv * inv * inv
}

/// Calculated animation frame values for the dual-text Liquid-Ink morph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphFrameValues {
    /// Opacity of the mistyped source text: fades 1.0 -> 0.0.
    pub old_alpha: f32,
    /// Opacity of the corrected target text: slides in 0.0 -> 1.0.
    pub new_alpha: f32,
    /// Vertical pixel offset of the old text: drifts 0.0 -> -2.0 px.
    pub old_y_offset: f32,
    /// Vertical pixel offset of the new text: settles 2.0 -> 0.0 px.
    pub new_y_offset: f32,
    /// Whether the animation has finished (progress >= 1.0).
    pub is_complete: bool,
}

/// Computes the cross-fade animation frame parameters for a given progress ratio (0.0 to 1.0).
pub fn morph_animation_frame(progress: f32) -> MorphFrameValues {
    let clamped = progress.clamp(0.0, 1.0);
    let eased = cubic_bezier_ease_out(clamped);
    MorphFrameValues {
        old_alpha: (1.0 - eased).clamp(0.0, 1.0),
        new_alpha: eased.clamp(0.0, 1.0),
        old_y_offset: -2.0 * eased,
        new_y_offset: 2.0 * (1.0 - eased),
        is_complete: progress >= 1.0,
    }
}

/// Bounding box dimensions (width and height in logical pixels) for a rendered string.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLayoutBounds {
    pub width: f32,
    pub height: f32,
}

impl TextLayoutBounds {
    /// Creates a new `TextLayoutBounds` instance.
    #[inline]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// Computes the layout bounds for text at the given font size.
pub fn compute_text_layout_bounds(text: &str, font_size: f32) -> TextLayoutBounds {
    platform::compute_text_layout_bounds(text, font_size)
}

/// Render hook for presenting the cross-fade morph frame.
///
/// If hardware rendering (Direct2D / DirectComposition) is initialized and available,
/// renders the dual-text layers (old text fading out drifting -2px, new text sliding in
/// settling 2px) to the render target / visual tree.
/// If hardware rendering is unavailable or running on non-windows platforms / headless CI,
/// cleanly evaluates and returns the computed frame values without error or panic.
pub fn render_morph_frame(
    progress: f32,
    old_text: &str,
    new_text: &str,
    metrics: MorphMetrics,
) -> MorphFrameValues {
    let frame = morph_animation_frame(progress);
    platform::render_layers(0, old_text, new_text, metrics, frame);
    frame
}

/// How a correction is shown. The user picks one in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InkStyle {
    /// A thin line is drawn under the corrected word, then fades. The default:
    /// proofreader's mark that covers no glyphs.
    Underline,
    /// A translucent marker shows behind the corrected word, then fades.
    Highlight,
    /// A band of light runs across the corrected word once.
    Shine,
    /// Lab: the corrected word forms grain by grain (dithering veil).
    Grain,
    /// Lab: the corrected word fades in from box colour.
    Fade,
    /// Lab: the corrected word is revealed by a soft edge, left to right.
    Wipe,
    /// Lab: a chip above the cursor: the typed word turns into the corrected one.
    Chip,
}

impl InkStyle {
    /// Every style, in picker order (Stable first, then Lab).
    pub const ALL: [InkStyle; 7] = [
        InkStyle::Underline,
        InkStyle::Highlight,
        InkStyle::Shine,
        InkStyle::Grain,
        InkStyle::Fade,
        InkStyle::Wipe,
        InkStyle::Chip,
    ];

    /// Stable in-place effects that never paint the app's background over glyphs.
    pub const STABLE: [InkStyle; 3] = [
        InkStyle::Underline,
        InkStyle::Highlight,
        InkStyle::Shine,
    ];

    /// Experimental ("Lab") effects that overwrite or float outside the line.
    pub const LAB: [InkStyle; 4] = [
        InkStyle::Grain,
        InkStyle::Fade,
        InkStyle::Wipe,
        InkStyle::Chip,
    ];

    /// Whether this style belongs in the experimental "Lab" section.
    pub const fn is_lab(self) -> bool {
        matches!(
            self,
            InkStyle::Grain | InkStyle::Fade | InkStyle::Wipe | InkStyle::Chip
        )
    }

    /// The name kept in the settings file.
    pub const fn name(self) -> &'static str {
        match self {
            InkStyle::Shine => "shine",
            InkStyle::Fade => "fade",
            InkStyle::Wipe => "wipe",
            InkStyle::Underline => "underline",
            InkStyle::Highlight => "highlight",
            InkStyle::Grain => "grain",
            InkStyle::Chip => "chip",
        }
    }

    /// The style a settings file names; anything else is the default (`Underline`).
    pub fn parse(name: &str) -> InkStyle {
        let normalized = name.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|style| style.name() == normalized)
            .unwrap_or(InkStyle::Underline)
    }

    /// The style after this one, round and round.
    pub fn next(self) -> InkStyle {
        let at = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    /// Whether the style covers the word with the text box's own colour, and
    /// so cannot be drawn where that colour cannot be read.
    pub const fn hides_the_word(self) -> bool {
        matches!(self, InkStyle::Fade | InkStyle::Wipe | InkStyle::Grain)
    }

    /// The moment of the style that is shown as one still frame when
    /// animation is off: where it shows most.
    pub const fn still_ms(self) -> u64 {
        match self {
            // The chip's one frame is the fully morphed chip.
            InkStyle::Chip => MORPH_DURATION_MS,
            _ => self.duration_ms() * 2 / 5,
        }
    }

    /// How long the one still frame stays before the effect is gone.
    pub const fn still_hold_ms(self) -> u64 {
        match self {
            InkStyle::Chip => LINGER_MS,
            _ => STILL_HOLD_MS,
        }
    }

    /// How long the style plays, in milliseconds (the chip has its own clock).
    pub const fn duration_ms(self) -> u64 {
        match self {
            InkStyle::Shine => 620,
            InkStyle::Fade => 420,
            InkStyle::Wipe => 480,
            InkStyle::Underline => 950,
            InkStyle::Highlight => 850,
            InkStyle::Grain => VEIL_COVER_MS + VEIL_HOLD_MS + VEIL_REVEAL_MS,
            InkStyle::Chip => MORPH_DURATION_MS + LINGER_MS,
        }
    }
}

/// How long an animation-off still marker frame holds behind the word (ms).
pub const STILL_HOLD_MS: u64 = 600;

/// The moment of `style` to draw when it is `elapsed_ms` old, or `None` once
/// it is over. With `still` (Windows' "Show animations" off) the first and
/// only frame is [`InkStyle::still_ms`], held for [`InkStyle::still_hold_ms`]:
/// nothing before it is drawn, nothing between, and no fade.
pub fn frame_time(style: InkStyle, elapsed_ms: u64, still: bool) -> Option<u64> {
    if still {
        (elapsed_ms < style.still_hold_ms()).then(|| style.still_ms())
    } else {
        (elapsed_ms < style.duration_ms()).then_some(elapsed_ms)
    }
}

static STYLE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static ACCENT_LIGHT: AtomicU32 = AtomicU32::new(0x002F_45B5);
static ACCENT_DARK: AtomicU32 = AtomicU32::new(0x00AA_B8FF);

/// The style corrections are shown in.
pub fn style() -> InkStyle {
    InkStyle::ALL[STYLE.load(Ordering::Relaxed) as usize % InkStyle::ALL.len()]
}

/// Choose the style corrections are shown in.
pub fn set_style(style: InkStyle) {
    let at = InkStyle::ALL.iter().position(|s| *s == style).unwrap_or(0);
    STYLE.store(at as u8, Ordering::Relaxed);
}

/// Update the active theme's ink accent pair (0xRRGGBB for light/dark text boxes).
pub fn set_accent_pair(light: u32, dark: u32) {
    ACCENT_LIGHT.store(light, Ordering::Relaxed);
    ACCENT_DARK.store(dark, Ordering::Relaxed);
}

#[inline]
fn unpack_rgb(rgb: u32) -> (u8, u8, u8) {
    (
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

/// Default light-box ink accent (RightType Indigo).
pub const INK_ACCENT: (u8, u8, u8) = (0x2F, 0x45, 0xB5);

/// The ink for a text box of colour `background`: active template's dark-box
/// ink on a dark box, light-box ink on a light one.
pub fn accent_for(background: Option<(u8, u8, u8)>) -> (u8, u8, u8) {
    accent_for_tone(background, None)
}

fn accent_for_tone(background: Option<(u8, u8, u8)>, dark_surface: Option<bool>) -> (u8, u8, u8) {
    let dark = dark_surface.unwrap_or_else(|| match background {
        None => false,
        Some((r, g, b)) => (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000 < 128,
    });
    if dark {
        unpack_rgb(ACCENT_DARK.load(Ordering::Relaxed))
    } else {
        unpack_rgb(ACCENT_LIGHT.load(Ordering::Relaxed))
    }
}

/// 0.0 below `from`, 1.0 above `to`, smooth in between.
fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Compose the frame of an in-place `style` over the corrected word,
/// `elapsed_ms` after it started. `background` is the text box's colour
/// (used by the styles that hide the word) and `accent` the light the other
/// styles draw with. `None` once the style is over, for the chip (drawn by
/// [`compose_morph_frame`]), and for a zero size.
pub fn compose_effect_frame(
    style: InkStyle,
    width: i32,
    height: i32,
    background: (u8, u8, u8),
    accent: (u8, u8, u8),
    elapsed_ms: u64,
) -> Option<MorphBitmap> {
    if width < 1 || height < 1 || elapsed_ms >= style.duration_ms() {
        return None;
    }
    if style == InkStyle::Chip {
        return None;
    }
    if style == InkStyle::Grain {
        let (cover, revealing) = veil_phase(elapsed_ms)?;
        return compose_veil_frame(width, height, background, cover, revealing);
    }
    let t = elapsed_ms as f32 / style.duration_ms() as f32;
    let (w, h) = (width as f32, height as f32);
    let feather = veil_feather(height) as f32;
    let line_top = h - 3.0;
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let along = fx / w;
            let ends = (fx / feather).min((w - fx) / feather).clamp(0.0, 1.0);
            let (colour, a) = match style {
                InkStyle::Fade => (background, (1.0 - smooth(0.0, 1.0, t)) * ends),
                InkStyle::Wipe => {
                    // The soft edge starts left of the word and leaves on its right.
                    let edge = -0.25 + 1.3 * smooth(0.0, 1.0, t);
                    (background, smooth(edge, edge + 0.22, along) * ends)
                }
                InkStyle::Shine => {
                    let centre = -0.25 + 1.5 * smooth(0.0, 0.85, t);
                    let band = 1.0 - smooth(0.0, 0.2, (along - centre).abs());
                    // Softer towards the top and bottom of the line.
                    let body = smooth(0.0, 0.3, fy / h) * smooth(0.0, 0.3, (h - fy) / h);
                    (accent, 0.5 * band * body * (1.0 - smooth(0.8, 1.0, t)) * ends)
                }
                InkStyle::Underline => {
                    let drawn = smooth(0.0, 0.3, t);
                    let on_line = fy >= line_top && fy < line_top + 2.0;
                    let inside = fx >= feather && fx <= feather + (w - 2.0 * feather) * drawn;
                    let a = if on_line && inside { 0.9 } else { 0.0 };
                    (accent, a * (1.0 - smooth(0.7, 1.0, t)))
                }
                InkStyle::Highlight => (
                    accent,
                    0.3 * smooth(0.0, 0.1, t) * (1.0 - smooth(0.35, 1.0, t)) * ends,
                ),
                InkStyle::Grain | InkStyle::Chip => (background, 0.0),
            };
            let a = a.clamp(0.0, 1.0);
            let part = |c: u8| (c as f32 * a).round() as u32;
            pixels.push(
                ((a * 255.0).round() as u32) << 24
                    | part(colour.0) << 16
                    | part(colour.1) << 8
                    | part(colour.2),
            );
        }
    }
    Some(MorphBitmap {
        width,
        height,
        pixels,
    })
}

/// Static animation-off marker behind the corrected word: feathered ends at
/// `accent` 0.30 opacity (held `600 ms`, Spec 6.3).
pub fn compose_still_frame(width: i32, height: i32, accent: (u8, u8, u8)) -> Option<MorphBitmap> {
    if width < 1 || height < 1 {
        return None;
    }
    let feather = veil_feather(height) as f32;
    let w = width as f32;
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for _y in 0..height {
        for x in 0..width {
            let fx = x as f32 + 0.5;
            let ends = (fx / feather).min((w - fx) / feather).clamp(0.0, 1.0);
            let a = (0.3 * ends).clamp(0.0, 1.0);
            let part = |c: u8| (c as f32 * a).round() as u32;
            pixels.push(
                ((a * 255.0).round() as u32) << 24
                    | part(accent.0) << 16
                    | part(accent.1) << 8
                    | part(accent.2),
            );
        }
    }
    Some(MorphBitmap {
        width,
        height,
        pixels,
    })
}

/// How long the veil takes to cover the corrected word, in milliseconds.
pub const VEIL_COVER_MS: u64 = 60;

/// How long the veil stays whole before it dissolves, in milliseconds.
pub const VEIL_HOLD_MS: u64 = 30;

/// How long the veil takes to dissolve off the corrected word, in milliseconds.
pub const VEIL_REVEAL_MS: u64 = 320;

/// How much of the veil is there at `elapsed_ms`, and whether it is
/// dissolving away (`true`) or still gathering. `None` once it is over.
pub fn veil_phase(elapsed_ms: u64) -> Option<(f32, bool)> {
    if elapsed_ms < VEIL_COVER_MS {
        Some((elapsed_ms as f32 / VEIL_COVER_MS as f32, false))
    } else if elapsed_ms < VEIL_COVER_MS + VEIL_HOLD_MS {
        Some((1.0, false))
    } else if elapsed_ms < VEIL_COVER_MS + VEIL_HOLD_MS + VEIL_REVEAL_MS {
        let t = (elapsed_ms - VEIL_COVER_MS - VEIL_HOLD_MS) as f32 / VEIL_REVEAL_MS as f32;
        // Slow at both ends: the word forms at an even pace.
        Some((1.0 - t * t * (3.0 - 2.0 * t), true))
    } else {
        None
    }
}

/// How wide the veil's soft ends are, for a veil `height` pixels tall.
fn veil_feather(height: i32) -> i32 {
    (height as f32 * 0.3).clamp(3.0, 10.0).round() as i32
}

/// Smooth grain in 0.0..1.0 for the pixel at (`x`, `y`): the same every time.
fn grain(x: i32, y: i32) -> f32 {
    const CELL: i32 = 3;
    let corner = |cx: i32, cy: i32| -> f32 {
        let mut h = (cx as u32).wrapping_mul(0x9E37_79B1) ^ (cy as u32).wrapping_mul(0x85EB_CA77);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        (h & 0xFFFF) as f32 / 65535.0
    };
    let (cx, cy) = (x.div_euclid(CELL), y.div_euclid(CELL));
    let (fx, fy) = (
        x.rem_euclid(CELL) as f32 / CELL as f32,
        y.rem_euclid(CELL) as f32 / CELL as f32,
    );
    let top = corner(cx, cy) * (1.0 - fx) + corner(cx + 1, cy) * fx;
    let bottom = corner(cx, cy + 1) * (1.0 - fx) + corner(cx + 1, cy + 1) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// Compose the veil that lies over the corrected word in the app: a patch of
/// the text box's own background colour, `cover` (0.0 to 1.0) of it there.
/// It comes and goes grain by grain, left to right, so the word under it
/// looks dissolved and then formed again; its ends are feathered so the
/// words beside it are not cut.
pub fn compose_veil_frame(
    width: i32,
    height: i32,
    colour: (u8, u8, u8),
    cover: f32,
    revealing: bool,
) -> Option<MorphBitmap> {
    if width < 1 || height < 1 {
        return None;
    }
    let cover = cover.clamp(0.0, 1.0);
    let feather = veil_feather(height) as f32;
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let along = x as f32 / width.max(2) as f32;
            // Gathering runs left to right; dissolving clears the left first.
            let order = if revealing { 1.0 - along } else { along };
            let threshold = 0.6 * grain(x, y) + 0.4 * order;
            let there = ((cover * 1.25 - threshold) / 0.25).clamp(0.0, 1.0);
            let edge = ((x as f32 + 0.5) / feather)
                .min((width as f32 - x as f32 - 0.5) / feather)
                .clamp(0.0, 1.0);
            let a = there * edge;
            let part = |c: u8| (c as f32 * a).round() as u32;
            pixels.push(
                ((a * 255.0).round() as u32) << 24
                    | part(colour.0) << 16
                    | part(colour.1) << 8
                    | part(colour.2),
            );
        }
    }
    Some(MorphBitmap {
        width,
        height,
        pixels,
    })
}

/// Where the veil goes for a corrected word that ends at the cursor: its
/// left edge, top, width and height on screen. The width is estimated from
/// the word (RightType does not know the app's font), a little generous.
pub fn veil_rect(new_text: &str, metrics: MorphMetrics) -> (i32, i32, i32, i32) {
    let height = metrics.line_height.round().max(8.0) as i32 + 2;
    // A line is about 1.35 times its font's size.
    let font_px = metrics.line_height * 0.74;
    let word = platform::measure_text(new_text, font_px)
        .unwrap_or_else(|| compute_text_layout_bounds(new_text, font_px).width.round() as i32);
    // The feathered ends lie outside the word, so the whole word is veiled.
    let feather = veil_feather(height);
    let width = word + 2 * feather + 2;
    (
        metrics.caret_x - word - feather - 1,
        metrics.caret_y - 1,
        width,
        height,
    )
}

/// The veil being shown.
#[derive(Clone, Copy)]
struct Veil {
    started: std::time::Instant,
    rect: (i32, i32, i32, i32),
    colour: (u8, u8, u8),
    accent: (u8, u8, u8),
    style: InkStyle,
    /// Where the cursor was when the effect started (x, y).
    anchor: (i32, i32),
    still_presented: bool,
}

/// For this long after an effect starts, it grows with a cursor that is
/// still moving right: the last letters of a correction can land late.
pub const FOLLOW_MS: u64 = 80;

/// Represents virtual screen bounds across single or multi-monitor setups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl ScreenRect {
    /// Creates a new `ScreenRect`.
    #[inline]
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Clamps caret coordinates and line height safely within the screen bounds.
    pub fn clamp_metrics(&self, metrics: MorphMetrics) -> MorphMetrics {
        let max_x = self.x.saturating_add(self.width);
        let max_y = self.y.saturating_add(self.height);

        let clamped_x = metrics.caret_x.clamp(self.x, max_x);
        let clamped_y = metrics.caret_y.clamp(self.y, max_y);
        let clamped_lh = if metrics.line_height.is_nan() || metrics.line_height < 1.0 {
            1.0
        } else {
            metrics.line_height.clamp(1.0, 1024.0)
        };

        MorphMetrics {
            caret_x: clamped_x,
            caret_y: clamped_y,
            line_height: clamped_lh,
        }
    }
}

/// Returns the current virtual screen bounding rectangle.
pub fn get_virtual_screen_bounds() -> ScreenRect {
    platform::get_virtual_screen_bounds()
}

/// Internal state of the morph controller.
struct MorphState {
    status: MorphStatus,
    old_text: String,
    new_text: String,
    metrics: Option<MorphMetrics>,
    start_time: Option<std::time::Instant>,
    duration_ms: u64,
    /// The morph is over and the corrected word is still shown until then.
    linger_until: Option<std::time::Instant>,
    /// The in-place veil, while one is shown.
    veil: Option<Veil>,
}

impl Drop for MorphState {
    fn drop(&mut self) {
        self.old_text.zeroize();
        self.new_text.zeroize();
    }
}

/// Internal controller representation.
struct ControllerInner {
    state: Mutex<MorphState>,
    dcomp_supported: bool,
    dwrite_supported: bool,
    d2d_supported: bool,
    /// The overlay window while a morph is shown, else 0.
    hwnd: AtomicIsize,
    creator_tid: AtomicU32,
    window_lock: Mutex<()>,
    /// Windows has "Show animations" off: an effect is one still frame that
    /// appears and disappears.
    still: StillFlag,
}

impl ControllerInner {
    /// The overlay window, created if there is none.
    fn ensure_window(&self) -> isize {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            return hwnd;
        }
        let _guard = self.window_lock.lock().unwrap_or_else(|e| e.into_inner());
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            return hwnd;
        }
        let created = platform::create_overlay_window();
        if created != 0 {
            self.creator_tid
                .store(platform::current_thread_id(), Ordering::Release);
            self.hwnd.store(created, Ordering::Release);
        }
        created
    }

    fn close_window(&self) {
        let _guard = self.window_lock.lock().unwrap_or_else(|e| e.into_inner());
        let hwnd = self.hwnd.swap(0, Ordering::AcqRel);
        if hwnd != 0 {
            let creator = self.creator_tid.swap(0, Ordering::AcqRel);
            if creator != 0 && creator != platform::current_thread_id() {
                platform::close_overlay_window_async(hwnd);
            } else {
                platform::destroy_overlay_window(hwnd);
            }
        }
    }
}

impl Drop for ControllerInner {
    fn drop(&mut self) {
        self.close_window();
    }
}

/// Liquid-Ink overlay window and animation controller.
#[derive(Clone)]
pub struct LiquidInkController {
    inner: Arc<ControllerInner>,
}

impl LiquidInkController {
    /// A controller with no window yet: the overlay is created by
    /// [`Self::trigger_morph`], on the thread that calls it.
    pub fn new() -> Option<Self> {
        #[cfg(feature = "winos")]
        let d2d_supported = crate::d2d::init();
        #[cfg(not(feature = "winos"))]
        let d2d_supported = platform::probe_direct2d();
        #[cfg(feature = "winos")]
        let dwrite_supported = d2d_supported;
        #[cfg(not(feature = "winos"))]
        let dwrite_supported = platform::probe_direct_write();
        let dcomp_supported = platform::probe_direct_composition();
        let inner = ControllerInner {
            state: Mutex::new(MorphState {
                status: MorphStatus::Idle,
                old_text: String::with_capacity(64),
                new_text: String::with_capacity(64),
                metrics: None,
                start_time: None,
                duration_ms: MORPH_DURATION_MS,
                linger_until: None,
                veil: None,
            }),
            dcomp_supported,
            dwrite_supported,
            d2d_supported,
            hwnd: AtomicIsize::new(0),
            creator_tid: AtomicU32::new(0),
            window_lock: Mutex::new(()),
            still: StillFlag::new(false),
        };

        Some(Self {
            inner: Arc::new(inner),
        })
    }

    /// Triggers a glyph morph from `old_text` to `new_text` anchored at `metrics`.
    ///
    /// Rapid consecutive calls collapse atomically to the latest text and metrics.
    pub fn trigger_morph(&self, old_text: &str, new_text: &str, metrics: MorphMetrics) {
        let clamped = self.clamp_metrics(metrics);
        let still = self.inner.still.load(Ordering::Relaxed);
        if let Ok(mut state) = self.inner.state.lock() {
            state.old_text.zeroize();
            state.old_text.push_str(old_text);
            state.new_text.zeroize();
            state.new_text.push_str(new_text);
            state.metrics = Some(clamped);
            state.veil = None;
            if still {
                // No animation: the finished chip, for its linger time.
                state.status = MorphStatus::Idle;
                state.start_time = None;
                state.linger_until = Some(
                    std::time::Instant::now() + std::time::Duration::from_millis(LINGER_MS),
                );
            } else {
                state.status = MorphStatus::Active;
                state.start_time = Some(std::time::Instant::now());
                state.linger_until = None;
            }
        }

        // The first frame at once: the chip is up before the next tick.
        let hwnd = self.inner.ensure_window();
        let first = frame_time(InkStyle::Chip, 0, still)
            .map_or(0.0, |ms| ms as f32 / MORPH_DURATION_MS as f32);
        platform::render_layers(
            hwnd,
            old_text,
            new_text,
            clamped,
            morph_animation_frame(first),
        );
    }

    /// Cancels any in-flight morph animation and hides the overlay window.
    pub fn cancel(&self) {
        if let Ok(mut state) = self.inner.state.lock() {
            if state.status == MorphStatus::Active {
                state.status = MorphStatus::Cancelled;
                state.start_time = None;
            }
            state.old_text.zeroize();
            state.new_text.zeroize();
            state.linger_until = None;
            state.veil = None;
        }
        self.inner.close_window();
    }

    /// Returns the current lifecycle status of the morph animation.
    pub fn status(&self) -> MorphStatus {
        self.inner
            .state
            .lock()
            .map(|s| s.status)
            .unwrap_or(MorphStatus::Cancelled)
    }

    /// Deterministically advances the animation to `elapsed_ms` milliseconds,
    /// triggering rendering and auto-completing to `MorphStatus::Idle` when
    /// the duration (default: 65ms) has elapsed.
    pub fn tick_frame_at(&self, elapsed_ms: u64) -> MorphFrameValues {
        let mut state = match self.inner.state.lock() {
            Ok(guard) => guard,
            Err(_) => return morph_animation_frame(1.0),
        };

        if state.status != MorphStatus::Active {
            return morph_animation_frame(1.0);
        }

        let duration = state.duration_ms.max(1);
        let progress = elapsed_ms as f32 / duration as f32;
        let frame = morph_animation_frame(progress);

        if frame.is_complete {
            // The morph is over; the corrected word stays for LINGER_MS
            // (ended by `drive`, `cancel` or the next morph).
            state.status = MorphStatus::Idle;
            state.start_time = None;
            state.linger_until =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(LINGER_MS));
        }
        if let Some(metrics) = state.metrics {
            let old = state.old_text.clone();
            let new = state.new_text.clone();
            drop(state);
            let hwnd = self.inner.hwnd.load(Ordering::Acquire);
            platform::render_layers(hwnd, &old, &new, metrics, frame);
        }

        frame
    }

    /// Advances the animation frame based on the elapsed wall-clock time
    /// since `trigger_morph` was invoked, auto-completing to `MorphStatus::Idle`
    /// when the animation duration has passed.
    pub fn tick_frame(&self) -> MorphFrameValues {
        let elapsed_ms = match self.inner.state.lock() {
            Ok(state) => {
                if state.status != MorphStatus::Active {
                    return morph_animation_frame(1.0);
                }
                state
                    .start_time
                    .map(|st| st.elapsed().as_millis() as u64)
                    .unwrap_or(0)
            }
            Err(_) => return morph_animation_frame(1.0),
        };

        self.tick_frame_at(elapsed_ms)
    }

    /// Lay a veil over the corrected word, in the app's own text: the word
    /// ends at the cursor (`metrics`, read after the correction landed).
    /// The veil takes the colour found beside the cursor; where that cannot
    /// be read there is no veil and `false` is returned.
    pub fn trigger_veil(&self, new_text: &str, metrics: MorphMetrics) -> bool {
        let clamped = self.clamp_metrics(metrics);
        let Some(colour) = platform::background_beside(clamped) else {
            return false;
        };
        self.trigger_veil_with(new_text, clamped, colour);
        true
    }

    /// Show the correction of `new_text`, which ends at the cursor
    /// (`metrics`, read after the correction landed), in `style`, on the
    /// word itself. A style that hides the word falls back to
    /// [`InkStyle::Underline`] where the text box's colour cannot be read.
    /// `false` for the chip, which [`Self::trigger_morph`] draws.
    pub fn trigger_effect(&self, style: InkStyle, new_text: &str, metrics: MorphMetrics) -> bool {
        if style == InkStyle::Chip {
            return false;
        }
        self.trigger_effect_within(style, new_text, metrics, None)
    }

    /// [`Self::trigger_effect`], kept right of `left_limit` (the text box's
    /// left edge on screen) when one is given: the word's width is an
    /// estimate, and an effect must not spill outside the box.
    pub fn trigger_effect_within(
        &self,
        style: InkStyle,
        new_text: &str,
        metrics: MorphMetrics,
        left_limit: Option<i32>,
    ) -> bool {
        if style == InkStyle::Chip {
            return false;
        }
        let clamped = self.clamp_metrics(metrics);
        let (mut x, y, mut width, height) = veil_rect(new_text, clamped);
        if let Some(limit) = left_limit {
            if x < limit {
                width -= limit - x;
                x = limit;
            }
        }
        if width < 4 {
            return true;
        }
        self.start_effect(style, (x, y, width, height), clamped);
        true
    }

    /// Play `style` over the screen rectangle `rect` (left, top, width,
    /// height): how Settings shows what a style looks like. The chip is
    /// shown above the rectangle's right end.
    pub fn trigger_effect_in(&self, style: InkStyle, rect: (i32, i32, i32, i32)) {
        self.trigger_effect_in_tone(style, rect, None);
    }

    /// Variant of [`Self::trigger_effect_in`] with an explicit light/dark
    /// surface tone override (`Some(true)` = dark surface, `Some(false)` = light).
    pub fn trigger_effect_in_tone(
        &self,
        style: InkStyle,
        rect: (i32, i32, i32, i32),
        dark_surface: Option<bool>,
    ) {
        let (x, y, width, height) = rect;
        if width < 1 || height < 1 {
            return;
        }
        let metrics = self.clamp_metrics(MorphMetrics::new(x + width, y, height as f32));
        if style == InkStyle::Chip {
            self.trigger_morph("l;ylfu", "สวัสดี", metrics);
        } else {
            // The colour is read just inside the rectangle's right end.
            let caret_x = (x + width - 8).clamp(x, x + width - 1);
            let inside = MorphMetrics::new(caret_x, y, height as f32);
            self.start_effect_with_tone(style, rect, inside, dark_surface);
        }
    }

    /// Start `style` over `rect`, with the colours found beside `beside`.
    fn start_effect(&self, style: InkStyle, rect: (i32, i32, i32, i32), beside: MorphMetrics) {
        self.start_effect_with_tone(style, rect, beside, None);
    }

    fn start_effect_with_tone(
        &self,
        style: InkStyle,
        rect: (i32, i32, i32, i32),
        beside: MorphMetrics,
        dark_surface: Option<bool>,
    ) {
        let background = platform::background_beside(beside);
        let style = if style.hides_the_word() && background.is_none() {
            InkStyle::Underline
        } else {
            style
        };
        self.show_effect(Veil {
            started: std::time::Instant::now(),
            rect,
            colour: background.unwrap_or((0, 0, 0)),
            accent: accent_for_tone(background, dark_surface),
            style,
            anchor: (beside.caret_x, beside.caret_y),
            still_presented: false,
        });
    }

    /// [`Self::trigger_veil`] with the background colour given.
    pub fn trigger_veil_with(&self, new_text: &str, metrics: MorphMetrics, colour: (u8, u8, u8)) {
        self.trigger_effect_with(InkStyle::Grain, new_text, metrics, colour);
    }

    /// [`Self::trigger_effect`] with the style and background colour given.
    pub fn trigger_effect_with(
        &self,
        style: InkStyle,
        new_text: &str,
        metrics: MorphMetrics,
        colour: (u8, u8, u8),
    ) {
        self.show_effect(Veil {
            started: std::time::Instant::now(),
            rect: veil_rect(new_text, metrics),
            colour,
            accent: accent_for(Some(colour)),
            style,
            anchor: (metrics.caret_x, metrics.caret_y),
            still_presented: false,
        });
    }

    fn show_effect(&self, veil: Veil) {
        if let Ok(mut state) = self.inner.state.lock() {
            state.status = MorphStatus::Idle;
            state.start_time = None;
            state.linger_until = None;
            state.veil = Some(veil);
        }
        let hwnd = self.inner.ensure_window();
        // With animation off the first frame is the static marker, not t=0.
        let still = self.inner.still.load(Ordering::Relaxed);
        if let Some(ms) = frame_time(veil.style, 0, still) {
            if self.show_veil(hwnd, veil, ms, still) && still && veil.style != InkStyle::Chip {
                if let Ok(mut state) = self.inner.state.lock() {
                    if let Some(cur) = state.veil.as_mut() {
                        cur.still_presented = true;
                    }
                }
            }
        }
    }

    /// Draw the veil as it is `elapsed_ms` in. `false` once it is over.
    fn show_veil(&self, hwnd: isize, veil: Veil, elapsed_ms: u64, still: bool) -> bool {
        let (x, y, width, height) = veil.rect;
        let bmp = if still && veil.style != InkStyle::Chip {
            compose_still_frame(width, height, veil.accent)
        } else {
            #[cfg(feature = "winos")]
            {
                if let Some(d2d_bmp) = platform::compose_effect_d2d(
                    veil.style,
                    width,
                    height,
                    veil.colour,
                    veil.accent,
                    elapsed_ms,
                ) {
                    Some(d2d_bmp)
                } else {
                    compose_effect_frame(
                        veil.style,
                        width,
                        height,
                        veil.colour,
                        veil.accent,
                        elapsed_ms,
                    )
                }
            }
            #[cfg(not(feature = "winos"))]
            compose_effect_frame(
                veil.style,
                width,
                height,
                veil.colour,
                veil.accent,
                elapsed_ms,
            )
        };
        match bmp {
            Some(bitmap) => {
                platform::present(hwnd, &bitmap, x, y);
                true
            }
            None => false,
        }
    }

    /// The cursor is now at `metrics`: early in an in-place effect, a cursor
    /// that moved right on the same line takes the effect's right end with
    /// it. `true` when the effect grew.
    pub fn follow_caret(&self, metrics: MorphMetrics) -> bool {
        let elapsed = self
            .inner
            .state
            .lock()
            .ok()
            .and_then(|s| s.veil.map(|v| v.started.elapsed().as_millis() as u64));
        elapsed.is_some_and(|ms| self.follow_caret_at(metrics, ms))
    }

    /// [`Self::follow_caret`] with the effect's age given.
    pub fn follow_caret_at(&self, metrics: MorphMetrics, elapsed_ms: u64) -> bool {
        let Ok(mut state) = self.inner.state.lock() else {
            return false;
        };
        let Some(veil) = state.veil.as_mut() else {
            return false;
        };
        let moved = metrics.caret_x - veil.anchor.0;
        if elapsed_ms > FOLLOW_MS
            || (metrics.caret_y - veil.anchor.1).abs() > 2
            || !(1..=400).contains(&moved)
        {
            return false;
        }
        veil.rect.2 += moved;
        veil.anchor.0 = metrics.caret_x;
        true
    }

    /// With `still`, an effect does not animate: one frame of it shows for
    /// the style's time, then it is gone (Windows' "Show animations" off).
    pub fn set_still(&self, still: bool) {
        self.inner.still.store(still, Ordering::Relaxed);
    }

    /// Whether the overlay still needs [`Self::drive`] calls.
    pub fn needs_frames(&self) -> bool {
        self.inner
            .state
            .lock()
            .map(|s| {
                s.status == MorphStatus::Active || s.linger_until.is_some() || s.veil.is_some()
            })
            .unwrap_or(false)
    }

    /// Advance the overlay: the next frame of a morph, then the linger and
    /// its fade, then closing the window. Call it from the thread that
    /// called [`Self::trigger_morph`], in a loop, until it returns `false`.
    pub fn drive(&self) -> bool {
        let hwnd = self.inner.hwnd.load(Ordering::Acquire);
        platform::pump_messages(hwnd);
        let veil = self.inner.state.lock().ok().and_then(|s| s.veil);
        if let Some(veil) = veil {
            let elapsed = veil.started.elapsed().as_millis() as u64;
            let still = self.inner.still.load(Ordering::Relaxed);
            if let Some(ms) = frame_time(veil.style, elapsed, still) {
                if still && veil.style != InkStyle::Chip && veil.still_presented {
                    platform::flush_dwm();
                    return true;
                }
                if self.show_veil(hwnd, veil, ms, still) {
                    if still && veil.style != InkStyle::Chip && !veil.still_presented {
                        if let Ok(mut state) = self.inner.state.lock() {
                            if let Some(cur) = state.veil.as_mut() {
                                cur.still_presented = true;
                            }
                        }
                    }
                    return true;
                }
            }
            if let Ok(mut state) = self.inner.state.lock() {
                state.veil = None;
            }
            self.inner.close_window();
            return false;
        }
        if self.status() == MorphStatus::Active {
            self.tick_frame();
            return true;
        }
        let left = match self.inner.state.lock() {
            Ok(mut state) => match state.linger_until {
                Some(until) => {
                    let left = until.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        state.linger_until = None;
                        state.old_text.zeroize();
                        state.new_text.zeroize();
                    }
                    left
                }
                None => return false,
            },
            Err(_) => return false,
        };
        if left.is_zero() {
            self.inner.close_window();
            return false;
        }
        let left_ms = left.as_millis() as u64;
        // With animation off the chip stays as it is and goes: no fade.
        if left_ms < FADE_OUT_MS && !self.inner.still.load(Ordering::Relaxed) {
            platform::set_window_alpha(hwnd, (left_ms * 255 / FADE_OUT_MS) as u8);
        }
        platform::flush_dwm();
        true
    }

    /// Whether the overlay window exists and is shown.
    pub fn overlay_visible(&self) -> bool {
        platform::window_visible(self.inner.hwnd.load(Ordering::Acquire))
    }

    /// The overlay window's size on screen, when it exists.
    pub fn overlay_size(&self) -> Option<(i32, i32)> {
        platform::window_size(self.inner.hwnd.load(Ordering::Acquire))
    }

    /// Computes layout bounds for the current old and new text if a morph is active or configured.
    pub fn compute_layout(&self) -> Option<(TextLayoutBounds, TextLayoutBounds)> {
        let state = self.inner.state.lock().ok()?;
        let metrics = state.metrics?;
        let old_bounds = compute_text_layout_bounds(&state.old_text, metrics.line_height);
        let new_bounds = compute_text_layout_bounds(&state.new_text, metrics.line_height);
        Some((old_bounds, new_bounds))
    }

    /// Updates the caret position during an active morph.
    ///
    /// If the caret jumps more than [`CARET_JUMP_THRESHOLD_PX`] (50px),
    /// the morph is automatically cancelled and `false` is returned.
    pub fn update_caret(&self, metrics: MorphMetrics) -> bool {
        let mut state = match self.inner.state.lock() {
            Ok(guard) => guard,
            Err(_) => return false,
        };

        if state.status != MorphStatus::Active {
            return false;
        }

        if let Some(prev) = state.metrics {
            let dist = prev.distance_to(&metrics);
            if dist > CARET_JUMP_THRESHOLD_PX {
                state.status = MorphStatus::Cancelled;
                state.start_time = None;
                state.linger_until = None;
                drop(state);
                self.inner.close_window();
                return false;
            }
        }

        let clamped = self.clamp_metrics(metrics);
        state.metrics = Some(clamped);
        true
    }

    /// Handles loss of window focus or blur by immediately cancelling active morphs.
    pub fn on_active_window_blur(&self) {
        self.cancel();
    }

    /// Clamps input metrics safely to the current virtual screen bounding rectangle.
    pub fn clamp_metrics(&self, metrics: MorphMetrics) -> MorphMetrics {
        get_virtual_screen_bounds().clamp_metrics(metrics)
    }

    /// Returns `true` if DirectComposition hardware acceleration is supported in this environment.
    pub fn is_direct_composition_supported(&self) -> bool {
        self.inner.dcomp_supported
    }

    /// Returns `true` if DirectWrite text layout is supported in this environment.
    pub fn is_direct_write_supported(&self) -> bool {
        self.inner.dwrite_supported
    }

    /// Returns `true` if Direct2D hardware rendering is supported in this environment.
    pub fn is_direct2d_supported(&self) -> bool {
        self.inner.d2d_supported
    }

    /// Returns the animation duration in milliseconds (default: 65ms).
    pub fn duration_ms(&self) -> u64 {
        self.inner
            .state
            .lock()
            .map(|s| s.duration_ms)
            .unwrap_or(MORPH_DURATION_MS)
    }

    /// Sets the animation duration in milliseconds.
    pub fn set_duration_ms(&self, ms: u64) {
        if let Ok(mut state) = self.inner.state.lock() {
            state.duration_ms = ms;
        }
    }

    /// Returns the Win32 extended window style flags used for the overlay.
    pub fn window_ex_flags(&self) -> u32 {
        LIQUID_INK_WINDOW_EX_FLAGS
    }

    /// The overlay's native window handle, or 0 while no morph is shown.
    pub fn window_handle(&self) -> isize {
        self.inner.hwnd.load(Ordering::Acquire)
    }

    /// Returns the current cached morph metrics, if any.
    pub fn current_metrics(&self) -> Option<MorphMetrics> {
        self.inner.state.lock().ok().and_then(|s| s.metrics)
    }
}

// ---------------------------------------------------------------------------
// Windows Platform Implementation
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[allow(clippy::upper_case_acronyms, non_camel_case_types)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    type HWND = *mut c_void;
    type HINSTANCE = *mut c_void;
    type HICON = *mut c_void;
    type HCURSOR = *mut c_void;
    type HBRUSH = *mut c_void;
    type HMENU = *mut c_void;
    type LRESULT = isize;
    type WPARAM = usize;
    type LPARAM = isize;

    #[repr(C)]
    struct WNDCLASSEXW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: HINSTANCE,
        h_icon: HICON,
        h_cursor: HCURSOR,
        hbr_background: HBRUSH,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: HICON,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: HWND,
            h_menu: HMENU,
            h_instance: HINSTANCE,
            lp_param: *mut c_void,
        ) -> HWND;
        fn DestroyWindow(h_wnd: HWND) -> i32;
        fn DefWindowProcW(h_wnd: HWND, msg: u32, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
        fn GetSystemMetrics(n_index: i32) -> i32;
        fn ShowWindow(h_wnd: HWND, n_cmd_show: i32) -> i32;
        fn IsWindowVisible(h_wnd: HWND) -> i32;
        fn GetDC(h_wnd: HWND) -> *mut c_void;
        fn ReleaseDC(h_wnd: HWND, hdc: *mut c_void) -> i32;
        fn GetWindowRect(h_wnd: HWND, rect: *mut RECT) -> i32;
        fn UpdateLayeredWindow(
            h_wnd: HWND,
            hdc_dst: *mut c_void,
            ppt_dst: *const POINT,
            psize: *const SIZE,
            hdc_src: *mut c_void,
            ppt_src: *const POINT,
            cr_key: u32,
            pblend: *const BLENDFUNCTION,
            dw_flags: u32,
        ) -> i32;
        fn PeekMessageW(msg: *mut MSG, h_wnd: HWND, min: u32, max: u32, remove: u32) -> i32;
        fn DispatchMessageW(msg: *const MSG) -> LRESULT;
        fn PostMessageW(h_wnd: HWND, msg: u32, w_param: WPARAM, l_param: LPARAM) -> i32;
        fn SetWindowDisplayAffinity(h_wnd: HWND, dw_affinity: u32) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateDIBSection(
            hdc: *mut c_void,
            info: *const BITMAPINFOHEADER,
            usage: u32,
            bits: *mut *mut c_void,
            section: *mut c_void,
            offset: u32,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, object: *mut c_void) -> *mut c_void;
        fn DeleteObject(object: *mut c_void) -> i32;
        #[allow(clippy::too_many_arguments)]
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike_out: u32,
            char_set: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face: *const u16,
        ) -> *mut c_void;
        fn SetTextColor(hdc: *mut c_void, colour: u32) -> u32;
        fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
        fn TextOutW(hdc: *mut c_void, x: i32, y: i32, text: *const u16, len: i32) -> i32;
        fn GetTextExtentPoint32W(
            hdc: *mut c_void,
            text: *const u16,
            len: i32,
            size: *mut SIZE,
        ) -> i32;
        fn GdiFlush() -> i32;
        fn BitBlt(
            hdc_dest: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: *mut c_void,
            x1: i32,
            y1: i32,
            rop: u32,
        ) -> i32;
    }
    const SRCCOPY: u32 = 0x00CC_0020;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SIZE {
        cx: i32,
        cy: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct MSG {
        hwnd: HWND,
        message: u32,
        w_param: WPARAM,
        l_param: LPARAM,
        time: u32,
        pt: POINT,
    }

    #[repr(C)]
    struct BLENDFUNCTION {
        blend_op: u8,
        blend_flags: u8,
        source_constant_alpha: u8,
        alpha_format: u8,
    }

    #[repr(C)]
    #[derive(Default)]
    struct BITMAPINFOHEADER {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels_per_meter: i32,
        y_pels_per_meter: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> HINSTANCE;
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
        fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
        fn GetCurrentThreadId() -> u32;
    }

    const WM_CLOSE: u32 = 0x0010;

    const WS_POPUP: u32 = 0x8000_0000;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const ULW_ALPHA: u32 = 2;
    const AC_SRC_ALPHA: u8 = 1;
    const PM_REMOVE: u32 = 1;
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;

    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;
    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;

    static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);
    const CLASS_NAME: &[u16] = &[
        b'R' as u16, b'i' as u16, b'g' as u16, b'h' as u16, b't' as u16, b'T' as u16,
        b'y' as u16, b'p' as u16, b'e' as u16, b'L' as u16, b'i' as u16, b'q' as u16,
        b'u' as u16, b'i' as u16, b'd' as u16, b'I' as u16, b'n' as u16, b'k' as u16,
        0,
    ];

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_CLOSE {
            DestroyWindow(hwnd);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn ensure_window_class(h_instance: HINSTANCE) {
        if !CLASS_REGISTERED.load(Ordering::Acquire) {
            let wc = WNDCLASSEXW {
                cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfn_wnd_proc: overlay_wnd_proc,
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance,
                h_icon: std::ptr::null_mut(),
                h_cursor: std::ptr::null_mut(),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: CLASS_NAME.as_ptr(),
                h_icon_sm: std::ptr::null_mut(),
            };
            unsafe {
                let _ = RegisterClassExW(&wc);
            }
            CLASS_REGISTERED.store(true, Ordering::Release);
        }
    }

    pub fn get_virtual_screen_bounds() -> ScreenRect {
        unsafe {
            let mut x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let mut y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let mut w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let mut h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            if w <= 0 || h <= 0 {
                x = 0;
                y = 0;
                w = GetSystemMetrics(SM_CXSCREEN);
                h = GetSystemMetrics(SM_CYSCREEN);
            }
            if w <= 0 {
                w = 1920;
            }
            if h <= 0 {
                h = 1080;
            }
            ScreenRect::new(x, y, w, h)
        }
    }

    pub fn probe_direct_composition() -> bool {
        static DCOMP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *DCOMP.get_or_init(|| {
            let dcomp_dll: [u16; 10] = [
                b'd' as u16, b'c' as u16, b'o' as u16, b'm' as u16, b'p' as u16, b'.' as u16,
                b'd' as u16, b'l' as u16, b'l' as u16, 0,
            ];
            unsafe {
                let hmod = LoadLibraryW(dcomp_dll.as_ptr());
                if hmod.is_null() {
                    return false;
                }
                let proc_name = b"DCompositionCreateDevice\0";
                let pfn = GetProcAddress(hmod, proc_name.as_ptr());
                let available = !pfn.is_null();
                FreeLibrary(hmod);
                available
            }
        })
    }

    #[allow(dead_code)]
    pub fn probe_direct_write() -> bool {
        #[cfg(feature = "winos")]
        {
            crate::d2d::init()
        }
        #[cfg(not(feature = "winos"))]
        {
            false
        }
    }

    #[allow(dead_code)]
    pub fn probe_direct2d() -> bool {
        #[cfg(feature = "winos")]
        {
            crate::d2d::init()
        }
        #[cfg(not(feature = "winos"))]
        {
            false
        }
    }

    pub fn create_overlay_window() -> isize {
        unsafe {
            let h_instance = GetModuleHandleW(std::ptr::null());
            ensure_window_class(h_instance);

            let hwnd = CreateWindowExW(
                LIQUID_INK_WINDOW_EX_FLAGS,
                CLASS_NAME.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                h_instance,
                std::ptr::null_mut(),
            );
            let allow_capture =
                cfg!(debug_assertions) && std::env::var_os("RIGHTTYPE_CAPTURE_OVERLAY").is_some();
            if !hwnd.is_null() && !allow_capture {
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            }

            hwnd as isize
        }
    }

    pub fn destroy_overlay_window(hwnd: isize) {
        if hwnd != 0 {
            unsafe {
                DestroyWindow(hwnd as HWND);
            }
        }
    }

    pub fn current_thread_id() -> u32 {
        unsafe { GetCurrentThreadId() }
    }

    pub fn close_overlay_window_async(hwnd: isize) {
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
            }
        }
    }

    pub fn compute_text_layout_bounds(text: &str, font_size: f32) -> TextLayoutBounds {
        if text.is_empty() {
            return TextLayoutBounds::new(0.0, 0.0);
        }
        let height = font_size * 1.25;
        let mut width = 0.0f32;
        for c in text.chars() {
            // Thai combining vowels and tone marks have zero horizontal advance
            let is_thai_combining = matches!(
                c,
                '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}'
            );
            if is_thai_combining {
                continue;
            }
            if c.is_ascii_uppercase() {
                width += font_size * 0.65;
            } else if c.is_ascii_graphic() || c.is_ascii_whitespace() {
                width += font_size * 0.55;
            } else {
                width += font_size * 0.60;
            }
        }
        TextLayoutBounds::new(width, height)
    }

    pub fn flush_dwm() {
        static DWM_FLUSH: std::sync::OnceLock<Option<unsafe extern "system" fn() -> i32>> =
            std::sync::OnceLock::new();
        let pfn = *DWM_FLUSH.get_or_init(|| {
            let dwmapi_dll: [u16; 11] = [
                b'd' as u16, b'w' as u16, b'm' as u16, b'a' as u16, b'p' as u16, b'i' as u16,
                b'.' as u16, b'd' as u16, b'l' as u16, b'l' as u16, 0,
            ];
            unsafe {
                let hmod = LoadLibraryW(dwmapi_dll.as_ptr());
                if hmod.is_null() {
                    return None;
                }
                let proc_name = b"DwmFlush\0";
                let sym = GetProcAddress(hmod, proc_name.as_ptr());
                if sym.is_null() {
                    None
                } else {
                    Some(std::mem::transmute::<
                        *mut c_void,
                        unsafe extern "system" fn() -> i32,
                    >(sym))
                }
            }
        });
        let flushed = match pfn {
            Some(dwm_flush) => unsafe { dwm_flush() == 0 },
            None => false,
        };
        if !flushed {
            std::thread::sleep(std::time::Duration::from_millis(7));
        }
    }

    /// Process this thread's pending window messages (the overlay's owner
    /// must, or other programs' broadcasts wait on it).
    pub fn pump_messages(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
    }

    /// Fade the whole window to `alpha` without redrawing it.
    pub fn set_window_alpha(hwnd: isize, alpha: u8) {
        if hwnd == 0 {
            return;
        }
        let blend = BLENDFUNCTION {
            blend_op: 0,
            blend_flags: 0,
            source_constant_alpha: alpha,
            alpha_format: AC_SRC_ALPHA,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd as HWND,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
                &blend,
                ULW_ALPHA,
            );
        }
    }

    pub fn window_visible(hwnd: isize) -> bool {
        hwnd != 0 && unsafe { IsWindowVisible(hwnd as HWND) } != 0
    }

    pub fn window_size(hwnd: isize) -> Option<(i32, i32)> {
        if hwnd == 0 {
            return None;
        }
        let mut rect = RECT::default();
        (unsafe { GetWindowRect(hwnd as HWND, &mut rect) } != 0)
            .then(|| (rect.right - rect.left, rect.bottom - rect.top))
    }

    /// A memory DC with a top-down 32-bit bitmap selected into it.
    struct Canvas {
        dc: *mut c_void,
        bitmap: *mut c_void,
        previous: *mut c_void,
        bits: *mut u32,
        width: i32,
        height: i32,
    }

    impl Canvas {
        fn new(width: i32, height: i32) -> Option<Self> {
            unsafe {
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                if dc.is_null() {
                    return None;
                }
                let info = BITMAPINFOHEADER {
                    size: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    width,
                    height: -height,
                    planes: 1,
                    bit_count: 32,
                    ..Default::default()
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bitmap =
                    CreateDIBSection(dc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let previous = SelectObject(dc, bitmap);
                Some(Self {
                    dc,
                    bitmap,
                    previous,
                    bits: bits.cast(),
                    width,
                    height,
                })
            }
        }

        fn pixels(&mut self) -> &mut [u32] {
            unsafe {
                GdiFlush();
                std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize)
            }
        }
    }

    impl Drop for Canvas {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.previous);
                DeleteObject(self.bitmap);
                DeleteDC(self.dc);
            }
        }
    }

    /// The chip's font: Leelawadee UI has both Thai and Latin.
    const FACE: &[u16] = &[
        b'L' as u16, b'e' as u16, b'e' as u16, b'l' as u16, b'a' as u16, b'w' as u16,
        b'a' as u16, b'd' as u16, b'e' as u16, b'e' as u16, b' ' as u16, b'U' as u16,
        b'I' as u16, 0,
    ];
    const ANTIALIASED_QUALITY: u32 = 4;
    const DEFAULT_CHARSET: u32 = 1;
    const TRANSPARENT: i32 = 1;
    /// The chip (dark, nearly opaque), the word as typed, the corrected word.
    const CHIP: (f32, f32, f32, f32) = (32.0, 32.0, 36.0, 0.93);
    const OLD_INK: (f32, f32, f32) = (176.0, 176.0, 184.0);
    const NEW_INK: (f32, f32, f32) = (255.0, 255.0, 255.0);
    const MAX_WIDTH: i32 = 640;

    /// How much of each pixel `text` covers (0-255) when drawn at (`x`, `y`).
    fn coverage(canvas: &mut Canvas, font: *mut c_void, text: &[u16], x: i32, y: i32) -> Vec<u8> {
        canvas.pixels().fill(0);
        if text.is_empty() {
            return vec![0; canvas.pixels().len()];
        }
        unsafe {
            let previous = SelectObject(canvas.dc, font);
            SetBkMode(canvas.dc, TRANSPARENT);
            SetTextColor(canvas.dc, 0x00FF_FFFF);
            TextOutW(canvas.dc, x, y, text.as_ptr(), text.len() as i32);
            SelectObject(canvas.dc, previous);
        }
        canvas.pixels().iter().map(|p| (*p & 0xFF) as u8).collect()
    }

    pub fn compose(
        old_text: &str,
        new_text: &str,
        line_height: f32,
        frame: MorphFrameValues,
    ) -> Option<MorphBitmap> {
        if old_text.is_empty() && new_text.is_empty() {
            return None;
        }
        #[cfg(feature = "winos")]
        if let Some(bmp) = compose_chip_d2d(old_text, new_text, line_height, frame) {
            return Some(bmp);
        }
        let mut old: Vec<u16> = old_text.encode_utf16().collect();
        let mut new: Vec<u16> = new_text.encode_utf16().collect();
        let px = (line_height * 0.8).clamp(13.0, 36.0).round() as i32;
        unsafe {
            let font = CreateFontW(
                -px,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                0,
                0,
                ANTIALIASED_QUALITY,
                0,
                FACE.as_ptr(),
            );
            if font.is_null() {
                old.zeroize();
                new.zeroize();
                return None;
            }
            let composed = compose_with(font, &old, &new, px, frame);
            DeleteObject(font);
            old.zeroize();
            new.zeroize();
            composed
        }
    }

    #[cfg(feature = "winos")]
    fn compose_chip_d2d(
        old_text: &str,
        new_text: &str,
        line_height: f32,
        frame: MorphFrameValues,
    ) -> Option<MorphBitmap> {
        use crate::d2d::{measure_text as dw_measure, Align, FontFace, LayeredD2d, VAlign};

        let px_f = (line_height * 0.8).clamp(13.0, 36.0);
        let px = px_f.round() as i32;
        let (ow, oh) = if old_text.is_empty() {
            (0.0, 0.0)
        } else {
            dw_measure(old_text, px_f, FontFace::Body, MAX_WIDTH as f32, false)
        };
        let (nw, nh) = if new_text.is_empty() {
            (0.0, 0.0)
        } else {
            dw_measure(new_text, px_f, FontFace::BodyBold, MAX_WIDTH as f32, false)
        };
        let pad_x = (px / 2).max(6);
        let pad_y = (px / 4).max(3);
        let text_h = oh.max(nh).ceil() as i32;
        let text_h = text_h.max(px);
        let width = (ow.max(nw).ceil() as i32 + 2 * pad_x).clamp(2 * pad_x + 1, MAX_WIDTH);
        let height = text_h + 2 * pad_y + 4;
        let radius = (height as f32 / 3.0).min(10.0);

        thread_local! {
            static CHIP_SURF: std::cell::RefCell<Option<LayeredD2d>> =
                const { std::cell::RefCell::new(None) };
        }

        CHIP_SURF.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                *slot = LayeredD2d::new(width, height);
            }
            let surf = slot.as_mut()?;
            if !surf.resize(width, height) {
                return None;
            }
            let mut canvas = surf.begin(true)?;
            // Edge-to-edge rounded chip (#202024 @ 93% alpha) with crisp 1px rim border.
            canvas.fill_and_stroke_round(
                0.0,
                0.0,
                width as f32,
                height as f32,
                radius,
                0x202024,
                237,
                0x3E3E46,
                195,
                1.0,
            );
            let inner_x = pad_x as f32;
            let inner_w = (width - 2 * pad_x).max(1) as f32;
            canvas.push_clip(inner_x - 1.0, 1.0, inner_w + 2.0, (height - 2) as f32);
            let old_a = (frame.old_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if !old_text.is_empty() && old_a > 2 {
                canvas.draw_text(
                    old_text,
                    inner_x,
                    frame.old_y_offset,
                    inner_w,
                    height as f32,
                    px_f,
                    FontFace::Body,
                    0xB0B0B8,
                    old_a,
                    Align::Center,
                    VAlign::Center,
                    false,
                    true,
                );
            }
            let new_a = (frame.new_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if !new_text.is_empty() && new_a > 2 {
                canvas.draw_text(
                    new_text,
                    inner_x,
                    frame.new_y_offset,
                    inner_w,
                    height as f32,
                    px_f,
                    FontFace::BodyBold,
                    0xFFFFFF,
                    new_a,
                    Align::Center,
                    VAlign::Center,
                    false,
                    true,
                );
            }
            canvas.pop_clip();
            if !canvas.finish() {
                return None;
            }
            unsafe {
                GdiFlush();
            }
            Some(MorphBitmap {
                width,
                height,
                pixels: surf.pixels().to_vec(),
            })
        })
    }

    #[cfg(feature = "winos")]
    pub fn compose_effect_d2d(
        style: InkStyle,
        width: i32,
        height: i32,
        _colour: (u8, u8, u8),
        accent: (u8, u8, u8),
        elapsed_ms: u64,
    ) -> Option<MorphBitmap> {
        use crate::d2d::LayeredD2d;

        if width < 1 || height < 1 {
            return None;
        }
        let dur = style.duration_ms();
        if elapsed_ms >= dur {
            return None;
        }
        if !matches!(
            style,
            InkStyle::Underline | InkStyle::Highlight | InkStyle::Shine
        ) {
            return None;
        }
        let accent_rgb = ((accent.0 as u32) << 16) | ((accent.1 as u32) << 8) | accent.2 as u32;
        let t = (elapsed_ms as f32 / dur.max(1) as f32).clamp(0.0, 1.0);

        thread_local! {
            static EFF_SURF: std::cell::RefCell<Option<LayeredD2d>> =
                const { std::cell::RefCell::new(None) };
        }
        EFF_SURF.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                *slot = LayeredD2d::new(width, height);
            }
            let surf = slot.as_mut()?;
            if !surf.resize(width, height) {
                return None;
            }
            let mut canvas = surf.begin(true)?;
            let wf = width as f32;
            let hf = height as f32;
            match style {
                InkStyle::Underline => {
                    let ease_in = crate::liquid_ink::cubic_bezier_ease_out((t / 0.14).clamp(0.0, 1.0));
                    let fade_out = 1.0 - ((t - 0.18) / 0.82).clamp(0.0, 1.0).powi(2);
                    let a = (ease_in * fade_out * 225.0).round().clamp(0.0, 255.0) as u8;
                    if a > 1 {
                        let pad = 2.0f32.min(wf * 0.1);
                        let line_w = ((wf - pad * 2.0) * ease_in).max(4.0);
                        let bar_h = (hf * 0.12).clamp(2.5, 4.5);
                        let y = hf - bar_h - 1.5;
                        canvas.fill_round(pad, y, line_w, bar_h, bar_h * 0.5, accent_rgb, a);
                    }
                }
                InkStyle::Highlight => {
                    let ease_in = crate::liquid_ink::cubic_bezier_ease_out((t / 0.18).clamp(0.0, 1.0));
                    let fade_out = 1.0 - ((t - 0.25) / 0.75).clamp(0.0, 1.0).powi(2);
                    let a = (ease_in * fade_out * 92.0).round().clamp(0.0, 255.0) as u8;
                    if a > 1 {
                        canvas.fill_round(0.0, 1.0, wf, (hf - 2.0).max(4.0), (hf * 0.22).min(7.0), accent_rgb, a);
                    }
                }
                InkStyle::Shine => {
                    let cx_frac = -0.25 + t * 1.5;
                    let half = 0.28f32;
                    let peak = (1.0 - (2.0 * t - 1.0).powi(2)).clamp(0.15, 1.0);
                    let max_a = (132.0 * peak).round().clamp(0.0, 140.0) as u8;
                    canvas.fill_round_linear_gradient(
                        0.0,
                        1.0,
                        wf,
                        (hf - 2.0).max(4.0),
                        (hf * 0.22).min(7.0),
                        (cx_frac - half, 0.0),
                        (cx_frac + half, 0.32),
                        &[
                            (0.0, accent_rgb, 0),
                            (0.35, accent_rgb, max_a / 2),
                            (0.5, accent_rgb, max_a),
                            (0.65, accent_rgb, max_a / 2),
                            (1.0, accent_rgb, 0),
                        ],
                    );
                }
                _ => {}
            }
            if !canvas.finish() {
                return None;
            }
            unsafe {
                GdiFlush();
            }
            Some(MorphBitmap {
                width,
                height,
                pixels: surf.pixels().to_vec(),
            })
        })
    }

    unsafe fn compose_with(
        font: *mut c_void,
        old: &[u16],
        new: &[u16],
        px: i32,
        frame: MorphFrameValues,
    ) -> Option<MorphBitmap> {
        // Measure both words with the font.
        let mut probe = Canvas::new(1, 1)?;
        let previous = SelectObject(probe.dc, font);
        let mut old_size = SIZE::default();
        let mut new_size = SIZE::default();
        if !old.is_empty() {
            GetTextExtentPoint32W(probe.dc, old.as_ptr(), old.len() as i32, &mut old_size);
        }
        if !new.is_empty() {
            GetTextExtentPoint32W(probe.dc, new.as_ptr(), new.len() as i32, &mut new_size);
        }
        SelectObject(probe.dc, previous);
        let _ = probe.pixels();
        drop(probe);

        let pad_x = (px / 2).max(6);
        let pad_y = (px / 4).max(3);
        // 2 px of room above and below for the drift.
        let text_h = old_size.cy.max(new_size.cy).max(px);
        let width = (old_size.cx.max(new_size.cx) + 2 * pad_x).clamp(2 * pad_x + 1, MAX_WIDTH);
        let height = text_h + 2 * pad_y + 4;
        let top = pad_y + 2;

        let mut canvas = Canvas::new(width, height)?;
        let mut old_cov = coverage(
            &mut canvas,
            font,
            old,
            pad_x,
            top + frame.old_y_offset.round() as i32,
        );
        let mut new_cov = coverage(
            &mut canvas,
            font,
            new,
            pad_x,
            top + frame.new_y_offset.round() as i32,
        );

        let radius = (height as f32 / 3.0).min(10.0);
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let i = (y * width + x) as usize;
                // The chip, with rounded corners.
                let mask = corner_mask(x, y, width, height, radius);
                let mut a = CHIP.3 * mask;
                let (mut r, mut g, mut b) = (CHIP.0 * a, CHIP.1 * a, CHIP.2 * a);
                for (cov, ink, alpha) in [
                    (old_cov[i], OLD_INK, frame.old_alpha),
                    (new_cov[i], NEW_INK, frame.new_alpha),
                ] {
                    let c = cov as f32 / 255.0 * alpha.clamp(0.0, 1.0) * mask;
                    r = ink.0 * c + r * (1.0 - c);
                    g = ink.1 * c + g * (1.0 - c);
                    b = ink.2 * c + b * (1.0 - c);
                    a = c + a * (1.0 - c);
                }
                let byte = |v: f32| v.round().clamp(0.0, 255.0) as u32;
                pixels.push(byte(a * 255.0) << 24 | byte(r) << 16 | byte(g) << 8 | byte(b));
            }
        }
        old_cov.zeroize();
        new_cov.zeroize();
        Some(MorphBitmap {
            width,
            height,
            pixels,
        })
    }

    /// 1.0 inside the rounded rectangle, 0.0 outside, in between on its edge.
    fn corner_mask(x: i32, y: i32, width: i32, height: i32, radius: f32) -> f32 {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let cx = fx.clamp(radius, width as f32 - radius);
        let cy = fy.clamp(radius, height as f32 - radius);
        let distance = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
        (radius + 0.5 - distance).clamp(0.0, 1.0)
    }

    /// Compose the frame and, when there is a window, show it just above the
    /// cursor (below it when there is no room), its right edge at the cursor.
    pub fn render_layers(
        hwnd: isize,
        old_text: &str,
        new_text: &str,
        metrics: MorphMetrics,
        frame: MorphFrameValues,
    ) {
        let Some(bitmap) = compose(old_text, new_text, metrics.line_height, frame) else {
            return;
        };
        if hwnd == 0 {
            return;
        }
        let screen = get_virtual_screen_bounds();
        let gap = 4;
        let mut x = metrics.caret_x - bitmap.width;
        let mut y = metrics.caret_y - bitmap.height - gap;
        if y < screen.y {
            y = metrics.caret_y + metrics.line_height.round() as i32 + gap;
        }
        x = x.clamp(
            screen.x,
            (screen.x + screen.width - bitmap.width).max(screen.x),
        );
        y = y.clamp(
            screen.y,
            (screen.y + screen.height - bitmap.height).max(screen.y),
        );
        present(hwnd, &bitmap, x, y);
    }

    /// The colour of the text box beside the cursor sampled via one tiny `BitBlt`.
    pub fn background_beside(metrics: MorphMetrics) -> Option<(u8, u8, u8)> {
        let height = metrics.line_height.round().clamp(4.0, 256.0) as i32;
        let base_x = metrics.caret_x + 3;
        let mut patch = Canvas::new(4, height)?;
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let ok = BitBlt(
                patch.dc,
                0,
                0,
                4,
                height,
                screen,
                base_x,
                metrics.caret_y,
                SRCCOPY,
            );
            ReleaseDC(std::ptr::null_mut(), screen);
            if ok == 0 {
                return None;
            }
        }
        let px_slice = patch.pixels();
        let coords = [
            (0usize, 1i32),
            (0, (height - 2).max(0)),
            (2, 1),
            (2, (height - 2).max(0)),
            (1, height / 2),
        ];
        let mut seen: Vec<(u32, u8)> = Vec::new();
        for (lx, ly) in coords {
            let ly = (ly as usize).min(height as usize - 1);
            let bgra = px_slice[ly * 4 + lx] & 0x00FF_FFFF;
            match seen.iter_mut().find(|(c, _)| *c == bgra) {
                Some((_, n)) => *n += 1,
                None => seen.push((bgra, 1)),
            }
        }
        let (bgra, _) = seen.into_iter().max_by_key(|(_, n)| *n)?;
        Some((
            ((bgra >> 16) & 0xFF) as u8,
            ((bgra >> 8) & 0xFF) as u8,
            (bgra & 0xFF) as u8,
        ))
    }

    /// How wide `text` is in the chip's font at `px` pixels: a stand-in for
    /// the app's own font, which RightType cannot know.
    pub fn measure_text(text: &str, px: f32) -> Option<i32> {
        if text.is_empty() {
            return Some(0);
        }
        #[cfg(feature = "winos")]
        {
            let (w, _) = crate::d2d::measure_text(
                text,
                px.max(1.0),
                crate::d2d::FontFace::Body,
                MAX_WIDTH as f32,
                false,
            );
            if w > 0.0 {
                return Some(w.ceil() as i32);
            }
        }
        let mut text: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let font = CreateFontW(
                -(px.round() as i32).max(1),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                0,
                0,
                ANTIALIASED_QUALITY,
                0,
                FACE.as_ptr(),
            );
            if font.is_null() {
                text.zeroize();
                return None;
            }
            let measured = Canvas::new(1, 1).map(|probe| {
                let previous = SelectObject(probe.dc, font);
                let mut size = SIZE::default();
                GetTextExtentPoint32W(probe.dc, text.as_ptr(), text.len() as i32, &mut size);
                SelectObject(probe.dc, previous);
                size.cx
            });
            DeleteObject(font);
            text.zeroize();
            measured
        }
    }

    /// Show `bitmap` in the overlay window with its top-left at (`x`, `y`).
    pub fn present(hwnd: isize, bitmap: &MorphBitmap, x: i32, y: i32) {
        if hwnd == 0 || bitmap.width <= 0 || bitmap.height <= 0 {
            return;
        }
        #[cfg(feature = "winos")]
        {
            thread_local! {
                static PRES_SURF: std::cell::RefCell<Option<crate::d2d::LayeredD2d>> =
                    const { std::cell::RefCell::new(None) };
            }
            let ok = PRES_SURF.with(|cell| {
                let mut slot = cell.borrow_mut();
                if slot.is_none() {
                    *slot = crate::d2d::LayeredD2d::new(bitmap.width, bitmap.height);
                }
                let Some(surf) = slot.as_mut() else {
                    return false;
                };
                if !surf.resize(bitmap.width, bitmap.height) {
                    return false;
                }
                let len = (bitmap.width * bitmap.height) as usize;
                if bitmap.pixels.len() < len {
                    return false;
                }
                surf.pixels_mut()[..len].copy_from_slice(&bitmap.pixels[..len]);
                let ok = surf.present(windows::Win32::Foundation::HWND(hwnd as *mut c_void), x, y, 255);
                if ok {
                    unsafe {
                        ShowWindow(hwnd as HWND, SW_SHOWNOACTIVATE);
                    }
                }
                ok
            });
            if ok {
                flush_dwm();
                return;
            }
        }
        let Some(mut canvas) = Canvas::new(bitmap.width, bitmap.height) else {
            return;
        };
        canvas.pixels().copy_from_slice(&bitmap.pixels);
        let position = POINT { x, y };
        let size = SIZE {
            cx: bitmap.width,
            cy: bitmap.height,
        };
        let origin = POINT::default();
        let blend = BLENDFUNCTION {
            blend_op: 0,
            blend_flags: 0,
            source_constant_alpha: 255,
            alpha_format: AC_SRC_ALPHA,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd as HWND,
                std::ptr::null_mut(),
                &position,
                &size,
                canvas.dc,
                &origin,
                0,
                &blend,
                ULW_ALPHA,
            );
            ShowWindow(hwnd as HWND, SW_SHOWNOACTIVATE);
        }
        flush_dwm();
    }
}

// ---------------------------------------------------------------------------
// Non-Windows Stub Platform Implementation
// ---------------------------------------------------------------------------

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn get_virtual_screen_bounds() -> ScreenRect {
        ScreenRect::new(0, 0, 1920, 1080)
    }

    pub fn probe_direct_composition() -> bool {
        false
    }

    pub fn probe_direct_write() -> bool {
        false
    }

    pub fn probe_direct2d() -> bool {
        false
    }

    pub fn create_overlay_window() -> isize {
        0
    }

    pub fn destroy_overlay_window(_hwnd: isize) {}

    pub fn current_thread_id() -> u32 {
        0
    }

    pub fn close_overlay_window_async(_hwnd: isize) {}

    pub fn flush_dwm() {}

    pub fn background_beside(_metrics: MorphMetrics) -> Option<(u8, u8, u8)> {
        None
    }

    pub fn present(_hwnd: isize, _bitmap: &MorphBitmap, _x: i32, _y: i32) {}

    pub fn measure_text(_text: &str, _px: f32) -> Option<i32> {
        None
    }

    pub fn pump_messages(_hwnd: isize) {}

    pub fn set_window_alpha(_hwnd: isize, _alpha: u8) {}

    pub fn window_visible(_hwnd: isize) -> bool {
        false
    }

    pub fn window_size(_hwnd: isize) -> Option<(i32, i32)> {
        None
    }

    pub fn compose(
        _old_text: &str,
        _new_text: &str,
        _line_height: f32,
        _frame: MorphFrameValues,
    ) -> Option<MorphBitmap> {
        None
    }

    pub fn compute_text_layout_bounds(text: &str, font_size: f32) -> TextLayoutBounds {
        if text.is_empty() {
            return TextLayoutBounds::new(0.0, 0.0);
        }
        let height = font_size * 1.25;
        let mut width = 0.0f32;
        for c in text.chars() {
            let is_thai_combining = matches!(
                c,
                '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}'
            );
            if is_thai_combining {
                continue;
            }
            if c.is_ascii_uppercase() {
                width += font_size * 0.65;
            } else if c.is_ascii_graphic() || c.is_ascii_whitespace() {
                width += font_size * 0.55;
            } else {
                width += font_size * 0.60;
            }
        }
        TextLayoutBounds::new(width, height)
    }

    pub fn render_layers(
        _hwnd: isize,
        _old_text: &str,
        _new_text: &str,
        _metrics: MorphMetrics,
        _frame: MorphFrameValues,
    ) {
    }
}

#[cfg(all(windows, feature = "winos"))]
/// Render an interactive 144 Hz Direct2D Hero Stage showcasing `style` on `sample_after`
/// (or morphing `sample_before` -> `sample_after` for `Chip`), shared with Settings Page 2.
#[allow(clippy::too_many_arguments)]
pub fn paint_stage_effect(
    canvas: &mut crate::d2d::D2dCanvas,
    style: Option<InkStyle>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    font_px: f32,
    elapsed_ms: u64,
    accent: u32,
    dark: bool,
    sample_before: &str,
    sample_after: &str,
    word_bg: u32,
    text_col: u32,
    dim_col: u32,
) {
    use crate::d2d::{measure_text as dw_measure, Align, FontFace, VAlign};

    if w <= 12.0 || h <= 12.0 {
        return;
    }
    let prefix = "hello ";
    let gap = 4.0f32;
    let (pre_w, _) = dw_measure(prefix, font_px, FontFace::Body, w, false);
    let (word_w, word_h) = dw_measure(sample_after, font_px, FontFace::BodyBold, w, false);
    let total_w = pre_w + gap + word_w;
    let left_x = x + ((w - total_w) * 0.5).max(12.0);
    let word_x = left_x + pre_w + gap;
    let line_h = (word_h * 1.25).clamp(font_px + 6.0, h * 0.65);
    let word_top = y + (h - line_h) * 0.52;
    let pad_x = 8.0f32;
    let pad_y = 4.0f32;
    let pill_x = (word_x - pad_x).max(x + 4.0);
    let pill_w = (word_w + pad_x * 2.0).min(w - (pill_x - x) - 4.0).max(8.0);
    let pill_y = (word_top - pad_y).max(y + 4.0);
    let pill_h = (line_h + pad_y * 2.0).min(h - 8.0);
    let pill_r = (pill_h * 0.28).min(8.0);

    // Subtle before->after caption above/below or dimmed mistyped prefix.
    canvas.draw_text(
        prefix,
        left_x,
        word_top,
        pre_w + 4.0,
        line_h,
        font_px,
        FontFace::Body,
        dim_col,
        215,
        Align::Left,
        VAlign::Center,
        false,
        false,
    );

    let cycle_ms: u64 = 1600;
    let cyc = elapsed_ms % cycle_ms;

    // Highlight sits behind the glyphs.
    if matches!(style, Some(InkStyle::Highlight)) {
        let dur = InkStyle::Highlight.duration_ms().max(1);
        if cyc < dur {
            let t = cyc as f32 / dur as f32;
            let ease_in = cubic_bezier_ease_out((t / 0.18).clamp(0.0, 1.0));
            let fade_out = 1.0 - ((t - 0.25) / 0.75).clamp(0.0, 1.0).powi(2);
            let a = (ease_in * fade_out * (if dark { 105.0 } else { 85.0 }))
                .round()
                .clamp(0.0, 255.0) as u8;
            if a > 1 {
                canvas.fill_round(pill_x, pill_y, pill_w, pill_h, pill_r, accent, a);
            }
        }
    }

    // Word glyphs (with Wipe/Fade/Grain modulation when active).
    match style {
        Some(InkStyle::Fade) => {
            let cover = veil_phase(cyc % 1100)
                .map(|(c, rev)| if rev { 1.0 - c } else { 1.0 })
                .unwrap_or(0.0);
            let word_a = ((1.0 - cover * 0.85) * 255.0).round() as u8;
            canvas.draw_text(
                sample_after,
                word_x,
                word_top,
                word_w + 4.0,
                line_h,
                font_px,
                FontFace::BodyBold,
                text_col,
                word_a,
                Align::Left,
                VAlign::Center,
                false,
                false,
            );
        }
        Some(InkStyle::Wipe) => {
            let phase = (cyc % 1100) as f32 / 750.0;
            let rev = phase.clamp(0.0, 1.0);
            canvas.draw_text(
                sample_before,
                word_x,
                word_top,
                word_w + 4.0,
                line_h,
                font_px,
                FontFace::Body,
                dim_col,
                ((1.0 - rev) * 180.0).round() as u8,
                Align::Left,
                VAlign::Center,
                false,
                false,
            );
            canvas.push_clip(pill_x, pill_y, (pill_w * rev).max(1.0), pill_h);
            canvas.draw_text(
                sample_after,
                word_x,
                word_top,
                word_w + 4.0,
                line_h,
                font_px,
                FontFace::BodyBold,
                text_col,
                255,
                Align::Left,
                VAlign::Center,
                false,
                false,
            );
            canvas.pop_clip();
            if rev > 0.02 && rev < 0.98 {
                let edge_x = word_x + word_w * rev;
                canvas.draw_line(edge_x, pill_y + 2.0, edge_x, pill_y + pill_h - 2.0, 2.0, accent, 200);
            }
        }
        Some(InkStyle::Grain) => {
            canvas.draw_text(
                sample_after,
                word_x,
                word_top,
                word_w + 4.0,
                line_h,
                font_px,
                FontFace::BodyBold,
                text_col,
                255,
                Align::Left,
                VAlign::Center,
                false,
                false,
            );
            if let Some((cov, rev)) = veil_phase(cyc % 1100) {
                let dots = 12;
                let cell_w = pill_w / dots as f32;
                for i in 0..dots {
                    let frac = i as f32 / dots as f32;
                    let order = if rev { 1.0 - frac } else { frac };
                    let alpha = ((cov * 1.3 - order * 0.6).clamp(0.0, 1.0) * 180.0).round() as u8;
                    if alpha > 8 {
                        canvas.fill_round(
                            pill_x + i as f32 * cell_w + 1.0,
                            pill_y + 2.0,
                            (cell_w - 2.0).max(2.0),
                            pill_h - 4.0,
                            3.0,
                            word_bg,
                            alpha,
                        );
                    }
                }
            }
        }
        Some(InkStyle::Chip) => {
            canvas.draw_text(
                sample_after,
                word_x,
                word_top,
                word_w + 4.0,
                line_h,
                font_px,
                FontFace::BodyBold,
                dim_col,
                85,
                Align::Left,
                VAlign::Center,
                false,
                false,
            );
        }
        _ => {
            canvas.draw_text(
                sample_after,
                word_x,
                word_top,
                word_w + 4.0,
                line_h,
                font_px,
                FontFace::BodyBold,
                text_col,
                255,
                Align::Left,
                VAlign::Center,
                false,
                false,
            );
        }
    }

    // Foreground in-place effects / floating Chip.
    match style {
        None => {}
        Some(InkStyle::Underline) => {
            let dur = InkStyle::Underline.duration_ms().max(1);
            if cyc < dur {
                let t = cyc as f32 / dur as f32;
                let ease_in = cubic_bezier_ease_out((t / 0.16).clamp(0.0, 1.0));
                let fade_out = 1.0 - ((t - 0.22) / 0.78).clamp(0.0, 1.0).powi(2);
                let a = (ease_in * fade_out * 235.0).round().clamp(0.0, 255.0) as u8;
                if a > 2 {
                    canvas.fill_round(
                        word_x,
                        word_top + line_h - 3.5,
                        (word_w * ease_in).max(4.0),
                        3.0,
                        1.5,
                        accent,
                        a,
                    );
                }
            }
        }
        Some(InkStyle::Shine) => {
            let dur = InkStyle::Shine.duration_ms().max(1);
            if cyc < dur {
                let t = cyc as f32 / dur as f32;
                let cx_frac = -0.2 + t * 1.4;
                let half = 0.28f32;
                let peak = (1.0 - (2.0 * t - 1.0).powi(2)).clamp(0.2, 1.0);
                let max_a = (132.0 * peak).round().clamp(0.0, 138.0) as u8;
                canvas.fill_round_linear_gradient(
                    pill_x,
                    pill_y,
                    pill_w,
                    pill_h,
                    pill_r,
                    (cx_frac - half, 0.0),
                    (cx_frac + half, 0.35),
                    &[
                        (0.0, accent, 0),
                        (0.35, accent, max_a / 2),
                        (0.5, accent, max_a),
                        (0.65, accent, max_a / 2),
                        (1.0, accent, 0),
                    ],
                );
            }
        }
        Some(InkStyle::Chip) => {
            let local = cyc % 1300;
            let prog = (local as f32 / 260.0).clamp(0.0, 1.0);
            let frame = morph_animation_frame(prog);
            let fade = if local > 800 {
                1.0 - ((local - 800) as f32 / 420.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let chip_a = (fade * 237.0).round().clamp(0.0, 255.0) as u8;
            if chip_a > 6 {
                let chip_h = (line_h * 0.92).clamp(22.0, 30.0);
                let chip_w = (pill_w + 16.0).min(w - 16.0);
                let chip_x = (word_x + word_w * 0.5 - chip_w * 0.5).clamp(x + 8.0, x + w - chip_w - 8.0);
                let chip_y = (word_top - chip_h - 4.0).max(y + 4.0);
                let chip_r = (chip_h * 0.33).min(9.0);
                canvas.soft_shadow_round(chip_x, chip_y, chip_w, chip_h, chip_r, 3.0, 6.0, (fade * 36.0) as u8);
                canvas.fill_and_stroke_round(
                    chip_x,
                    chip_y,
                    chip_w,
                    chip_h,
                    chip_r,
                    0x202024,
                    chip_a,
                    0x4A4A56,
                    chip_a,
                    1.0,
                );
                let old_a = (frame.old_alpha * fade * 255.0).round().clamp(0.0, 255.0) as u8;
                let new_a = (frame.new_alpha * fade * 255.0).round().clamp(0.0, 255.0) as u8;
                let sub_px = (font_px * 0.85).clamp(11.0, 16.0);
                canvas.push_clip(chip_x + 4.0, chip_y + 1.0, chip_w - 8.0, chip_h - 2.0);
                if old_a > 2 {
                    canvas.draw_text(
                        sample_before,
                        chip_x + 6.0,
                        chip_y + frame.old_y_offset,
                        chip_w - 12.0,
                        chip_h,
                        sub_px,
                        FontFace::Body,
                        0xB0B0B8,
                        old_a,
                        Align::Center,
                        VAlign::Center,
                        false,
                        true,
                    );
                }
                if new_a > 2 {
                    canvas.draw_text(
                        sample_after,
                        chip_x + 6.0,
                        chip_y + frame.new_y_offset,
                        chip_w - 12.0,
                        chip_h,
                        sub_px,
                        FontFace::BodyBold,
                        0xFFFFFF,
                        new_a,
                        Align::Center,
                        VAlign::Center,
                        false,
                        true,
                    );
                }
                canvas.pop_clip();
            }
        }
        _ => {}
    }

    // Animated typing caret right after the word.
    let caret_on = (elapsed_ms / 530) % 2 == 0;
    if caret_on {
        let cx = (word_x + word_w + 3.0).min(x + w - 6.0);
        canvas.fill_round(cx, word_top + 2.0, 2.0, line_h - 4.0, 1.0, accent, 235);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unit_morph_metrics_construction() {
        let m = MorphMetrics::new(50, 100, 16.0);
        assert_eq!(m.caret_x, 50);
        assert_eq!(m.caret_y, 100);
        assert_eq!(m.line_height, 16.0);
    }

    #[test]
    fn test_unit_screen_clamping() {
        let rect = ScreenRect::new(0, 0, 800, 600);
        let clamped = rect.clamp_metrics(MorphMetrics::new(-50, 700, 0.5));
        assert_eq!(clamped.caret_x, 0);
        assert_eq!(clamped.caret_y, 600);
        assert_eq!(clamped.line_height, 1.0);
    }

    #[test]
    fn test_unit_controller_lifecycle() {
        let controller = LiquidInkController::new().unwrap();
        assert_eq!(controller.status(), MorphStatus::Idle);

        controller.trigger_morph("a", "b", MorphMetrics::new(100, 100, 20.0));
        assert_eq!(controller.status(), MorphStatus::Active);

        controller.cancel();
        assert_eq!(controller.status(), MorphStatus::Cancelled);
    }

    #[test]
    fn test_unit_cubic_bezier_ease_out() {
        assert_eq!(cubic_bezier_ease_out(0.0), 0.0);
        assert_eq!(cubic_bezier_ease_out(1.0), 1.0);
        let mid = cubic_bezier_ease_out(0.5);
        assert!((mid - 0.875).abs() < 1e-4);
    }

    #[test]
    fn test_unit_morph_frame_values() {
        let f0 = morph_animation_frame(0.0);
        assert_eq!(f0.old_alpha, 1.0);
        assert_eq!(f0.new_alpha, 0.0);
        assert_eq!(f0.old_y_offset, 0.0);
        assert_eq!(f0.new_y_offset, 2.0);
        assert!(!f0.is_complete);

        let f1 = morph_animation_frame(1.0);
        assert_eq!(f1.old_alpha, 0.0);
        assert_eq!(f1.new_alpha, 1.0);
        assert_eq!(f1.old_y_offset, -2.0);
        assert_eq!(f1.new_y_offset, 0.0);
        assert!(f1.is_complete);
    }
}
