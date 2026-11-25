//! Thread-safe Direct2D + DirectWrite graphics core for RightType.
//!
//! Design invariants (verified against `windows 0.58` on Windows 10/11):
//! 1. `ID2D1Factory` uses `D2D1_FACTORY_TYPE_MULTI_THREADED` and never requires
//!    per-thread `CoInitializeEx` on worker or test threads.
//! 2. `IDWriteFactory5` registers the embedded IBM Plex Sans Thai (regular,
//!    semibold, looped regular, looped semibold) via `IDWriteInMemoryFontFileLoader`
//!    into a custom `IDWriteFontCollection`, kept alive for the process lifetime,
//!    with system font fallback attached so symbols and emoji still render.
//! 3. Opaque targets (`D2D1_ALPHA_MODE_IGNORE`) use `CLEARTYPE`; premultiplied
//!    layered targets (`D2D1_ALPHA_MODE_PREMULTIPLIED`) strictly use `GRAYSCALE`
//!    (ClearType on premultiplied targets fails `EndDraw` with `D2DERR_INVALID_CALL`).
//! 4. `ID2D1DCRenderTarget::BindDC` always receives `(0, 0, full_w, full_h)`;
//!    sub-region clipping is done via `PushAxisAlignedClip`.
//! 5. Render targets and brushes are thread-local and never shared across threads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows::core::{Interface, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{BOOL, COLORREF, D2DERR_RECREATE_TARGET, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_PROPERTIES,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory2, IDWriteFactory5, IDWriteFontCollection,
    IDWriteFontFallback, IDWriteInMemoryFontFileLoader, IDWriteTextFormat, IDWriteTextFormat1,
    IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_FAR,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

/// Embedded IBM Plex Sans Thai (Regular & SemiBold, Loopless & Looped).
pub static FONT_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexSansThai-Regular.ttf");
pub static FONT_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexSansThai-SemiBold.ttf");
pub static FONT_LOOPED_REGULAR: &[u8] =
    include_bytes!("../assets/fonts/IBMPlexSansThaiLooped-Regular.ttf");
pub static FONT_LOOPED_SEMIBOLD: &[u8] =
    include_bytes!("../assets/fonts/IBMPlexSansThaiLooped-SemiBold.ttf");

const FAMILY_LOOPLESS: &str = "IBM Plex Sans Thai";
const FAMILY_LOOPED: &str = "IBM Plex Sans Thai Looped";
const FAMILY_FALLBACK: &str = "Segoe UI";
const FAMILY_ICON_FLUENT: &str = "Segoe Fluent Icons";
const FAMILY_ICON_MDL2: &str = "Segoe MDL2 Assets";

/// Logical font selection for DirectWrite text formatting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontFace {
    Body,
    BodyBold,
    Title,
    TitleBold,
    IconFluent,
    IconMdl2,
}

/// Horizontal text alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Vertical text alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

struct Factories {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    custom_fonts: Option<IDWriteFontCollection>,
    fallback: Option<IDWriteFontFallback>,
    _in_mem_loader: Option<IDWriteInMemoryFontFileLoader>,
}

static FACTORIES: OnceLock<Option<Factories>> = OnceLock::new();
static FLUENT_EXISTS: OnceLock<bool> = OnceLock::new();
static MDL2_EXISTS: OnceLock<bool> = OnceLock::new();

fn build_custom_fonts(
    dwrite: &IDWriteFactory,
) -> Option<(IDWriteInMemoryFontFileLoader, IDWriteFontCollection)> {
    unsafe {
        let f5: IDWriteFactory5 = dwrite.cast().ok()?;
        let loader = f5.CreateInMemoryFontFileLoader().ok()?;
        f5.RegisterFontFileLoader(&loader).ok()?;
        let builder = f5.CreateFontSetBuilder().ok()?;
        for data in [
            FONT_REGULAR,
            FONT_SEMIBOLD,
            FONT_LOOPED_REGULAR,
            FONT_LOOPED_SEMIBOLD,
        ] {
            let ff = loader
                .CreateInMemoryFontFileReference(
                    dwrite,
                    data.as_ptr() as *const c_void,
                    data.len() as u32,
                    None,
                )
                .ok()?;
            builder.AddFontFile(&ff).ok()?;
        }
        let set = builder.CreateFontSet().ok()?;
        let col1 = f5.CreateFontCollectionFromFontSet(&set).ok()?;
        let col: IDWriteFontCollection = col1.cast().ok()?;
        Some((loader, col))
    }
}

fn factories() -> Option<&'static Factories> {
    FACTORIES
        .get_or_init(|| unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None).ok()?;
            let dwrite: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let fallback = dwrite
                .cast::<IDWriteFactory2>()
                .ok()
                .and_then(|f2| f2.GetSystemFontFallback().ok());
            let (in_mem_loader, custom_fonts) = match build_custom_fonts(&dwrite) {
                Some((loader, col)) => (Some(loader), Some(col)),
                None => (None, None),
            };
            Some(Factories {
                d2d,
                dwrite,
                custom_fonts,
                fallback,
                _in_mem_loader: in_mem_loader,
            })
        })
        .as_ref()
}

/// Ensure Direct2D and DirectWrite singletons are initialized.
pub fn init() -> bool {
    factories().is_some()
}

