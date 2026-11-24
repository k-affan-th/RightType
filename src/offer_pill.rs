//! The offer pill's look, as pure functions (no Windows calls): where it sits,
//! its two styles, and the pixels of the capsule and its key cap.
//!
//! `overlay` measures the text, has GDI draw the glyphs into a coverage mask,
//! and hands both to [`compose`], which returns the premultiplied BGRA bitmap
//! `UpdateLayeredWindow` wants. Keeping this apart from the window code lets
//! the tests check the geometry and the colours without a screen.

use crate::theme::{capsule, radii};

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
/// spanning `line_top..line_bottom`: its left edge at the word, **under** the
/// line, above when there is no room under, and always inside `work`.
pub fn offer_origin_on_line(
    word_left: i32,
    line_top: i32,
    line_bottom: i32,
    pill: (i32, i32),
    work: Area,
) -> (i32, i32) {
    let (w, h) = pill;
    let gap = gap_for(h);
    let below = line_bottom + gap;
    let y = if below + h <= work.bottom {
        below
    } else {
        line_top - gap - h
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

/// A rectangle in screen pixels, as the placement rules below use it.
pub type Rect = Area;

// ---------------------------------------------------------------------------
// One look for everything that pops up (docs/superpowers/specs/
// 2026-11-15-transient-feedback-design.md): the feedback level, the order in
// which capsules replace one another, where a capsule sits relative to the
// text cursor, and how long a capsule fades. All pure, so they are tested
// without a screen and measured against real windows by the e2e capture.
// ---------------------------------------------------------------------------

/// How much RightType puts on the screen next to what is typed. One setting
/// in place of a handful of switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum FeedbackLevel {
    /// The correction effect and offers only.
    Minimal,
    /// Adds the language tag when RightType switches the layout.
    #[default]
    Normal,
    /// Adds the preview of the word being typed.
    Detailed,
}

/// The kinds of thing RightType puts at the text cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    /// The correction effect on the word.
    Effect,
    /// An offer Tab takes.
    Offer,
    /// The TH / EN tag after a layout switch.
    LanguageTag,
    /// The preview of the word being typed.
    Preview,
    /// A notice that a state changed what the keys do (CapsLock, NumLock, a
    /// keypad with NumLock off): shown at every level, never held back by
    /// the quiet rule.
    Notice,
}

impl OverlayKind {
    /// The capsule this kind is, for the order capsules replace one another
    /// in (`None` for the correction effect, which is not a capsule).
    pub fn pill(self) -> Option<PillKind> {
        match self {
            OverlayKind::Effect => None,
            OverlayKind::Offer => Some(PillKind::Offer(crate::offers::OfferKind::WrongLayout)),
            OverlayKind::Notice => Some(PillKind::Notice),
            OverlayKind::LanguageTag => Some(PillKind::LanguageTag),
            OverlayKind::Preview => Some(PillKind::Preview),
        }
    }
}

/// Whether a waiting `pending` request is kept when `new` is asked for: a
/// request that outranks the new one is not replaced by it.
pub fn keeps_pending(pending: OverlayKind, new: OverlayKind) -> bool {
    match (pending.pill(), new.pill()) {
        (Some(p), Some(n)) if p != n => overlay_priority(&[p, n]) == Some(0),
        _ => false,
    }
}

/// Whether a request of `kind` waits for a pause in typing (150 ms quiet rule):
/// only the optional live preview does. Language tags, notices, offers, and
/// the effect are never dropped by fast typing.
pub const fn waits_for_quiet(kind: OverlayKind) -> bool {
    matches!(kind, OverlayKind::Preview)
}

impl FeedbackLevel {
    /// Every level, in the order Settings steps through them.
    pub const ALL: [FeedbackLevel; 3] = [
        FeedbackLevel::Minimal,
        FeedbackLevel::Normal,
        FeedbackLevel::Detailed,
    ];