fn system_family_exists(name: &str) -> bool {
    let Some(f) = factories() else {
        return false;
    };
    unsafe {
        let mut sys_col: Option<IDWriteFontCollection> = None;
        if f.dwrite
            .GetSystemFontCollection(&mut sys_col, BOOL::from(false))
            .is_err()
        {
            return false;
        }
        let Some(col) = sys_col else {
            return false;
        };
        let wide = utf16z(name);
        let mut idx = 0u32;
        let mut exists = BOOL::from(false);
        col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
            .is_ok()
            && exists.as_bool()
    }
}

/// True if "Segoe Fluent Icons" (Windows 11) is installed on this host.
pub fn has_fluent_icons() -> bool {
    *FLUENT_EXISTS.get_or_init(|| system_family_exists(FAMILY_ICON_FLUENT))
}

/// True if "Segoe MDL2 Assets" (Windows 10/11) is installed on this host.
pub fn has_mdl2_icons() -> bool {
    *MDL2_EXISTS.get_or_init(|| system_family_exists(FAMILY_ICON_MDL2))
}

/// Preferred system icon font face available on this Windows host.
pub fn icon_font_face() -> Option<FontFace> {
    if has_fluent_icons() {
        Some(FontFace::IconFluent)
    } else if has_mdl2_icons() {
        Some(FontFace::IconMdl2)
    } else {
        None
    }
}

#[inline]
fn utf16z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Convert `0x00RRGGBB` + straight `alpha` (`0..=255`) into `D2D1_COLOR_F`.
///
/// Note: Direct2D color structs always take *straight* RGBA floats `[0.0..=1.0]`,
/// even when rendering onto a `D2D1_ALPHA_MODE_PREMULTIPLIED` target.
#[inline]
pub fn color_f(rgb: u32, alpha: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: alpha as f32 / 255.0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FormatKey {
    face: FontFace,
    size_tenths: u32,
    align: Align,
    valign: VAlign,
    wrap: bool,
    ellipsis: bool,
}

thread_local! {
    static TEXT_FORMATS: RefCell<HashMap<FormatKey, IDWriteTextFormat>> =
        RefCell::new(HashMap::with_capacity(32));
}

fn get_or_create_format(
    face: FontFace,
    size_px: f32,
    align: Align,
    valign: VAlign,
    wrap: bool,
    ellipsis: bool,
) -> Option<IDWriteTextFormat> {
    let f = factories()?;
    let size = size_px.max(4.0);
    let key = FormatKey {
        face,
        size_tenths: (size * 10.0).round() as u32,
        align,
        valign,
        wrap,
        ellipsis,
    };

    if let Some(hit) = TEXT_FORMATS.with(|m| m.borrow().get(&key).cloned()) {
        return Some(hit);
    }

    let (family, weight, use_custom) = match face {
        FontFace::Body => (FAMILY_LOOPED, DWRITE_FONT_WEIGHT_REGULAR, true),
        FontFace::BodyBold => (FAMILY_LOOPED, DWRITE_FONT_WEIGHT_SEMI_BOLD, true),
        FontFace::Title => (FAMILY_LOOPLESS, DWRITE_FONT_WEIGHT_REGULAR, true),
        FontFace::TitleBold => (FAMILY_LOOPLESS, DWRITE_FONT_WEIGHT_SEMI_BOLD, true),
        FontFace::IconFluent => (FAMILY_ICON_FLUENT, DWRITE_FONT_WEIGHT_REGULAR, false),
        FontFace::IconMdl2 => (FAMILY_ICON_MDL2, DWRITE_FONT_WEIGHT_REGULAR, false),
    };

    let (family_w, collection): (Vec<u16>, Option<&IDWriteFontCollection>) =
        if use_custom && f.custom_fonts.is_some() {
            (utf16z(family), f.custom_fonts.as_ref())
        } else if use_custom {
            (utf16z(FAMILY_FALLBACK), None)
        } else {
            (utf16z(family), None)
        };
    let locale_w = utf16z("en-US");

    unsafe {
        let fmt = f
            .dwrite
            .CreateTextFormat(
                PCWSTR(family_w.as_ptr()),
                collection,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(locale_w.as_ptr()),
            )
            .ok()?;

        if use_custom {
            if let (Some(fb), Ok(fmt1)) = (&f.fallback, fmt.cast::<IDWriteTextFormat1>()) {
                let _ = fmt1.SetFontFallback(fb);
            }
        }

        let _ = fmt.SetTextAlignment(match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = fmt.SetParagraphAlignment(match valign {
            VAlign::Top => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            VAlign::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            VAlign::Bottom => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
        });
        let _ = fmt.SetWordWrapping(if wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        });
        if ellipsis {
            if let Ok(sign) = f.dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = fmt.SetTrimming(&trimming, &sign);
            }
        }

        TEXT_FORMATS.with(|m| {
            let mut map = m.borrow_mut();
            if map.len() > 256 {
                map.clear();
            }
            map.insert(key, fmt.clone());
        });
        Some(fmt)
    }
}

#[allow(clippy::too_many_arguments)]
fn create_text_layout(
    text: &str,
    size_px: f32,
    face: FontFace,
    max_w: f32,
    max_h: f32,
    align: Align,
    valign: VAlign,
    wrap: bool,
    ellipsis: bool,
) -> Option<IDWriteTextLayout> {
    let f = factories()?;
    let fmt = get_or_create_format(face, size_px, align, valign, wrap, ellipsis)?;
    let wtext: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        f.dwrite
            .CreateTextLayout(&wtext, &fmt, max_w.max(1.0), max_h.max(1.0))
            .ok()
    }
}

/// Measure `text` dimensions `(width, height)` in DIPs/pixels using DirectWrite.
/// Returns `widthIncludingTrailingWhitespace` when `!wrap` so UI badges/buttons
/// preserve intentional padding cleanly.
pub fn measure_text(
    text: &str,
    size_px: f32,
    face: FontFace,
    max_w: f32,
    wrap: bool,
) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, 0.0);
    }
    let width_bound = if wrap { max_w.max(1.0) } else { 16_384.0 };
    let Some(layout) = create_text_layout(
        text,
        size_px,
        face,
        width_bound,
        16_384.0,
        Align::Left,
        VAlign::Top,
        wrap,
        false,
    ) else {
        return (0.0, size_px.max(1.0));
    };
    unsafe {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if layout.GetMetrics(&mut metrics).is_err() {
            return (0.0, size_px.max(1.0));
        }
        let w = if wrap {
            metrics.width
        } else {
            metrics.widthIncludingTrailingWhitespace.max(metrics.width)
        };
        (w, metrics.height.max(1.0))
    }
}

struct TargetSlot {
    rt: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
}

impl TargetSlot {
    const fn empty() -> Self {
        Self {
            rt: None,
            brush: None,
        }
    }

    fn reset(&mut self) {
        self.brush = None;
        self.rt = None;
    }

    fn ensure(&mut self, premultiplied: bool) -> Option<(ID2D1DCRenderTarget, ID2D1SolidColorBrush)> {
        if let (Some(rt), Some(brush)) = (&self.rt, &self.brush) {
            return Some((rt.clone(), brush.clone()));
        }
        let f = factories()?;
        let alpha_mode = if premultiplied {
            D2D1_ALPHA_MODE_PREMULTIPLIED
        } else {
            D2D1_ALPHA_MODE_IGNORE
        };
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: alpha_mode,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: Default::default(),
        };
        unsafe {
            let rt = f.d2d.CreateDCRenderTarget(&props).ok()?;
            let init_color = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };
            let brush = rt.CreateSolidColorBrush(&init_color, None).ok()?;
            self.rt = Some(rt.clone());
            self.brush = Some(brush.clone());
            Some((rt, brush))
        }
    }
}

thread_local! {
    static OPAQUE_SLOT: RefCell<TargetSlot> = const { RefCell::new(TargetSlot::empty()) };
    static PREMUL_SLOT: RefCell<TargetSlot> = const { RefCell::new(TargetSlot::empty()) };
}

fn identity_matrix() -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: 0.0,
        M32: 0.0,
    }
}

fn rotation_matrix(angle_rad: f32, cx: f32, cy: f32) -> Matrix3x2 {
    let (s, c) = angle_rad.sin_cos();
    Matrix3x2 {
        M11: c,
        M12: s,
        M21: -s,
        M22: c,
        M31: cx - c * cx + s * cy,
        M32: cy - s * cx - c * cy,
    }
}

/// Active Direct2D drawing session scoped between `BeginDraw` and `EndDraw`.
/// Always binds to `(0, 0, full_w, full_h)` and applies optional origin offset `(ox, oy)`
/// plus `PushAxisAlignedClip` so scrolled canvases never suffer `BindDC` offset artifacts.
pub struct D2dCanvas {
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    premultiplied: bool,
    ox: f32,
    oy: f32,
    clip_depth: usize,
    ended: bool,
}

impl D2dCanvas {
    /// Begin a Direct2D paint session on an opaque memory DC (`D2D1_ALPHA_MODE_IGNORE`, ClearType).
    pub fn begin_opaque(
        hdc: HDC,
        full_w: i32,
        full_h: i32,
        clip: Option<(i32, i32, i32, i32)>,
        ox: f32,
        oy: f32,
    ) -> Option<Self> {
        Self::begin_inner(hdc, full_w, full_h, clip, ox, oy, false, false)
    }

    /// Begin a Direct2D paint session on a premultiplied ARGB memory DC (`GRAYSCALE` text).
    /// Clears to transparent `(0, 0, 0, 0)` when `clear` is true.
    pub fn begin_premultiplied(
        hdc: HDC,
        full_w: i32,
        full_h: i32,
        clip: Option<(i32, i32, i32, i32)>,
        ox: f32,
        oy: f32,
        clear: bool,
    ) -> Option<Self> {
        Self::begin_inner(hdc, full_w, full_h, clip, ox, oy, true, clear)
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_inner(
        hdc: HDC,
        full_w: i32,
        full_h: i32,
        clip: Option<(i32, i32, i32, i32)>,
        ox: f32,
        oy: f32,
        premultiplied: bool,
        clear: bool,
    ) -> Option<Self> {
        let w = full_w.max(1);
        let h = full_h.max(1);
        let pair = if premultiplied {
            PREMUL_SLOT.with(|s| s.borrow_mut().ensure(true))
        } else {
            OPAQUE_SLOT.with(|s| s.borrow_mut().ensure(false))
        };
        let (rt, brush) = pair?;

        let full_rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        unsafe {
            if rt.BindDC(hdc, &full_rect).is_err() {
                if premultiplied {
                    PREMUL_SLOT.with(|s| s.borrow_mut().reset());
                } else {
                    OPAQUE_SLOT.with(|s| s.borrow_mut().reset());
                }
                let (rt2, brush2) = if premultiplied {
                    PREMUL_SLOT.with(|s| s.borrow_mut().ensure(true))
                } else {
                    OPAQUE_SLOT.with(|s| s.borrow_mut().ensure(false))
                }?;
                rt2.BindDC(hdc, &full_rect).ok()?;
                return Self::start_frame(rt2, brush2, clip, ox, oy, premultiplied, clear);
            }
        }
        Self::start_frame(rt, brush, clip, ox, oy, premultiplied, clear)
    }

    fn start_frame(
        rt: ID2D1DCRenderTarget,
        brush: ID2D1SolidColorBrush,
        clip: Option<(i32, i32, i32, i32)>,
        ox: f32,
        oy: f32,
        premultiplied: bool,
        clear: bool,
    ) -> Option<Self> {
        unsafe {
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.SetTextAntialiasMode(if premultiplied {
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
            } else {
                D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE
            });
            rt.BeginDraw();
            rt.SetTransform(&identity_matrix());
            if premultiplied && clear {
                let z = D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                };
                rt.Clear(Some(&z));
            }
            let mut clip_depth = 0usize;
            if let Some((cx, cy, cw, ch)) = clip {
                let r = D2D_RECT_F {
                    left: cx as f32,
                    top: cy as f32,
                    right: (cx + cw.max(0)) as f32,
                    bottom: (cy + ch.max(0)) as f32,
                };
                rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
                clip_depth = 1;
            }
            Some(Self {
                rt,
                brush,
                premultiplied,
                ox,
                oy,
                clip_depth,
                ended: false,
            })
        }
    }