    /// The name kept in the settings file.
    pub const fn name(self) -> &'static str {
        match self {
            FeedbackLevel::Minimal => "minimal",
            FeedbackLevel::Normal => "normal",
            FeedbackLevel::Detailed => "detailed",
        }
    }

    /// The level a settings file names; anything else is Normal.
    pub fn parse(name: &str) -> FeedbackLevel {
        Self::ALL
            .into_iter()
            .find(|l| l.name() == name.trim().to_ascii_lowercase())
            .unwrap_or_default()
    }

    /// The level the old "Hints at the text cursor" switch stood for: Normal
    /// when it was on, Minimal when off.
    pub const fn from_hints(on: bool) -> FeedbackLevel {
        if on {
            FeedbackLevel::Normal
        } else {
            FeedbackLevel::Minimal
        }
    }

    /// The level for a settings file: its `feedback_level` when it names one,
    /// else what its old `caret_hints` switch meant.
    pub fn resolve(feedback_level: &str, caret_hints: bool) -> FeedbackLevel {
        let named = feedback_level.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|l| l.name() == named)
            .unwrap_or_else(|| Self::from_hints(caret_hints))
    }

    /// The level after this one, round and round.
    pub fn next(self) -> FeedbackLevel {
        let at = Self::ALL.iter().position(|l| *l == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    /// Whether this level shows `kind`.
    pub const fn shows(self, kind: OverlayKind) -> bool {
        match kind {
            OverlayKind::Effect | OverlayKind::Offer | OverlayKind::Notice => true,
            OverlayKind::LanguageTag => !matches!(self, FeedbackLevel::Minimal),
            OverlayKind::Preview => matches!(self, FeedbackLevel::Detailed),
        }
    }
}

/// What can ask for the one capsule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillKind {
    Offer(crate::offers::OfferKind),
    /// CapsLock, NumLock and the like: outranks a tag and a preview.
    Notice,
    LanguageTag,
    Preview,
}

/// Which of the capsules asking for the screen shows, as an index into
/// `kinds`: one at a time, in the order snippet, symbol offer, wrong-layout
/// suggestion, remembered line, long word, notice, language tag, preview. The order
/// among offers is [`crate::offers::winner`]'s, not a second copy of it; an
/// offer is never replaced by a tag or a preview. The first of equals wins.
pub fn overlay_priority(kinds: &[PillKind]) -> Option<usize> {
    let offers: Vec<crate::offers::OfferKind> = kinds
        .iter()
        .filter_map(|k| match k {
            PillKind::Offer(o) => Some(*o),
            _ => None,
        })
        .collect();
    if let Some(best) = crate::offers::winner(&offers) {
        return kinds.iter().position(|k| *k == PillKind::Offer(best));
    }
    kinds
        .iter()
        .position(|k| *k == PillKind::Notice)
        .or_else(|| kinds.iter().position(|k| *k == PillKind::LanguageTag))
        .or_else(|| kinds.iter().position(|k| *k == PillKind::Preview))
}

/// Whether a request for a tag or a preview, stamped with the generation
/// `request_gen` when it was asked for, is out of date when the UI thread
/// pumps it at `current_gen` (a key or a dismissal bumped the generation in
/// between): it is dropped, not shown late.
pub const fn is_stale(request_gen: u64, current_gen: u64) -> bool {
    request_gen < current_gen
}

/// How long a capsule fades in, and out (ms). The correction effect's own
/// fade is the same.
pub const FADE_MS: u32 = 120;
/// The most a capsule moves while it appears (96-dpi pixels).
pub const RISE_PX: i32 = 2;
/// How long the language tag stays while typing continues (ms).
pub const TAG_TYPING_MS: u32 = 600;
/// How long the language tag stays on a pause in typing (ms).
pub const TAG_PAUSE_MS: u32 = 1200;
/// Default hold lifetime for the language tag (ms).
pub const TAG_MS: u32 = TAG_PAUSE_MS;
/// The room kept between a capsule and the line it sits under/above (96-dpi px).
pub const CLEARANCE_PX: i32 = 6;
/// The resting gap kept under or above the line (96-dpi px).
pub const REST_GAP_PX: i32 = CLEARANCE_PX;
/// Horizontal gap when a capsule sits beside the cursor on the same line (96-dpi px).
pub const BESIDE_GAP_PX: i32 = 14;
/// Margin around a capsule that triggers fast exit if the cursor approaches (96-dpi px).
pub const APPROACH_MARGIN_PX: i32 = 8;
/// How far the cursor's rectangle is grown on every side before a capsule
/// is kept off it (96-dpi pixels).
pub const CARET_GROW_PX: i32 = 4;
/// The key cap's concentric distance from the capsule's edge, and from the text.
pub const CAP_EDGE_PX: i32 = radii::CAPSULE_KEYCAP_PAD;
pub const CAP_TEXT_PX: i32 = 4;
/// A preview waits for this long without another key (ms).
pub const QUIET_MS: u64 = 150;