    /// Update the drawing origin offset (e.g., for scroll views).
    pub fn set_origin(&mut self, ox: f32, oy: f32) {
        self.ox = ox;
        self.oy = oy;
    }

    /// Current origin offset.
    pub fn origin(&self) -> (f32, f32) {
        (self.ox, self.oy)
    }

    /// Push an axis-aligned clip rectangle in canvas coordinates (affected by `origin`).
    pub fn push_clip(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let r = D2D_RECT_F {
            left: x + self.ox,
            top: y + self.oy,
            right: x + self.ox + w.max(0.0),
            bottom: y + self.oy + h.max(0.0),
        };
        unsafe {
            self.rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
        }
        self.clip_depth += 1;
    }

    /// Pop the most recently pushed clip rectangle.
    pub fn pop_clip(&mut self) {
        if self.clip_depth > 0 {
            unsafe {
                self.rt.PopAxisAlignedClip();
            }
            self.clip_depth -= 1;
        }
    }

    /// Rotate subsequent draws around `(cx, cy)` (in canvas coordinates) by `angle_rad`.
    pub fn set_rotation(&mut self, angle_rad: f32, cx: f32, cy: f32) {
        let m = rotation_matrix(angle_rad, cx + self.ox, cy + self.oy);
        unsafe {
            self.rt.SetTransform(&m);
        }
    }

    /// Reset any active rotation/scale transform back to identity.
    pub fn reset_transform(&mut self) {
        unsafe {
            self.rt.SetTransform(&identity_matrix());
        }
    }

    /// Fill the entire clip / target with a solid color.
    pub fn clear(&mut self, rgb: u32, alpha: u8) {
        let c = color_f(rgb, alpha);
        unsafe {
            self.rt.Clear(Some(&c));
        }
    }

    #[inline]
    fn set_brush(&mut self, rgb: u32, alpha: u8) {
        let c = color_f(rgb, alpha);
        unsafe {
            self.brush.SetColor(&c);
        }
    }

    /// Fill a crisp axis-aligned rectangle.
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgb: u32, alpha: u8) {
        if w <= 0.0 || h <= 0.0 || alpha == 0 {
            return;
        }
        self.set_brush(rgb, alpha);
        let r = D2D_RECT_F {
            left: x + self.ox,
            top: y + self.oy,
            right: x + self.ox + w,
            bottom: y + self.oy + h,
        };
        unsafe {
            self.rt.FillRectangle(&r, &self.brush);
        }
    }

    /// Stroke a pixel-snapped rectangle inside its bounds (`inset = stroke_w * 0.5`).
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        stroke_w: f32,
        rgb: u32,
        alpha: u8,
    ) {
        if w <= 0.0 || h <= 0.0 || stroke_w <= 0.0 || alpha == 0 {
            return;
        }
        self.set_brush(rgb, alpha);
        let inset = stroke_w * 0.5;
        let r = D2D_RECT_F {
            left: x + self.ox + inset,
            top: y + self.oy + inset,
            right: (x + self.ox + w - inset).max(x + self.ox + inset),
            bottom: (y + self.oy + h - inset).max(y + self.oy + inset),
        };
        unsafe {
            self.rt.DrawRectangle(&r, &self.brush, stroke_w, None);
        }
    }

    /// Fill a rounded rectangle cleanly with Direct2D antialiasing.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_round(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, rgb: u32, alpha: u8) {
        if w <= 0.0 || h <= 0.0 || alpha == 0 {
            return;
        }
        self.set_brush(rgb, alpha);
        let r_clamped = radius.max(0.0).min(w * 0.5).min(h * 0.5);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + self.ox,
                top: y + self.oy,
                right: x + self.ox + w,
                bottom: y + self.oy + h,
            },
            radiusX: r_clamped,
            radiusY: r_clamped,
        };
        unsafe {
            self.rt.FillRoundedRectangle(&rr, &self.brush);
        }
    }

    /// Stroke a rounded rectangle inside its bounds (`inset = stroke_w * 0.5`) so 1px borders
    /// align crisply to device pixel centers without GDI+ `PixelOffsetModeHalf` smearing.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_round(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        stroke_w: f32,
        rgb: u32,
        alpha: u8,
    ) {
        if w <= 0.0 || h <= 0.0 || stroke_w <= 0.0 || alpha == 0 {
            return;
        }
        self.set_brush(rgb, alpha);
        let inset = stroke_w * 0.5;
        let iw = (w - stroke_w).max(0.0);
        let ih = (h - stroke_w).max(0.0);
        let r_clamped = (radius - inset).max(0.0).min(iw * 0.5).min(ih * 0.5);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + self.ox + inset,
                top: y + self.oy + inset,
                right: x + self.ox + w - inset,
                bottom: y + self.oy + h - inset,
            },
            radiusX: r_clamped,
            radiusY: r_clamped,
        };
        unsafe {
            self.rt
                .DrawRoundedRectangle(&rr, &self.brush, stroke_w, None);
        }
    }

    /// Fill + stroke a rounded rectangle with consistent geometry.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_and_stroke_round(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill_rgb: u32,
        fill_alpha: u8,
        stroke_rgb: u32,
        stroke_alpha: u8,
        stroke_w: f32,
    ) {
        self.fill_round(x, y, w, h, radius, fill_rgb, fill_alpha);
        self.stroke_round(x, y, w, h, radius, stroke_w, stroke_rgb, stroke_alpha);
    }

    /// Fill a circle centered at `(cx, cy)`.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, rgb: u32, alpha: u8) {
        if r <= 0.0 || alpha == 0 {
            return;
        }
        self.set_brush(rgb, alpha);
        let e = D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: cx + self.ox,
                y: cy + self.oy,
            },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.rt.FillEllipse(&e, &self.brush);
        }
    }

    /// Stroke a circle centered at `(cx, cy)`.
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, stroke_w: f32, rgb: u32, alpha: u8) {
        if r <= 0.0 || stroke_w <= 0.0 || alpha == 0 {
            return;
        }
        self.set_brush(rgb, alpha);
        let e = D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: cx + self.ox,
                y: cy + self.oy,
            },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.rt.DrawEllipse(&e, &self.brush, stroke_w, None);
        }
    }

    /// Draw an antialiased line segment from `(x1, y1)` to `(x2, y2)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stroke_w: f32,
        rgb: u32,
        alpha: u8,
    ) {
        if stroke_w <= 0.0 || alpha == 0 {
            return;
        }
        self.set_brush(rgb, alpha);
        unsafe {
            self.rt.DrawLine(
                D2D_POINT_2F {
                    x: x1 + self.ox,
                    y: y1 + self.oy,
                },
                D2D_POINT_2F {
                    x: x2 + self.ox,
                    y: y2 + self.oy,
                },
                &self.brush,
                stroke_w,
                None,
            );
        }
    }

    /// Fill a rounded rectangle using a linear gradient defined by normalized `[0.0..=1.0]`
    /// points `start_frac` and `end_frac` across `(w, h)`, and `(pos, rgb, alpha)` stops.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_round_linear_gradient(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        start: (f32, f32),
        end: (f32, f32),
        stops: &[(f32, u32, u8)],
    ) {
        if w <= 0.0 || h <= 0.0 || stops.is_empty() {
            return;
        }
        let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(pos, rgb, alpha)| D2D1_GRADIENT_STOP {
                position: pos.clamp(0.0, 1.0),
                color: color_f(rgb, alpha),
            })
            .collect();
        unsafe {
            let Ok(gsc) = self.rt.CreateGradientStopCollection(
                &d2d_stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            let lg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: D2D_POINT_2F {
                    x: x + self.ox + start.0 * w,
                    y: y + self.oy + start.1 * h,
                },
                endPoint: D2D_POINT_2F {
                    x: x + self.ox + end.0 * w,
                    y: y + self.oy + end.1 * h,
                },
            };
            let Ok(brush) = self.rt.CreateLinearGradientBrush(&lg_props, None, &gsc) else {
                return;
            };
            let r_clamped = radius.max(0.0).min(w * 0.5).min(h * 0.5);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x + self.ox,
                    top: y + self.oy,
                    right: x + self.ox + w,
                    bottom: y + self.oy + h,
                },
                radiusX: r_clamped,
                radiusY: r_clamped,
            };
            self.rt.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// Fill a rounded rectangle using a radial glow centered at `(cx_frac, cy_frac)`.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_round_radial_gradient(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        center: (f32, f32),
        rx: f32,
        ry: f32,
        stops: &[(f32, u32, u8)],
    ) {
        if w <= 0.0 || h <= 0.0 || rx <= 0.0 || ry <= 0.0 || stops.is_empty() {
            return;
        }
        let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(pos, rgb, alpha)| D2D1_GRADIENT_STOP {
                position: pos.clamp(0.0, 1.0),
                color: color_f(rgb, alpha),
            })
            .collect();
        unsafe {
            let Ok(gsc) = self.rt.CreateGradientStopCollection(
                &d2d_stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            let rg_props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: D2D_POINT_2F {
                    x: x + self.ox + center.0 * w,
                    y: y + self.oy + center.1 * h,
                },
                gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            let Ok(brush) = self.rt.CreateRadialGradientBrush(&rg_props, None, &gsc) else {
                return;
            };
            let r_clamped = radius.max(0.0).min(w * 0.5).min(h * 0.5);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x + self.ox,
                    top: y + self.oy,
                    right: x + self.ox + w,
                    bottom: y + self.oy + h,
                },
                radiusX: r_clamped,
                radiusY: r_clamped,
            };
            self.rt.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// Paint a soft analytical multi-ring rounded drop shadow beneath `(x, y, w, h)`.
    /// Ideal for floating layered cards (`overlay`, `caretlist`, `onscreen`, `pwhint`, hero stages).
    #[allow(clippy::too_many_arguments)]
    pub fn soft_shadow_round(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        offset_y: f32,
        blur_radius: f32,
        max_alpha: u8,
    ) {
        if w <= 0.0 || h <= 0.0 || blur_radius <= 0.0 || max_alpha == 0 {
            return;
        }
        const RINGS: usize = 6;
        let peak = max_alpha as f32 / (RINGS as f32 * 0.68);
        for i in 0..RINGS {
            let t = (i + 1) as f32 / RINGS as f32;
            let spread = blur_radius * t;
            // Smooth Gaussian-like falloff across rings.
            let falloff = (1.0 - t * 0.86).powi(2);
            let a = (peak * falloff).clamp(1.0, 255.0).round() as u8;
            self.fill_round(
                x - spread,
                y + offset_y * t - spread * 0.45,
                w + spread * 2.0,
                h + spread * 1.45,
                radius + spread,
                0x000000,
                a,
            );
        }
    }

    /// Draw a top-down BGRA bitmap (`0xAARRGGBB` premultiplied or opaque) at `(x, y, w, h)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_bgra_bitmap(
        &mut self,
        x: f32,
        y: f32,
        w: i32,
        h: i32,
        src: &[u32],
        dest_w: f32,
        dest_h: f32,
        opacity: f32,
    ) {
        if w <= 0 || h <= 0 || src.len() < (w * h) as usize {
            return;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let pitch = (w as u32) * 4;
        unsafe {
            let Ok(bmp) = self.rt.CreateBitmap(
                windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: w as u32,
                    height: h as u32,
                },
                Some(src.as_ptr() as *const c_void),
                pitch,
                &props,
            ) else {
                return;
            };
            let dst = D2D_RECT_F {
                left: x + self.ox,
                top: y + self.oy,
                right: x + self.ox + dest_w,
                bottom: y + self.oy + dest_h,
            };
            let src_r = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w as f32,
                bottom: h as f32,
            };
            self.rt.DrawBitmap(
                &bmp,
                Some(&dst),
                opacity.clamp(0.0, 1.0),
                Default::default(),
                Some(&src_r),
            );
        }
    }

    /// Render UTF-8 text via DirectWrite into `(x, y, w, h)` using crisp ClearType
    /// (opaque targets) or Grayscale coverage (premultiplied layered targets).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size_px: f32,
        face: FontFace,
        rgb: u32,
        alpha: u8,
        align: Align,
        valign: VAlign,
        wrap: bool,
        ellipsis: bool,
    ) {
        if text.is_empty() || w <= 0.0 || h <= 0.0 || alpha == 0 {
            return;
        }
        let Some(layout) =
            create_text_layout(text, size_px, face, w, h, align, valign, wrap, ellipsis)
        else {
            return;
        };
        self.set_brush(rgb, alpha);
        let opts = if self.premultiplied {
            D2D1_DRAW_TEXT_OPTIONS_CLIP
        } else {
            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
        };
        unsafe {
            self.rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: x + self.ox,
                    y: y + self.oy,
                },
                &layout,
                &self.brush,
                opts,
            );
        }
    }

    /// Finish the drawing frame (`EndDraw`). Automatically resets the thread-local
    /// target cache if Windows reports `D2DERR_RECREATE_TARGET`.
    pub fn finish(mut self) -> bool {
        self.end_internal()
    }

    fn end_internal(&mut self) -> bool {
        if self.ended {
            return true;
        }
        self.ended = true;
        unsafe {
            while self.clip_depth > 0 {
                self.rt.PopAxisAlignedClip();
                self.clip_depth -= 1;
            }
            let res = self.rt.EndDraw(None, None);
            if let Err(ref e) = res {
                if e.code() == D2DERR_RECREATE_TARGET {
                    if self.premultiplied {
                        PREMUL_SLOT.with(|s| s.borrow_mut().reset());
                    } else {
                        OPAQUE_SLOT.with(|s| s.borrow_mut().reset());
                    }
                }
                return false;
            }
            true
        }
    }
}