/// `px` 96-dpi pixels at `dpi`, rounded to the nearest pixel.
pub fn scaled(px: i32, dpi: u32) -> i32 {
    ((px as i64 * dpi.max(1) as i64 + 48) / 96) as i32
}

fn grown(rc: Rect, by: i32) -> Rect {
    Rect {
        left: rc.left - by,
        top: rc.top - by,
        right: rc.right + by,
        bottom: rc.bottom + by,
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// Whether `pill` keeps clear of `caret` at `dpi`: either vertically (`6 px`)
/// or beside it horizontally (`14 px`), and never overlapping `caret` grown
/// by `4 px`.
pub fn clearance_ok(pill: Rect, caret: Rect, dpi: u32) -> bool {
    let vgap = scaled(CLEARANCE_PX, dpi);
    let hgap = scaled(BESIDE_GAP_PX, dpi);
    let vertical = pill.bottom + vgap <= caret.top || pill.top >= caret.bottom + vgap;
    let horizontal = pill.left >= caret.right + hgap || pill.right + hgap <= caret.left;
    (vertical || horizontal) && !overlaps(pill, grown(caret, scaled(CARET_GROW_PX, dpi)))
}

/// Whether `caret` has reached within [`APPROACH_MARGIN_PX`] of `pill` so the
/// capsule should vacate quickly (`83 ms`).
pub fn cursor_approaches(pill: Rect, caret: Rect, dpi: u32) -> bool {
    overlaps(grown(pill, scaled(APPROACH_MARGIN_PX, dpi)), caret)
}

/// Direction-aware variant of [`cursor_approaches`] relative to `anchor_caret`
/// (where the caret was when the capsule opened). Typing horizontally along
/// the anchor line at the 6 px resting gap does not dismiss a capsule placed
/// under or above that line; moving down/up toward it or approaching a beside
/// capsule within `8 px` does.
pub fn cursor_approaches_from(pill: Rect, anchor_caret: Rect, caret: Rect, dpi: u32) -> bool {
    if overlaps(pill, caret) {
        return true;
    }
    if !overlaps(grown(pill, scaled(APPROACH_MARGIN_PX, dpi)), caret) {
        return false;
    }
    if pill.top >= anchor_caret.bottom {
        caret.bottom > anchor_caret.bottom
    } else if pill.bottom <= anchor_caret.top {
        caret.top < anchor_caret.top
    } else {
        true
    }
}

/// Vertical travel sign during [`motion::Phase::Enter`] so a capsule leaves
/// the line it is about: `-1` when placed under the line (settles downward),
/// `+1` when placed above (settles upward), `0` when beside on the same line.
pub const fn enter_direction_sign(pill: Rect, caret: Rect) -> i32 {
    if pill.top >= caret.bottom {
        -1
    } else if pill.bottom <= caret.top {
        1
    } else {
        0
    }
}

/// Where a capsule of `pill` (w, h) goes for a word starting at `word_left`
/// on the line of `caret`: under the line (`6 px` gap) -> beside cursor
/// (`14 px` after) -> above the line (`6 px` gap), always clamped inside
/// `work` and keeping clear of `caret`.
pub fn place_pill(word_left: i32, caret: Rect, pill: (i32, i32), work: Rect, dpi: u32) -> Rect {
    place_pill_in(word_left, caret, pill, work, dpi, None)
}

/// [`place_pill`] knowing the text field's rectangle: "above the line"
/// stays inside `field.top` when room allows so the capsule avoids toolbars.
pub fn place_pill_in(
    word_left: i32,
    caret: Rect,
    pill: (i32, i32),
    work: Rect,
    dpi: u32,
    field: Option<Rect>,
) -> Rect {
    let (w, h) = pill;
    let vgap = scaled(REST_GAP_PX, dpi);
    let hgap = scaled(BESIDE_GAP_PX, dpi);
    let guard = grown(caret, scaled(CARET_GROW_PX, dpi));
    let x = word_left.clamp(work.left, (work.right - w).max(work.left));
    let at = |px_x: i32, px_y: i32| Rect {
        left: px_x,
        top: px_y,
        right: px_x + w,
        bottom: px_y + h,
    };

    // 1. Under the line, aligned with word start.
    let below = caret.bottom + vgap;
    if below >= work.top && below + h <= work.bottom {
        let rc = at(x, below);
        if !overlaps(rc, guard) {
            return rc;
        }
    }

    // 2. Beside the cursor on the same line (14 px after caret).
    let y_mid = ((caret.top + caret.bottom - h) / 2).clamp(work.top, (work.bottom - h).max(work.top));
    let right_of = caret.right + hgap;
    if right_of >= work.left && right_of + w <= work.right {
        let rc = at(right_of, y_mid);
        if !overlaps(rc, guard) {
            return rc;
        }
    }

    // 3. Above the line inside field bounds.
    let above = caret.top - vgap - h;
    let top_limit = field.map_or(work.top, |f| f.top.max(work.top));
    if above >= top_limit && above + h <= work.bottom {
        let rc = at(x, above);
        if !overlaps(rc, guard) {
            return rc;
        }
    }

    // 4. Fallback: beside on the left before crossing `field.top`.
    let left_of = caret.left - hgap - w;
    if left_of >= work.left && left_of + w <= work.right {
        let rc = at(left_of, y_mid);
        if !overlaps(rc, guard) {
            return rc;
        }
    }

    if above >= work.top && above + h <= work.bottom {
        let rc = at(x, above);
        if !overlaps(rc, guard) {
            return rc;
        }
    }

    // 5. Degenerate work area fallback: clamp strictly inside work.
    let fallback_y = if below + h <= work.bottom {
        below
    } else {
        above
    }
    .clamp(work.top, (work.bottom - h).max(work.top));
    at(x, fallback_y)
}

/// The two sizes of the capsule family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapsuleSize {
    /// The language tag.
    Small,
    /// The preview, and an offer with its key cap.
    Normal,
}

/// A laid-out capsule: the bitmap geometry and where the text sits in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capsule {
    pub geometry: Geometry,
    pub text: Area,
}