impl Drop for D2dCanvas {
    fn drop(&mut self) {
        if !self.ended {
            let _ = self.end_internal();
        }
    }
}

/// Reusable 32bpp top-down premultiplied ARGB DIBSection backed by Direct2D (`GRAYSCALE` text).
/// Ideal for `UpdateLayeredWindow` overlays and offscreen coverage masks.
pub struct LayeredD2d {
    dc: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl LayeredD2d {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        let mut s = Self {
            dc: HDC::default(),
            bmp: HBITMAP::default(),
            old_bmp: HGDIOBJ::default(),
            bits: null_mut(),
            w: 0,
            h: 0,
        };
        if !s.resize(w.max(1), h.max(1)) {
            return None;
        }
        Some(s)
    }

    /// Resize the backing 32bpp DIBSection if `(w, h)` changed.
    pub fn resize(&mut self, w: i32, h: i32) -> bool {
        let w = w.max(1);
        let h = h.max(1);
        if self.w == w && self.h == h && !self.bits.is_null() {
            return true;
        }
        unsafe {
            if !self.old_bmp.is_invalid() && !self.dc.is_invalid() {
                SelectObject(self.dc, self.old_bmp);
                self.old_bmp = HGDIOBJ::default();
            }
            if !self.bmp.is_invalid() {
                let _ = DeleteObject(self.bmp);
                self.bmp = HBITMAP::default();
            }
            if self.dc.is_invalid() {
                self.dc = CreateCompatibleDC(None);
                if self.dc.is_invalid() {
                    return false;
                }
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let Ok(bmp) = CreateDIBSection(self.dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return false;
            };
            if bmp.is_invalid() || bits.is_null() {
                return false;
            }
            self.old_bmp = SelectObject(self.dc, bmp);
            self.bmp = bmp;
            self.bits = bits as *mut u32;
            self.w = w;
            self.h = h;
            true
        }
    }

    pub fn width(&self) -> i32 {
        self.w
    }

    pub fn height(&self) -> i32 {
        self.h
    }

    pub fn dc(&self) -> HDC {
        self.dc
    }

    /// Access premultiplied BGRA (`0xAARRGGBB`) pixels after `D2dCanvas::finish()`.
    pub fn pixels(&self) -> &[u32] {
        if self.bits.is_null() || self.w <= 0 || self.h <= 0 {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize) }
    }

    /// Mutable access to premultiplied BGRA pixels for hybrid post-effects (e.g., film grain).
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        if self.bits.is_null() || self.w <= 0 || self.h <= 0 {
            return &mut [];
        }
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }

    /// Begin drawing onto the premultiplied surface (clears to transparent if `clear`).
    pub fn begin(&mut self, clear: bool) -> Option<D2dCanvas> {
        D2dCanvas::begin_premultiplied(self.dc, self.w, self.h, None, 0.0, 0.0, clear)
    }

    /// Cut an anti-aliased rounded-rectangle transparent hole out of this premultiplied
    /// surface (call after `D2dCanvas::finish()`).
    pub fn punch_round_hole(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        if self.bits.is_null() || self.w <= 0 || self.h <= 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let hx = (w * 0.5 - r).max(0.0);
        let hy = (h * 0.5 - r).max(0.0);
        let x0 = ((x - 1.5).floor() as i32).max(0);
        let x1 = ((x + w + 1.5).ceil() as i32).min(self.w);
        let y0 = ((y - 1.5).floor() as i32).max(0);
        let y1 = ((y + h + 1.5).ceil() as i32).min(self.h);
        let stride = self.w as usize;
        let px = self.pixels_mut();
        for py in y0..y1 {
            let dy = (py as f32 + 0.5 - cy).abs() - hy;
            for px_i in x0..x1 {
                let dx = (px_i as f32 + 0.5 - cx).abs() - hx;
                let sd = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                if sd <= -0.5 {
                    px[py as usize * stride + px_i as usize] = 0;
                } else if sd < 0.5 {
                    let cov = (sd + 0.5).clamp(0.0, 1.0);
                    let idx = py as usize * stride + px_i as usize;
                    let argb = px[idx];
                    let a = ((argb >> 24) & 0xFF) as f32 * cov;
                    let rr = ((argb >> 16) & 0xFF) as f32 * cov;
                    let g = ((argb >> 8) & 0xFF) as f32 * cov;
                    let b = (argb & 0xFF) as f32 * cov;
                    px[idx] = ((a.round() as u32) << 24)
                        | ((rr.round() as u32) << 16)
                        | ((g.round() as u32) << 8)
                        | (b.round() as u32);
                }
            }
        }
    }

    /// Present the premultiplied surface to a `WS_EX_LAYERED` window via `UpdateLayeredWindow`.
    pub fn present(&self, hwnd: HWND, x: i32, y: i32, master_alpha: u8) -> bool {
        if self.dc.is_invalid() || self.w <= 0 || self.h <= 0 {
            return false;
        }
        let pt_dst = POINT { x, y };
        let sz = SIZE {
            cx: self.w,
            cy: self.h,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let bf = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: master_alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pt_dst),
                Some(&sz),
                self.dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&bf),
                ULW_ALPHA,
            )
            .is_ok()
        }
    }
}