/// Lay out a capsule for text `text_w` wide, with a key cap `cap_w` wide
/// after it when there is one, at `dpi`. Uses concentric corners (`10 px`
/// capsule with `5 px` padding around a `5 px` key cap, or `7 px` for small tags).
pub fn capsule_layout(text_w: i32, cap_w: Option<i32>, size: CapsuleSize, dpi: u32) -> Capsule {
    let s = |px: i32| scaled(px, dpi);
    let shadow_pad = s(8);
    let (pill_h, pad_l, pad_r, pill_radius) = match size {
        CapsuleSize::Small => (s(24), s(10), s(10), s(radii::TAG)),
        CapsuleSize::Normal => (s(30), s(14), s(14), s(radii::CAPSULE)),
    };
    let inset = s(CAP_EDGE_PX);
    let gap = s(10).max(s(CAP_TEXT_PX));
    let pill_w = match cap_w {
        Some(cw) => pad_l + text_w + gap + cw + inset,
        None => pad_l + text_w + pad_r,
    };
    let (w, h) = (pill_w + 2 * shadow_pad, pill_h + 2 * shadow_pad);
    let cap_area = match cap_w {
        Some(cw) => {
            let left = shadow_pad + pad_l + text_w + gap;
            Area {
                left,
                top: shadow_pad + inset,
                right: left + cw,
                bottom: shadow_pad + pill_h - inset,
            }
        }
        None => Area {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    };
    Capsule {
        geometry: Geometry {
            w,
            h,
            pill: Area {
                left: shadow_pad,
                top: shadow_pad,
                right: shadow_pad + pill_w,
                bottom: shadow_pad + pill_h,
            },
            pill_radius,
            cap: cap_area,
            cap_radius: if cap_w.is_some() {
                (pill_radius - inset).max(s(2))
            } else {
                0
            },
            shadow_dy: s(2),
            shadow_blur: s(6),
        },
        text: Area {
            left: shadow_pad + pad_l,
            top: shadow_pad,
            right: shadow_pad + pad_l + text_w,
            bottom: shadow_pad + pill_h,
        },
    }
}

/// What to do with a tag or preview asked for after the key at
/// `requested_key_ms` (all times in one clock, in ms).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    /// Not yet: look again after this many ms.
    Wait(u64),
    /// No key for [`QUIET_MS`]: show it.
    Show,
    /// Another key came first: do not show it.
    Drop,
}