impl Drop for LayeredD2d {
    fn drop(&mut self) {
        unsafe {
            if !self.old_bmp.is_invalid() && !self.dc.is_invalid() {
                SelectObject(self.dc, self.old_bmp);
            }
            if !self.bmp.is_invalid() {
                let _ = DeleteObject(self.bmp);
            }
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

thread_local! {
    static MASK_SCRATCH: RefCell<Option<LayeredD2d>> = const { RefCell::new(None) };
}

/// Render crisp DirectWrite grayscale coverage (`0..=255` per pixel) for `text`
/// into a `(w, h, coverage)` buffer without GDI ClearType RGB fringing.
pub fn render_grayscale_text_mask(
    text: &str,
    size_px: f32,
    face: FontFace,
    w: i32,
    h: i32,
    align: Align,
    valign: VAlign,
) -> Option<(i32, i32, Vec<u8>)> {
    let w = w.max(1);
    let h = h.max(1);
    MASK_SCRATCH.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = LayeredD2d::new(w, h);
        }
        let surf = slot.as_mut()?;
        if !surf.resize(w, h) {
            return None;
        }
        let mut canvas = surf.begin(true)?;
        canvas.draw_text(
            text,
            0.0,
            0.0,
            w as f32,
            h as f32,
            size_px,
            face,
            0xFFFFFF,
            255,
            align,
            valign,
            false,
            false,
        );
        if !canvas.finish() {
            return None;
        }
        let cov: Vec<u8> = surf.pixels().iter().map(|&px| (px >> 24) as u8).collect();
        Some((w, h, cov))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_and_custom_fonts_loaded() {
        assert!(init(), "Direct2D / DirectWrite must initialize");
        let f = factories().expect("factories ready");
        let custom = f
            .custom_fonts
            .as_ref()
            .expect("custom in-memory font collection must load");
        for fam in [FAMILY_LOOPLESS, FAMILY_LOOPED] {
            let wide = utf16z(fam);
            let mut idx = 0u32;
            let mut exists = BOOL::from(false);
            unsafe {
                custom
                    .FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
                    .expect("FindFamilyName");
            }
            assert!(exists.as_bool(), "missing embedded family {fam}");
        }
    }

    #[test]
    fn opaque_d2d_renders_crisp_text_and_round_rect() {
        let surf = LayeredD2d::new(240, 80).expect("dib");
        {
            let mut c = D2dCanvas::begin_opaque(surf.dc(), 240, 80, None, 0.0, 0.0)
                .expect("begin_opaque");
            c.clear(0xF6F7FB, 255);
            c.fill_and_stroke_round(8.0, 8.0, 224.0, 64.0, 12.0, 0xFFFFFF, 255, 0xCBD5E1, 255, 1.0);
            c.draw_text(
                "สวัสดี RightType",
                20.0,
                12.0,
                200.0,
                56.0,
                16.0,
                FontFace::BodyBold,
                0x111827,
                255,
                Align::Center,
                VAlign::Center,
                false,
                true,
            );
            assert!(c.finish(), "Opaque EndDraw must succeed");
        }
        let px = surf.pixels();
        assert_eq!(px.len(), 240 * 80);
        // Inside card background should be white (ignoring top byte on opaque DIB), and dark text pixels present.
        assert_eq!(px[20 * 240 + 12] & 0x00FF_FFFF, 0x00FF_FFFF);
        let dark_glyph_pixels = px
            .iter()
            .filter(|&&p| {
                let r = (p >> 16) & 0xFF;
                let g = (p >> 8) & 0xFF;
                let b = p & 0xFF;
                r < 0x80 && g < 0x80 && b < 0x80
            })
            .count();
        assert!(
            dark_glyph_pixels > 40,
            "expected DirectWrite text pixels, got {dark_glyph_pixels}"
        );
    }

    #[test]
    fn layered_d2d_premultiplied_grayscale_text_and_shadow() {
        let mut surf = LayeredD2d::new(220, 90).expect("layered");
        {
            let mut c = surf.begin(true).expect("begin premultiplied");
            c.soft_shadow_round(16.0, 12.0, 188.0, 56.0, 12.0, 4.0, 8.0, 38);
            c.fill_and_stroke_round(16.0, 12.0, 188.0, 56.0, 12.0, 0x1E222A, 240, 0x4B5563, 255, 1.0);
            c.draw_text(
                "ภาษาไทย UI",
                24.0,
                16.0,
                172.0,
                48.0,
                15.0,
                FontFace::TitleBold,
                0xFFFFFF,
                255,
                Align::Center,
                VAlign::Center,
                false,
                true,
            );
            assert!(
                c.finish(),
                "Premultiplied EndDraw with GRAYSCALE text must succeed"
            );
        }
        let px = surf.pixels();
        assert_eq!(px[0] >> 24, 0, "corner outside shadow must stay transparent");
        let mid_alpha = px[40 * 220 + 30] >> 24;
        assert!(mid_alpha >= 230, "card interior alpha={mid_alpha}");
        // Verify premultiplied invariant: RGB channels <= Alpha
        for (idx, &p) in px.iter().enumerate() {
            let a = (p >> 24) & 0xFF;
            let r = (p >> 16) & 0xFF;
            let g = (p >> 8) & 0xFF;
            let b = p & 0xFF;
            assert!(
                r <= a && g <= a && b <= a,
                "non-premultiplied pixel at {idx}: ARGB={p:#010x}"
            );
        }
    }

    #[test]
    fn render_grayscale_text_mask_produces_smooth_coverage() {
        let (w, h, cov) = render_grayscale_text_mask(
            "สวัสดี right",
            15.0,
            FontFace::BodyBold,
            160,
            32,
            Align::Center,
            VAlign::Center,
        )
        .expect("grayscale mask");
        assert_eq!((w, h), (160, 32));
        let non_zero = cov.iter().filter(|&&a| a > 0).count();
        let aa_steps = cov.iter().filter(|&&a| a > 8 && a < 248).count();
        assert!(non_zero > 50, "mask empty: {non_zero}");
        assert!(aa_steps > 10, "expected antialiased coverage steps: {aa_steps}");
    }

    #[test]
    fn punch_round_hole_clears_interior_and_keeps_outer_premultiplied() {
        let mut surf = LayeredD2d::new(100, 80).expect("layered d2d");
        {
            let mut c = surf.begin(true).expect("begin");
            c.fill_rect(0.0, 0.0, 100.0, 80.0, 0x101218, 200);
            assert!(c.finish());
        }
        surf.punch_round_hole(20.0, 15.0, 60.0, 50.0, 8.0);
        let px = surf.pixels();
        assert_eq!(px[40 * 100 + 50], 0, "hole center must be transparent");
        assert!((px[2 * 100 + 2] >> 24) >= 190, "outer curtain must stay dimmed");
    }
}