/// Rule 7, no pop while typing fast: a tag or preview is not shown when the
/// next key arrives within 150 ms of the one that asked for it. Offers and
/// the correction effect do not ask this.
pub fn quiet_check(requested_key_ms: u64, latest_key_ms: u64, now_ms: u64) -> Quiet {
    if latest_key_ms > requested_key_ms {
        return Quiet::Drop;
    }
    let since = now_ms.saturating_sub(latest_key_ms);
    if since >= QUIET_MS {
        Quiet::Show
    } else {
        Quiet::Wait(QUIET_MS - since)
    }
}

/// Colours of a pill: RGB and an opacity from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint(pub (u8, u8, u8), pub f32);

/// Everything the pill is painted with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub fill: Tint,
    pub edge: Tint,
    /// Border stroke thickness in bitmap pixels (e.g. `1.5` for offers, `2.0` in High Contrast).
    pub edge_width: f32,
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

const CAPSULE_RGB: (u8, u8, u8) = (
    ((capsule::BG >> 16) & 0xFF) as u8,
    ((capsule::BG >> 8) & 0xFF) as u8,
    (capsule::BG & 0xFF) as u8,
);

/// Neutral `#5C5B63` capsule palette for Solid (`Glow`) and Sheer (`Glass`),
/// highlighting actionable capsules (`Offer`, `UndoTip`) with `offer_edge`.
pub fn palette_for(
    style: OfferStyle,
    actionable: bool,
    offer_edge: (u8, u8, u8),
    contrast: Option<Contrast>,
) -> Palette {
    if let Some(c) = contrast {
        return Palette {
            fill: Tint(c.window, 1.0),
            edge: Tint(c.text, 1.0),
            edge_width: 2.0,
            ink: c.text,
            cap_fill: Tint(c.window, 1.0),
            cap_edge: Tint(c.text, 1.0),
            cap_ink: c.text,
            shadow: 0.0,
        };
    }
    match style {
        OfferStyle::Glow => Palette {
            fill: Tint(CAPSULE_RGB, capsule::SOLID_ALPHA as f32),
            edge: if actionable {
                Tint(offer_edge, 0.95)
            } else {
                Tint((0xFF, 0xFF, 0xFF), 0.36)
            },
            edge_width: if actionable { 1.5 } else { 1.0 },
            ink: (0xFF, 0xFF, 0xFF),
            cap_fill: Tint((0x00, 0x00, 0x00), 0.20),
            cap_edge: Tint((0xFF, 0xFF, 0xFF), 0.50),
            cap_ink: (0xFF, 0xFF, 0xFF),
            shadow: 0.22,
        },
        OfferStyle::Glass => Palette {
            fill: Tint(CAPSULE_RGB, capsule::SHEER_ALPHA as f32),
            edge: if actionable {
                Tint(offer_edge, 0.95)
            } else {
                Tint((0xFF, 0xFF, 0xFF), 0.55)
            },
            edge_width: if actionable { 1.5 } else { 1.0 },
            ink: (0xFF, 0xFF, 0xFF),
            cap_fill: Tint((0x00, 0x00, 0x00), 0.20),
            cap_edge: Tint((0xFF, 0xFF, 0xFF), 0.50),
            cap_ink: (0xFF, 0xFF, 0xFF),
            shadow: 0.0,
        },
    }
}

/// Legacy wrapper for actionable capsules (delegates to [`palette_for`]).
pub fn palette(
    style: OfferStyle,
    _dark_box: bool,
    accent: (u8, u8, u8),
    contrast: Option<Contrast>,
) -> Palette {
    palette_for(style, true, accent, contrast)
}

/// Where things sit in the bitmap, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// Bitmap size: the pill plus room for the shadow on every side.
    pub w: i32,
    pub h: i32,
    /// The capsule.
    pub pill: Area,
    /// Concentric corner radius of the capsule (`0` falls back to pill `height / 2`).
    pub pill_radius: i32,
    /// The key cap inside it.
    pub cap: Area,
    /// Concentric corner radius of the key cap.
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
    let half_h = (geometry.pill.bottom - geometry.pill.top) as f32 / 2.0;
    let radius = if geometry.pill_radius > 0 {
        (geometry.pill_radius as f32).min(half_h)
    } else {
        half_h
    };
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
                let has_cap = geometry.cap.right > geometry.cap.left;
                let dc = if has_cap {
                    sdf(fx, fy, geometry.cap, geometry.cap_radius as f32)
                } else {
                    1.0e6
                };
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
                // The capsule border stroke (1.0 / 1.5 / 2.0 px).
                let ew = palette.edge_width.max(1.0);
                let edge = (inside - cover(d + ew)).max(0.0);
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
