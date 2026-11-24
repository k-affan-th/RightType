//! RightType's look — Windows only.
//!
//! A small retained UI kit shared by the Settings, Welcome and Statistics
//! windows:
//!
//! - **DPI**: the process is per-monitor-DPI-aware (v2, see `main`), and every
//!   length here is written in 96-DPI units and scaled with [`px`], so text and
//!   shapes are crisp at 125–200 %. A window opens at the DPI of the monitor
//!   under the mouse; dragged to a monitor with another scale it re-lays itself
//!   out (`WM_DPICHANGED`) instead of being bitmap-stretched.
//! - **Theme**: a light and a dark palette; [`refresh`] follows the Windows
//!   "app mode" setting each time a window opens.
//! - **Controls** are real Win32 `BUTTON`/`STATIC`/`EDIT` children — toggles are
//!   genuine check boxes, the mode picker and navigation are genuine radio
//!   buttons — so keyboard navigation (Tab, arrows, Space) and screen readers
//!   keep working. Only their *painting* is ours: buttons through
//!   `NM_CUSTOMDRAW`, text through `SS_OWNERDRAW`, shapes anti-aliased with
//!   GDI+ and text with ClearType GDI.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU8, Ordering};
use std::sync::OnceLock;

use righttype::motion;
use righttype::theme::{self, type_scale, AccentTemplate, ThemeTokens};
use righttype::ui_layout::{Band, BandKind, LayoutResult, RuleLine};

use native_windows_gui as nwg;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, EndPaint,
    GetViewportOrgEx, IntersectClipRect, MonitorFromRect, ScreenToClient, SelectClipRgn,
    WindowFromDC, HBITMAP, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, InvalidateRect, SelectObject,
    SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HBRUSH, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    TRANSPARENT,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath,
    GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDrawLine, GdipDrawPath, GdipFillEllipse, GdipFillPath, GdipSetPenEndCap,
    GdipSetPenStartCap, GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdiplusStartup,
    GdiplusStartupInput, GpBrush, GpGraphics, GpPath, GpPen, GpSolidFill, LineCapRound,
    PixelOffsetModeHalf, SmoothingModeAntiAlias, UnitPixel,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetActiveWindow, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, CreateWindowExW, DefWindowProcW, DeferWindowPos, DestroyWindow,
    DispatchMessageW, EndDeferWindowPos, GetClientRect, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, KillTimer,
    LoadCursorW, PostQuitMessage, RegisterClassW, SendMessageW, SetLayeredWindowAttributes,
    SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, SystemParametersInfoW,
    TranslateMessage, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, GWL_STYLE,
    HMENU, IDC_ARROW, LWA_ALPHA, MINMAXINFO, MSG, SET_WINDOW_POS_FLAGS, SPI_GETCLIENTAREAANIMATION,
    SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOMOVE,
    SWP_NOREDRAW, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
    WS_EX_CONTROLPARENT, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_POPUP,
    WS_THICKFRAME,
};
use zeroize::Zeroize;

// ------------------------------------------------------------------ palette

/// A colour as `0xRRGGBB`.
pub type Rgb = u32;

/// `a` moved `percent` (0–100) of the way to `b`.
pub fn blend(a: Rgb, b: Rgb, percent: u8) -> Rgb {
    let t = percent.min(100) as u32;
    let ch = |c: Rgb, s: u32| (c >> s) & 0xFF;
    [0, 8, 16]
        .iter()
        .map(|&sh| ((ch(a, sh) * (100 - t) + ch(b, sh) * t) / 100) << sh)
        .sum()
}

/// Every colour the windows use.
#[derive(Clone, PartialEq, Eq)]
pub struct Palette {
    /// Window background and navigation rail.
    pub bg: Rgb,
    /// Content pane, buttons, fields.
    pub surface: Rgb,
    /// Row or nav item under the pointer.
    pub surface_hover: Rgb,
    /// Inset fields: segmented track, text boxes.
    pub inset: Rgb,
    /// Outline of a control (switch off, field, button, key cap).
    pub border: Rgb,
    /// Rules between rows (decorative).
    pub hairline: Rgb,
    pub text: Rgb,
    pub text_dim: Rgb,
    /// Inactive control text.
    pub disabled: Rgb,
    pub accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_pressed: Rgb,
    /// Accent wash behind selected rows/chips.
    pub wash: Rgb,
    /// Text and knobs drawn on the accent colour.
    pub on_accent: Rgb,
    /// Warning text/icon and row background.
    pub attention: Rgb,
    pub attention_fill: Rgb,
    /// Error text/icon and row background.
    pub danger: Rgb,
    pub danger_fill: Rgb,
    /// Hyperlink text ("More", links).
    pub link: Rgb,
    /// Secondary buttons.
    pub button: Rgb,
    pub button_hover: Rgb,
    pub button_pressed: Rgb,
    pub btn_text: Rgb,
    /// Segmented control track and active thumb.
    pub seg_track: Rgb,
    pub seg_thumb: Rgb,
    /// An "off" switch's outline and knob.
    pub toggle_off: Rgb,
    /// Key caps on the hotkeys page and figures.
    pub keycap: Rgb,
    pub keycap_border: Rgb,
    /// Offer capsule accent border edge.
    pub offer_edge: Rgb,
}

impl Palette {
    fn from_tokens(t: ThemeTokens) -> Self {
        Self {
            bg: t.bg,
            surface: t.surface,
            surface_hover: t.hover,
            inset: t.seg_track,
            border: t.border,
            hairline: t.hairline,
            text: t.text,
            text_dim: t.text2,
            disabled: t.disabled,
            accent: t.ink,
            accent_hover: t.ink_hover,
            accent_pressed: t.ink_pressed,
            wash: t.wash,
            on_accent: t.on_ink,
            attention: t.attention,
            attention_fill: t.attention_fill,
            danger: t.danger,
            danger_fill: t.danger_fill,
            link: t.ink,
            button: t.surface,
            button_hover: t.hover,
            button_pressed: t.seg_track,
            btn_text: t.text,
            seg_track: t.seg_track,
            seg_thumb: t.seg_thumb,
            toggle_off: t.border,
            keycap: t.keycap,
            keycap_border: t.border,
            offer_edge: t.offer_edge,
        }
    }
}

static DARK_MODE: AtomicBool = AtomicBool::new(true);
/// Windows' High Contrast is on: every colour comes from the system's
/// contrast theme instead (see [`contrast_palette`]).
static HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);
static ACCENT_TEMPLATE: AtomicU8 = AtomicU8::new(0);
static TEXT_SCALE: AtomicU32 = AtomicU32::new(100);
/// Currently active palette pointer. Only replaced (never freed, `'static`
/// borrows) when computed tokens differ from what is currently active.
static ACTIVE_PAL: AtomicPtr<Palette> = AtomicPtr::new(std::ptr::null_mut());
static DPI: AtomicU32 = AtomicU32::new(96);

/// Active accent template.
pub fn accent_template() -> AccentTemplate {
    let idx = ACCENT_TEMPLATE.load(Ordering::Relaxed) as usize;
    AccentTemplate::ALL.get(idx).copied().unwrap_or_default()
}

/// Set the active accent template and rebuild the live palette immediately.
pub fn set_accent_template(template: AccentTemplate) {
    let at = AccentTemplate::ALL
        .iter()
        .position(|t| *t == template)
        .unwrap_or(0);
    ACCENT_TEMPLATE.store(at as u8, Ordering::Relaxed);
    rebuild_palette();
}

/// Whether Windows' High Contrast was active at the last [`refresh`].
pub fn is_high_contrast() -> bool {
    HIGH_CONTRAST.load(Ordering::Relaxed)
}

/// Current effective display DPI stored for UI painting.
#[allow(dead_code)]
pub fn dpi_now() -> u32 {
    DPI.load(Ordering::Relaxed)
}

/// Convert a device-pixel length at `dpi` back into 96-DPI units (ceiling for positive values).
pub fn to96(dev_px: i32, dpi: u32) -> i32 {
    let d = dpi.max(1) as i32;
    if dev_px > 0 {
        (dev_px * 96 + d - 1) / d
    } else {
        (dev_px * 96) / d
    }
}

/// Whether Windows client-area animations are enabled.
pub fn animations_on() -> bool {
    let mut on: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_err() || on != 0
}

/// Current Windows Accessibility text scale percentage (`100..=225`).
pub fn text_scale_pct() -> u32 {
    TEXT_SCALE.load(Ordering::Relaxed)
}

fn store_palette(fresh: Palette) {
    let old = ACTIVE_PAL.load(Ordering::Acquire);
    if !old.is_null() && unsafe { &*old } == &fresh {
        return;
    }
    let next = Box::into_raw(Box::new(fresh));
    let _ = ACTIVE_PAL.swap(next, Ordering::AcqRel);
}

fn rebuild_palette() {
    let tmpl = accent_template();
    let sys = (tmpl == AccentTemplate::System)
        .then(windows_accent_rgb)
        .flatten();
    let light_ink = theme::tokens(tmpl, false, sys).ink;
    let dark_ink = theme::tokens(tmpl, true, sys).ink;
    righttype::liquid_ink::set_accent_pair(light_ink, dark_ink);

    if HIGH_CONTRAST.load(Ordering::Relaxed) {
        let hc = contrast_palette();
        righttype::liquid_ink::set_accent_pair(hc.accent, hc.accent);
        store_palette(hc);
    } else {
        let dark = is_dark();
        store_palette(Palette::from_tokens(theme::tokens(tmpl, dark, sys)));
    }
}

/// Re-read the Windows theme, accent colour, text scale, and High Contrast
/// without changing the stored DPI (useful on `WM_SETTINGCHANGE`).
fn refresh_appearance() {
    let contrast = high_contrast();
    HIGH_CONTRAST.store(contrast, Ordering::Relaxed);
    TEXT_SCALE.store(read_text_scale(), Ordering::Relaxed);
    if !contrast {
        DARK_MODE.store(preferred_dark(), Ordering::Relaxed);
    }
    rebuild_palette();
    if contrast {
        DARK_MODE.store(luminance(pal().bg) < 0x80, Ordering::Relaxed);
    }
}

/// Re-read the Windows theme, accent colour, text scale, and DPI. Call when a
/// window opens: it will open on the monitor under the mouse (see
/// [`size_and_center`]), at that monitor's DPI.
pub fn refresh() {
    DPI.store(monitor_dpi(cursor_monitor()), Ordering::Relaxed);
    refresh_appearance();
}

/// The theme to use: Windows' app setting. A debug build takes
/// `RIGHTTYPE_THEME=light|dark` instead, to look at a theme without changing
/// the one Windows has.
fn preferred_dark() -> bool {
    if let Ok(theme) = std::env::var("RIGHTTYPE_THEME") {
        match theme.as_str() {
            "light" => return false,
            "dark" => return true,
            _ => {}
        }
    }
    windows_prefers_dark()
}

/// The monitor under the mouse pointer.
pub fn cursor_monitor() -> HMONITOR {
    unsafe {
        let mut pt = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut pt);
        MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
    }
}

/// The effective DPI of `monitor` (the system DPI if Windows cannot say).
pub fn monitor_dpi(monitor: HMONITOR) -> u32 {
    let (mut x, mut y) = (0u32, 0u32);
    let ok = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }.is_ok();
    let dpi = if ok && x != 0 {
        x
    } else {
        unsafe { GetDpiForSystem() }
    };
    if dpi == 0 {
        96
    } else {
        dpi
    }
}

/// The work area (the screen minus the taskbar) of `monitor`, in physical
/// pixels.
pub fn work_area(monitor: HMONITOR) -> RECT {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return info.rcWork;
    }
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    wa
}

/// Is Windows' High Contrast on? Read live (cheap).
pub fn high_contrast() -> bool {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::SPI_GETHIGHCONTRAST;
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

/// A system colour as `0xRRGGBB`.
pub fn sys_rgb(index: windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX) -> Rgb {
    let c = unsafe { windows::Win32::Graphics::Gdi::GetSysColor(index) };
    ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

fn luminance(rgb: Rgb) -> u32 {
    let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
    (r * 299 + g * 587 + b * 114) / 1000
}

/// The contrast theme's own colours, used as they are: text on window
/// colour, the selection colours for anything picked or primary, and plain
/// outlines instead of subtle fills (which a contrast theme does not have).
fn contrast_palette() -> Palette {
    use windows::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
        COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    };
    let window = sys_rgb(COLOR_WINDOW);
    let text = sys_rgb(COLOR_WINDOWTEXT);
    let hi = sys_rgb(COLOR_HIGHLIGHT);
    let hi_text = sys_rgb(COLOR_HIGHLIGHTTEXT);
    let btn_face = sys_rgb(COLOR_BTNFACE);
    Palette {
        bg: window,
        surface: window,
        surface_hover: window,
        inset: window,
        border: text,
        hairline: text,
        text,
        text_dim: text,
        disabled: sys_rgb(COLOR_GRAYTEXT),
        accent: hi,
        accent_hover: hi,
        accent_pressed: hi,
        wash: window,
        on_accent: hi_text,
        attention: text,
        attention_fill: window,
        danger: text,
        danger_fill: window,
        link: sys_rgb(COLOR_HOTLIGHT),
        button: btn_face,
        button_hover: btn_face,
        button_pressed: btn_face,
        btn_text: sys_rgb(COLOR_BTNTEXT),
        seg_track: window,
        seg_thumb: hi,
        toggle_off: text,
        keycap: window,
        keycap_border: text,
        offer_edge: hi,
    }
}

/// The palette for the current theme.
pub fn pal() -> &'static Palette {
    let p = ACTIVE_PAL.load(Ordering::Acquire);
    if !p.is_null() {
        return unsafe { &*p };
    }
    let fresh = Palette::from_tokens(theme::tokens(accent_template(), is_dark(), None));
    let ptr = Box::into_raw(Box::new(fresh));
    match ACTIVE_PAL.compare_exchange(
        std::ptr::null_mut(),
        ptr,
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        Ok(_) => unsafe { &*ptr },
        Err(existing) => {
            unsafe { drop(Box::from_raw(ptr)) };
            unsafe { &*existing }
        }
    }
}

pub fn is_dark() -> bool {
    DARK_MODE.load(Ordering::Relaxed)
}

/// A DWORD of the current user's registry, if it is there.
pub fn user_dword(key: &str, value: &str) -> Option<u32> {
    let key: Vec<u16> = format!("{key}\0").encode_utf16().collect();
    let value: Vec<u16> = format!("{value}\0").encode_utf16().collect();
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(data)
}

/// Windows' own autocorrect for the hardware keyboard (Settings → Time &
/// language → Typing) is on: it may change an English word again after
/// RightType wrote it.
pub fn windows_autocorrects() -> bool {
    user_dword(
        "Software\\Microsoft\\Input\\Settings",
        "EnableHwkbAutocorrection",
    ) == Some(1)
}

/// `AppsUseLightTheme` = 0 means the user chose dark apps. Missing = light,
/// the Windows default.
fn windows_prefers_dark() -> bool {
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    status.is_ok() && data == 0
}

/// Windows DWM accent colour (`0xAABBGGRR` -> `0xRRGGBB`), if available.
pub fn windows_accent_rgb() -> Option<Rgb> {
    let abgr = user_dword("Software\\Microsoft\\Windows\\DWM", "AccentColor")?;
    let r = abgr & 0xFF;
    let g = (abgr >> 8) & 0xFF;
    let b = (abgr >> 16) & 0xFF;
    Some((r << 16) | (g << 8) | b)
}

/// Windows Ease-of-Access text scale (`100..=225`), overridable in debug builds
/// or tests via `RIGHTTYPE_TEXT_SCALE`.
fn read_text_scale() -> u32 {
    if let Ok(raw) = std::env::var("RIGHTTYPE_TEXT_SCALE") {
        if let Ok(pct) = raw.trim().parse::<u32>() {
            return type_scale::clamp_text_scale(pct);
        }
    }
    user_dword(
        "Software\\Microsoft\\Accessibility",
        "TextScaleFactor",
    )
    .map(type_scale::clamp_text_scale)
    .unwrap_or(100)
}

/// Scale a 96-DPI length to the display.
pub fn px(v: i32) -> i32 {
    px_at(v, DPI.load(Ordering::Relaxed))
}

/// Scale a 96-DPI length to a display of `dpi`.
pub fn px_at(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32 + 48) / 96
}

/// Scale a 96-DPI font length by both current display DPI and Windows text scale.
pub fn text_px(v: i32) -> i32 {
    text_px_at(v, DPI.load(Ordering::Relaxed), text_scale_pct())
}

/// Scale a 96-DPI font length by `dpi` and `text_scale` (`100..=225`).
pub fn text_px_at(v: i32, dpi: u32, text_scale: u32) -> i32 {
    let scale = type_scale::clamp_text_scale(text_scale) as i64;
    let d = dpi.max(1) as i64;
    let n = v as i64 * d * scale;
    let half = 4800i64 * n.signum();
    ((n + half) / 9600) as i32
}

pub fn pxf(v: f32) -> f32 {
    v * DPI.load(Ordering::Relaxed) as f32 / 96.0
}

pub fn colorref(rgb: Rgb) -> COLORREF {
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

fn argb(rgb: Rgb) -> u32 {
    0xFF00_0000 | rgb
}

// ------------------------------------------------------------------ fonts

/// The fonts one window uses, sized for the current DPI and Windows text scale.
pub struct Fonts {
    pub body: HFONT,
    pub body_strong: HFONT,
    pub small: HFONT,
    pub caption_strong: HFONT,
    pub micro: HFONT,
    pub subtitle: HFONT,
    pub title: HFONT,
    pub display: HFONT,
    /// Windows' icon font for navigation and controls (not text-scaled);
    /// `None` where the system has none.
    pub icons: Option<HFONT>,
    pub icons_small: Option<HFONT>,
}

impl Fonts {
    pub fn new() -> Fonts {
        Fonts {
            body: make_font(type_scale::BODY, 400),
            body_strong: make_font(type_scale::BODY, 600),
            small: make_font(type_scale::CAPTION, 400),
            caption_strong: make_font(type_scale::CAPTION, 600),
            micro: make_font(type_scale::MICRO, 600),
            subtitle: make_heading_font(type_scale::SUBTITLE, 600),
            title: make_heading_font(type_scale::TITLE, 600),
            display: make_heading_font(type_scale::TITLE, 600),
            icons: make_icon_font(16),
            icons_small: make_icon_font(13),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [
            self.body,
            self.body_strong,
            self.small,
            self.caption_strong,
            self.micro,
            self.subtitle,
            self.title,
            self.display,
        ]
        .into_iter()
        .chain(self.icons)
        .chain(self.icons_small)
        {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
        }
    }
}

/// The interface typefaces (SIL OFL 1.1, `assets/fonts`), embedded in the binary:
/// - **IBM Plex Sans Thai Looped** for body text, descriptions, controls, and capsules
/// - **IBM Plex Sans Thai** (Loopless) for titles and subtitles
///
/// GDI registers each weight/cut under its own 31-char-safe family name.
static FONT_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexSansThai-Regular.ttf");
static FONT_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexSansThai-SemiBold.ttf");
static FONT_LOOPED_REGULAR: &[u8] =
    include_bytes!("../assets/fonts/IBMPlexSansThaiLooped-Regular.ttf");
static FONT_LOOPED_SEMIBOLD: &[u8] =
    include_bytes!("../assets/fonts/IBMPlexSansThaiLooped-SemiBold.ttf");
const FACE_REGULAR: &str = "IBM Plex Sans Thai";
const FACE_SEMIBOLD: &str = "IBM Plex Sans Thai SmBld";
const FACE_LOOPED_REGULAR: &str = "IBM Plex Sans Thai Looped";
const FACE_LOOPED_SEMIBOLD: &str = "IBM Plex Sans Thai Looped SmBld";
/// Used if the embedded fonts could not be registered.
const FACE_FALLBACK: &str = "Segoe UI";

static FONTS_INIT: OnceLock<bool> = OnceLock::new();
static FONTS_LOADED: AtomicBool = AtomicBool::new(false);

/// Make the embedded typefaces available to this process (only). Safe to call
/// multiple times; initialization runs once before any window or toast opens.
pub fn load_fonts() {
    let ok = *FONTS_INIT.get_or_init(|| {
        let mut loaded = true;
        for data in [
            FONT_REGULAR,
            FONT_SEMIBOLD,
            FONT_LOOPED_REGULAR,
            FONT_LOOPED_SEMIBOLD,
        ] {
            let mut count = 0u32;
            let handle = unsafe {
                windows::Win32::Graphics::Gdi::AddFontMemResourceEx(
                    data.as_ptr() as *const c_void,
                    data.len() as u32,
                    None,
                    // Written by the call despite the `*const` in the binding.
                    std::ptr::addr_of_mut!(count).cast_const(),
                )
            };
            loaded &= !handle.is_invalid() && count > 0;
        }
        loaded
    });
    FONTS_LOADED.store(ok, Ordering::Relaxed);
}

/// Create an embedded typeface handle for `size` (96-DPI px), `weight`,
/// `looped` (Looped vs Loopless), `dpi`, and `text_scale` (`100..=225`).
pub fn make_font_styled(
    size: i32,
    weight: i32,
    looped: bool,
    dpi: u32,
    text_scale: u32,
) -> HFONT {
    load_fonts();
    let (face, w) = if !FONTS_LOADED.load(Ordering::Relaxed) {
        (FACE_FALLBACK, weight)
    } else if looped {
        if weight >= 600 {
            (FACE_LOOPED_SEMIBOLD, 400)
        } else {
            (FACE_LOOPED_REGULAR, 400)
        }
    } else if weight >= 600 {
        (FACE_SEMIBOLD, 400)
    } else {
        (FACE_REGULAR, 400)
    };
    let face: Vec<u16> = format!("{face}\0").encode_utf16().collect();
    let height = text_px_at(size, dpi, text_scale).max(1);
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            w,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

/// A body/control font (Looped) at `size` 96-DPI pixels scaled by current DPI
/// and Windows text scale; `weight` >= 600 selects SemiBold.
pub fn make_font(size: i32, weight: i32) -> HFONT {
    make_font_styled(
        size,
        weight,
        true,
        DPI.load(Ordering::Relaxed),
        text_scale_pct(),
    )
}

/// A heading font (Loopless) at `size` 96-DPI pixels scaled by current DPI and
/// Windows text scale; `weight` >= 600 selects SemiBold.
pub fn make_heading_font(size: i32, weight: i32) -> HFONT {
    make_font_styled(
        size,
        weight,
        false,
        DPI.load(Ordering::Relaxed),
        text_scale_pct(),
    )
}

/// Body/overlay font (Looped) at `size` 96-DPI pixels on a display of `dpi`
/// without Windows window text scaling (for fixed-size cursor capsules).
pub fn make_font_at(size: i32, weight: i32, dpi: u32) -> HFONT {
    make_font_styled(size, weight, true, dpi, 100)
}

/// The icon font this Windows has: Segoe Fluent Icons (Windows 11), else
/// Segoe MDL2 Assets (Windows 10). The glyphs used are in both, at the same
/// code points.
fn icon_face() -> Option<&'static str> {
    static FACE: OnceLock<Option<&'static str>> = OnceLock::new();
    *FACE.get_or_init(|| {
        ["Segoe Fluent Icons", "Segoe MDL2 Assets"]
            .into_iter()
            .find(|&face| installed(face))
    })
}

/// Whether GDI gives `face` itself when asked for it, rather than a stand-in.
fn installed(face: &str) -> bool {
    let wide: Vec<u16> = format!("{face}\0").encode_utf16().collect();
    unsafe {
        let font = CreateFontW(
            -16,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            PCWSTR(wide.as_ptr()),
        );
        let hdc = windows::Win32::Graphics::Gdi::GetDC(None);
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let mut got = [0u16; 64];
        let n = windows::Win32::Graphics::Gdi::GetTextFaceW(hdc, Some(&mut got));
        SelectObject(hdc, old);
        windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let n = (n.max(1) as usize - 1).min(got.len());
        String::from_utf16_lossy(&got[..n]).eq_ignore_ascii_case(face)
    }
}

/// The icon font at `size` 96-DPI pixels on current display, if Windows has one.
pub fn make_icon_font(size: i32) -> Option<HFONT> {
    make_icon_font_at(size, DPI.load(Ordering::Relaxed))
}

/// The icon font at `size` 96-DPI pixels on a display of `dpi`, if Windows has one.
pub fn make_icon_font_at(size: i32, dpi: u32) -> Option<HFONT> {
    let face: Vec<u16> = format!("{}\0", icon_face()?).encode_utf16().collect();
    Some(unsafe {
        CreateFontW(
            -px_at(size, dpi).max(1),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            PCWSTR(face.as_ptr()),
        )
    })
}

// ------------------------------------------------------------------ show

/// Show a window that has just been built, whole. Every label and button is
/// its own child window that paints separately, so a plain show let the
/// frame appear first and the controls fill in one by one. The window is
/// cloaked (DWM keeps it off screen), painted completely, then uncloaked.
/// `started` is when building it began: the debug trace reports how long
/// building and painting took.
pub fn present(hwnd: HWND, name: &str, started: std::time::Instant) {
    const DWMWA_CLOAK: i32 = 13;
    let built = started.elapsed();
    unsafe {
        let on: i32 = 1;
        let cloaked = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_CLOAK),
            &on as *const i32 as _,
            4,
        )
        .is_ok();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
            hwnd,
            None,
            None,
            windows::Win32::Graphics::Gdi::RDW_ERASE
                | windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN
                | windows::Win32::Graphics::Gdi::RDW_UPDATENOW,
        );
        if cloaked {
            let off: i32 = 0;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(DWMWA_CLOAK),
                &off as *const i32 as _,
                4,
            );
        }
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
    }
    crate::hook::e2e_trace(format!(
        "window {name}: built in {} ms, shown painted at {} ms",
        built.as_millis(),
        started.elapsed().as_millis()
    ));
}

// ------------------------------------------------------------------ frame

/// The app icon (the exe's icon resource) in the title bar, the taskbar and
/// Alt+Tab of a window that has a caption. Popups have none, so they are left
/// alone. Sized for the display's DPI so it stays sharp.
fn set_app_icon(hwnd: HWND) {
    use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
    use windows::Win32::UI::WindowsAndMessaging::{
        LoadImageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, SM_CXICON, SM_CXSMICON,
        WM_SETICON, WS_CAPTION,
    };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if style & WS_CAPTION.0 != WS_CAPTION.0 {
            return;
        }
        let dpi = DPI.load(Ordering::Relaxed).max(96);
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        for (which, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let size = GetSystemMetricsForDpi(metric, dpi);
            // Resource 1 of righttype.exe is the icon (packaging/windows/righttype.rc).
            if let Ok(icon) = LoadImageW(
                hinst,
                PCWSTR(1 as *const u16),
                IMAGE_ICON,
                size,
                size,
                LR_SHARED,
            ) {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(which as usize),
                    LPARAM(icon.0 as isize),
                );
            }
        }
    }
}

/// Title bar matching the theme, rounded corners on Windows 11.
pub fn apply_frame(hwnd: HWND) {
    unsafe {
        let dark: i32 = is_dark() as i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as _,
            4,
        );
        let round: i32 = 2; // DWMWCP_ROUND
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const i32 as _,
            4,
        );
        // Windows 11: caption the same colour as the window, so the title bar
        // and the content read as one surface. In High Contrast keep Windows'
        // system caption color (`DWMWA_COLOR_DEFAULT`).
        let caption = if is_high_contrast() {
            COLORREF(0xFFFF_FFFF)
        } else {
            colorref(pal().bg)
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(35), // DWMWA_CAPTION_COLOR
            &caption as *const COLORREF as _,
            4,
        );
    }
}

/// Resize `hwnd` so its client area is `w`×`h` (96-DPI units) and centre it in
/// the work area of the monitor under the mouse — the monitor whose DPI
/// [`refresh`] picked.
pub fn size_and_center(hwnd: HWND, w: i32, h: i32) {
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: px(w),
            bottom: px(h),
        };
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, ex, DPI.load(Ordering::Relaxed));
        let wa = work_area(cursor_monitor());
        let wa_w = (wa.right - wa.left).max(1);
        let wa_h = (wa.bottom - wa.top).max(1);
        let ww = (rc.right - rc.left).min(wa_w);
        let wh = (rc.bottom - rc.top).min(wa_h);
        let x = wa.left + (wa_w - ww) / 2;
        let y = wa.top + (wa_h - wh) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE);
        redraw_all(hwnd);
    }
}

/// Repaint a window and its controls in full. A window drawn before it
/// reached its final size and place can otherwise keep showing the plain
/// background where the first drawing was lost (seen at 144 DPI: the
/// typing practice text and keyboard missing until something changed).
pub fn redraw_all(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{
        RedrawWindow, RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE,
    };
    unsafe {
        let _ = RedrawWindow(
            hwnd,
            None,
            None,
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME,
        );
    }
}

// ------------------------------------------------------------------ GDI+

pub(crate) fn gdiplus() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        GdiplusStartup(&mut token, &input, std::ptr::null_mut()).0 == 0
    })
}

/// A table's column header is a control of its own. The theme draws its
/// text in a dim grey, so the header is painted here (`header_proc`) in the
/// interface colours. Safe to call again for the same table.
fn theme_table_header(table: HWND) {
    const LVM_GETHEADER: u32 = 0x101F;
    unsafe {
        let header = SendMessageW(table, LVM_GETHEADER, WPARAM(0), LPARAM(0));
        if header.0 != 0 {
            let _ = windows::Win32::UI::Shell::SetWindowSubclass(
                HWND(header.0 as *mut c_void),
                Some(header_proc),
                1,
                0,
            );
        }
    }
}

unsafe extern "system" fn header_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
    use windows::Win32::UI::Controls::{HDITEMW, HDI_TEXT};
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_PAINT: u32 = 0x000F;
    const WM_NCDESTROY: u32 = 0x0082;
    const HDM_GETITEMCOUNT: u32 = 0x1200;
    const HDM_GETITEMRECT: u32 = 0x1207;
    const HDM_GETITEMW: u32 = 0x120B;
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(header_proc), id);
        return DefSubclassProc(hwnd, msg, w, l);
    }
    if is_high_contrast() {
        return DefSubclassProc(hwnd, msg, w, l);
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let p = pal();
            fill(hdc, client, p.surface);
            let font = make_font(type_scale::CAPTION, 600);
            let count = SendMessageW(hwnd, HDM_GETITEMCOUNT, WPARAM(0), LPARAM(0))
                .0
                .max(0);
            for i in 0..count as usize {
                let mut rc = RECT::default();
                SendMessageW(
                    hwnd,
                    HDM_GETITEMRECT,
                    WPARAM(i),
                    LPARAM(&mut rc as *mut _ as isize),
                );
                let mut buf = [0u16; 128];
                let mut item = HDITEMW {
                    mask: HDI_TEXT,
                    pszText: windows::core::PWSTR(buf.as_mut_ptr()),
                    cchTextMax: buf.len() as i32,
                    ..Default::default()
                };
                SendMessageW(
                    hwnd,
                    HDM_GETITEMW,
                    WPARAM(i),
                    LPARAM(&mut item as *mut _ as isize),
                );
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let title = String::from_utf16_lossy(&buf[..len]);
                text(
                    hdc,
                    &title,
                    RECT {
                        left: rc.left + px(10),
                        right: rc.right - px(6),
                        ..rc
                    },
                    font,
                    p.text_dim,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            let rule_h = px(1).max(1);
            fill(
                hdc,
                RECT {
                    left: client.left,
                    top: client.bottom - rule_h,
                    right: client.right,
                    bottom: client.bottom,
                },
                p.hairline,
            );
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefSubclassProc(hwnd, msg, w, l),
    }
}

/// Anti-aliased shapes on one device context.
pub struct Gfx {
    g: *mut GpGraphics,
}

impl Gfx {
    pub fn new(hdc: HDC) -> Option<Gfx> {
        if !gdiplus() {
            return None;
        }
        let mut g = std::ptr::null_mut();
        unsafe {
            if GdipCreateFromHDC(hdc, &mut g).0 != 0 || g.is_null() {
                return None;
            }
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        }
        Some(Gfx { g })
    }

    pub(crate) fn path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
        let mut path = std::ptr::null_mut();
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut path);
            let d = (r * 2.0).min(w).min(h).max(0.0);
            if d <= 0.5 {
                GdipAddPathArc(path, x, y, 0.0, 0.0, 180.0, 90.0);
                GdipAddPathArc(path, x + w, y, 0.0, 0.0, 270.0, 90.0);
                GdipAddPathArc(path, x + w, y + h, 0.0, 0.0, 0.0, 90.0);
                GdipAddPathArc(path, x, y + h, 0.0, 0.0, 90.0, 90.0);
            } else {
                GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
                GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
                GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            }
            GdipClosePathFigure(path);
        }
        path
    }

    /// Fill a rounded rectangle; coordinates are device pixels, `r` too.
    pub fn fill_round(&self, rc: RECT, r: f32, color: Rgb) {
        unsafe {
            let path = Self::path(
                rc.left as f32,
                rc.top as f32,
                (rc.right - rc.left) as f32,
                (rc.bottom - rc.top) as f32,
                r,
            );
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            GdipCreateSolidFill(argb(color), &mut brush);
            GdipFillPath(self.g, brush as *mut GpBrush, path);
            GdipDeleteBrush(brush as *mut GpBrush);
            GdipDeletePath(path);
        }
    }

    /// Outline a rounded rectangle with a `width`-pixel line inside `rc`.
    pub fn stroke_round(&self, rc: RECT, r: f32, width: f32, color: Rgb) {
        unsafe {
            let inset = width / 2.0;
            let path = Self::path(
                rc.left as f32 + inset,
                rc.top as f32 + inset,
                (rc.right - rc.left) as f32 - width,
                (rc.bottom - rc.top) as f32 - width,
                (r - inset).max(0.0),
            );
            let mut pen: *mut GpPen = std::ptr::null_mut();
            GdipCreatePen1(argb(color), width, UnitPixel, &mut pen);
            GdipDrawPath(self.g, pen, path);
            GdipDeletePen(pen);
            GdipDeletePath(path);
        }
    }

    /// A check mark drawn as two rounded strokes inside `rc`: a font's own
    /// "✓" reads as a "V" at this size.
    #[allow(dead_code)]
    pub fn check_mark(&self, rc: RECT, color: Rgb) {
        let (x, y) = (rc.left as f32, rc.top as f32);
        let (w, h) = ((rc.right - rc.left) as f32, (rc.bottom - rc.top) as f32);
        let at = |fx: f32, fy: f32| (x + w * fx, y + h * fy);
        let (a, b, c) = (at(0.27, 0.52), at(0.43, 0.68), at(0.74, 0.34));
        unsafe {
            let mut pen: *mut GpPen = std::ptr::null_mut();
            GdipCreatePen1(argb(color), (h * 0.11).max(1.5), UnitPixel, &mut pen);
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipDrawLine(self.g, pen, a.0, a.1, b.0, b.1);
            GdipDrawLine(self.g, pen, b.0, b.1, c.0, c.1);
            GdipDeletePen(pen);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, color: Rgb) {
        unsafe {
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            GdipCreateSolidFill(argb(color), &mut brush);
            GdipFillEllipse(
                self.g,
                brush as *mut GpBrush,
                cx - radius,
                cy - radius,
                radius * 2.0,
                radius * 2.0,
            );
            GdipDeleteBrush(brush as *mut GpBrush);
        }
    }

    /// Outline a circle centered at `(cx, cy)`.
    pub fn stroke_circle(&self, cx: f32, cy: f32, radius: f32, width: f32, color: Rgb) {
        unsafe {
            let d = (radius * 2.0).max(1.0);
            let mut path = std::ptr::null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            GdipAddPathArc(path, cx - radius, cy - radius, d, d, 0.0, 360.0);
            GdipClosePathFigure(path);
            let mut pen: *mut GpPen = std::ptr::null_mut();
            GdipCreatePen1(argb(color), width, UnitPixel, &mut pen);
            GdipDrawPath(self.g, pen, path);
            GdipDeletePen(pen);
            GdipDeletePath(path);
        }
    }

    /// Fill the left semicircle of a circle centered at `(cx, cy)` (contrast dot glyph).
    pub fn fill_half_circle_left(&self, cx: f32, cy: f32, radius: f32, color: Rgb) {
        unsafe {
            let d = (radius * 2.0).max(1.0);
            let mut path = std::ptr::null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            GdipAddPathArc(path, cx - radius, cy - radius, d, d, 90.0, 180.0);
            GdipClosePathFigure(path);
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            GdipCreateSolidFill(argb(color), &mut brush);
            GdipFillPath(self.g, brush as *mut GpBrush, path);
            GdipDeleteBrush(brush as *mut GpBrush);
            GdipDeletePath(path);
        }
    }
}

impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.g);
        }
    }
}

// ------------------------------------------------------------------ text

pub fn fill(hdc: HDC, rc: RECT, color: Rgb) {
    unsafe {
        let brush = CreateSolidBrush(colorref(color));
        FillRect(hdc, &rc, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

/// Draw `text` in `rc`. Returns the height it needed.
pub fn text(
    hdc: HDC,
    s: &str,
    mut rc: RECT,
    font: HFONT,
    color: Rgb,
    flags: DRAW_TEXT_FORMAT,
) -> i32 {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    if wide.is_empty() {
        return 0;
    }
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, colorref(color));
        let h = DrawTextW(hdc, &mut wide, &mut rc, flags | DT_NOPREFIX);
        SelectObject(hdc, old);
        h
    }
}

/// A single symbol (e.g. a check mark) centred in `rc`, sized to fit it.
/// A button's label centred in `rc`, with `icon` (a glyph of the icon font,
/// `'\0'` for none) before it; the label alone where the font is missing or
/// the two do not fit.
fn label_with_icon(
    hdc: HDC,
    f: &Fonts,
    label: &str,
    icon: char,
    rc: RECT,
    font: HFONT,
    color: Rgb,
) {
    let center = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
    let (Some(icons), false) = (f.icons_small, icon == '\0') else {
        text(hdc, label, rc, font, color, center);
        return;
    };
    let icon_w = px(16);
    let gap = px(8);
    let total = icon_w + gap + measure_width(hdc, label, font);
    if total > rc.right - rc.left - px(12) {
        text(hdc, label, rc, font, color, center);
        return;
    }
    let left = rc.left + ((rc.right - rc.left) - total) / 2;
    let ic = RECT {
        left,
        right: left + icon_w,
        ..rc
    };
    text(
        hdc,
        &icon.to_string(),
        ic,
        icons,
        color,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    let lr = RECT {
        left: left + icon_w + gap,
        right: left + total,
        ..rc
    };
    text(
        hdc,
        label,
        lr,
        font,
        color,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
}

/// A rounded tile with `icon` (a glyph of the icon font) in it, for a row that
/// is not a switch: drawn from a page painter, like a card. Nothing where the
/// font is missing.
#[allow(dead_code)]
pub fn icon_tile(g: &Gfx, hdc: HDC, rc: RECT, icon: char, lit: bool) {
    let p = pal();
    g.fill_round(rc, pxf(8.0), p.inset);
    let Some(font) = make_icon_font(16) else {
        return;
    };
    text(
        hdc,
        &icon.to_string(),
        rc,
        font,
        if lit { p.accent } else { p.text_dim },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    unsafe {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

/// `icon` (a glyph of the icon font) alone, small, centred in `rc`: before a
/// caption drawn by a page painter. Nothing where the font is missing.
pub fn icon_glyph(hdc: HDC, rc: RECT, icon: char, color: Rgb) {
    let Some(font) = make_icon_font(14) else {
        return;
    };
    text(
        hdc,
        &icon.to_string(),
        rc,
        font,
        color,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    unsafe {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

#[allow(dead_code)]
pub fn glyph(hdc: HDC, s: &str, rc: RECT, color: Rgb) {
    let size = (rc.bottom - rc.top) * 7 / 10;
    // `make_font` takes 96-DPI units; `rc` is already in device pixels.
    let dpi = DPI.load(Ordering::Relaxed) as i32;
    let font = make_font(size * 96 / dpi.max(1), 700);
    text(
        hdc,
        s,
        rc,
        font,
        color,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    unsafe {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

/// Width in device pixels of `s` on one line in the interface typeface, on a
/// display of `dpi`.
pub fn text_width_at(s: &str, size: i32, weight: i32, dpi: u32) -> i32 {
    if s.is_empty() {
        return 0;
    }
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    let font = make_font_at(size, weight, dpi);
    let mut rc = RECT::default();
    unsafe {
        let hdc = windows::Win32::Graphics::Gdi::GetDC(None);
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        DrawTextW(
            hdc,
            &mut wide,
            &mut rc,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
    wide.zeroize();
    rc.right - rc.left
}

/// Height `s` needs when wrapped to `width` device pixels.
/// The width of `s` on one line in `font`.
pub fn measure_width(hdc: HDC, s: &str, font: HFONT) -> i32 {
    if s.is_empty() {
        return 0;
    }
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    let mut m = RECT::default();
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        DrawTextW(
            hdc,
            &mut wide,
            &mut m,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    }
    m.right - m.left
}

pub fn measure(hdc: HDC, s: &str, width: i32, font: HFONT) -> i32 {
    if s.is_empty() {
        return 0;
    }
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: 0,
    };
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        DrawTextW(
            hdc,
            &mut wide,
            &mut rc,
            DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    }
    rc.bottom
}

fn window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

// ------------------------------------------------------------------ controls

/// How a text control is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TextStyle {
    #[allow(dead_code)]
    Display,
    Title,
    Subtitle,
    Body,
    BodyStrong,
    #[allow(dead_code)]
    CaptionStrong,
    Dim,
    Small,
    #[allow(dead_code)]
    Micro,
    State,
    StateOff,
    WarningTitle,
    WarningBody,
    MoreBody,
    NavGroup,
    /// `Small` in the main text colour, centred vertically in its box
    /// (one line or two, as for a wallet address).
    SmallMiddle,
    /// A single line of text with ellipsis if it overflows, vertically centered.
    #[allow(dead_code)]
    SingleLine,
    /// A section heading of a page: `icon` (a glyph of the icon font) before
    /// a semibold line.
    Section(char),
    /// `Shift + Backspace` drawn as key caps.
    Keys,
    /// A palette heading: small dim text after an icon (a glyph of the icon
    /// font, kept out of the text so a screen reader does not read it).
    Heading(char),
}

/// One choice inside a [`Kind::MenuButton`] popup menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItemSpec {
    pub label: String,
    pub note: String,
    pub swatch: Option<Rgb>,
    pub group_header: Option<String>,
    pub separator_before: bool,
}

impl MenuItemSpec {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            note: String::new(),
            swatch: None,
            group_header: None,
            separator_before: false,
        }
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub fn swatch(mut self, rgb: Rgb) -> Self {
        self.swatch = Some(rgb);
        self
    }

    pub fn group_header(mut self, hdr: impl Into<String>) -> Self {
        self.group_header = Some(hdr.into());
        self
    }

    pub fn separator_before(mut self, sep: bool) -> Self {
        self.separator_before = sep;
        self
    }
}

/// One typed-vs-result cell in a Figure band.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigureCell {
    pub label: String,
    pub content: String,
    pub underline_content: bool,
    pub dim_content: bool,
    pub note: Option<String>,
}

/// One boxed option inside a Figure's states strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigureState {
    pub label: String,
    pub content: String,
    pub note: Option<String>,
    pub chosen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FigurePart {
    Cell(FigureCell),
    Arrow { via_key: Option<String> },
    States(Vec<FigureState>),
}

/// Visual before-and-after or multi-state diagram rendered inside a Figure band.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FigureSpec {
    pub parts: Vec<FigurePart>,
}

#[derive(Clone)]
pub enum Kind {
    Text(TextStyle),
    /// Filled accent button — the one action a window is about. `icon` is a
    /// glyph of the icon font before the label, or `'\0'` for none.
    Primary {
        icon: char,
    },
    /// Neutral button.
    Secondary {
        icon: char,
    },
    /// Plainer Settings switch with state label ("On" / "Off") before the 40x20 track.
    Switch {
        on_label: String,
        off_label: String,
    },
    /// Quiet inline link button ("More") or collapsible fold header when `chevron` is `Some(open)`.
    Link {
        chevron: Option<bool>,
        fold_title: Option<String>,
        fold_count: Option<String>,
    },
    /// Button that opens a native Win32 popup menu with tick + optional group headers / swatches.
    MenuButton {
        items: Vec<MenuItemSpec>,
        selected: usize,
    },
    /// Hold-to-flip contrast peek button (hold >= 220 ms snaps back; click toggles).
    HoldButton {
        active: bool,
    },
    /// A whole card row that is a check box: title, optional description,
    /// switch at the right.
    Toggle {
        sub: String,
        /// A glyph of the icon font in a round tile before the title, or `'\0'`.
        icon: char,
    },
    /// One option of a segmented picker (a radio button), with an optional
    /// icon before its label.
    Segment {
        icon: char,
    },
    /// A navigation entry (a radio button), with an optional icon.
    Nav {
        icon: char,
    },
    Edit,
    /// A list with columns (a report-view list view); drawn by Windows in
    /// the window's colours.
    Table,
    /// A palette row: left-aligned text with an optional number key cap in
    /// front (`"3\tFix text"`; `"\tFix text"` without), and `hint` in dim
    /// text at the right (a state, or what a key does). `icon` (a glyph of
    /// the icon font) goes between the key cap and the text.
    Row {
        hint: String,
        icon: char,
    },
    /// A small "i" button: a click shows `text` in a popover next to it, so a
    /// long explanation does not have to sit in the row.
    #[allow(dead_code)]
    Info {
        text: String,
    },
    /// The popover itself (one per window, reused).
    Popover {
        text: String,
    },
}

/// Something done to a table row with the mouse or keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableEvent {
    /// Right-click (or the context-menu key): show the row's actions here,
    /// in screen pixels.
    Menu { x: i32, y: i32 },
    /// Delete pressed on the selected row.
    Delete,
    /// The selection moved.
    Selected,
    /// A row double-clicked, or Enter pressed on it.
    Activated,
}

/// Receives table events.
type TableHandler = Rc<dyn Fn(u16, TableEvent)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BgRole {
    Bg,
    Surface,
    Inset,
    AttentionFill,
    SegTrack,
    Wash,
    Custom(Rgb),
}

fn infer_bg_role(bg: Rgb, kind: &Kind, page: u8) -> BgRole {
    if is_high_contrast() {
        match kind {
            Kind::Edit | Kind::Segment { .. } | Kind::Text(TextStyle::SmallMiddle) => BgRole::Inset,
            Kind::Text(TextStyle::WarningBody) => BgRole::AttentionFill,
            Kind::Nav { .. } => BgRole::Bg,
            _ if page == 0 => BgRole::Bg,
            _ => BgRole::Surface,
        }
    } else {
        let p = pal();
        if bg == p.bg {
            BgRole::Bg
        } else if bg == p.surface {
            BgRole::Surface
        } else if bg == p.inset {
            BgRole::Inset
        } else if bg == p.attention_fill {
            BgRole::AttentionFill
        } else if bg == p.seg_track {
            BgRole::SegTrack
        } else if bg == p.wash {
            BgRole::Wash
        } else {
            BgRole::Custom(bg)
        }
    }
}

fn color_for_role(role: BgRole, p: &Palette) -> Rgb {
    match role {
        BgRole::Bg => p.bg,
        BgRole::Surface => p.surface,
        BgRole::Inset => p.inset,
        BgRole::AttentionFill => p.attention_fill,
        BgRole::SegTrack => p.seg_track,
        BgRole::Wash => p.wash,
        BgRole::Custom(rgb) => rgb,
    }
}

pub struct Control {
    pub hwnd: HWND,
    pub id: u16,
    kind: Kind,
    /// Semantic colour role so High Contrast transitions preserve exact backgrounds.
    bg_role: BgRole,
    /// The colour under this control.
    bg: Rgb,
    /// 0 = shown on every page.
    page: u8,
    /// Hidden inside a collapsed "More" or "Advanced" fold.
    hidden: bool,
    /// Where it sits, in 96-DPI units (re-scaled on a DPI change).
    rc96: (i32, i32, i32, i32),
}

/// Background painter: draws cards and other decoration for the given page
/// into the window's client area.
pub type Painter = Box<dyn Fn(&Gfx, HDC, RECT, u8)>;

/// Receives the id of a clicked control.
type ClickHandler = Rc<dyn Fn(u16)>;
type ChangeHandler = Rc<dyn Fn(u16)>;
type RelayoutHandler = Rc<dyn Fn(i32, i32)>;
type HoldHandler = Rc<dyn Fn(u16, bool)>;
type MenuPickHandler = Rc<dyn Fn(u16, usize)>;
/// `(control_id, (x, y, w, h))` in 96-DPI logical units.
pub type ControlRect96 = (u16, (i32, i32, i32, i32));

#[derive(Clone, Copy)]
struct AnimTrack {
    start: std::time::Instant,
    from: f32,
    to: f32,
    duration_ms: u32,
}

impl AnimTrack {
    fn value(self) -> f32 {
        let elapsed = self.start.elapsed().as_millis() as u32;
        if elapsed >= self.duration_ms || self.duration_ms == 0 {
            self.to
        } else {
            let t = elapsed as f32 / self.duration_ms as f32;
            let e = motion::ease_move(t);
            self.from + (self.to - self.from) * e
        }
    }

    fn done(self) -> bool {
        self.duration_ms == 0 || self.start.elapsed().as_millis() as u32 >= self.duration_ms
    }
}

struct HoldEntry {
    surface: std::rc::Weak<Surface>,
    id: u16,
    down_at: Option<std::time::Instant>,
    base_active: bool,
    space_down: bool,
    ignore_next_click: bool,
}

thread_local! {
    static HOLD_ENTRIES: RefCell<HashMap<isize, HoldEntry>> = RefCell::new(HashMap::new());
}

const HOLD_SUBCLASS_ID: usize = 0x5254_4801;
const NO_ERASE_SUBCLASS_ID: usize = 0x5254_4802;
const ANIM_TIMER_ID: usize = 0x5254_4101;
const SCROLL_TIMER_ID: usize = 0x5254_4102;
const HOLD_MIN_MS: u128 = 220;

/// One themed window's controls and fonts.
pub struct Surface {
    pub hwnd: HWND,
    fonts: RefCell<Fonts>,
    /// The DPI this window is laid out for.
    dpi: std::cell::Cell<u32>,
    pub controls: RefCell<Vec<Control>>,
    page: std::cell::Cell<u8>,
    painter: Painter,
    brushes: RefCell<HashMap<Rgb, HBRUSH>>,
    handler: RefCell<Option<nwg::RawEventHandler>>,
    on_click: RefCell<Option<ClickHandler>>,
    on_table: RefCell<Option<TableHandler>>,
    on_change: RefCell<Option<ChangeHandler>>,
    on_relayout: RefCell<Option<RelayoutHandler>>,
    on_hold: RefCell<Option<HoldHandler>>,
    on_menu_pick: RefCell<Option<MenuPickHandler>>,
    min_size_96: std::cell::Cell<(i32, i32)>,
    in_relayout: std::cell::Cell<bool>,
    anims: RefCell<HashMap<u16, AnimTrack>>,
    /// Left X of the scrollable right pane (96-DPI units), so wheel scrolling
    /// only invalidates the right pane and leaves any navigation rail untouched.
    scroll_pane_x: std::cell::Cell<i32>,
    scroll_viewport: std::cell::Cell<HWND>,
    scroll_canvas: std::cell::Cell<HWND>,
    /// How far the shown page is scrolled down, in device pixels.
    scroll_dev: std::cell::Cell<i32>,
    scroll_pos: std::cell::Cell<f32>,
    scroll_target: std::cell::Cell<f32>,
    scroll_last_tick: std::cell::Cell<Option<std::time::Instant>>,
    /// Active scrollbar-thumb drag `(start_mouse_y_dev, start_scroll_dev)`.
    scroll_drag: std::cell::Cell<Option<(i32, i32)>>,
    /// Cached off-screen backbuffer `(mem_dc, bmp, prev_obj, w, h)` reused across repaints.
    backbuf: std::cell::Cell<(HDC, HBITMAP, HGDIOBJ, i32, i32)>,
    /// Tracks a menu button dismissed by clicking on itself so it toggles closed cleanly.
    last_menu_dismiss: std::cell::Cell<(u16, Option<std::time::Instant>)>,
    /// The height of pages taller than the window, in 96-DPI units: those
    /// scroll with the mouse wheel.
    page_heights: RefCell<HashMap<u8, i32>>,
    /// Buttons whose label is faded toward their fill, 0–100 (percent).
    faded: RefCell<HashMap<isize, u8>>,
    /// The popover control, once made, and the info button it is open for
    /// (`None` while closed).
    popover: RefCell<(Option<u16>, Option<u16>)>,
    /// Last appearance snapshot actually applied to this surface's child controls.
    applied_pal: RefCell<Palette>,
    applied_ts: std::cell::Cell<u32>,
    applied_hc: std::cell::Cell<bool>,
    applied_dark: std::cell::Cell<bool>,
}

thread_local! {
    /// Device-pixel scroll offset of the page being painted, for its painter.
    static PAINT_SCROLL_DEV: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// Dirty clip rectangle in client device pixels for the active paint pass.
    static PAINT_CLIP: std::cell::Cell<RECT> = const {
        std::cell::Cell::new(RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        })
    };
    /// HWND of the surface whose [`Painter`] callback is currently executing.
    static PAINT_HWND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

struct PaintGuard {
    prev_hwnd: isize,
    prev_scroll_dev: i32,
    prev_clip: RECT,
}

impl PaintGuard {
    fn enter(hwnd: HWND, scroll_dev: i32, clip: RECT) -> Self {
        let prev_hwnd = PAINT_HWND.with(|h| h.replace(hwnd.0 as isize));
        let prev_scroll_dev = PAINT_SCROLL_DEV.with(|s| s.replace(scroll_dev));
        let prev_clip = PAINT_CLIP.with(|c| c.replace(clip));
        Self {
            prev_hwnd,
            prev_scroll_dev,
            prev_clip,
        }
    }
}

impl Drop for PaintGuard {
    fn drop(&mut self) {
        PAINT_HWND.with(|h| h.set(self.prev_hwnd));
        PAINT_SCROLL_DEV.with(|s| s.set(self.prev_scroll_dev));
        PAINT_CLIP.with(|c| c.set(self.prev_clip));
    }
}

thread_local! {
    /// The open themed windows (UI thread), for [`focus_moved_to`].
    static SURFACES: RefCell<Vec<std::rc::Weak<Surface>>> = const { RefCell::new(Vec::new()) };
}

/// Access the active painting surface's current font set safely from inside a [`Painter`].
pub fn with_active_fonts<R>(f: impl FnOnce(&Fonts) -> R) -> Option<R> {
    let target = PAINT_HWND.with(|h| h.get());
    if target == 0 {
        return None;
    }
    let surface = SURFACES.with(|v| {
        v.borrow()
            .iter()
            .filter_map(|w| w.upgrade())
            .find(|s| s.hwnd.0 as isize == target)
    })?;
    let fonts = surface.fonts.borrow();
    Some(f(&fonts))
}

/// Refresh theme, palettes, fonts, and layout on every open surface on this thread.
pub fn refresh_all_surfaces() {
    let surfaces: Vec<Rc<Surface>> =
        SURFACES.with(|v| v.borrow().iter().filter_map(|w| w.upgrade()).collect());
    for s in surfaces {
        s.refresh_theme();
    }
}

/// Keyboard focus went to `hwnd` (a focus event on the UI thread): if it is
/// a control of a scrolled page, bring it into view (Tab through a page
/// taller than the window).
pub fn focus_moved_to(hwnd: HWND) {
    let surfaces: Vec<Rc<Surface>> =
        SURFACES.with(|v| v.borrow().iter().filter_map(|w| w.upgrade()).collect());
    for s in surfaces {
        s.scroll_into_view(hwnd);
        // Tab to another control closes an open popover (not onto its own
        // button).
        let keep = s.popover.borrow().1.map(|id| s.hwnd_of(id));
        if keep != Some(hwnd) {
            s.close_popover();
        }
    }
}

/// While a [`Painter`] runs: how far its page is scrolled down, in device
/// pixels (0 for pages that do not scroll).
pub fn page_scroll_dev() -> i32 {
    PAINT_SCROLL_DEV.with(|s| s.get())
}

/// Dirty clip rectangle of the active [`Painter`] pass (empty when unclipped).
pub fn paint_clip() -> RECT {
    PAINT_CLIP.with(|c| c.get())
}

/// Convert a 96-DPI document rect shifted by `scroll_dev` device pixels to client device coordinates.
pub fn rect_scrolled(x: i32, y: i32, w: i32, h: i32, scroll_dev: i32) -> RECT {
    RECT {
        left: px(x),
        top: px(y) - scroll_dev,
        right: px(x + w),
        bottom: px(y + h) - scroll_dev,
    }
}

/// One wheel notch scrolls this far (96-DPI units): three lines of text.
const WHEEL_STEP: i32 = 72;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_THEMECHANGED: u32 = 0x031A;
const WM_TIMER: u32 = 0x0113;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_NCDESTROY: u32 = 0x0082;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_PRINTCLIENT: u32 = 0x0318;
const WM_ACTIVATE: u32 = 0x0006;
const WM_CLOSE: u32 = 0x0010;
const WM_KEYDOWN: u32 = 0x0100;
const WM_MOUSELEAVE: u32 = 0x02A3;

const WM_ERASEBKGND: u32 = 0x0014;
const WM_COMMAND: u32 = 0x0111;
const WM_LBUTTONDOWN: u32 = 0x0201;
const BN_CLICKED: usize = 0;
const WM_DRAWITEM: u32 = 0x002B;
const WM_NOTIFY: u32 = 0x004E;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_SETFONT: u32 = 0x0030;
const WM_DPICHANGED: u32 = 0x02E0;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const CDDS_PREPAINT: u32 = 1;
const CDDS_ITEMPREPAINT: u32 = 0x0001_0001;
const CDDS_ITEMPOSTPAINT: u32 = 0x0001_0002;
const CDRF_DODEFAULT: isize = 0;
const CDRF_NEWFONT: isize = 2;
const CDRF_SKIPDEFAULT: isize = 4;
const CDRF_NOTIFYPOSTPAINT: isize = 0x10;
const CDRF_NOTIFYITEMDRAW: isize = 0x20;
const CDIS_SELECTED: u32 = 0x1;
const CDIS_DISABLED: u32 = 0x4;
const CDIS_FOCUS: u32 = 0x10;
const CDIS_HOT: u32 = 0x40;
const CDIS_SHOWKEYBOARDCUES: u32 = 0x200;

#[repr(C)]
struct NmHdr {
    hwnd_from: HWND,
    id_from: usize,
    code: u32,
}

#[repr(C)]
struct NmCustomDraw {
    hdr: NmHdr,
    draw_stage: u32,
    hdc: HDC,
    rc: RECT,
    item_spec: usize,
    item_state: u32,
    item_lparam: isize,
}

#[repr(C)]
struct NmLvCustomDraw {
    nmcd: NmCustomDraw,
    clr_text: COLORREF,
    clr_text_bk: COLORREF,
    i_sub_item: i32,
}

#[repr(C)]
struct DrawItem {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    hdc: HDC,
    rc: RECT,
    item_data: usize,
}

const WS_CHILD: u32 = 0x4000_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_GROUP: u32 = 0x0002_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const BS_PUSHBUTTON: u32 = 0x0;
const BS_AUTOCHECKBOX: u32 = 0x3;
const BS_AUTORADIOBUTTON: u32 = 0x9;
const SS_OWNERDRAW: u32 = 0xD;
const SS_NOPREFIX: u32 = 0x80;
const ES_MULTILINE: u32 = 0x4;
const ES_AUTOVSCROLL: u32 = 0x40;
const ES_WANTRETURN: u32 = 0x1000;

const SCROLL_VIEWPORT_CLASS: PCWSTR = windows::core::w!("RightTypeScrollViewport");
const SCROLL_CANVAS_CLASS: PCWSTR = windows::core::w!("RightTypeScrollCanvas");

fn find_surface(hwnd: HWND) -> Option<Rc<Surface>> {
    if hwnd.0.is_null() {
        return None;
    }
    SURFACES.with(|v| {
        v.borrow()
            .iter()
            .filter_map(|w| w.upgrade())
            .find(|s| s.hwnd == hwnd)
    })
}

fn ensure_scroll_classes() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let vp = WNDCLASSW {
            lpfnWndProc: Some(scroll_viewport_proc),
            hInstance: hinst.into(),
            hCursor: cursor,
            lpszClassName: SCROLL_VIEWPORT_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&vp);
        let cv = WNDCLASSW {
            lpfnWndProc: Some(scroll_canvas_proc),
            hInstance: hinst.into(),
            hCursor: cursor,
            lpszClassName: SCROLL_CANVAS_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&cv);
    });
}

unsafe extern "system" fn scroll_viewport_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_invalid() {
                fill(hdc, ps.rcPaint, pal().surface);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            let hdc = HDC(w.0 as *mut c_void);
            let dc_hwnd = WindowFromDC(hdc);
            let mut org = POINT::default();
            let _ = GetViewportOrgEx(hdc, &mut org);
            if (dc_hwnd != hwnd && !dc_hwnd.0.is_null()) || org.x != 0 || org.y != 0 {
                return LRESULT(0);
            }
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            fill(hdc, rc, pal().surface);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let owner = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut c_void);
            if let Some(s) = find_surface(owner) {
                s.close_popover();
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

unsafe extern "system" fn scroll_canvas_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    let owner = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut c_void);
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_invalid() {
                if let Some(s) = find_surface(owner) {
                    s.paint_canvas_dc(hwnd, hdc, Some(ps.rcPaint));
                }
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            let hdc = HDC(w.0 as *mut c_void);
            let dc_hwnd = WindowFromDC(hdc);
            let mut org = POINT::default();
            let _ = GetViewportOrgEx(hdc, &mut org);
            if (dc_hwnd != hwnd && !dc_hwnd.0.is_null()) || org.x != 0 || org.y != 0 {
                return LRESULT(0);
            }
            if let Some(s) = find_surface(owner) {
                s.paint_canvas_dc(hwnd, hdc, None);
            }
            LRESULT(0)
        }
        WM_COMMAND | WM_DRAWITEM | WM_NOTIFY | WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC
        | WM_CTLCOLORBTN => {
            if !owner.0.is_null() {
                SendMessageW(owner, msg, w, l)
            } else {
                DefWindowProcW(hwnd, msg, w, l)
            }
        }
        WM_LBUTTONDOWN => {
            if let Some(s) = find_surface(owner) {
                s.close_popover();
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

impl Surface {
    /// Take over painting of `window` (its client area, children and text).
    pub fn attach(window: &nwg::Window, handler_id: usize, painter: Painter) -> Rc<Surface> {
        let hwnd = window
            .handle
            .hwnd()
            .map(|h| HWND(h as _))
            .unwrap_or_default();
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            SetWindowLongPtrW(
                hwnd,
                GWL_STYLE,
                (style | WS_CLIPCHILDREN) as isize,
            );
        }
        apply_frame(hwnd);
        set_app_icon(hwnd);
        let surface = Rc::new(Surface {
            hwnd,
            fonts: RefCell::new(Fonts::new()),
            dpi: std::cell::Cell::new(DPI.load(Ordering::Relaxed)),
            controls: RefCell::new(Vec::new()),
            page: std::cell::Cell::new(1),
            painter,
            brushes: RefCell::new(HashMap::new()),
            handler: RefCell::new(None),
            on_click: RefCell::new(None),
            on_table: RefCell::new(None),
            on_change: RefCell::new(None),
            on_relayout: RefCell::new(None),
            on_hold: RefCell::new(None),
            on_menu_pick: RefCell::new(None),
            min_size_96: std::cell::Cell::new((0, 0)),
            in_relayout: std::cell::Cell::new(false),
            anims: RefCell::new(HashMap::new()),
            scroll_pane_x: std::cell::Cell::new(0),
            scroll_viewport: std::cell::Cell::new(HWND::default()),
            scroll_canvas: std::cell::Cell::new(HWND::default()),
            scroll_dev: std::cell::Cell::new(0),
            scroll_pos: std::cell::Cell::new(0.0),
            scroll_target: std::cell::Cell::new(0.0),
            scroll_last_tick: std::cell::Cell::new(None),
            scroll_drag: std::cell::Cell::new(None),
            backbuf: std::cell::Cell::new((HDC::default(), HBITMAP::default(), HGDIOBJ::default(), 0, 0)),
            last_menu_dismiss: std::cell::Cell::new((0, None)),
            page_heights: RefCell::new(HashMap::new()),
            faded: RefCell::new(HashMap::new()),
            popover: RefCell::new((None, None)),
            applied_pal: RefCell::new(pal().clone()),
            applied_ts: std::cell::Cell::new(text_scale_pct()),
            applied_hc: std::cell::Cell::new(is_high_contrast()),
            applied_dark: std::cell::Cell::new(is_dark()),
        });
        SURFACES.with(|v| {
            let mut v = v.borrow_mut();
            v.retain(|w| w.strong_count() > 0);
            v.push(Rc::downgrade(&surface));
        });
        let weak = Rc::downgrade(&surface);
        let handler =
            nwg::bind_raw_event_handler(&window.handle, handler_id, move |_h, msg, w, l| {
                let s = weak.upgrade()?;
                unsafe { s.on_message(msg, w, l) }.map(|r| r.0)
            })
            .ok();
        *surface.handler.borrow_mut() = handler;
        surface
    }

    /// Stop handling messages (call before closing the window).
    pub fn detach(&self) {
        self.on_click.borrow_mut().take();
        self.on_table.borrow_mut().take();
        self.on_change.borrow_mut().take();
        self.on_relayout.borrow_mut().take();
        self.on_hold.borrow_mut().take();
        self.on_menu_pick.borrow_mut().take();
        self.anims.borrow_mut().clear();
        self.stop_scroll_anim();
        self.scroll_drag.set(None);
        self.free_backbuf();
        unsafe {
            let _ = KillTimer(self.hwnd, ANIM_TIMER_ID);
            let _ = KillTimer(self.hwnd, SCROLL_TIMER_ID);
        }
        if let Some(h) = self.handler.borrow_mut().take() {
            let _ = nwg::unbind_raw_event_handler(&h);
        }
    }

    /// Called with the control id when a button, toggle or radio is clicked.
    pub fn on_click(&self, f: impl Fn(u16) + 'static) {
        *self.on_click.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with the table's id when one of its rows is acted on.
    pub fn on_table(&self, f: impl Fn(u16, TableEvent) + 'static) {
        *self.on_table.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with the control id when an edit field's text changes (EN_CHANGE).
    #[allow(dead_code)]
    pub fn on_change(&self, f: impl Fn(u16) + 'static) {
        *self.on_change.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with `(client_w_96, client_h_96)` on resize, DPI change, theme/text-scale change, or manual relayout.
    pub fn on_relayout(&self, f: impl Fn(i32, i32) + 'static) {
        *self.on_relayout.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with `(id, active)` when a [`Kind::HoldButton`] flips (press-and-hold or click/Enter).
    pub fn on_hold(&self, f: impl Fn(u16, bool) + 'static) {
        *self.on_hold.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with `(id, chosen_index)` when a [`Kind::MenuButton`] item is picked.
    pub fn on_menu_pick(&self, f: impl Fn(u16, usize) + 'static) {
        *self.on_menu_pick.borrow_mut() = Some(Rc::new(f));
    }

    /// Current scroll offset of the active page in device pixels.
    pub fn scroll_dev(&self) -> i32 {
        self.scroll_dev.get()
    }

    /// Release the cached off-screen backbuffer, if allocated.
    fn free_backbuf(&self) {
        let (mem, bmp, old, _, _) =
            self.backbuf
                .replace((HDC::default(), HBITMAP::default(), HGDIOBJ::default(), 0, 0));
        unsafe {
            if !mem.is_invalid() {
                if !old.is_invalid() {
                    SelectObject(mem, old);
                }
                if !bmp.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
                let _ = DeleteDC(mem);
            } else if !bmp.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }
        }
    }

    fn canvas_hwnd(&self) -> Option<HWND> {
        let h = self.scroll_canvas.get();
        (!h.0.is_null()).then_some(h)
    }

    fn scroll_pane_left_dev(&self) -> i32 {
        px_at(self.scroll_pane_x.get(), self.dpi.get().max(1)).max(0)
    }

    fn sync_scroll_pane(&self) {
        let viewport = self.scroll_viewport.get();
        let canvas = self.scroll_canvas.get();
        if viewport.0.is_null() || canvas.0.is_null() {
            return;
        }
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let cw = client.right - client.left;
        let ch = client.bottom - client.top;
        if cw <= 0 || ch <= 0 {
            return;
        }
        let dpi = self.dpi.get().max(1);
        let pane_left = px_at(self.scroll_pane_x.get(), dpi).clamp(0, cw);
        let bar_strip_w = px_at(12, dpi).max(10);
        let bar_left = (cw - bar_strip_w).max(pane_left);
        let vp_w = (bar_left - pane_left).max(1);
        let vp_h = ch.max(1);
        let content_h96 = self
            .page_heights
            .borrow()
            .get(&self.page.get())
            .copied()
            .unwrap_or(0);
        let canvas_h = px_at(content_h96, dpi).max(vp_h);
        unsafe {
            let _ = SetWindowPos(
                viewport,
                None,
                pane_left,
                0,
                vp_w,
                vp_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = SetWindowPos(
                canvas,
                None,
                0,
                -self.scroll_dev.get(),
                vp_w,
                canvas_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Put `page != 0` controls inside a clipped single-HWND scroll canvas so scrolling
    /// moves one container instead of dozens of sibling child windows per tick.
    pub fn enable_scroll_pane(&self) {
        if self.canvas_hwnd().is_some() {
            return;
        }
        ensure_scroll_classes();
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let vp = unsafe {
            CreateWindowExW(
                WS_EX_CONTROLPARENT,
                SCROLL_VIEWPORT_CLASS,
                windows::core::w!(""),
                WINDOW_STYLE(WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS),
                0,
                0,
                1,
                1,
                self.hwnd,
                None,
                hinst,
                None,
            )
        }
        .unwrap_or_default();
        if vp.0.is_null() {
            return;
        }
        unsafe {
            SetWindowLongPtrW(vp, GWLP_USERDATA, self.hwnd.0 as isize);
        }
        let cv = unsafe {
            CreateWindowExW(
                WS_EX_CONTROLPARENT,
                SCROLL_CANVAS_CLASS,
                windows::core::w!(""),
                WINDOW_STYLE(WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS),
                0,
                0,
                1,
                1,
                vp,
                None,
                hinst,
                None,
            )
        }
        .unwrap_or_default();
        if cv.0.is_null() {
            unsafe {
                let _ = DestroyWindow(vp);
            }
            return;
        }
        unsafe {
            SetWindowLongPtrW(cv, GWLP_USERDATA, self.hwnd.0 as isize);
        }
        self.scroll_viewport.set(vp);
        self.scroll_canvas.set(cv);
        self.sync_scroll_pane();
    }

    /// Set the X coordinate (in 96-DPI units) where the scrollable pane starts.
    pub fn set_scroll_pane_x(&self, x96: i32) {
        let next = x96.max(0);
        let changed = self.scroll_pane_x.replace(next) != next;
        if changed {
            self.sync_scroll_pane();
        }
    }

    /// Allow resizing/maximizing this window down to `(min_w_96, min_h_96)` client units.
    pub fn enable_resize(&self, min_w_96: i32, min_h_96: i32) {
        self.min_size_96.set((min_w_96.max(240), min_h_96.max(200)));
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
            windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
                self.hwnd,
                GWL_STYLE,
                (style | WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0) as isize,
            );
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// Client size in 96-DPI units at this surface's current DPI.
    pub fn client_size_96(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let dpi = self.dpi.get().max(1);
        (to96(rc.right - rc.left, dpi), to96(rc.bottom - rc.top, dpi))
    }

    /// Invoke the registered `on_relayout` callback with current client dimensions.
    pub fn trigger_relayout(&self) {
        if self.in_relayout.get() {
            return;
        }
        let Some(cb) = self.on_relayout.borrow().clone() else {
            return;
        };
        self.in_relayout.set(true);
        let (w96, h96) = self.client_size_96();
        cb(w96, h96);
        self.in_relayout.set(false);
    }

    /// Re-read theme, High Contrast, and accessibility text scale, rebuild fonts/brushes,
    /// and trigger relayout + full redraw when anything visible changed.
    pub fn refresh_theme(&self) {
        let old_pal = self.applied_pal.borrow().clone();
        let old_ts = self.applied_ts.get();
        let old_hc = self.applied_hc.get();
        let old_dark = self.applied_dark.get();
        DPI.store(self.dpi.get(), Ordering::Relaxed);
        refresh_appearance();
        let new_pal = pal();
        let new_ts = text_scale_pct();
        let new_hc = is_high_contrast();
        let new_dark = is_dark();
        if new_pal == &old_pal
            && new_ts == old_ts
            && new_hc == old_hc
            && new_dark == old_dark
        {
            return;
        }
        for (_, brush) in self.brushes.borrow_mut().drain() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
        }
        let old_fonts = self.fonts.replace(Fonts::new());
        let updates: Vec<(HWND, HFONT, bool, bool)> = {
            let mut controls = self.controls.borrow_mut();
            controls
                .iter_mut()
                .map(|c| {
                    c.bg = color_for_role(c.bg_role, new_pal);
                    let font = self.font_for(&c.kind);
                    (
                        c.hwnd,
                        font,
                        matches!(c.kind, Kind::Table),
                        matches!(c.kind, Kind::Edit),
                    )
                })
                .collect()
        };
        let empty_w: Vec<u16> = "\0".encode_utf16().collect();
        let dark_w: Vec<u16> = "DarkMode_Explorer\0".encode_utf16().collect();
        for (hwnd, font, is_table, is_edit) in updates {
            unsafe {
                SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
                if is_table {
                    self.retheme_table(hwnd);
                } else if is_edit {
                    if new_hc {
                        let _ = SetWindowTheme(
                            hwnd,
                            PCWSTR(empty_w.as_ptr()),
                            PCWSTR(empty_w.as_ptr()),
                        );
                    } else if new_dark {
                        let _ = SetWindowTheme(hwnd, PCWSTR(dark_w.as_ptr()), PCWSTR::null());
                    } else {
                        let _ = SetWindowTheme(hwnd, PCWSTR::null(), PCWSTR::null());
                    }
                }
            }
        }
        drop(old_fonts);
        *self.applied_pal.borrow_mut() = new_pal.clone();
        self.applied_ts.set(new_ts);
        self.applied_hc.set(new_hc);
        self.applied_dark.set(new_dark);
        apply_frame(self.hwnd);
        self.trigger_relayout();
        redraw_all(self.hwnd);
    }

    unsafe fn retheme_table(&self, hwnd: HWND) {
        const LVM_SETBKCOLOR: u32 = 0x1001;
        const LVM_SETTEXTCOLOR: u32 = 0x1024;
        const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
        let p = pal();
        let bg = if is_high_contrast() {
            sys_rgb(windows::Win32::Graphics::Gdi::COLOR_WINDOW)
        } else {
            p.surface
        };
        SendMessageW(hwnd, LVM_SETBKCOLOR, WPARAM(0), LPARAM(colorref(bg).0 as isize));
        SendMessageW(
            hwnd,
            LVM_SETTEXTBKCOLOR,
            WPARAM(0),
            LPARAM(colorref(bg).0 as isize),
        );
        SendMessageW(
            hwnd,
            LVM_SETTEXTCOLOR,
            WPARAM(0),
            LPARAM(colorref(p.text).0 as isize),
        );
        if is_high_contrast() {
            let empty_w: Vec<u16> = "\0".encode_utf16().collect();
            let _ = SetWindowTheme(hwnd, PCWSTR(empty_w.as_ptr()), PCWSTR(empty_w.as_ptr()));
        } else if is_dark() {
            let wide: Vec<u16> = "DarkMode_Explorer\0".encode_utf16().collect();
            let _ = SetWindowTheme(hwnd, PCWSTR(wide.as_ptr()), PCWSTR::null());
        } else {
            let wide: Vec<u16> = "Explorer\0".encode_utf16().collect();
            let _ = SetWindowTheme(hwnd, PCWSTR(wide.as_ptr()), PCWSTR::null());
        }
        theme_table_header(hwnd);
    }

    fn brush(&self, color: Rgb) -> HBRUSH {
        *self
            .brushes
            .borrow_mut()
            .entry(color)
            .or_insert_with(|| unsafe { CreateSolidBrush(colorref(color)) })
    }

    fn find(&self, hwnd: HWND) -> Option<(Kind, Rgb)> {
        self.controls
            .borrow()
            .iter()
            .find(|c| c.hwnd == hwnd)
            .map(|c| (c.kind.clone(), c.bg))
    }

    unsafe fn ensure_backbuf(&self, screen: HDC, cw: i32, ch: i32) -> HDC {
        let (mut mem, mut bmp, _, cached_w, cached_h) = self.backbuf.get();
        if cached_w != cw || cached_h != ch || mem.is_invalid() || bmp.is_invalid() {
            self.free_backbuf();
            mem = CreateCompatibleDC(screen);
            bmp = CreateCompatibleBitmap(screen, cw.max(1), ch.max(1));
            if !mem.is_invalid() && !bmp.is_invalid() {
                let old = SelectObject(mem, HGDIOBJ(bmp.0));
                self.backbuf.set((mem, bmp, old, cw, ch));
            } else {
                if !bmp.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
                if !mem.is_invalid() {
                    let _ = DeleteDC(mem);
                }
                return HDC::default();
            }
        }
        mem
    }

    unsafe fn paint_canvas_dc(&self, canvas: HWND, screen: HDC, clip_rc: Option<RECT>) {
        let mut client = RECT::default();
        let _ = GetClientRect(self.hwnd, &mut client);
        let (cw, ch) = (client.right - client.left, client.bottom - client.top);
        if cw <= 0 || ch <= 0 {
            return;
        }
        let mut canvas_rc = RECT::default();
        let _ = GetClientRect(canvas, &mut canvas_rc);
        let (can_w, can_h) = (
            canvas_rc.right - canvas_rc.left,
            canvas_rc.bottom - canvas_rc.top,
        );
        if can_w <= 0 || can_h <= 0 {
            return;
        }
        let dpi = self.dpi.get().max(1);
        DPI.store(dpi, Ordering::Relaxed);
        let pane_left = px_at(self.scroll_pane_x.get(), dpi).clamp(0, cw);
        let scroll_dev = self.scroll_dev.get();
        let vis_top_min = scroll_dev.clamp(0, can_h);
        let vis_bot_max = (scroll_dev + ch).min(can_h).max(vis_top_min);
        let c_blit = match clip_rc {
            Some(cr) => RECT {
                left: cr.left.clamp(0, can_w),
                top: cr.top.clamp(vis_top_min, vis_bot_max),
                right: cr.right.clamp(0, can_w),
                bottom: cr.bottom.clamp(vis_top_min, vis_bot_max),
            },
            None => RECT {
                left: 0,
                top: vis_top_min,
                right: can_w,
                bottom: vis_bot_max,
            },
        };
        if c_blit.right <= c_blit.left || c_blit.bottom <= c_blit.top {
            return;
        }
        let vis_blit = RECT {
            left: (pane_left + c_blit.left).clamp(0, cw),
            top: (c_blit.top - scroll_dev).clamp(0, ch),
            right: (pane_left + c_blit.right).clamp(0, cw),
            bottom: (c_blit.bottom - scroll_dev).clamp(0, ch),
        };
        let bw = vis_blit.right - vis_blit.left;
        let bh = vis_blit.bottom - vis_blit.top;
        if bw <= 0 || bh <= 0 {
            return;
        }
        let mem = self.ensure_backbuf(screen, cw, ch);
        if mem.is_invalid() {
            return;
        }
        let _ = SelectClipRgn(mem, None);
        let _ = IntersectClipRect(mem, vis_blit.left, vis_blit.top, vis_blit.right, vis_blit.bottom);
        fill(mem, vis_blit, pal().surface);
        if let Some(g) = Gfx::new(mem) {
            let _paint_guard = PaintGuard::enter(self.hwnd, scroll_dev, vis_blit);
            (self.painter)(&g, mem, client, self.page.get());
        }
        let _ = SelectClipRgn(mem, None);
        let _ = BitBlt(
            screen,
            vis_blit.left - pane_left,
            vis_blit.top + scroll_dev,
            bw,
            bh,
            mem,
            vis_blit.left,
            vis_blit.top,
            SRCCOPY,
        );
    }

    unsafe fn paint_surface_dc(&self, screen: HDC, clip_rc: Option<RECT>) {
        // Drawn into a persistent off-screen backbuffer, clipped to `clip_rc`,
        // then blitted in one copy: no flicker, no per-frame bitmap allocs.
        let mut rc = RECT::default();
        let _ = GetClientRect(self.hwnd, &mut rc);
        let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
        if cw <= 0 || ch <= 0 {
            return;
        }
        let blit = match clip_rc {
            Some(cr) => RECT {
                left: cr.left.clamp(0, cw),
                top: cr.top.clamp(0, ch),
                right: cr.right.clamp(0, cw),
                bottom: cr.bottom.clamp(0, ch),
            },
            None => RECT {
                left: 0,
                top: 0,
                right: cw,
                bottom: ch,
            },
        };
        let bw = blit.right - blit.left;
        let bh = blit.bottom - blit.top;
        if bw <= 0 || bh <= 0 {
            return;
        }
        let own = WindowFromDC(screen) == self.hwnd;
        let hdc = if own {
            let mem = self.ensure_backbuf(screen, cw, ch);
            if mem.is_invalid() {
                screen
            } else {
                mem
            }
        } else {
            screen
        };
        let used_mem = hdc != screen;
        if used_mem {
            let _ = SelectClipRgn(hdc, None);
            let _ = IntersectClipRect(hdc, blit.left, blit.top, blit.right, blit.bottom);
        }
        fill(hdc, blit, pal().bg);
        if let Some(g) = Gfx::new(hdc) {
            let _paint_guard = PaintGuard::enter(self.hwnd, self.scroll_dev.get(), blit);
            (self.painter)(&g, hdc, rc, self.page.get());
            self.paint_scroll_thumb(&g, rc);
        }
        if used_mem {
            let _ = SelectClipRgn(hdc, None);
            let _ = BitBlt(
                screen,
                blit.left,
                blit.top,
                bw,
                bh,
                hdc,
                blit.left,
                blit.top,
                SRCCOPY,
            );
        }
    }

    unsafe fn on_message(&self, msg: u32, w: usize, l: isize) -> Option<LRESULT> {
        // `px` and `make_font` read the shared DPI; make it this window's
        // while it handles a message (another window may be on another
        // monitor).
        DPI.store(self.dpi.get(), Ordering::Relaxed);
        match msg {
            WM_GETMINMAXINFO => {
                let (mw, mh) = self.min_size_96.get();
                if mw > 0 && mh > 0 && l != 0 {
                    let style = WINDOW_STYLE(GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32);
                    let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32);
                    let mut rc = RECT {
                        left: 0,
                        top: 0,
                        right: px(mw),
                        bottom: px(mh),
                    };
                    let _ = AdjustWindowRectExForDpi(&mut rc, style, false, ex, self.dpi.get());
                    let mmi = &mut *(l as *mut MINMAXINFO);
                    mmi.ptMinTrackSize.x = rc.right - rc.left;
                    mmi.ptMinTrackSize.y = rc.bottom - rc.top;
                    return Some(LRESULT(0));
                }
                None
            }
            WM_SIZE => {
                // SIZE_MINIMIZED = 1
                if w != 1 && self.on_relayout.borrow().is_some() {
                    let clamped = self.scroll_dev.get().clamp(0, self.max_scroll_dev());
                    self.scroll_dev.set(clamped);
                    self.scroll_pos.set(clamped as f32);
                    self.scroll_target.set(clamped as f32);
                    self.trigger_relayout();
                }
                None
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                self.refresh_theme();
                None
            }
            WM_TIMER if w == ANIM_TIMER_ID => {
                self.tick_anims();
                Some(LRESULT(0))
            }
            WM_TIMER if w == SCROLL_TIMER_ID => {
                self.tick_scroll();
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                let dpi = (w & 0xFFFF) as u32;
                if dpi != 0 && dpi != self.dpi.get() {
                    self.rescale(dpi, &*(l as *const RECT));
                }
                Some(LRESULT(0))
            }
            WM_COMMAND if (w >> 16) & 0xFFFF == 0x0300 && l != 0 => {
                let id = (w & 0xFFFF) as u16;
                let cb = self.on_change.borrow().clone();
                if let Some(cb) = cb {
                    cb(id);
                }
                Some(LRESULT(0))
            }
            WM_COMMAND if (w >> 16) & 0xFFFF == BN_CLICKED && l != 0 => {
                let id = (w & 0xFFFF) as u16;
                let info =
                    self.controls
                        .borrow()
                        .iter()
                        .find(|c| c.id == id)
                        .and_then(|c| match &c.kind {
                            Kind::Info { text } => Some(text.clone()),
                            _ => None,
                        });
                if let Some(text) = info {
                    self.toggle_popover(id, &text);
                    return Some(LRESULT(0));
                }
                self.close_popover();
                let ctrl_kind = self
                    .controls
                    .borrow()
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| c.kind.clone());
                match ctrl_kind {
                    Some(Kind::MenuButton { .. }) => {
                        self.open_menu_button(id);
                        return Some(LRESULT(0));
                    }
                    Some(Kind::HoldButton { active }) => {
                        let hwnd = self.hwnd_of(id);
                        let skip = HOLD_ENTRIES.with(|map| {
                            if let Some(entry) = map.borrow_mut().get_mut(&(hwnd.0 as isize)) {
                                if entry.ignore_next_click {
                                    entry.ignore_next_click = false;
                                    return true;
                                }
                            }
                            false
                        });
                        if !skip {
                            self.apply_hold_state(id, !active);
                        }
                        return Some(LRESULT(0));
                    }
                    Some(Kind::Switch { .. }) => {
                        let hwnd = self.hwnd_of(id);
                        let now = SendMessageW(hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1;
                        let from = self
                            .anims
                            .borrow()
                            .get(&id)
                            .map(|a| a.value())
                            .unwrap_or(if now { 0.0 } else { 1.0 });
                        let to = if now { 1.0 } else { 0.0 };
                        self.start_anim(id, from, to, motion::DUR_BASE_MS);
                    }
                    _ => {}
                }
                // Clone out of the cell: the callback may rebuild this window.
                let cb = self.on_click.borrow().clone();
                if let Some(cb) = cb {
                    cb(id);
                }
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(self.hwnd, &mut ps);
                if !hdc.is_invalid() {
                    self.paint_surface_dc(hdc, Some(ps.rcPaint));
                }
                let _ = EndPaint(self.hwnd, &ps);
                Some(LRESULT(0))
            }
            WM_PRINTCLIENT => {
                let hdc = HDC(w as *mut c_void);
                let dc_hwnd = WindowFromDC(hdc);
                let mut org = POINT::default();
                let _ = GetViewportOrgEx(hdc, &mut org);
                // Ignore child `DrawThemeParentBackground` probes; genuine top-level
                // `PrintWindow`/DWM captures arrive un-shifted for the window itself.
                if (dc_hwnd != self.hwnd && !dc_hwnd.0.is_null()) || org.x != 0 || org.y != 0 {
                    return Some(LRESULT(0));
                }
                self.paint_surface_dc(hdc, None);
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL if self.max_scroll_dev() > 0 => {
                let delta = ((w >> 16) & 0xFFFF) as u16 as i16 as i32;
                self.on_wheel(delta);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                self.close_popover();
                let mx = (l & 0xFFFF) as i16 as i32;
                let my = ((l >> 16) & 0xFFFF) as i16 as i32;
                let mut client = RECT::default();
                let _ = GetClientRect(self.hwnd, &mut client);
                if mx >= client.right - px(16) && mx <= client.right {
                    if let Some((thumb, max, travel)) = self.scroll_thumb_rect(client) {
                        if my >= thumb.top && my <= thumb.bottom {
                            self.scroll_drag.set(Some((my, self.scroll_dev.get())));
                        } else {
                            let target_top =
                                (my - client.top - px(4) - (thumb.bottom - thumb.top) / 2)
                                    .clamp(0, travel);
                            let new_scroll = target_top * max / travel.max(1);
                            self.scroll_to(new_scroll);
                            self.scroll_drag.set(Some((my, self.scroll_dev.get())));
                        }
                        SetCapture(self.hwnd);
                        let strip = RECT {
                            left: (client.right - px(16)).max(0),
                            ..client
                        };
                        let _ = InvalidateRect(self.hwnd, Some(&strip), false);
                        return Some(LRESULT(0));
                    }
                }
                None
            }
            WM_MOUSEMOVE => {
                if let Some((start_my, start_scroll)) = self.scroll_drag.get() {
                    let my = ((l >> 16) & 0xFFFF) as i16 as i32;
                    let mut client = RECT::default();
                    let _ = GetClientRect(self.hwnd, &mut client);
                    if let Some((_, max, travel)) = self.scroll_thumb_rect(client) {
                        let dy = my - start_my;
                        let next_scroll = start_scroll + dy * max / travel.max(1);
                        self.scroll_to(next_scroll);
                    }
                    return Some(LRESULT(0));
                }
                None
            }
            WM_LBUTTONUP => {
                if self.scroll_drag.take().is_some() {
                    let _ = ReleaseCapture();
                    let mut client = RECT::default();
                    let _ = GetClientRect(self.hwnd, &mut client);
                    let strip = RECT {
                        left: (client.right - px(16)).max(0),
                        ..client
                    };
                    let _ = InvalidateRect(self.hwnd, Some(&strip), false);
                    return Some(LRESULT(0));
                }
                None
            }
            WM_CAPTURECHANGED => {
                if self.scroll_drag.take().is_some() {
                    let mut client = RECT::default();
                    let _ = GetClientRect(self.hwnd, &mut client);
                    let strip = RECT {
                        left: (client.right - px(16)).max(0),
                        ..client
                    };
                    let _ = InvalidateRect(self.hwnd, Some(&strip), false);
                }
                None
            }
            WM_DRAWITEM => {
                let di = &*(l as *const DrawItem);
                let (kind, bg) = self.find(di.hwnd_item)?;
                if let Kind::Text(style) = kind {
                    self.paint_text(di.hdc, di.hwnd_item, di.rc, style, bg);
                    return Some(LRESULT(1));
                }
                if let Kind::Popover { text } = kind {
                    self.paint_popover(di.hdc, di.rc, &text);
                    return Some(LRESULT(1));
                }
                None
            }
            WM_NOTIFY => {
                let nm = &*(l as *const NmCustomDraw);
                if let Some((Kind::Table, _)) = self.find(nm.hdr.hwnd_from) {
                    if nm.hdr.code == windows::Win32::UI::Controls::NM_CUSTOMDRAW
                        && !is_high_contrast()
                    {
                        return Some(LRESULT(self.table_custom_draw(l as *mut NmLvCustomDraw)));
                    }
                    self.table_notify(nm.hdr.hwnd_from, nm.hdr.id_from as u16, nm.hdr.code, l);
                    return None;
                }
                if nm.hdr.code != windows::Win32::UI::Controls::NM_CUSTOMDRAW {
                    return None;
                }
                let (kind, bg) = self.find(nm.hdr.hwnd_from)?;
                if nm.draw_stage != CDDS_PREPAINT {
                    return Some(LRESULT(CDRF_DODEFAULT));
                }
                self.paint_button(nm, &kind, bg);
                Some(LRESULT(CDRF_SKIPDEFAULT))
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(w as *mut c_void);
                SetTextColor(hdc, colorref(pal().text));
                windows::Win32::Graphics::Gdi::SetBkColor(hdc, colorref(pal().inset));
                Some(LRESULT(self.brush(pal().inset).0 as isize))
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let child = HWND(l as *mut c_void);
                let bg = self.find(child).map(|(_, bg)| bg).unwrap_or(pal().bg);
                let hdc = HDC(w as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, colorref(pal().text));
                Some(LRESULT(self.brush(bg).0 as isize))
            }
            WM_NCDESTROY => {
                self.detach();
                None
            }
            _ => None,
        }
    }

    unsafe fn table_custom_draw(&self, lv_ptr: *mut NmLvCustomDraw) -> isize {
        const LVM_GETITEMSTATE: u32 = 0x102C;
        const LVIS_SELECTED: isize = 0x2;
        if lv_ptr.is_null() {
            return CDRF_DODEFAULT;
        }
        let lv = &mut *lv_ptr;
        let p = pal();
        match lv.nmcd.draw_stage {
            CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW,
            CDDS_ITEMPREPAINT => {
                let selected = SendMessageW(
                    lv.nmcd.hdr.hwnd_from,
                    LVM_GETITEMSTATE,
                    WPARAM(lv.nmcd.item_spec),
                    LPARAM(LVIS_SELECTED),
                )
                .0 & LVIS_SELECTED
                    != 0;
                if selected {
                    lv.nmcd.item_state &= !CDIS_SELECTED;
                    lv.clr_text_bk = colorref(p.wash);
                    lv.clr_text = colorref(p.text);
                    CDRF_NEWFONT | CDRF_NOTIFYPOSTPAINT
                } else {
                    lv.clr_text_bk = colorref(p.surface);
                    lv.clr_text = colorref(p.text);
                    CDRF_NEWFONT
                }
            }
            CDDS_ITEMPOSTPAINT => {
                let selected = SendMessageW(
                    lv.nmcd.hdr.hwnd_from,
                    LVM_GETITEMSTATE,
                    WPARAM(lv.nmcd.item_spec),
                    LPARAM(LVIS_SELECTED),
                )
                .0 & LVIS_SELECTED
                    != 0;
                if selected {
                    let bar_w = px(2).max(2);
                    let bar = RECT {
                        left: lv.nmcd.rc.left,
                        top: lv.nmcd.rc.top + px(2),
                        right: lv.nmcd.rc.left + bar_w,
                        bottom: lv.nmcd.rc.bottom - px(2),
                    };
                    fill(lv.nmcd.hdc, bar, p.accent);
                }
                CDRF_DODEFAULT
            }
            _ => CDRF_DODEFAULT,
        }
    }

    fn start_anim(&self, id: u16, from: f32, to: f32, duration_ms: u32) {
        let hwnd = self.hwnd_of(id);
        if !animations_on() || (from - to).abs() < 0.001 || duration_ms == 0 {
            self.anims.borrow_mut().remove(&id);
            unsafe {
                let _ = InvalidateRect(hwnd, None, true);
            }
            return;
        }
        self.anims.borrow_mut().insert(
            id,
            AnimTrack {
                start: std::time::Instant::now(),
                from,
                to,
                duration_ms,
            },
        );
        unsafe {
            let _ = SetTimer(self.hwnd, ANIM_TIMER_ID, 16, None);
            let _ = InvalidateRect(hwnd, None, true);
        }
    }

    fn tick_anims(&self) {
        let ids: Vec<u16> = self.anims.borrow().keys().copied().collect();
        for id in &ids {
            let hwnd = self.hwnd_of(*id);
            unsafe {
                let _ = InvalidateRect(hwnd, None, true);
            }
        }
        let mut anims = self.anims.borrow_mut();
        anims.retain(|_, track| !track.done());
        if anims.is_empty() {
            unsafe {
                let _ = KillTimer(self.hwnd, ANIM_TIMER_ID);
            }
        }
    }

    fn anim_value(&self, id: u16, fallback: f32) -> f32 {
        self.anims
            .borrow()
            .get(&id)
            .map(|t| t.value())
            .unwrap_or(fallback)
    }

    fn apply_hold_state(&self, id: u16, active: bool) {
        let hwnd = self.hwnd_of(id);
        for c in self.controls.borrow_mut().iter_mut() {
            if c.id == id {
                if let Kind::HoldButton { active: cur } = &mut c.kind {
                    *cur = active;
                }
                break;
            }
        }
        unsafe {
            let _ = InvalidateRect(hwnd, None, true);
        }
        let cb = self.on_hold.borrow().clone();
        if let Some(cb) = cb {
            cb(id, active);
        }
    }

    unsafe fn open_menu_button(&self, id: u16) {
        if let (prev_id, Some(when)) = self.last_menu_dismiss.get() {
            if prev_id == id && when.elapsed() < std::time::Duration::from_millis(350) {
                self.last_menu_dismiss.set((0, None));
                return;
            }
        }
        let (btn_hwnd, items, selected) = {
            let controls = self.controls.borrow();
            let Some(c) = controls.iter().find(|c| c.id == id) else {
                return;
            };
            let Kind::MenuButton { items, selected } = &c.kind else {
                return;
            };
            (c.hwnd, items.clone(), *selected)
        };
        if items.is_empty() {
            return;
        }
        let mut rc_win = RECT::default();
        let _ = GetWindowRect(btn_hwnd, &mut rc_win);
        if let Some(new_idx) = show_popup_menu(
            self.hwnd,
            rc_win,
            rc_win.right - rc_win.left,
            &items,
            Some(selected),
        ) {
            self.last_menu_dismiss.set((0, None));
            if let Some(chosen) = items.get(new_idx) {
                for c in self.controls.borrow_mut().iter_mut() {
                    if c.id == id {
                        if let Kind::MenuButton { selected, .. } = &mut c.kind {
                            *selected = new_idx;
                        }
                        break;
                    }
                }
                self.set_text(id, &chosen.label);
                let cb = self.on_menu_pick.borrow().clone();
                if let Some(cb) = cb {
                    cb(id, new_idx);
                }
            }
        } else {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok()
                && pt.x >= rc_win.left
                && pt.x < rc_win.right
                && pt.y >= rc_win.top
                && pt.y < rc_win.bottom
            {
                self.last_menu_dismiss
                    .set((id, Some(std::time::Instant::now())));
            }
        }
    }

    /// Re-lay the window out for a new DPI: fonts, every control, and the
    /// window itself at the size Windows suggests (or triggers `on_relayout`).
    unsafe fn rescale(&self, dpi: u32, suggested: &RECT) {
        let prev_dpi = self.dpi.get().max(1);
        self.dpi.set(dpi);
        DPI.store(dpi, Ordering::Relaxed);
        let scaled_scroll = (self.scroll_dev.get() as i64 * dpi as i64 / prev_dpi as i64) as i32;
        self.scroll_dev.set(scaled_scroll);
        self.scroll_pos.set(scaled_scroll as f32);
        self.scroll_target.set(scaled_scroll as f32);
        self.free_backbuf();
        // The controls keep using the old fonts until each is given a new
        // one, so the old set is freed only after the loop.
        let old_fonts = self.fonts.replace(Fonts::new());
        let has_relayout = self.on_relayout.borrow().is_some();
        for c in self.controls.borrow().iter() {
            if !has_relayout {
                self.place(c);
            }
            let font = self.font_for(&c.kind);
            SendMessageW(c.hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
        }
        drop(old_fonts);
        let _ = SetWindowPos(
            self.hwnd,
            None,
            suggested.left,
            suggested.top,
            suggested.right - suggested.left,
            suggested.bottom - suggested.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        if has_relayout {
            self.trigger_relayout();
        }
        let clamped = self.scroll_dev.get().clamp(0, self.max_scroll_dev());
        self.scroll_dev.set(clamped);
        self.scroll_pos.set(clamped as f32);
        self.scroll_target.set(clamped as f32);
        self.sync_scroll_pane();
        let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
            self.hwnd,
            None,
            None,
            windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN,
        );
    }

    /// Put a control where it belongs, the shown page's scroll taken off.
    unsafe fn place(&self, c: &Control) {
        let (x, y, w, h) = c.rc96;
        let has_canvas = self.canvas_hwnd().is_some();
        let x_dev = if c.page != 0 && has_canvas {
            px(x) - self.scroll_pane_left_dev()
        } else {
            px(x)
        };
        let dy_dev = if c.page != 0 && c.page == self.page.get() && !has_canvas {
            self.scroll_dev.get()
        } else {
            0
        };
        let _ = SetWindowPos(
            c.hwnd,
            None,
            x_dev,
            px(y) - dy_dev,
            px(w),
            px(h),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }

    /// Update control coordinates in one `DeferWindowPos` batch (with scroll offset preserved).
    pub fn move_controls(&self, updates: &[ControlRect96]) {
        let has_canvas = self.canvas_hwnd().is_some();
        let pane_left = if has_canvas {
            self.scroll_pane_left_dev()
        } else {
            0
        };
        let mut to_move = Vec::with_capacity(updates.len());
        {
            let mut controls = self.controls.borrow_mut();
            for &(id, rc96) in updates {
                if let Some(c) = controls.iter_mut().find(|c| c.id == id) {
                    c.rc96 = rc96;
                    let x_dev = if c.page != 0 && has_canvas {
                        px(rc96.0) - pane_left
                    } else {
                        px(rc96.0)
                    };
                    let dy_dev = if c.page != 0 && c.page == self.page.get() && !has_canvas {
                        self.scroll_dev.get()
                    } else {
                        0
                    };
                    to_move.push((c.hwnd, x_dev, px(rc96.1) - dy_dev, px(rc96.2), px(rc96.3)));
                }
            }
        }
        Self::defer_move(&to_move, false);
    }

    /// Apply a pure [`LayoutResult`] to `page`: stores page height, updates `placed`
    /// coordinates, shows active-page placed controls, hides `result.hidden`, and moves
    /// controls cleanly in one `DeferWindowPos` batch.
    pub fn apply_layout(&self, result: &LayoutResult, page: u8) {
        self.set_page_height(page, result.height);
        let has_canvas = self.canvas_hwnd().is_some();
        let pane_left = if has_canvas {
            self.scroll_pane_left_dev()
        } else {
            0
        };
        let active = page == 0 || page == self.page.get();
        if active {
            let clamped = self.scroll_dev.get().clamp(0, self.max_scroll_dev());
            self.scroll_dev.set(clamped);
            self.scroll_pos.set(clamped as f32);
            self.scroll_target.set(clamped as f32);
            self.sync_scroll_pane();
        }
        let dy_dev = if active && page != 0 && !has_canvas {
            self.scroll_dev.get()
        } else {
            0
        };

        let mut ops: Vec<(HWND, i32, i32, i32, i32, SET_WINDOW_POS_FLAGS)> =
            Vec::with_capacity(result.placed.len() + result.hidden.len());
        {
            let mut controls = self.controls.borrow_mut();
            for p in &result.placed {
                if let Some(c) = controls.iter_mut().find(|c| c.id == p.id) {
                    c.rc96 = p.rc;
                    c.hidden = false;
                    let flags = if active {
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_SHOWWINDOW
                    } else {
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS
                    };
                    let x_dev = if c.page != 0 && has_canvas {
                        px(p.rc.0) - pane_left
                    } else {
                        px(p.rc.0)
                    };
                    let y_dev = if c.page != 0 && !has_canvas {
                        px(p.rc.1) - dy_dev
                    } else {
                        px(p.rc.1)
                    };
                    ops.push((
                        c.hwnd,
                        x_dev,
                        y_dev,
                        px(p.rc.2),
                        px(p.rc.3),
                        flags,
                    ));
                }
            }
            for &hid in &result.hidden {
                if let Some(c) = controls.iter_mut().find(|c| c.id == hid) {
                    c.hidden = true;
                    ops.push((
                        c.hwnd,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW,
                    ));
                }
            }
        }
        Self::defer_ops(&ops);
    }

    fn defer_move(items: &[(HWND, i32, i32, i32, i32)], repaint: bool) {
        let _ = repaint;
        let ops: Vec<(HWND, i32, i32, i32, i32, SET_WINDOW_POS_FLAGS)> = items
            .iter()
            .map(|&(h, x, y, w, hh)| (h, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE))
            .collect();
        Self::defer_ops(&ops);
    }

    fn defer_ops(ops: &[(HWND, i32, i32, i32, i32, SET_WINDOW_POS_FLAGS)]) {
        if ops.is_empty() {
            return;
        }
        unsafe {
            if let Ok(mut hdwp) = BeginDeferWindowPos(ops.len() as i32) {
                let mut ok = true;
                for &(hwnd, x, y, w, h, flags) in ops {
                    match DeferWindowPos(hdwp, hwnd, None, x, y, w, h, flags) {
                        Ok(next) => hdwp = next,
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    let _ = EndDeferWindowPos(hdwp);
                    return;
                }
            }
            for &(hwnd, x, y, w, h, flags) in ops {
                let _ = SetWindowPos(hwnd, None, x, y, w, h, flags);
            }
        }
    }

    /// Measure a control's natural `(width, height)` in 96-DPI units within `avail_w_96`.
    pub fn measure_control(&self, id: u16, avail_w_96: i32) -> (i32, i32) {
        let Some((hwnd, kind)) = self
            .controls
            .borrow()
            .iter()
            .find(|c| c.id == id)
            .map(|c| (c.hwnd, c.kind.clone()))
        else {
            return (0, 0);
        };
        let dpi = self.dpi.get().max(1);
        let ts = text_scale_pct();
        let avail_dev = px_at(avail_w_96.max(40), dpi);
        let label = window_text(hwnd);
        let f = self.fonts.borrow();
        let hdc = unsafe { windows::Win32::Graphics::Gdi::GetDC(self.hwnd) };
        let (w_dev, h_dev) = match &kind {
            Kind::Text(style) => match style {
                TextStyle::Title | TextStyle::Display => {
                    let w = measure_width(hdc, &label, f.title).min(avail_dev);
                    let h = measure(hdc, &label, avail_dev, f.title);
                    (w, h)
                }
                TextStyle::Subtitle => {
                    let w = measure_width(hdc, &label, f.subtitle).min(avail_dev);
                    let h = measure(hdc, &label, avail_dev, f.subtitle);
                    (w, h)
                }
                TextStyle::BodyStrong | TextStyle::WarningTitle => {
                    let w = measure_width(hdc, &label, f.body_strong).min(avail_dev);
                    let h = measure(hdc, &label, avail_dev, f.body_strong);
                    (w, h)
                }
                TextStyle::CaptionStrong => {
                    let w = measure_width(hdc, &label, f.caption_strong).min(avail_dev);
                    let h = measure(hdc, &label, avail_dev, f.caption_strong);
                    (w, h)
                }
                TextStyle::Small
                | TextStyle::SmallMiddle
                | TextStyle::WarningBody
                | TextStyle::MoreBody => {
                    let w = measure_width(hdc, &label, f.small).min(avail_dev);
                    let h = measure(hdc, &label, avail_dev, f.small);
                    (w, h)
                }
                TextStyle::Micro | TextStyle::NavGroup => {
                    let w = measure_width(hdc, &label, f.micro).min(avail_dev);
                    let h = measure(hdc, &label, avail_dev, f.micro);
                    (w, h)
                }
                TextStyle::Section(_) => {
                    let lead = px_at(26, dpi);
                    let tw = measure_width(hdc, &label, f.body_strong);
                    let w = (lead + tw).min(avail_dev);
                    let h = measure(hdc, &label, (avail_dev - lead).max(40), f.body_strong);
                    (w, h)
                }
                TextStyle::Heading(_) => {
                    let lead = px_at(22, dpi);
                    let tw = measure_width(hdc, &label, f.small);
                    let w = (lead + tw).min(avail_dev);
                    let h = measure(hdc, &label, (avail_dev - lead).max(40), f.small);
                    (w, h)
                }
                TextStyle::Keys => {
                    let (name, keys_str) = label.split_once('\t').unwrap_or(("", &label));
                    let keys: Vec<&str> = keys_str.split(" + ").collect();
                    let cap_pad = px_at(14, dpi);
                    let cap_min = text_px_at(24, dpi, ts).max(px_at(24, dpi));
                    let gap = px_at(6, dpi);
                    let plus_w = px_at(10, dpi);
                    let caps_w: i32 = keys
                        .iter()
                        .map(|k| (measure_width(hdc, k, f.micro) + cap_pad).max(cap_min))
                        .sum::<i32>()
                        + (keys.len() as i32 - 1).max(0) * (gap * 2 + plus_w);
                    let name_w = if name.is_empty() {
                        0
                    } else {
                        measure_width(hdc, name, f.body) + px_at(12, dpi)
                    };
                    let h = text_px_at(24, dpi, ts).max(px_at(26, dpi));
                    ((caps_w + name_w).min(avail_dev), h)
                }
                TextStyle::Body
                | TextStyle::Dim
                | TextStyle::State
                | TextStyle::StateOff
                | TextStyle::SingleLine => {
                    let w = measure_width(hdc, &label, f.body).min(avail_dev);
                    let h = measure(hdc, &label, avail_dev, f.body);
                    (w, h)
                }
            },
            Kind::Primary { icon } | Kind::Secondary { icon } => {
                let font = if matches!(kind, Kind::Primary { .. }) {
                    f.body_strong
                } else {
                    f.body
                };
                let ic_w = if *icon != '\0' { px_at(24, dpi) } else { 0 };
                let w = measure_width(hdc, &label, font) + px_at(28, dpi) + ic_w;
                let h = text_px_at(30, dpi, ts).max(px_at(30, dpi));
                (w, h)
            }
            Kind::MenuButton { items, .. } => {
                let mut widest = measure_width(hdc, &label, f.body);
                let mut has_swatch = false;
                for it in items {
                    widest = widest.max(measure_width(hdc, &it.label, f.body));
                    has_swatch |= it.swatch.is_some();
                }
                let sw_w = if has_swatch { px_at(20, dpi) } else { 0 };
                let w = (widest + sw_w + px_at(44, dpi)).max(text_px_at(150, dpi, ts));
                let h = text_px_at(30, dpi, ts).max(px_at(30, dpi));
                (w, h)
            }
            Kind::Switch {
                on_label,
                off_label,
            } => {
                let lw = measure_width(hdc, on_label, f.small)
                    .max(measure_width(hdc, off_label, f.small));
                let lh = measure(hdc, on_label, lw.max(20), f.small);
                let w = lw + px_at(10 + 40 + 10, dpi);
                let h = lh.max(px_at(26, dpi));
                (w, h)
            }
            Kind::HoldButton { .. } => {
                let w = measure_width(hdc, &label, f.small) + px_at(12 + 8 + 24, dpi);
                let h = text_px_at(26, dpi, ts).max(px_at(26, dpi));
                (w, h)
            }
            Kind::Link {
                chevron,
                fold_title,
                fold_count,
            } => {
                if chevron.is_some() {
                    let t = fold_title.as_deref().unwrap_or(&label);
                    let c = fold_count.as_deref().unwrap_or("");
                    let tw = measure_width(hdc, t, f.body_strong);
                    let cw = if c.is_empty() {
                        0
                    } else {
                        px_at(10, dpi) + measure_width(hdc, c, f.small)
                    };
                    let w = (px_at(28, dpi) + tw + cw).min(avail_dev);
                    let h = text_px_at(28, dpi, ts).max(px_at(44, dpi));
                    (w, h)
                } else {
                    let w = (measure_width(hdc, &label, f.small) + px_at(12, dpi)).min(avail_dev);
                    let h = text_px_at(22, dpi, ts).max(px_at(24, dpi));
                    (w, h)
                }
            }
            Kind::Segment { icon } | Kind::Nav { icon } => {
                let ic_w = if *icon != '\0' { px_at(22, dpi) } else { 0 };
                let w = measure_width(hdc, &label, f.body) + px_at(24, dpi) + ic_w;
                let h = text_px_at(28, dpi, ts).max(px_at(28, dpi));
                (w, h)
            }
            Kind::Toggle { .. } | Kind::Row { .. } | Kind::Edit | Kind::Table => {
                (avail_dev, text_px_at(32, dpi, ts).max(px_at(32, dpi)))
            }
            Kind::Info { .. } | Kind::Popover { .. } => (px_at(24, dpi), px_at(24, dpi)),
        };
        unsafe {
            windows::Win32::Graphics::Gdi::ReleaseDC(self.hwnd, hdc);
        }
        (to96(w_dev.max(1), dpi), to96(h_dev.max(1), dpi))
    }

    /// Let `page` scroll: its content is `height` tall (96-DPI units).
    pub fn set_page_height(&self, page: u8, height: i32) {
        self.page_heights.borrow_mut().insert(page, height);
    }

    /// How far the shown page can scroll in device pixels (0 if it fits).
    fn max_scroll_dev(&self) -> i32 {
        let Some(&height_96) = self.page_heights.borrow().get(&self.page.get()) else {
            return 0;
        };
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let shown_dev = (rc.bottom - rc.top).max(0);
        let dpi = self.dpi.get().max(1);
        (px_at(height_96, dpi) - shown_dev).max(0)
    }

    fn stop_scroll_anim(&self) {
        self.scroll_last_tick.set(None);
        unsafe {
            let _ = KillTimer(self.hwnd, SCROLL_TIMER_ID);
        }
    }

    /// Scroll the right pane to `new_dev` device pixels via a single `SetWindowPos`
    /// move on the scroll canvas (or fallback child move when no canvas is enabled).
    fn apply_scroll_position(&self, new_dev: i32) {
        let new_dev = new_dev.clamp(0, self.max_scroll_dev());
        if new_dev == self.scroll_dev.get() {
            return;
        }
        self.close_popover();
        self.scroll_dev.set(new_dev);
        let page = self.page.get();
        let dpi = self.dpi.get().max(1);
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let cw = client.right - client.left;
        let ch = client.bottom - client.top;
        if cw <= 0 || ch <= 0 {
            return;
        }
        let pane_left = px_at(self.scroll_pane_x.get(), dpi).clamp(0, cw);
        let bar_strip_w = px_at(12, dpi).max(10);
        let bar_left = (cw - bar_strip_w).max(pane_left);
        let bar_rc = RECT {
            left: bar_left,
            top: 0,
            right: cw,
            bottom: ch,
        };

        if let Some(canvas) = self.canvas_hwnd() {
            unsafe {
                let _ = SetWindowPos(
                    canvas,
                    None,
                    0,
                    -new_dev,
                    0,
                    0,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
                );
                // Pass 1: flush only the thin newly-exposed edge of `canvas`.
                let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                    canvas,
                    None,
                    None,
                    windows::Win32::Graphics::Gdi::RDW_UPDATENOW
                        | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN,
                );
                // Pass 2: repaint strictly the 12 px right-edge scrollbar strip.
                let _ = InvalidateRect(self.hwnd, Some(&bar_rc), false);
                let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                    self.hwnd,
                    None,
                    None,
                    windows::Win32::Graphics::Gdi::RDW_UPDATENOW,
                );
            }
        } else {
            let ops: Vec<(HWND, i32, i32, i32, i32, SET_WINDOW_POS_FLAGS)> = {
                let controls = self.controls.borrow();
                controls
                    .iter()
                    .filter(|c| !c.hidden && c.page != 0 && c.page == page)
                    .map(|c| {
                        (
                            c.hwnd,
                            px_at(c.rc96.0, dpi),
                            px_at(c.rc96.1, dpi) - new_dev,
                            0,
                            0,
                            SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | SWP_NOSIZE
                                | SWP_NOCOPYBITS
                                | SWP_NOREDRAW,
                        )
                    })
                    .collect()
            };
            Self::defer_ops(&ops);
            let pane_rc = RECT {
                left: pane_left,
                top: 0,
                right: cw,
                bottom: ch,
            };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                    self.hwnd,
                    Some(&pane_rc),
                    None,
                    windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                        | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN
                        | windows::Win32::Graphics::Gdi::RDW_UPDATENOW,
                );
            }
        }
    }

    /// Scroll the shown page to `y_dev` device pixels immediately (focus-into-view / drag).
    fn scroll_to(&self, y_dev: i32) {
        self.stop_scroll_anim();
        let clamped = y_dev.clamp(0, self.max_scroll_dev());
        self.scroll_pos.set(clamped as f32);
        self.scroll_target.set(clamped as f32);
        self.apply_scroll_position(clamped);
    }

    /// Handle a `WM_MOUSEWHEEL` delta with precision-touchpad pass-through and
    /// smooth sub-pixel ease-out in device pixels.
    fn on_wheel(&self, delta: i32) {
        let max = self.max_scroll_dev();
        if max <= 0 {
            return;
        }
        let dpi = self.dpi.get().max(1);
        let step_dev = -(delta as f32 / 120.0) * (px_at(WHEEL_STEP, dpi) as f32);
        let base = if self.scroll_last_tick.get().is_some() {
            self.scroll_target.get()
        } else {
            self.scroll_dev.get() as f32
        };
        let next = (base + step_dev).clamp(0.0, max as f32);
        self.scroll_target.set(next);
        if !animations_on() || delta.abs() < 40 {
            self.stop_scroll_anim();
            self.scroll_pos.set(next);
            self.apply_scroll_position(next.round() as i32);
            return;
        }
        if self.scroll_last_tick.get().is_none() {
            self.scroll_pos.set(self.scroll_dev.get() as f32);
            unsafe {
                let _ = SetTimer(self.hwnd, SCROLL_TIMER_ID, 12, None);
            }
        }
        self.tick_scroll();
    }

    fn tick_scroll(&self) {
        let max = self.max_scroll_dev() as f32;
        if max <= 0.0 {
            self.stop_scroll_anim();
            return;
        }
        let target = self.scroll_target.get().clamp(0.0, max);
        self.scroll_target.set(target);
        let cur = self.scroll_pos.get().clamp(0.0, max);
        let now = std::time::Instant::now();
        let dt = self
            .scroll_last_tick
            .replace(Some(now))
            .map_or(0.016_f32, |prev| prev.elapsed().as_secs_f32())
            .clamp(0.008, 0.050);
        let alpha = 1.0 - (-dt / 0.065_f32).exp();
        let next = cur + (target - cur) * alpha;
        if (target - next).abs() < 0.5 {
            self.scroll_pos.set(target);
            self.stop_scroll_anim();
            self.apply_scroll_position(target.round() as i32);
        } else {
            self.scroll_pos.set(next);
            self.apply_scroll_position(next.round() as i32);
        }
    }

    /// Bring a control of the shown page into view (keyboard focus moved to
    /// it): scroll as little as needed.
    pub fn scroll_into_view(&self, hwnd: HWND) {
        let Some((y96, h96)) = self
            .controls
            .borrow()
            .iter()
            .find(|c| c.hwnd == hwnd && !c.hidden && c.page == self.page.get() && c.page != 0)
            .map(|c| (c.rc96.1, c.rc96.3))
        else {
            return;
        };
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let dpi = self.dpi.get().max(1);
        let y_dev = px_at(y96, dpi);
        let h_dev = px_at(h96, dpi);
        let shown_dev = rc.bottom - rc.top;
        let top_dev = self.scroll_dev.get();
        let margin_dev = px_at(16, dpi);
        if y_dev - margin_dev < top_dev {
            self.scroll_to(y_dev - margin_dev);
        } else if y_dev + h_dev + margin_dev > top_dev + shown_dev {
            self.scroll_to(y_dev + h_dev + margin_dev - shown_dev);
        }
    }

    fn scroll_thumb_rect(&self, rc: RECT) -> Option<(RECT, i32, i32)> {
        let max_dev = self.max_scroll_dev();
        if max_dev <= 0 {
            return None;
        }
        let shown = (rc.bottom - rc.top).max(1);
        let total = shown + max_dev;
        let thumb_h = (shown * shown / total.max(1)).max(px(32)).min(shown);
        let travel = (shown - thumb_h - px(8)).max(1);
        let top = rc.top + px(4) + (travel as i64 * self.scroll_dev.get() as i64 / max_dev.max(1) as i64) as i32;
        let w = if self.scroll_drag.get().is_some() {
            px(6)
        } else {
            px(4)
        };
        let x = rc.right - w - px(3);
        let bar = RECT {
            left: x,
            top,
            right: x + w,
            bottom: top + thumb_h,
        };
        Some((bar, max_dev, travel))
    }

    /// A slim bar at the right edge while the shown page is scrolled or can
    /// be: where in the page the window is, and that there is more.
    fn paint_scroll_thumb(&self, g: &Gfx, rc: RECT) {
        let Some((bar, _, _)) = self.scroll_thumb_rect(rc) else {
            return;
        };
        let w = bar.right - bar.left;
        let col = if self.scroll_drag.get().is_some() {
            pal().border
        } else {
            pal().toggle_off
        };
        g.fill_round(bar, w as f32 / 2.0, col);
    }

    fn font_for(&self, kind: &Kind) -> HFONT {
        let f = self.fonts.borrow();
        match kind {
            Kind::Edit
            | Kind::Secondary { .. }
            | Kind::MenuButton { .. }
            | Kind::Toggle { .. }
            | Kind::Table
            | Kind::Row { .. } => f.body,
            Kind::Switch { .. } | Kind::HoldButton { .. } | Kind::Link { chevron: None, .. } => {
                f.small
            }
            _ => f.body_strong,
        }
    }

    /// A small "i" button that shows `text` in a popover (see [`Kind::Info`]).
    /// `label` is what a screen reader says for it.
    #[allow(dead_code)]
    pub fn info(
        &self,
        label: &str,
        text: &str,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        self.create(
            "BUTTON",
            label,
            BS_PUSHBUTTON | WS_TABSTOP | WS_GROUP,
            rc,
            Kind::Info {
                text: text.to_string(),
            },
            bg,
            page,
        )
    }

    /// An info button right after the title of a toggle row (the row's `rc`,
    /// `icon` whether the row has an icon tile), where the title ends: the
    /// pattern is "Title (i)" with a one-line description below. `label` is
    /// what a screen reader says for it, `text` what the popover shows.
    #[allow(clippy::too_many_arguments, dead_code)]
    pub fn info_after(
        &self,
        label: &str,
        text: &str,
        row: (i32, i32, i32, i32),
        icon: bool,
        title: &str,
        bg: Rgb,
        page: u8,
    ) -> u16 {
        let width = unsafe {
            let hdc = windows::Win32::Graphics::Gdi::GetDC(self.hwnd);
            let w = measure_width(hdc, title, self.fonts.borrow().body);
            windows::Win32::Graphics::Gdi::ReleaseDC(self.hwnd, hdc);
            w
        };
        let to96 = |v: i32| v * 96 / self.dpi.get().max(1) as i32;
        let x = row.0 + 16 + if icon { 32 + 12 } else { 0 } + to96(width) + 4;
        // The title line of a title + one-line description block centred in the row.
        let y = row.1 + (row.3 - 38) / 2 - 2;
        // Spoken by a screen reader, never drawn: which row the button is for.
        let name = format!("{label}: {title}");
        self.info(&name, text, (x, y, 24, 24), bg, page)
    }

    /// Open the popover for the info button `id`, or close it if it is the
    /// one already open.
    fn toggle_popover(&self, id: u16, text: &str) {
        if self.popover.borrow().1 == Some(id) {
            self.close_popover();
            return;
        }
        let anchor = {
            let hwnd = self.hwnd_of(id);
            if hwnd.0.is_null() {
                return;
            }
            let mut wrc = RECT::default();
            unsafe {
                let _ = GetWindowRect(hwnd, &mut wrc);
                let mut tl = POINT {
                    x: wrc.left,
                    y: wrc.top,
                };
                let mut br = POINT {
                    x: wrc.right,
                    y: wrc.bottom,
                };
                let _ = ScreenToClient(self.hwnd, &mut tl);
                let _ = ScreenToClient(self.hwnd, &mut br);
                RECT {
                    left: tl.x,
                    top: tl.y,
                    right: br.x,
                    bottom: br.y,
                }
            }
        };
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let width = px(300).min(client.right - px(24));
        let pad = px(14);
        let height = unsafe {
            let hdc = windows::Win32::Graphics::Gdi::GetDC(self.hwnd);
            let h = measure(hdc, text, width - 2 * pad, self.fonts.borrow().small);
            windows::Win32::Graphics::Gdi::ReleaseDC(self.hwnd, hdc);
            h + 2 * pad
        };
        // Under the button, its right edges level (the button sits at the
        // right of its row); above it when there is no room below.
        let left =
            (anchor.right - width).clamp(px(12), (client.right - width - px(12)).max(px(12)));
        let mut top = anchor.bottom + px(26);
        if top + height > client.bottom - px(8) {
            top = (anchor.top - height - px(6)).max(px(8));
        }
        let to96 = |v: i32| v * 96 / self.dpi.get().max(1) as i32;
        let rc96 = (to96(left), to96(top), to96(width), to96(height));
        let existing = self.popover.borrow().0;
        let pid = match existing {
            Some(pid) => {
                if let Some(c) = self.controls.borrow_mut().iter_mut().find(|c| c.id == pid) {
                    c.kind = Kind::Popover {
                        text: text.to_string(),
                    };
                    c.rc96 = rc96;
                }
                pid
            }
            None => self.create(
                "STATIC",
                "",
                SS_OWNERDRAW | SS_NOPREFIX | WS_CLIPSIBLINGS,
                rc96,
                Kind::Popover {
                    text: text.to_string(),
                },
                pal().surface,
                0,
            ),
        };
        let hwnd = self.hwnd_of(pid);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HWND_TOP,
                left,
                top,
                width,
                height,
                windows::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(hwnd, None, true);
        }
        *self.popover.borrow_mut() = (Some(pid), Some(id));
    }

    /// Hide the popover, if one is open.
    pub fn close_popover(&self) {
        let (pid, open_for) = *self.popover.borrow();
        if open_for.is_none() {
            return;
        }
        if let Some(pid) = pid {
            unsafe {
                let _ = ShowWindow(self.hwnd_of(pid), SW_HIDE);
            }
        }
        *self.popover.borrow_mut() = (pid, None);
    }

    unsafe fn with_buffered_dc(hdc: HDC, rc: RECT, f: impl FnOnce(HDC, RECT)) {
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 || h <= 0 {
            return;
        }
        // Skip extra buffering when already painting into an offscreen memory DC.
        if WindowFromDC(hdc).0.is_null() {
            f(hdc, rc);
            return;
        }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        if mem.is_invalid() || bmp.is_invalid() {
            if !bmp.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }
            if !mem.is_invalid() {
                let _ = DeleteDC(mem);
            }
            f(hdc, rc);
            return;
        }
        let old = SelectObject(mem, HGDIOBJ(bmp.0));
        let local_rc = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        f(mem, local_rc);
        let _ = BitBlt(hdc, rc.left, rc.top, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
    }

    unsafe fn paint_popover(&self, hdc: HDC, rc: RECT, body: &str) {
        Self::with_buffered_dc(hdc, rc, |hdc, rc| {
            let p = pal();
            fill(hdc, rc, p.bg);
            let Some(g) = Gfx::new(hdc) else { return };
            g.fill_round(rc, pxf(8.0), p.border);
            g.fill_round(inset(rc, px(1)), pxf(7.0), p.surface_hover);
            let f = self.fonts.borrow();
            let pad = px(14);
            text(
                hdc,
                body,
                RECT {
                    left: rc.left + pad,
                    top: rc.top + pad,
                    right: rc.right - pad,
                    bottom: rc.bottom - pad,
                },
                f.small,
                p.text,
                DT_WORDBREAK | DT_LEFT,
            );
        });
    }

    unsafe fn paint_text(&self, hdc: HDC, hwnd: HWND, rc: RECT, style: TextStyle, bg: Rgb) {
        let s = window_text(hwnd);
        Self::with_buffered_dc(hdc, rc, |hdc, rc| {
            fill(hdc, rc, bg);
            let f = self.fonts.borrow();
            let p = pal();
            let wrap = DT_WORDBREAK | DT_LEFT;
            match style {
                TextStyle::Display => text(hdc, &s, rc, f.display, p.text, wrap),
                TextStyle::Title => text(hdc, &s, rc, f.title, p.text, wrap),
                TextStyle::Subtitle => text(hdc, &s, rc, f.subtitle, p.text, wrap),
                TextStyle::Body => text(hdc, &s, rc, f.body, p.text, wrap),
                TextStyle::BodyStrong => text(hdc, &s, rc, f.body_strong, p.text, wrap),
                TextStyle::CaptionStrong => text(hdc, &s, rc, f.caption_strong, p.text_dim, wrap),
                TextStyle::Dim => text(hdc, &s, rc, f.body, p.text_dim, wrap),
                TextStyle::Small => text(hdc, &s, rc, f.small, p.text_dim, wrap),
                TextStyle::Micro => text(hdc, &s, rc, f.micro, p.text_dim, wrap),
                TextStyle::State => text(hdc, &s, rc, f.body, p.accent, wrap),
                TextStyle::StateOff => text(hdc, &s, rc, f.body, p.text_dim, wrap),
                TextStyle::WarningTitle => text(hdc, &s, rc, f.body_strong, p.attention, wrap),
                TextStyle::WarningBody => text(hdc, &s, rc, f.small, p.text, wrap),
                TextStyle::MoreBody => text(hdc, &s, rc, f.small, p.text_dim, wrap),
                TextStyle::NavGroup => text(
                    hdc,
                    &s,
                    rc,
                    f.micro,
                    p.text_dim,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                ),
                TextStyle::SmallMiddle => {
                    let h = measure(hdc, &s, rc.right - rc.left, f.small);
                    let top = rc.top + ((rc.bottom - rc.top) - h).max(0) / 2;
                    text(hdc, &s, RECT { top, ..rc }, f.small, p.text, wrap)
                }
                TextStyle::SingleLine => text(
                    hdc,
                    &s,
                    rc,
                    f.body,
                    p.text,
                    DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS,
                ),
                TextStyle::Keys => {
                    self.paint_keys(hdc, &s, rc);
                    0
                }
                TextStyle::Section(icon) => {
                    let mut t = rc;
                    if let Some(font) = f.icons_small {
                        let ic = RECT {
                            right: rc.left + px(18),
                            ..rc
                        };
                        text(
                            hdc,
                            &icon.to_string(),
                            ic,
                            font,
                            p.text_dim,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                        );
                        t.left += px(26);
                    }
                    text(
                        hdc,
                        &s,
                        t,
                        f.body_strong,
                        p.text,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    )
                }
                TextStyle::Heading(icon) => {
                    let mut t = rc;
                    if let Some(font) = f.icons_small {
                        let ic = RECT {
                            right: rc.left + px(16),
                            ..rc
                        };
                        text(
                            hdc,
                            &icon.to_string(),
                            ic,
                            font,
                            p.text_dim,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                        );
                        t.left += px(22);
                    }
                    text(
                        hdc,
                        &s,
                        t,
                        f.small,
                        p.text_dim,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    )
                }
            };
        });
    }

    /// `Ctrl + Shift + CapsLock` as right-aligned key caps. With a name
    /// before a tab (`Undo\tCtrl + Z`), the name fills the space left of the
    /// caps, cut short with an ellipsis rather than hidden under them.
    unsafe fn paint_keys(&self, hdc: HDC, s: &str, rc: RECT) {
        let Some(g) = Gfx::new(hdc) else { return };
        let p = pal();
        let f = self.fonts.borrow();
        let font = f.small;
        let key_font = f.micro;
        let (name, s) = s.split_once('\t').unwrap_or(("", s));
        let keys: Vec<&str> = s.split(" + ").collect();
        let cap_h = text_px(22).max(px(22));
        let cap_min = text_px(24).max(px(24));
        let pad = px(7);
        let gap = px(6);
        let plus_w = px(10);
        let cap_r = pxf(theme::radii::CONTROL as f32);
        let cap_inner_r = pxf((theme::radii::CONTROL - 1).max(2) as f32);
        let widths: Vec<i32> = keys
            .iter()
            .map(|k| (measure_width(hdc, k, key_font) + pad * 2).max(cap_min))
            .collect();
        let total: i32 =
            widths.iter().sum::<i32>() + (keys.len() as i32 - 1).max(0) * (gap * 2 + plus_w);
        let mut x = (rc.right - total).max(rc.left);
        if !name.is_empty() {
            let room = RECT {
                right: x - px(12),
                ..rc
            };
            text(
                hdc,
                name,
                room,
                f.body,
                p.text,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        let top = rc.top + ((rc.bottom - rc.top) - cap_h) / 2;
        for (i, (k, w)) in keys.iter().zip(&widths).enumerate() {
            if i > 0 {
                let plus = RECT {
                    left: x + gap,
                    top,
                    right: x + gap + plus_w,
                    bottom: top + cap_h,
                };
                text(
                    hdc,
                    "+",
                    plus,
                    font,
                    p.text_dim,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                x += gap * 2 + plus_w;
            }
            let cap = RECT {
                left: x,
                top,
                right: x + w,
                bottom: top + cap_h,
            };
            g.fill_round(cap, cap_r, p.keycap_border);
            let inner = RECT {
                left: cap.left + px(1),
                top: cap.top + px(1),
                right: cap.right - px(1),
                bottom: cap.bottom - px(2),
            };
            g.fill_round(inner, cap_inner_r, p.keycap);
            text(
                hdc,
                k,
                inner,
                key_font,
                p.text,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            x += w;
        }
    }

    unsafe fn paint_button(&self, nm: &NmCustomDraw, kind: &Kind, bg: Rgb) {
        Self::with_buffered_dc(nm.hdc, nm.rc, |hdc, rc| {
            self.paint_button_inner(hdc, nm, kind, bg, rc);
        });
    }

    unsafe fn paint_button_inner(
        &self,
        hdc: HDC,
        nm: &NmCustomDraw,
        kind: &Kind,
        bg: Rgb,
        rc: RECT,
    ) {
        let state = nm.item_state;
        let hot = state & CDIS_HOT != 0;
        let pressed = state & CDIS_SELECTED != 0;
        let disabled = state & CDIS_DISABLED != 0;
        let focus = state & CDIS_FOCUS != 0 && state & CDIS_SHOWKEYBOARDCUES != 0;
        let checked = SendMessageW(nm.hdr.hwnd_from, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1;
        let label = window_text(nm.hdr.hwnd_from);
        let p = pal();
        let f = self.fonts.borrow();
        fill(hdc, rc, bg);
        let Some(g) = Gfx::new(hdc) else { return };
        let radius = pxf(theme::radii::CONTROL as f32);
        let center = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;

        match kind {
            Kind::Primary { icon } => {
                let fillc = if pressed {
                    p.accent_pressed
                } else if hot {
                    p.accent_hover
                } else {
                    p.accent
                };
                g.fill_round(rc, radius, if disabled { p.button } else { fillc });
                let ink = if disabled { p.disabled } else { p.on_accent };
                label_with_icon(hdc, &f, &label, *icon, rc, f.body_strong, ink);
            }
            Kind::Secondary { icon } => {
                let fillc = if pressed {
                    p.button_pressed
                } else if hot {
                    p.button_hover
                } else {
                    p.button
                };
                let fade = self
                    .faded
                    .borrow()
                    .get(&(nm.hdr.hwnd_from.0 as isize))
                    .copied()
                    .unwrap_or(0);
                let edge = blend(p.border, fillc, fade);
                g.fill_round(rc, radius, edge);
                g.fill_round(inset(rc, px(1)), radius, fillc);
                let ink = if hot || pressed {
                    p.btn_text
                } else {
                    blend(p.btn_text, fillc, fade)
                };
                label_with_icon(hdc, &f, &label, *icon, rc, f.body, ink);
            }
            Kind::Toggle { sub, icon } => {
                if hot {
                    g.fill_round(rc, pxf(8.0), p.surface_hover);
                }
                let sw_w = px(44);
                let sw_h = px(22);
                let right = rc.right - px(16);
                let sw = RECT {
                    left: right - sw_w,
                    top: rc.top + ((rc.bottom - rc.top) - sw_h) / 2,
                    right,
                    bottom: rc.top + ((rc.bottom - rc.top) - sw_h) / 2 + sw_h,
                };
                let pill_r = sw_h as f32 / 2.0;
                let knob_r = if pressed { pxf(8.0) } else { pxf(7.0) };
                let cy = (sw.top + sw.bottom) as f32 / 2.0;
                if checked {
                    let c = if hot { p.accent_hover } else { p.accent };
                    g.fill_round(sw, pill_r, c);
                    g.fill_circle(sw.right as f32 - pxf(11.0), cy, knob_r, p.on_accent);
                } else {
                    g.fill_round(sw, pill_r, p.inset);
                    g.stroke_round(sw, pill_r, pxf(1.5).max(1.0), p.toggle_off);
                    g.fill_circle(sw.left as f32 + pxf(11.0), cy, knob_r, p.toggle_off);
                }
                // Title and description, left of the switch; after the icon tile
                // when there is one.
                let mut text_left = rc.left + px(16);
                if let (Some(font), false) = (f.icons, *icon == '\0') {
                    let tile = px(32);
                    let top = rc.top + ((rc.bottom - rc.top) - tile) / 2;
                    let tile_rc = RECT {
                        left: text_left,
                        top,
                        right: text_left + tile,
                        bottom: top + tile,
                    };
                    g.fill_round(tile_rc, pxf(8.0), p.inset);
                    text(
                        hdc,
                        &icon.to_string(),
                        tile_rc,
                        font,
                        if checked { p.accent } else { p.text_dim },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    text_left += tile + px(12);
                }
                let text_rc = RECT {
                    left: text_left,
                    top: rc.top,
                    right: sw.left - px(16),
                    bottom: rc.bottom,
                };
                if sub.is_empty() {
                    text(
                        hdc,
                        &label,
                        text_rc,
                        f.body,
                        p.text,
                        DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                } else {
                    let w = text_rc.right - text_rc.left;
                    let h1 = measure(hdc, &label, w, f.body);
                    let h2 = measure(hdc, sub, w, f.small);
                    let top = rc.top + ((rc.bottom - rc.top) - (h1 + px(2) + h2)) / 2;
                    let r1 = RECT {
                        top,
                        bottom: top + h1,
                        ..text_rc
                    };
                    text(hdc, &label, r1, f.body, p.text, DT_WORDBREAK);
                    let r2 = RECT {
                        top: top + h1 + px(2),
                        bottom: rc.bottom,
                        ..text_rc
                    };
                    text(hdc, sub, r2, f.small, p.text_dim, DT_WORDBREAK);
                }
                if focus {
                    g.stroke_round(rc, pxf(6.0), pxf(2.0), p.text);
                }
                return;
            }
            Kind::Switch {
                on_label,
                off_label,
            } => {
                let inner_rc = inset(rc, px(3).max(2));
                let sw_w = px(40);
                let sw_h = px(20);
                let right = inner_rc.right;
                let sw_top = inner_rc.top + ((inner_rc.bottom - inner_rc.top) - sw_h) / 2;
                let sw = RECT {
                    left: right - sw_w,
                    top: sw_top,
                    right,
                    bottom: sw_top + sw_h,
                };
                let state_text = if checked { on_label } else { off_label };
                let label_rc = RECT {
                    left: inner_rc.left,
                    top: inner_rc.top,
                    right: (sw.left - px(10)).max(inner_rc.left),
                    bottom: inner_rc.bottom,
                };
                text(
                    hdc,
                    state_text,
                    label_rc,
                    f.small,
                    if disabled { p.disabled } else { p.text_dim },
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                let id = nm.hdr.id_from as u16;
                let pos = self.anim_value(id, if checked { 1.0 } else { 0.0 });
                let pill_r = sw_h as f32 / 2.0;
                let cy = (sw.top + sw.bottom) as f32 / 2.0;
                let kd = pxf(12.0);
                let kw = if pressed { pxf(14.0) } else { kd };
                let margin = pxf(4.0);
                let travel = (sw_w as f32 - margin * 2.0 - kw).max(0.0);
                let kx = sw.left as f32 + margin + travel * pos;
                if checked {
                    let track_col = if disabled {
                        p.disabled
                    } else if hot && !is_high_contrast() {
                        p.accent_hover
                    } else {
                        p.accent
                    };
                    let knob_col = if disabled { p.surface } else { p.on_accent };
                    g.fill_round(sw, pill_r, track_col);
                    if pressed {
                        let kr = kd / 2.0;
                        let krc = RECT {
                            left: kx.round() as i32,
                            top: (cy - kr).round() as i32,
                            right: (kx + kw).round() as i32,
                            bottom: (cy + kr).round() as i32,
                        };
                        g.fill_round(krc, kr, knob_col);
                    } else {
                        g.fill_circle(kx + kd / 2.0, cy, kd / 2.0, knob_col);
                    }
                } else {
                    let edge_col = if disabled {
                        p.disabled
                    } else if hot {
                        p.text
                    } else {
                        p.border
                    };
                    let fill_col = if is_high_contrast() {
                        p.surface
                    } else {
                        p.seg_track
                    };
                    g.fill_round(sw, pill_r, fill_col);
                    g.stroke_round(sw, pill_r, pxf(1.0).max(1.0), edge_col);
                    if pressed {
                        let kr = kd / 2.0;
                        let krc = RECT {
                            left: kx.round() as i32,
                            top: (cy - kr).round() as i32,
                            right: (kx + kw).round() as i32,
                            bottom: (cy + kr).round() as i32,
                        };
                        g.fill_round(krc, kr, edge_col);
                    } else {
                        g.fill_circle(kx + kd / 2.0, cy, kd / 2.0, edge_col);
                    }
                }
            }
            Kind::Link {
                chevron,
                fold_title,
                fold_count,
            } => {
                if let Some(open) = chevron {
                    if hot || pressed {
                        g.fill_round(rc, radius, p.surface_hover);
                    }
                    let ch_rc = RECT {
                        left: rc.left + px(4),
                        right: rc.left + px(20),
                        ..rc
                    };
                    if let Some(font) = f.icons_small {
                        let glyph = if *open { '\u{E70D}' } else { '\u{E76C}' };
                        text(
                            hdc,
                            &glyph.to_string(),
                            ch_rc,
                            font,
                            p.text_dim,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    } else {
                        text(
                            hdc,
                            if *open { "v" } else { ">" },
                            ch_rc,
                            f.small,
                            p.text_dim,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                    let title = fold_title.as_deref().unwrap_or(&label);
                    let count = fold_count.as_deref().unwrap_or("");
                    let tx = rc.left + px(24);
                    let title_w = measure_width(hdc, title, f.body_strong);
                    text(
                        hdc,
                        title,
                        RECT {
                            left: tx,
                            right: (tx + title_w + px(4)).min(rc.right),
                            ..rc
                        },
                        f.body_strong,
                        if disabled { p.disabled } else { p.text },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    if !count.is_empty() {
                        let c_left = tx + title_w + px(12);
                        let c_right = rc.right - px(6);
                        if c_left < c_right {
                            text(
                                hdc,
                                count,
                                RECT {
                                    left: c_left,
                                    right: c_right,
                                    ..rc
                                },
                                f.small,
                                if disabled { p.disabled } else { p.text_dim },
                                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                            );
                        }
                    }
                } else {
                    if hot || pressed {
                        g.fill_round(rc, radius, p.wash);
                    }
                    text(
                        hdc,
                        &label,
                        RECT {
                            left: rc.left + px(4),
                            right: rc.right - px(4),
                            ..rc
                        },
                        f.small,
                        if disabled { p.disabled } else { p.link },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
            }
            Kind::MenuButton { items, selected } => {
                let fillc = if pressed {
                    p.button_pressed
                } else if hot {
                    p.button_hover
                } else {
                    p.button
                };
                g.fill_round(rc, radius, if disabled { p.hairline } else { p.border });
                g.fill_round(
                    inset(rc, px(1).max(1)),
                    pxf((theme::radii::CONTROL - 1).max(2) as f32),
                    fillc,
                );
                let mut tx = rc.left + px(12);
                if let Some(swatch) = items.get(*selected).and_then(|i| i.swatch) {
                    let sz = px(12);
                    let sy = rc.top + ((rc.bottom - rc.top) - sz) / 2;
                    let sw_rc = RECT {
                        left: tx,
                        top: sy,
                        right: tx + sz,
                        bottom: sy + sz,
                    };
                    g.fill_round(sw_rc, pxf(3.0), p.border);
                    g.fill_round(inset(sw_rc, px(1).max(1)), pxf(2.0), swatch);
                    tx += sz + px(8);
                }
                let chev_rc = RECT {
                    left: rc.right - px(24),
                    right: rc.right - px(8),
                    ..rc
                };
                if let Some(font) = f.icons_small {
                    text(
                        hdc,
                        "\u{E70D}",
                        chev_rc,
                        font,
                        if disabled { p.disabled } else { p.text_dim },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                } else {
                    text(
                        hdc,
                        "v",
                        chev_rc,
                        f.small,
                        if disabled { p.disabled } else { p.text_dim },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
                text(
                    hdc,
                    &label,
                    RECT {
                        left: tx,
                        right: (rc.right - px(26)).max(tx),
                        ..rc
                    },
                    f.body,
                    if disabled { p.disabled } else { p.text },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            Kind::HoldButton { active } => {
                let fillc = if *active {
                    if hot {
                        p.accent_hover
                    } else {
                        p.accent
                    }
                } else if pressed {
                    p.button_pressed
                } else if hot {
                    p.button_hover
                } else {
                    p.surface
                };
                let edge = if *active { p.accent } else { p.border };
                let ink = if *active {
                    p.on_accent
                } else if disabled {
                    p.disabled
                } else {
                    p.text
                };
                g.fill_round(rc, radius, edge);
                g.fill_round(
                    inset(rc, px(1).max(1)),
                    pxf((theme::radii::CONTROL - 1).max(2) as f32),
                    fillc,
                );
                let pad_x = px(10);
                let dot_r = pxf(6.0);
                let cx = rc.left as f32 + pad_x as f32 + dot_r;
                let cy = (rc.top + rc.bottom) as f32 / 2.0;
                g.stroke_circle(cx, cy, dot_r, pxf(1.25).max(1.0), ink);
                g.fill_half_circle_left(cx, cy, dot_r, ink);
                let tr = RECT {
                    left: rc.left + pad_x + px(12) + px(8),
                    right: rc.right - pad_x,
                    ..rc
                };
                text(
                    hdc,
                    &label,
                    tr,
                    f.small,
                    ink,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            Kind::Segment { icon } => {
                let pill = inset(rc, px(1).max(1));
                let thumb_r = pxf(theme::radii::CONTROL_INNER as f32);
                if disabled {
                    // Greyed out: the choice shows but cannot be changed.
                    if checked {
                        g.fill_round(pill, thumb_r, p.button);
                    }
                    label_with_icon(hdc, &f, &label, *icon, pill, f.body, p.disabled);
                } else if checked {
                    if is_high_contrast() {
                        g.fill_round(pill, thumb_r, p.accent);
                        label_with_icon(hdc, &f, &label, *icon, pill, f.body_strong, p.on_accent);
                    } else {
                        g.fill_round(pill, thumb_r, p.seg_thumb);
                        let bar_h = px(2).max(2);
                        let bar = RECT {
                            left: pill.left + px(2),
                            top: pill.bottom - bar_h,
                            right: pill.right - px(2),
                            bottom: pill.bottom,
                        };
                        if bar.right > bar.left {
                            fill(hdc, bar, p.accent);
                        }
                        label_with_icon(hdc, &f, &label, *icon, pill, f.body_strong, p.text);
                    }
                } else {
                    if hot {
                        g.fill_round(pill, thumb_r, p.surface_hover);
                    }
                    label_with_icon(
                        hdc,
                        &f,
                        &label,
                        *icon,
                        pill,
                        f.body,
                        if hot { p.text } else { p.text_dim },
                    );
                }
            }
            Kind::Info { .. } => {
                if let Some(font) = f.icons {
                    let lit = hot || pressed || focus;
                    text(
                        hdc,
                        &crate::icons::INFO.to_string(),
                        rc,
                        font,
                        if lit { p.accent } else { p.text_dim },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                } else {
                    text(hdc, "i", rc, f.body_strong, p.text_dim, center);
                }
            }
            Kind::Nav { icon } => {
                let hc_checked = is_high_contrast() && checked;
                if hc_checked {
                    g.fill_round(rc, radius, p.accent);
                } else if checked || hot {
                    g.fill_round(rc, radius, p.surface_hover);
                }
                if checked && !hc_checked {
                    let bar_h = px(16);
                    let bar = RECT {
                        left: rc.left,
                        top: rc.top + ((rc.bottom - rc.top) - bar_h) / 2,
                        right: rc.left + px(3),
                        bottom: rc.top + ((rc.bottom - rc.top) - bar_h) / 2 + bar_h,
                    };
                    g.fill_round(bar, pxf(1.5), p.accent);
                }
                let mut text_left = rc.left + px(14);
                if let (Some(font), false) = (f.icons, *icon == '\0') {
                    let ic = RECT {
                        left: text_left,
                        right: text_left + px(20),
                        ..rc
                    };
                    text(
                        hdc,
                        &icon.to_string(),
                        ic,
                        font,
                        if hc_checked {
                            p.on_accent
                        } else if checked {
                            p.accent
                        } else {
                            p.text_dim
                        },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    text_left += px(20) + px(10);
                }
                let t = RECT {
                    left: text_left,
                    ..rc
                };
                text(
                    hdc,
                    &label,
                    t,
                    if checked { f.body_strong } else { f.body },
                    if hc_checked { p.on_accent } else { p.text },
                    DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            Kind::Popover { .. } => {}
            Kind::Row { hint, icon } => {
                if focus || hot || pressed {
                    g.fill_round(rc, radius, p.surface_hover);
                }
                if focus {
                    let bar_h = (rc.bottom - rc.top) - px(14);
                    let bar = RECT {
                        left: rc.left + px(2),
                        top: rc.top + px(7),
                        right: rc.left + px(5),
                        bottom: rc.top + px(7) + bar_h,
                    };
                    g.fill_round(bar, pxf(1.5), p.accent);
                }
                let (number, text_s) = label.split_once('\t').unwrap_or(("", &label));
                let mut x = rc.left + px(12);
                let cap_w = px(22);
                if !number.is_empty() {
                    let cap_h = px(20);
                    let top = rc.top + ((rc.bottom - rc.top) - cap_h) / 2;
                    let cap = RECT {
                        left: x,
                        top,
                        right: x + cap_w,
                        bottom: top + cap_h,
                    };
                    g.fill_round(cap, pxf(4.0), p.keycap_border);
                    g.fill_round(inset(cap, px(1)), pxf(3.0), p.keycap);
                    text(
                        hdc,
                        number,
                        cap,
                        f.small,
                        p.text,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
                x += cap_w + px(10);
                if let (Some(font), false) = (f.icons, *icon == '\0') {
                    let ic = RECT {
                        left: x,
                        right: x + px(18),
                        ..rc
                    };
                    // The selected row's icon in the accent colour: the eye
                    // finds the row by it.
                    text(
                        hdc,
                        &icon.to_string(),
                        ic,
                        font,
                        if focus { p.accent } else { p.text_dim },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    x += px(18) + px(10);
                }
                let hint_w = if hint.is_empty() {
                    0
                } else {
                    measure_width(hdc, hint, f.small) + px(12)
                };
                if !hint.is_empty() {
                    let hr = RECT {
                        left: rc.right - hint_w - px(4),
                        right: rc.right - px(12),
                        ..rc
                    };
                    text(
                        hdc,
                        hint,
                        hr,
                        f.small,
                        p.text_dim,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                    );
                }
                let tr_rc = RECT {
                    left: x,
                    right: rc.right - hint_w - px(8),
                    ..rc
                };
                text(
                    hdc,
                    text_s,
                    tr_rc,
                    f.body,
                    p.text,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                return;
            }
            Kind::Text(_) | Kind::Edit | Kind::Table => {}
        }
        if focus {
            let accent_filled = matches!(kind, Kind::Primary { .. })
                || matches!(kind, Kind::HoldButton { active: true })
                || (is_high_contrast()
                    && checked
                    && matches!(kind, Kind::Nav { .. } | Kind::Segment { .. }));
            let (ring_rc, ring_r, ring_col) = if accent_filled {
                (
                    inset(rc, px(2).max(2)),
                    (radius - pxf(2.0)).max(2.0),
                    p.on_accent,
                )
            } else if is_high_contrast() {
                (rc, radius + pxf(1.0), p.text)
            } else {
                (rc, radius + pxf(1.0), p.accent)
            };
            g.stroke_round(ring_rc, ring_r, pxf(2.0), ring_col);
        }
    }

    // --- building --------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn create(
        &self,
        class: &str,
        label: &str,
        style: u32,
        rc: (i32, i32, i32, i32),
        kind: Kind,
        bg: Rgb,
        page: u8,
    ) -> u16 {
        let id = 1000 + self.controls.borrow().len() as u16;
        let class_w: Vec<u16> = format!("{class}\0").encode_utf16().collect();
        let text_w: Vec<u16> = format!("{label}\0").encode_utf16().collect();
        let visible = if page == 0 || page == self.page.get() {
            WS_VISIBLE
        } else {
            0
        };
        let in_canvas = page != 0 && self.canvas_hwnd().is_some();
        let parent = if in_canvas {
            self.canvas_hwnd().unwrap()
        } else {
            self.hwnd
        };
        let x_dev = if in_canvas {
            px(rc.0) - self.scroll_pane_left_dev()
        } else {
            px(rc.0)
        };
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR(text_w.as_ptr()),
                WINDOW_STYLE(WS_CHILD | WS_CLIPSIBLINGS | visible | style),
                x_dev,
                px(rc.1),
                px(rc.2),
                px(rc.3),
                parent,
                HMENU(id as usize as *mut c_void),
                GetModuleHandleW(None).unwrap_or_default(),
                None,
            )
        }
        .unwrap_or_default();
        let font = self.font_for(&kind);
        let bg_role = infer_bg_role(bg, &kind, page);
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            if matches!(class, "STATIC" | "BUTTON") && !hwnd.0.is_null() {
                let _ = SetWindowSubclass(hwnd, Some(child_no_erase_proc), NO_ERASE_SUBCLASS_ID, 0);
            }
        }
        self.controls.borrow_mut().push(Control {
            hwnd,
            id,
            kind,
            bg_role,
            bg,
            page,
            hidden: false,
            rc96: rc,
        });
        id
    }

    /// A text label. `rc` is `(x, y, w, h)` in 96-DPI units.
    pub fn label(
        &self,
        s: &str,
        style: TextStyle,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        self.create(
            "STATIC",
            s,
            SS_OWNERDRAW | SS_NOPREFIX | WS_CLIPSIBLINGS,
            rc,
            Kind::Text(style),
            bg,
            page,
        )
    }

    pub fn button(
        &self,
        s: &str,
        primary: bool,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        self.button_icon(s, '\0', primary, rc, bg, page)
    }

    /// A button with an icon (a glyph of the icon font) before its label.
    pub fn button_icon(
        &self,
        s: &str,
        icon: char,
        primary: bool,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        let kind = if primary {
            Kind::Primary { icon }
        } else {
            Kind::Secondary { icon }
        };
        self.create(
            "BUTTON",
            s,
            BS_PUSHBUTTON | WS_TABSTOP | WS_GROUP,
            rc,
            kind,
            bg,
            page,
        )
    }

    /// One row of the palette (see [`Kind::Row`]): joins the previous row's
    /// group, so the arrow keys move between them.
    /// `icon` is a glyph of the icon font, or `'\0'` for none.
    pub fn row(
        &self,
        s: &str,
        hint: &str,
        icon: char,
        first: bool,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
    ) -> u16 {
        let group = if first { WS_GROUP } else { 0 };
        self.create(
            "BUTTON",
            s,
            BS_PUSHBUTTON | WS_TABSTOP | group,
            rc,
            Kind::Row {
                hint: hint.to_string(),
                icon,
            },
            bg,
            0,
        )
    }

    /// Plainer Settings switch with state text (`on_label` / `off_label`) before the 40x20 track.
    pub fn switch(
        &self,
        name: &str,
        on_label: &str,
        off_label: &str,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        self.create(
            "BUTTON",
            name,
            BS_AUTOCHECKBOX | WS_TABSTOP | WS_GROUP | WS_CLIPSIBLINGS,
            rc,
            Kind::Switch {
                on_label: on_label.to_string(),
                off_label: off_label.to_string(),
            },
            bg,
            page,
        )
    }

    fn fold_accessible_label(title: &str, count: Option<&str>, open: bool) -> String {
        let state = match (righttype::i18n::lang(), open) {
            (righttype::i18n::Lang::Th, true) => "เปิดอยู่",
            (righttype::i18n::Lang::Th, false) => "พับอยู่",
            (_, true) => "expanded",
            (_, false) => "collapsed",
        };
        match count {
            Some(c) if !c.is_empty() => format!("{title} · {c} ({state})"),
            _ => format!("{title} ({state})"),
        }
    }

    /// Quiet inline link button ("More").
    pub fn link(&self, label: &str, rc: (i32, i32, i32, i32), bg: Rgb, page: u8) -> u16 {
        self.create(
            "BUTTON",
            label,
            BS_PUSHBUTTON | WS_TABSTOP | WS_GROUP,
            rc,
            Kind::Link {
                chevron: None,
                fold_title: None,
                fold_count: None,
            },
            bg,
            page,
        )
    }

    /// Collapsible fold header (`label\tcount`) with a chevron indicator.
    pub fn fold_header(
        &self,
        label: &str,
        open: bool,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        let (title, count) = label.split_once('\t').unwrap_or((label, ""));
        let fold_title = (!title.is_empty()).then(|| title.to_string());
        let fold_count = (!count.is_empty()).then(|| count.to_string());
        let accessible = Self::fold_accessible_label(title, fold_count.as_deref(), open);
        self.create(
            "BUTTON",
            &accessible,
            BS_PUSHBUTTON | WS_TABSTOP | WS_GROUP,
            rc,
            Kind::Link {
                chevron: Some(open),
                fold_title,
                fold_count,
            },
            bg,
            page,
        )
    }

    /// Update the chevron direction of a fold header control.
    pub fn set_fold_open(&self, id: u16, open: bool) {
        let hwnd = self.hwnd_of(id);
        let mut accessible = None;
        for c in self.controls.borrow_mut().iter_mut() {
            if c.id == id {
                if let Kind::Link {
                    chevron,
                    fold_title,
                    fold_count,
                } = &mut c.kind
                {
                    *chevron = Some(open);
                    let t = fold_title.as_deref().unwrap_or("");
                    accessible = Some(Self::fold_accessible_label(t, fold_count.as_deref(), open));
                }
                break;
            }
        }
        unsafe {
            if let Some(acc) = accessible {
                let wide: Vec<u16> = format!("{acc}\0").encode_utf16().collect();
                let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
            }
            let _ = InvalidateRect(hwnd, None, true);
        }
    }

    /// Native popup menu picker button (chevron on right, optional colour swatch on items).
    pub fn menu_button(
        &self,
        items: Vec<MenuItemSpec>,
        selected: usize,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        let sel = if items.is_empty() {
            0
        } else {
            selected.min(items.len() - 1)
        };
        let label = items
            .get(sel)
            .map(|i| i.label.clone())
            .unwrap_or_default();
        self.create(
            "BUTTON",
            &label,
            BS_PUSHBUTTON | WS_TABSTOP | WS_GROUP,
            rc,
            Kind::MenuButton {
                items,
                selected: sel,
            },
            bg,
            page,
        )
    }

    pub fn set_menu_selected(&self, id: u16, selected: usize) {
        let mut label = None;
        for c in self.controls.borrow_mut().iter_mut() {
            if c.id == id {
                if let Kind::MenuButton {
                    items,
                    selected: cur,
                } = &mut c.kind
                {
                    if !items.is_empty() {
                        let s = selected.min(items.len() - 1);
                        *cur = s;
                        label = Some(items[s].label.clone());
                    }
                }
                break;
            }
        }
        if let Some(l) = label {
            self.set_text(id, &l);
        }
    }

    pub fn set_menu_items(&self, id: u16, items: Vec<MenuItemSpec>, selected: usize) {
        let sel = if items.is_empty() {
            0
        } else {
            selected.min(items.len() - 1)
        };
        let label = items
            .get(sel)
            .map(|i| i.label.clone())
            .unwrap_or_default();
        for c in self.controls.borrow_mut().iter_mut() {
            if c.id == id {
                c.kind = Kind::MenuButton {
                    items,
                    selected: sel,
                };
                break;
            }
        }
        self.set_text(id, &label);
    }

    #[allow(dead_code)]
    pub fn menu_selected(&self, id: u16) -> usize {
        self.controls
            .borrow()
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| match &c.kind {
                Kind::MenuButton { selected, .. } => Some(*selected),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// Hold-to-flip contrast peek button: hold >= 220 ms snaps back on release,
    /// short click (< 220 ms) or Enter toggles latched state.
    pub fn hold_button(&self, label: &str, rc: (i32, i32, i32, i32), bg: Rgb, page: u8) -> u16 {
        let id = self.create(
            "BUTTON",
            label,
            BS_PUSHBUTTON | WS_TABSTOP | WS_GROUP,
            rc,
            Kind::HoldButton { active: false },
            bg,
            page,
        );
        let hwnd = self.hwnd_of(id);
        let surface_weak = SURFACES
            .with(|v| {
                v.borrow()
                    .iter()
                    .find(|w| w.upgrade().is_some_and(|s| s.hwnd == self.hwnd))
                    .cloned()
            })
            .unwrap_or_default();
        HOLD_ENTRIES.with(|map| {
            map.borrow_mut().insert(
                hwnd.0 as isize,
                HoldEntry {
                    surface: surface_weak,
                    id,
                    down_at: None,
                    base_active: false,
                    space_down: false,
                    ignore_next_click: false,
                },
            );
        });
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(hold_proc), HOLD_SUBCLASS_ID, 0);
        }
        id
    }

    pub fn set_hold_active(&self, id: u16, active: bool) {
        let hwnd = self.hwnd_of(id);
        for c in self.controls.borrow_mut().iter_mut() {
            if c.id == id {
                if let Kind::HoldButton { active: cur } = &mut c.kind {
                    *cur = active;
                }
                break;
            }
        }
        unsafe {
            let _ = InvalidateRect(hwnd, None, true);
        }
    }

    #[allow(dead_code)]
    pub fn hold_active(&self, id: u16) -> bool {
        self.controls
            .borrow()
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| match &c.kind {
                Kind::HoldButton { active } => Some(*active),
                _ => None,
            })
            .unwrap_or(false)
    }

    /// A card row that is a check box, with an icon tile before the title.
    pub fn toggle_icon(
        &self,
        title: &str,
        sub: &str,
        icon: char,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        self.create(
            "BUTTON",
            title,
            BS_AUTOCHECKBOX | WS_TABSTOP | WS_GROUP | WS_CLIPSIBLINGS,
            rc,
            Kind::Toggle {
                sub: sub.to_string(),
                icon,
            },
            bg,
            page,
        )
    }

    /// Radio buttons; `first` starts a new group (and takes the Tab stop).
    pub fn segment(
        &self,
        s: &str,
        first: bool,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        self.segment_icon(s, '\0', first, rc, bg, page)
    }

    /// A segment with an icon (a glyph of the icon font) before its label.
    pub fn segment_icon(
        &self,
        s: &str,
        icon: char,
        first: bool,
        rc: (i32, i32, i32, i32),
        bg: Rgb,
        page: u8,
    ) -> u16 {
        let group = if first { WS_GROUP | WS_TABSTOP } else { 0 };
        self.create(
            "BUTTON",
            s,
            BS_AUTORADIOBUTTON | group,
            rc,
            Kind::Segment { icon },
            bg,
            page,
        )
    }

    pub fn nav(&self, s: &str, icon: char, first: bool, rc: (i32, i32, i32, i32)) -> u16 {
        let group = if first { WS_GROUP | WS_TABSTOP } else { 0 };
        self.create(
            "BUTTON",
            s,
            BS_AUTORADIOBUTTON | group,
            rc,
            Kind::Nav { icon },
            pal().bg,
            0,
        )
    }

    /// A one-line text box.
    pub fn line_edit(&self, s: &str, rc: (i32, i32, i32, i32), page: u8) -> u16 {
        const ES_AUTOHSCROLL: u32 = 0x80;
        let id = self.create(
            "EDIT",
            s,
            ES_AUTOHSCROLL | WS_TABSTOP | WS_GROUP,
            rc,
            Kind::Edit,
            pal().inset,
            page,
        );
        if is_high_contrast() {
            let empty_w: Vec<u16> = "\0".encode_utf16().collect();
            unsafe {
                let _ = SetWindowTheme(
                    self.hwnd_of(id),
                    PCWSTR(empty_w.as_ptr()),
                    PCWSTR(empty_w.as_ptr()),
                );
            }
        } else if is_dark() {
            let theme: Vec<u16> = "DarkMode_Explorer\0".encode_utf16().collect();
            unsafe {
                let _ = SetWindowTheme(self.hwnd_of(id), PCWSTR(theme.as_ptr()), PCWSTR::null());
            }
        }
        id
    }

    pub fn edit(&self, s: &str, rc: (i32, i32, i32, i32), page: u8) -> u16 {
        let id = self.create(
            "EDIT",
            s,
            ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | WS_VSCROLL | WS_TABSTOP | WS_GROUP,
            rc,
            Kind::Edit,
            pal().inset,
            page,
        );
        let hwnd = self.hwnd_of(id);
        if is_high_contrast() {
            let empty_w: Vec<u16> = "\0".encode_utf16().collect();
            unsafe {
                let _ = SetWindowTheme(hwnd, PCWSTR(empty_w.as_ptr()), PCWSTR(empty_w.as_ptr()));
            }
        } else if is_dark() {
            let theme: Vec<u16> = "DarkMode_Explorer\0".encode_utf16().collect();
            unsafe {
                let _ = SetWindowTheme(hwnd, PCWSTR(theme.as_ptr()), PCWSTR::null());
            }
        }
        id
    }

    /// A table with `columns` (title, width in 96-DPI units); rows are put in
    /// with [`Surface::set_rows`].
    pub fn table(&self, columns: &[(&str, i32)], rc: (i32, i32, i32, i32), page: u8) -> u16 {
        const LVS_REPORT: u32 = 0x1;
        const LVS_SINGLESEL: u32 = 0x4;
        const LVS_SHOWSELALWAYS: u32 = 0x8;
        const LVS_NOSORTHEADER: u32 = 0x8000;
        const WS_BORDER: u32 = 0x0080_0000;
        const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
        const LVS_EX_FULLROWSELECT: usize = 0x20;
        const LVS_EX_DOUBLEBUFFER: usize = 0x0001_0000;
        const LVM_SETBKCOLOR: u32 = 0x1001;
        const LVM_SETTEXTCOLOR: u32 = 0x1024;
        const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
        const LVM_INSERTCOLUMNW: u32 = 0x1061;
        let id = self.create(
            "SysListView32",
            "",
            LVS_REPORT
                | LVS_SINGLESEL
                | LVS_SHOWSELALWAYS
                | LVS_NOSORTHEADER
                | WS_BORDER
                | WS_TABSTOP
                | WS_GROUP,
            rc,
            Kind::Table,
            pal().surface,
            page,
        );
        let hwnd = self.hwnd_of(id);
        let p = pal();
        let bk = if is_high_contrast() {
            sys_rgb(windows::Win32::Graphics::Gdi::COLOR_WINDOW)
        } else {
            p.surface
        };
        unsafe {
            let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
            SendMessageW(
                hwnd,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                WPARAM(ex),
                LPARAM(ex as isize),
            );
            SendMessageW(
                hwnd,
                LVM_SETBKCOLOR,
                WPARAM(0),
                LPARAM(colorref(bk).0 as isize),
            );
            SendMessageW(
                hwnd,
                LVM_SETTEXTBKCOLOR,
                WPARAM(0),
                LPARAM(colorref(bk).0 as isize),
            );
            SendMessageW(
                hwnd,
                LVM_SETTEXTCOLOR,
                WPARAM(0),
                LPARAM(colorref(p.text).0 as isize),
            );
            if is_high_contrast() {
                let empty_w: Vec<u16> = "\0".encode_utf16().collect();
                let _ = SetWindowTheme(hwnd, PCWSTR(empty_w.as_ptr()), PCWSTR(empty_w.as_ptr()));
            } else if is_dark() {
                let theme: Vec<u16> = "DarkMode_Explorer\0".encode_utf16().collect();
                let _ = SetWindowTheme(hwnd, PCWSTR(theme.as_ptr()), PCWSTR::null());
            }
            theme_table_header(hwnd);
            for (i, (title, width)) in columns.iter().enumerate() {
                let mut text: Vec<u16> = format!("{title}\0").encode_utf16().collect();
                let col = windows::Win32::UI::Controls::LVCOLUMNW {
                    mask: windows::Win32::UI::Controls::LVCF_TEXT
                        | windows::Win32::UI::Controls::LVCF_WIDTH,
                    cx: px(*width),
                    pszText: windows::core::PWSTR(text.as_mut_ptr()),
                    ..Default::default()
                };
                SendMessageW(
                    hwnd,
                    LVM_INSERTCOLUMNW,
                    WPARAM(i),
                    LPARAM(&col as *const _ as isize),
                );
            }
        }
        id
    }

    /// Update a table's column widths (in 96-DPI units).
    pub fn set_table_col_widths(&self, id: u16, widths_96: &[i32]) {
        const LVM_SETCOLUMNWIDTH: u32 = 0x101E;
        let hwnd = self.hwnd_of(id);
        let dpi = self.dpi.get().max(1);
        for (i, &w96) in widths_96.iter().enumerate() {
            unsafe {
                SendMessageW(
                    hwnd,
                    LVM_SETCOLUMNWIDTH,
                    WPARAM(i),
                    LPARAM(px_at(w96.max(20), dpi) as isize),
                );
            }
        }
    }

    /// Replace a table's rows (each a cell per column), keeping the row
    /// `select` selected.
    pub fn set_rows(&self, id: u16, rows: &[Vec<String>], select: Option<usize>) {
        const LVM_DELETEALLITEMS: u32 = 0x1009;
        const LVM_INSERTITEMW: u32 = 0x104D;
        const LVM_SETITEMTEXTW: u32 = 0x1074;
        let hwnd = self.hwnd_of(id);
        unsafe {
            SendMessageW(hwnd, LVM_DELETEALLITEMS, WPARAM(0), LPARAM(0));
            for (r, row) in rows.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    let mut text: Vec<u16> = format!("{cell}\0").encode_utf16().collect();
                    let item = windows::Win32::UI::Controls::LVITEMW {
                        mask: windows::Win32::UI::Controls::LVIF_TEXT,
                        iItem: r as i32,
                        iSubItem: c as i32,
                        pszText: windows::core::PWSTR(text.as_mut_ptr()),
                        ..Default::default()
                    };
                    let msg = if c == 0 {
                        LVM_INSERTITEMW
                    } else {
                        LVM_SETITEMTEXTW
                    };
                    let wparam = if c == 0 { 0 } else { r };
                    SendMessageW(
                        hwnd,
                        msg,
                        WPARAM(wparam),
                        LPARAM(&item as *const _ as isize),
                    );
                }
            }
        }
        if let Some(i) = select.filter(|&i| i < rows.len()) {
            self.select_row(id, i);
        }
    }

    /// Select (and scroll to) row `i` of a table.
    pub fn select_row(&self, id: u16, i: usize) {
        const LVM_SETITEMSTATE: u32 = 0x102B;
        const LVM_ENSUREVISIBLE: u32 = 0x1013;
        let hwnd = self.hwnd_of(id);
        let state = windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(
            windows::Win32::UI::Controls::LVIS_SELECTED.0
                | windows::Win32::UI::Controls::LVIS_FOCUSED.0,
        );
        let item = windows::Win32::UI::Controls::LVITEMW {
            stateMask: state,
            state,
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                hwnd,
                LVM_SETITEMSTATE,
                WPARAM(i),
                LPARAM(&item as *const _ as isize),
            );
            SendMessageW(hwnd, LVM_ENSUREVISIBLE, WPARAM(i), LPARAM(0));
        }
    }

    /// The selected row of a table.
    pub fn selected_row(&self, id: u16) -> Option<usize> {
        const LVM_GETNEXTITEM: u32 = 0x100C;
        const LVNI_SELECTED: isize = 0x2;
        let i = unsafe {
            SendMessageW(
                self.hwnd_of(id),
                LVM_GETNEXTITEM,
                WPARAM(usize::MAX),
                LPARAM(LVNI_SELECTED),
            )
        }
        .0;
        usize::try_from(i).ok()
    }

    /// A table told its parent something (`WM_NOTIFY`).
    unsafe fn table_notify(&self, hwnd: HWND, id: u16, code: u32, l: isize) {
        const NM_RCLICK: u32 = (-5i32) as u32;
        const NM_DBLCLK: u32 = (-3i32) as u32;
        const VK_RETURN: u16 = 0x0D;
        const LVN_KEYDOWN: u32 = (-155i32) as u32;
        const LVN_ITEMCHANGED: u32 = (-101i32) as u32;
        const VK_DELETE: u16 = 0x2E;
        const VK_APPS: u16 = 0x5D;
        #[repr(C)]
        struct NmKey {
            hdr: NmHdr,
            vkey: u16,
            flags: u32,
        }
        let event = match code {
            NM_RCLICK => {
                let mut pt = windows::Win32::Foundation::POINT::default();
                let _ = GetCursorPos(&mut pt);
                Some(TableEvent::Menu { x: pt.x, y: pt.y })
            }
            LVN_KEYDOWN => match (*(l as *const NmKey)).vkey {
                VK_DELETE => Some(TableEvent::Delete),
                VK_RETURN => Some(TableEvent::Activated),
                VK_APPS => {
                    let mut rc = RECT::default();
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc);
                    Some(TableEvent::Menu {
                        x: rc.left + px(40),
                        y: rc.top + px(40),
                    })
                }
                _ => None,
            },
            LVN_ITEMCHANGED => Some(TableEvent::Selected),
            NM_DBLCLK => Some(TableEvent::Activated),
            _ => None,
        };
        let Some(event) = event else { return };
        let cb = self.on_table.borrow().clone();
        if let Some(cb) = cb {
            cb(id, event);
        }
    }

    // --- state -----------------------------------------------------------

    pub fn hwnd_of(&self, id: u16) -> HWND {
        self.controls
            .borrow()
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.hwnd)
            .unwrap_or_default()
    }

    pub fn checked(&self, id: u16) -> bool {
        unsafe { SendMessageW(self.hwnd_of(id), BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1 }
    }

    pub fn set_checked(&self, id: u16, on: bool) {
        self.anims.borrow_mut().remove(&id);
        unsafe {
            SendMessageW(
                self.hwnd_of(id),
                BM_SETCHECK,
                WPARAM(on as usize),
                LPARAM(0),
            );
            let _ = InvalidateRect(self.hwnd_of(id), None, true);
        }
    }

    /// Fade a button's label and edge toward its fill (`percent` 0–100);
    /// it shows in full again under the mouse.
    pub fn set_fade(&self, id: u16, percent: u8) {
        let hwnd = self.hwnd_of(id);
        let percent = percent.min(100);
        let old = self.faded.borrow_mut().insert(hwnd.0 as isize, percent);
        if old != Some(percent) {
            unsafe {
                let _ = InvalidateRect(hwnd, None, true);
            }
        }
    }

    pub fn text_of(&self, id: u16) -> String {
        window_text(self.hwnd_of(id))
    }

    /// Enable or grey out a control.
    pub fn set_enabled(&self, id: u16, on: bool) {
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(self.hwnd_of(id), on);
            let _ = InvalidateRect(self.hwnd_of(id), None, true);
        }
    }

    /// Show or hide a control (a page change shows them all again).
    #[allow(dead_code)]
    pub fn set_shown(&self, id: u16, on: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd_of(id), if on { SW_SHOW } else { SW_HIDE });
        }
    }

    pub fn set_text(&self, id: u16, s: &str) {
        let mut display = None;
        for c in self.controls.borrow_mut().iter_mut() {
            if c.id == id {
                if let Kind::Link {
                    chevron: Some(open),
                    fold_title,
                    fold_count,
                } = &mut c.kind
                {
                    let (t, cnt) = s.split_once('\t').unwrap_or((s, ""));
                    *fold_title = (!t.is_empty()).then(|| t.to_string());
                    *fold_count = (!cnt.is_empty()).then(|| cnt.to_string());
                    display = Some(Self::fold_accessible_label(t, fold_count.as_deref(), *open));
                }
                break;
            }
        }
        let text = display.as_deref().unwrap_or(s);
        let wide: Vec<u16> = format!("{text}\0").encode_utf16().collect();
        unsafe {
            let _ = SetWindowTextW(self.hwnd_of(id), PCWSTR(wide.as_ptr()));
            let _ = InvalidateRect(self.hwnd_of(id), None, true);
        }
    }

    /// Change the [`TextStyle`] of a text label and repaint it.
    pub fn set_text_style(&self, id: u16, style: TextStyle) {
        let hwnd = self.hwnd_of(id);
        for c in self.controls.borrow_mut().iter_mut() {
            if c.id == id {
                c.kind = Kind::Text(style);
                break;
            }
        }
        unsafe {
            let _ = InvalidateRect(hwnd, None, true);
        }
    }

    /// Switch to `page` for a `layout_at` + `apply_layout` pass: hides other
    /// pages and resets scroll to 0 without prematurely showing unpositioned or
    /// collapsed controls on `page`.
    pub fn prepare_page(&self, page: u8) {
        self.close_popover();
        self.stop_scroll_anim();
        self.page.set(page);
        let scrolled = self.scroll_dev.replace(0) != 0;
        self.scroll_pos.set(0.0);
        self.scroll_target.set(0.0);
        let has_canvas = self.canvas_hwnd().is_some();
        if has_canvas {
            self.sync_scroll_pane();
        }
        let mut ops: Vec<(HWND, i32, i32, i32, i32, SET_WINDOW_POS_FLAGS)> = Vec::new();
        let dpi = self.dpi.get().max(1);
        for c in self.controls.borrow().iter() {
            if c.page != 0 && c.page != page {
                ops.push((
                    c.hwnd,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW | SWP_NOREDRAW,
                ));
            } else if scrolled && !has_canvas {
                ops.push((
                    c.hwnd,
                    px_at(c.rc96.0, dpi),
                    px_at(c.rc96.1, dpi),
                    px_at(c.rc96.2, dpi),
                    px_at(c.rc96.3, dpi),
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_NOREDRAW,
                ));
            }
        }
        Self::defer_ops(&ops);
    }

    /// Show the controls of `page` (and the always-visible ones).
    pub fn show_page(&self, page: u8) {
        self.close_popover();
        self.stop_scroll_anim();
        self.page.set(page);
        // Each page opens at its top.
        self.scroll_pos.set(0.0);
        self.scroll_target.set(0.0);
        if self.scroll_dev.replace(0) != 0 {
            if self.canvas_hwnd().is_some() {
                self.sync_scroll_pane();
            } else {
                for c in self.controls.borrow().iter() {
                    unsafe { self.place(c) };
                }
            }
        }
        // Swap the pages' controls with drawing off, then paint once: showing
        // them one by one repainted the window dozens of times.
        const WM_SETREDRAW: u32 = 0x000B;
        unsafe {
            SendMessageW(self.hwnd, WM_SETREDRAW, WPARAM(0), LPARAM(0));
        }
        for c in self.controls.borrow().iter() {
            let show = (c.page == 0 || c.page == page)
                && !c.hidden
                && !matches!(c.kind, Kind::Popover { .. });
            unsafe {
                let _ = ShowWindow(c.hwnd, if show { SW_SHOW } else { SW_HIDE });
            }
            if show && matches!(c.kind, Kind::Info { .. }) {
                unsafe {
                    let _ = SetWindowPos(
                        c.hwnd,
                        windows::Win32::UI::WindowsAndMessaging::HWND_TOP,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            if show && matches!(c.kind, Kind::Table) {
                theme_table_header(c.hwnd);
            }
        }
        unsafe {
            SendMessageW(self.hwnd, WM_SETREDRAW, WPARAM(1), LPARAM(0));
            let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                self.hwnd,
                None,
                None,
                windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                    | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN,
            );
        }
    }

    pub fn page(&self) -> u8 {
        self.page.get()
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.free_backbuf();
        for (_, brush) in self.brushes.borrow_mut().drain() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
        }
    }
}

/// `rc` shrunk by `d` on every side.
pub fn inset(rc: RECT, d: i32) -> RECT {
    RECT {
        left: rc.left + d,
        top: rc.top + d,
        right: rc.right - d,
        bottom: rc.bottom - d,
    }
}

/// A 96-DPI `(x, y, w, h)` as a device rectangle.
pub fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: px(x),
        top: px(y),
        right: px(x + w),
        bottom: px(y + h),
    }
}

/// A card: surface fill with a hairline border (Rev 3 `8 px` surface radius).
pub fn card(g: &Gfx, rc: RECT) {
    let p = pal();
    let r = pxf(theme::radii::SURFACE as f32);
    let edge = if is_high_contrast() {
        p.border
    } else {
        p.hairline
    };
    g.fill_round(rc, r, edge);
    g.fill_round(inset(rc, px(1).max(1)), (r - 1.0).max(2.0), p.surface);
}

/// A hairline between two card rows.
pub fn divider(hdc: HDC, x: i32, y: i32, w: i32) {
    fill(
        hdc,
        rect(x, y, w, 0).with_height(px(1).max(1)),
        pal().hairline,
    );
}

trait WithHeight {
    fn with_height(self, h: i32) -> RECT;
}

impl WithHeight for RECT {
    fn with_height(self, h: i32) -> RECT {
        RECT {
            bottom: self.top + h,
            ..self
        }
    }
}

unsafe extern "system" fn child_no_erase_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(child_no_erase_proc), id);
        return DefSubclassProc(hwnd, msg, w, l);
    }
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    DefSubclassProc(hwnd, msg, w, l)
}

unsafe extern "system" fn hold_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    const WM_KILLFOCUS: u32 = 0x0008;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_CAPTURECHANGED: u32 = 0x0215;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_KEYUP: u32 = 0x0101;
    const WM_NCDESTROY: u32 = 0x0082;
    const VK_RETURN: usize = 0x0D;
    const VK_SPACE: usize = 0x20;
    let key = hwnd.0 as isize;
    match msg {
        WM_NCDESTROY => {
            HOLD_ENTRIES.with(|m| {
                m.borrow_mut().remove(&key);
            });
            let _ = RemoveWindowSubclass(hwnd, Some(hold_proc), id);
        }
        WM_LBUTTONDOWN => {
            let action = HOLD_ENTRIES.with(|m| {
                let mut map = m.borrow_mut();
                let entry = map.get_mut(&key)?;
                let s = entry.surface.upgrade()?;
                let cur = s.hold_active(entry.id);
                entry.base_active = cur;
                entry.down_at = Some(std::time::Instant::now());
                entry.ignore_next_click = false;
                Some((s, entry.id, !cur))
            });
            if let Some((s, cid, next)) = action {
                s.apply_hold_state(cid, next);
            }
        }
        WM_LBUTTONUP => {
            let mut client_rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut client_rc);
            let x = (l.0 & 0xFFFF) as i16 as i32;
            let y = ((l.0 >> 16) & 0xFFFF) as i16 as i32;
            let inside = x >= client_rc.left
                && x < client_rc.right
                && y >= client_rc.top
                && y < client_rc.bottom;
            let action = HOLD_ENTRIES.with(|m| {
                let mut map = m.borrow_mut();
                let entry = map.get_mut(&key)?;
                let down = entry.down_at.take();
                if !inside {
                    entry.ignore_next_click = false;
                    let s = entry.surface.upgrade()?;
                    return Some((s, entry.id, entry.base_active));
                }
                let held = down.is_some_and(|t| t.elapsed().as_millis() >= HOLD_MIN_MS);
                entry.ignore_next_click = true;
                if held {
                    let s = entry.surface.upgrade()?;
                    Some((s, entry.id, entry.base_active))
                } else {
                    None
                }
            });
            if let Some((s, cid, base)) = action {
                s.apply_hold_state(cid, base);
            }
        }
        WM_CAPTURECHANGED => {
            let action = HOLD_ENTRIES.with(|m| {
                let mut map = m.borrow_mut();
                let entry = map.get_mut(&key)?;
                if entry.down_at.take().is_some() {
                    let s = entry.surface.upgrade()?;
                    Some((s, entry.id, entry.base_active))
                } else {
                    None
                }
            });
            if let Some((s, cid, base)) = action {
                s.apply_hold_state(cid, base);
            }
        }
        WM_KILLFOCUS => {
            let action = HOLD_ENTRIES.with(|m| {
                let mut map = m.borrow_mut();
                let entry = map.get_mut(&key)?;
                let had = entry.space_down || entry.down_at.is_some();
                entry.space_down = false;
                entry.down_at = None;
                if had {
                    let s = entry.surface.upgrade()?;
                    Some((s, entry.id, entry.base_active))
                } else {
                    None
                }
            });
            if let Some((s, cid, base)) = action {
                s.apply_hold_state(cid, base);
            }
        }
        WM_KEYDOWN if (l.0 & (1 << 30)) == 0 && w.0 == VK_SPACE => {
            let action = HOLD_ENTRIES.with(|m| {
                let mut map = m.borrow_mut();
                let entry = map.get_mut(&key)?;
                let s = entry.surface.upgrade()?;
                let cur = s.hold_active(entry.id);
                entry.space_down = true;
                entry.base_active = cur;
                entry.down_at = Some(std::time::Instant::now());
                entry.ignore_next_click = false;
                Some((s, entry.id, !cur))
            });
            if let Some((s, cid, next)) = action {
                s.apply_hold_state(cid, next);
            }
        }
        WM_KEYUP if w.0 == VK_SPACE => {
            let action = HOLD_ENTRIES.with(|m| {
                let mut map = m.borrow_mut();
                let entry = map.get_mut(&key)?;
                if !entry.space_down {
                    return None;
                }
                entry.space_down = false;
                entry.ignore_next_click = true;
                let held = entry
                    .down_at
                    .take()
                    .is_some_and(|t| t.elapsed().as_millis() >= HOLD_MIN_MS);
                if held {
                    let s = entry.surface.upgrade()?;
                    Some((s, entry.id, entry.base_active))
                } else {
                    None
                }
            });
            if let Some((s, cid, base)) = action {
                s.apply_hold_state(cid, base);
            }
        }
        WM_KEYDOWN if (l.0 & (1 << 30)) == 0 && w.0 == VK_RETURN => {
            let action = HOLD_ENTRIES.with(|m| {
                let mut map = m.borrow_mut();
                let entry = map.get_mut(&key)?;
                let s = entry.surface.upgrade()?;
                let cur = s.hold_active(entry.id);
                Some((s, entry.id, !cur))
            });
            if let Some((s, cid, next)) = action {
                s.apply_hold_state(cid, next);
                return LRESULT(0);
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}

/// The segmented picker's track behind its radio buttons.
pub fn track(g: &Gfx, rc: RECT) {
    let p = pal();
    let r = pxf(theme::radii::CONTROL as f32);
    g.fill_round(rc, r, p.border);
    g.fill_round(inset(rc, px(1).max(1)), (r - 1.0).max(2.0), p.seg_track);
}

/// Draw decorative structural bands and hairline dividers emitted by [`righttype::ui_layout::layout`].
pub fn paint_layout_bands(g: &Gfx, hdc: HDC, bands: &[Band], rules: &[RuleLine], scroll_dev: i32) {
    let p = pal();
    let clip = paint_clip();
    let has_clip = clip.right > clip.left && clip.bottom > clip.top;
    let in_clip = |rc: RECT| {
        !has_clip
            || (rc.bottom > clip.top
                && rc.top < clip.bottom
                && rc.right > clip.left
                && rc.left < clip.right)
    };
    let rule_h = px(1).max(1);
    for r in rules {
        let rc = rect_scrolled(r.x, r.y, r.w, 0, scroll_dev).with_height(rule_h);
        if in_clip(rc) {
            fill(hdc, rc, p.hairline);
        }
    }
    let hc = is_high_contrast();
    let surf_r = pxf(theme::radii::SURFACE as f32);
    let ctl_r = pxf(theme::radii::CONTROL as f32);
    for b in bands {
        let rc = rect_scrolled(b.rc.0, b.rc.1, b.rc.2, b.rc.3, scroll_dev);
        if !in_clip(rc) {
            continue;
        }
        match b.kind {
            BandKind::MoreBar => {
                let bar = RECT {
                    left: rc.left,
                    top: rc.top,
                    right: rc.left + px(2).max(2),
                    bottom: rc.bottom,
                };
                fill(hdc, bar, p.hairline);
            }
            BandKind::Warning => {
                g.fill_round(rc, ctl_r, p.attention_fill);
                if hc {
                    g.stroke_round(rc, ctl_r, pxf(2.0).max(2.0), p.border);
                }
            }
            BandKind::Figure => {
                g.fill_round(rc, surf_r, p.bg);
                if hc {
                    g.stroke_round(rc, surf_r, pxf(1.0).max(1.0), p.border);
                }
            }
            BandKind::SegmentTrack => {
                g.fill_round(rc, ctl_r, p.border);
                g.fill_round(inset(rc, px(1).max(1)), (ctl_r - 1.0).max(2.0), p.seg_track);
            }
        }
    }
}

/// Paint a Figure diagram (before -> after cells, arrows, or boxed states) centred inside `rc`.
pub fn paint_figure(g: &Gfx, hdc: HDC, rc: RECT, spec: &FigureSpec, fonts: &Fonts) {
    if rc.right <= rc.left || rc.bottom <= rc.top || spec.parts.is_empty() {
        return;
    }
    let p = pal();
    let surf_r = pxf(theme::radii::SURFACE as f32);
    g.fill_round(rc, surf_r, p.bg);
    if is_high_contrast() {
        g.stroke_round(rc, surf_r, pxf(1.0).max(1.0), p.border);
    }
    let inner_pad_x = px(14);
    let avail_w = ((rc.right - rc.left) - inner_pad_x * 2).max(40);
    let part_gap = px(12);
    let state_gap = px(10);

    let mut part_widths = Vec::with_capacity(spec.parts.len());
    for part in &spec.parts {
        let w = match part {
            FigurePart::Cell(cell) => {
                let lw = measure_width(hdc, &cell.label, fonts.micro);
                let cw = measure_width(hdc, &cell.content, fonts.subtitle) + px(6);
                let nw = cell
                    .note
                    .as_deref()
                    .map(|n| measure_width(hdc, n, fonts.micro))
                    .unwrap_or(0);
                lw.max(cw).max(nw).max(px(68)) + px(8)
            }
            FigurePart::Arrow { via_key } => {
                let kw = via_key
                    .as_deref()
                    .map(|k| measure_width(hdc, k, fonts.micro) + px(12))
                    .unwrap_or(0);
                kw.max(px(28))
            }
            FigurePart::States(states) => {
                let sws: i32 = states
                    .iter()
                    .map(|st| {
                        let lw = measure_width(hdc, &st.label, fonts.micro);
                        let cw = measure_width(hdc, &st.content, fonts.subtitle);
                        let nw = st
                            .note
                            .as_deref()
                            .map(|n| measure_width(hdc, n, fonts.micro))
                            .unwrap_or(0);
                        (lw.max(cw).max(nw) + px(24)).max(px(80))
                    })
                    .sum();
                sws + (states.len() as i32 - 1).max(0) * state_gap
            }
        };
        part_widths.push(w);
    }

    let n_parts = spec.parts.len() as i32;
    let gaps_n = (n_parts - 1).max(0);
    let mut effective_gap = part_gap;
    if gaps_n > 0 && gaps_n * effective_gap > avail_w / 3 {
        effective_gap = (avail_w / 3 / gaps_n).max(2);
    }
    let total_gaps = gaps_n * effective_gap;
    let content_avail = (avail_w - total_gaps).max(n_parts * 16);
    let raw_parts_sum: i32 = part_widths.iter().sum();
    let scaled_widths: Vec<i32> = part_widths
        .iter()
        .map(|&raw_w| {
            if raw_parts_sum > content_avail && raw_parts_sum > 0 {
                (raw_w * content_avail / raw_parts_sum).max(16)
            } else {
                raw_w
            }
        })
        .collect();
    let total_w = (scaled_widths.iter().sum::<i32>() + total_gaps).min(avail_w);
    let start_x = rc.left + ((rc.right - rc.left) - total_w) / 2;

    let avail_h = (rc.bottom - rc.top - px(8)).max(12);
    let mut label_h = text_px(18);
    let mut content_h = text_px(28);
    let mut note_h = text_px(18);
    let raw_h = label_h + content_h + note_h;
    if raw_h > avail_h && raw_h > 0 {
        label_h = (label_h * avail_h / raw_h).max(4);
        content_h = (content_h * avail_h / raw_h).max(4);
        note_h = (avail_h - label_h - content_h).max(4);
        if label_h + content_h + note_h > avail_h {
            content_h = (avail_h - label_h - note_h).max(4);
        }
    }
    let fig_inner_h = label_h + content_h + note_h;
    let top_y = rc.top + ((rc.bottom - rc.top) - fig_inner_h).max(px(8)) / 2;

    let mut x = start_x;
    for (part, w) in spec.parts.iter().zip(scaled_widths) {
        match part {
            FigurePart::Cell(cell) => {
                text(
                    hdc,
                    &cell.label,
                    RECT {
                        left: x,
                        top: top_y,
                        right: x + w,
                        bottom: top_y + label_h,
                    },
                    fonts.micro,
                    p.text_dim,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                let c_rc = RECT {
                    left: x,
                    top: top_y + label_h,
                    right: x + w,
                    bottom: top_y + label_h + content_h,
                };
                text(
                    hdc,
                    &cell.content,
                    c_rc,
                    fonts.subtitle,
                    if cell.dim_content { p.text_dim } else { p.text },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                if cell.underline_content && !cell.content.is_empty() {
                    let cw = measure_width(hdc, &cell.content, fonts.subtitle).min(w);
                    let ul_x = x + (w - cw) / 2;
                    let ul_h = px(2).max(2);
                    fill(
                        hdc,
                        RECT {
                            left: ul_x,
                            top: c_rc.bottom - ul_h - px(1),
                            right: ul_x + cw,
                            bottom: c_rc.bottom - px(1),
                        },
                        p.accent,
                    );
                }
                if let Some(note) = &cell.note {
                    text(
                        hdc,
                        note,
                        RECT {
                            left: x,
                            top: top_y + label_h + content_h,
                            right: x + w,
                            bottom: top_y + fig_inner_h,
                        },
                        fonts.micro,
                        p.text_dim,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
            }
            FigurePart::Arrow { via_key } => {
                if let Some(key) = via_key {
                    text(
                        hdc,
                        key,
                        RECT {
                            left: x,
                            top: top_y,
                            right: x + w,
                            bottom: top_y + label_h,
                        },
                        fonts.micro,
                        p.text_dim,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
                text(
                    hdc,
                    "→",
                    RECT {
                        left: x,
                        top: top_y + label_h,
                        right: x + w,
                        bottom: top_y + label_h + content_h,
                    },
                    fonts.subtitle,
                    p.text_dim,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            FigurePart::States(states) if !states.is_empty() => {
                let n = states.len();
                let single_each = (w - (n as i32 - 1).max(0) * state_gap) / n as i32;
                let wrap = n >= 2 && single_each < px(84);
                let rows: Vec<&[FigureState]> = if wrap {
                    let mid = n.div_ceil(2);
                    vec![&states[..mid], &states[mid..]]
                } else {
                    vec![states.as_slice()]
                };
                let area_top = rc.top + px(6);
                let area_bot = rc.bottom - px(6);
                let row_gap = px(6);
                let row_count = rows.len() as i32;
                let row_h = ((area_bot - area_top - (row_count - 1) * row_gap) / row_count).max(12);
                for (r_idx, row) in rows.iter().enumerate() {
                    let rn = row.len() as i32;
                    let gaps = (rn - 1).max(0) * state_gap;
                    let each_w = ((w - gaps) / rn).max(16);
                    let r_top = area_top + r_idx as i32 * (row_h + row_gap);
                    let r_bot = (r_top + row_h).min(area_bot);
                    let bh = (r_bot - r_top).max(12);
                    let (b_label_h, b_content_h, b_note_h, b_top_y) = if rows.len() == 1 {
                        (label_h, content_h, note_h, top_y)
                    } else {
                        let avail_b = (bh - px(4)).max(12);
                        let lh = (label_h * avail_b / fig_inner_h.max(1)).max(4);
                        let ch = (content_h * avail_b / fig_inner_h.max(1)).max(4);
                        let nh = (avail_b - lh - ch).max(4);
                        let total_b = lh + ch + nh;
                        (lh, ch, nh, r_top + ((bh - total_b) / 2).max(2))
                    };
                    let mut sx = x;
                    for st in *row {
                        let box_rc = RECT {
                            left: sx,
                            top: r_top,
                            right: (sx + each_w).min(rc.right - px(6)),
                            bottom: r_bot,
                        };
                        if box_rc.right > box_rc.left + px(4) {
                            g.fill_round(box_rc, surf_r, p.surface);
                            if st.chosen {
                                g.stroke_round(box_rc, surf_r, pxf(1.5).max(1.5), p.accent);
                            } else {
                                g.stroke_round(box_rc, surf_r, pxf(1.0).max(1.0), p.hairline);
                            }
                            let t_left = box_rc.left + px(4);
                            let t_right = box_rc.right - px(4);
                            if t_right > t_left {
                                text(
                                    hdc,
                                    &st.label,
                                    RECT {
                                        left: t_left,
                                        top: b_top_y,
                                        right: t_right,
                                        bottom: b_top_y + b_label_h,
                                    },
                                    fonts.micro,
                                    if st.chosen { p.accent } else { p.text_dim },
                                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                                );
                                text(
                                    hdc,
                                    &st.content,
                                    RECT {
                                        left: t_left,
                                        top: b_top_y + b_label_h,
                                        right: t_right,
                                        bottom: b_top_y + b_label_h + b_content_h,
                                    },
                                    fonts.subtitle,
                                    p.text,
                                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                                );
                                if let Some(note) = &st.note {
                                    text(
                                        hdc,
                                        note,
                                        RECT {
                                            left: t_left,
                                            top: b_top_y + b_label_h + b_content_h,
                                            right: t_right,
                                            bottom: b_top_y + b_label_h + b_content_h + b_note_h,
                                        },
                                        fonts.micro,
                                        p.text_dim,
                                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                                    );
                                }
                            }
                        }
                        sx += each_w + state_gap;
                    }
                }
            }
            FigurePart::States(_) => {}
        }
        x += w + effective_gap;
    }
}

/// A text field's frame, drawn around an edit control at `rc`.
pub fn field(g: &Gfx, rc: RECT) {
    let p = pal();
    let r = pxf(theme::radii::CONTROL as f32);
    g.fill_round(rc, r, p.border);
    g.fill_round(inset(rc, px(1)), (r - 1.0).max(2.0), p.inset);
}

// ------------------------------------------------------------ themed popup menu

const POPUP_MENU_CLASS: &str = "RightTypeMenuPopup";
const POPUP_FADE_TIMER_ID: usize = 0x5254_4D01;

#[derive(Clone, Debug, PartialEq, Eq)]
enum PopupRowKind {
    Separator,
    Header(String),
    Item(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PopupRow {
    kind: PopupRowKind,
    top: i32,
    height: i32,
}

fn popup_layout_rows(items: &[MenuItemSpec], dpi: u32, ts: u32) -> (Vec<PopupRow>, i32, i32) {
    let sep_h = px_at(9, dpi).max(5);
    let hdr_h = text_px_at(22, dpi, ts).max(px_at(22, dpi));
    let item_h = text_px_at(32, dpi, ts).max(px_at(32, dpi));
    let mut rows = Vec::with_capacity(items.len() * 2);
    let mut y = 0;
    for (idx, item) in items.iter().enumerate() {
        if item.separator_before && !rows.is_empty() {
            rows.push(PopupRow {
                kind: PopupRowKind::Separator,
                top: y,
                height: sep_h,
            });
            y += sep_h;
        }
        if let Some(hdr) = &item.group_header {
            rows.push(PopupRow {
                kind: PopupRowKind::Header(hdr.clone()),
                top: y,
                height: hdr_h,
            });
            y += hdr_h;
        }
        rows.push(PopupRow {
            kind: PopupRowKind::Item(idx),
            top: y,
            height: item_h,
        });
        y += item_h;
    }
    (rows, y, item_h)
}

#[derive(Clone, Copy)]
struct PopupMetrics {
    item_h: i32,
    pad_y: i32,
    gap: i32,
    wa_margin: i32,
}

fn popup_place_rect(
    anchor: RECT,
    ideal_w: i32,
    content_h: i32,
    m: PopupMetrics,
    wa: RECT,
) -> (RECT, i32) {
    let min_h = m.item_h + 2 * m.pad_y;
    let max_w = (wa.right - wa.left - 2 * m.wa_margin).max(min_h.max(120));
    let win_w = ideal_w.max(120).min(max_w);
    let max_h = (wa.bottom - wa.top - 2 * m.wa_margin).max(min_h);
    let ideal_h = content_h + 2 * m.pad_y;
    let below_top = anchor.bottom + m.gap;
    let avail_below = (wa.bottom - m.wa_margin) - below_top;
    let avail_above = (anchor.top - m.gap) - (wa.top + m.wa_margin);
    let (mut y, win_h) = if ideal_h <= avail_below || avail_below >= avail_above {
        let h = ideal_h.min(avail_below.max(min_h)).min(max_h);
        (below_top, h)
    } else {
        let h = ideal_h.min(avail_above.max(min_h)).min(max_h);
        (anchor.top - m.gap - h, h)
    };
    let min_x = wa.left + m.wa_margin;
    let max_x = (wa.right - m.wa_margin - win_w).max(min_x);
    let x = anchor.left.clamp(min_x, max_x);
    let min_y = wa.top + m.wa_margin;
    let max_y = (wa.bottom - m.wa_margin - win_h).max(min_y);
    y = y.clamp(min_y, max_y);
    let max_scroll = (content_h - (win_h - 2 * m.pad_y)).max(0);
    (
        RECT {
            left: x,
            top: y,
            right: x + win_w,
            bottom: y + win_h,
        },
        max_scroll,
    )
}

struct PopupMenuState {
    hwnd: HWND,
    dpi: u32,
    items: Vec<MenuItemSpec>,
    rows: Vec<PopupRow>,
    selected: Option<usize>,
    active: Option<usize>,
    scroll: i32,
    max_scroll: i32,
    pad_y: i32,
    has_swatch: bool,
    fonts: Fonts,
    fade_start: Option<std::time::Instant>,
    tracking_leave: bool,
    result: Option<usize>,
    done: bool,
}

impl PopupMenuState {
    fn row_at_y(&self, my: i32) -> Option<usize> {
        let cy = my - self.pad_y + self.scroll;
        for row in &self.rows {
            if cy >= row.top && cy < row.top + row.height {
                if let PopupRowKind::Item(idx) = row.kind {
                    return Some(idx);
                }
                return None;
            }
        }
        None
    }

    fn ensure_item_visible(&mut self, item_idx: usize) {
        if self.max_scroll <= 0 {
            return;
        }
        let Some(row) = self
            .rows
            .iter()
            .find(|r| matches!(r.kind, PopupRowKind::Item(i) if i == item_idx))
        else {
            return;
        };
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let view_h = ((client.bottom - client.top) - 2 * self.pad_y).max(1);
        if row.top < self.scroll {
            self.scroll = row.top.clamp(0, self.max_scroll);
        } else if row.top + row.height > self.scroll + view_h {
            self.scroll = (row.top + row.height - view_h).clamp(0, self.max_scroll);
        }
    }

    fn step_item(&self, dir: i32) -> Option<usize> {
        let item_indices: Vec<usize> = self
            .rows
            .iter()
            .filter_map(|r| match r.kind {
                PopupRowKind::Item(i) => Some(i),
                _ => None,
            })
            .collect();
        if item_indices.is_empty() {
            return None;
        }
        let cur = self.active.or(self.selected);
        match cur.and_then(|c| item_indices.iter().position(|&i| i == c)) {
            Some(pos) => {
                let len = item_indices.len() as isize;
                let next = (pos as isize + dir as isize).rem_euclid(len) as usize;
                Some(item_indices[next])
            }
            None => {
                if dir >= 0 {
                    item_indices.first().copied()
                } else {
                    item_indices.last().copied()
                }
            }
        }
    }

    unsafe fn paint(&self, hdc: HDC) {
        let mut rc = RECT::default();
        let _ = GetClientRect(self.hwnd, &mut rc);
        let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
        if cw <= 0 || ch <= 0 {
            return;
        }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, cw, ch);
        let (dc, old) = if mem.is_invalid() || bmp.is_invalid() {
            if !bmp.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }
            if !mem.is_invalid() {
                let _ = DeleteDC(mem);
            }
            (hdc, None)
        } else {
            (mem, Some(SelectObject(mem, HGDIOBJ(bmp.0))))
        };

        let p = pal();
        let hc = is_high_contrast();
        let dark = is_dark();
        let dpi = self.dpi;
        let px_d = |v: i32| px_at(v, dpi);
        let pxf_d = |v: f32| v * dpi.max(96) as f32 / 96.0;

        fill(dc, rc, p.surface);
        if let Some(g) = Gfx::new(dc) {
            let inset_x = px_d(4);
            let pad_inner = px_d(10);
            let inner_r = pxf_d(theme::radii::CONTROL_INNER as f32);
            let scroll_reserve = if self.max_scroll > 0 { px_d(8) } else { 0 };
            for row in &self.rows {
                let top = self.pad_y + row.top - self.scroll;
                let bottom = top + row.height;
                if bottom <= 0 || top >= ch {
                    continue;
                }
                match &row.kind {
                    PopupRowKind::Separator => {
                        let y = top + row.height / 2;
                        let h = px_d(1).max(1);
                        let sep_rc = RECT {
                            left: px_d(10),
                            top: y,
                            right: (cw - px_d(10) - scroll_reserve).max(px_d(20)),
                            bottom: y + h,
                        };
                        fill(dc, sep_rc, p.hairline);
                    }
                    PopupRowKind::Header(hdr) => {
                        let hrc = RECT {
                            left: px_d(14),
                            top,
                            right: (cw - px_d(14) - scroll_reserve).max(px_d(30)),
                            bottom,
                        };
                        text(
                            dc,
                            hdr,
                            hrc,
                            self.fonts.micro,
                            p.text_dim,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                    }
                    PopupRowKind::Item(idx) => {
                        let Some(item) = self.items.get(*idx) else {
                            continue;
                        };
                        let is_selected = self.selected == Some(*idx);
                        let is_active = self.active == Some(*idx);
                        let row_rc = RECT {
                            left: inset_x,
                            top: top + px_d(1),
                            right: (cw - inset_x - scroll_reserve).max(inset_x + 20),
                            bottom: bottom - px_d(1),
                        };
                        if hc && is_active {
                            g.fill_round(row_rc, inner_r, p.accent);
                        } else if is_active {
                            g.fill_round(row_rc, inner_r, p.surface_hover);
                        } else if is_selected && !hc {
                            g.fill_round(row_rc, inner_r, p.wash);
                        }

                        if is_selected && !(hc && is_active) {
                            let pill_h = (row_rc.bottom - row_rc.top - px_d(10)).clamp(px_d(10), px_d(16));
                            let pill_top = row_rc.top + ((row_rc.bottom - row_rc.top) - pill_h) / 2;
                            let pill = RECT {
                                left: row_rc.left + px_d(2),
                                top: pill_top,
                                right: row_rc.left + px_d(2) + px_d(3).max(2),
                                bottom: pill_top + pill_h,
                            };
                            g.fill_round(pill, pxf_d(1.5), p.accent);
                        }

                        let mut x = row_rc.left + pad_inner;
                        if let Some(sw) = item.swatch {
                            let r = pxf_d(6.0);
                            let cx = x as f32 + r;
                            let cy = (row_rc.top + row_rc.bottom) as f32 / 2.0;
                            g.fill_circle(cx, cy, r, sw);
                            g.stroke_circle(cx, cy, r, pxf_d(1.0).max(1.0), p.border);
                            x += px_d(12) + px_d(8);
                        } else if self.has_swatch {
                            x += px_d(12) + px_d(8);
                        }

                        let fg = if hc && is_active { p.on_accent } else { p.text };
                        let dim_fg = if hc && is_active {
                            p.on_accent
                        } else {
                            p.text_dim
                        };

                        let mut right_edge = row_rc.right - pad_inner;
                        if !item.note.is_empty() {
                            let nw = measure_width(dc, &item.note, self.fonts.small).min((cw / 2).max(40));
                            let nrc = RECT {
                                left: (right_edge - nw).max(x),
                                top: row_rc.top,
                                right: right_edge,
                                bottom: row_rc.bottom,
                            };
                            text(
                                dc,
                                &item.note,
                                nrc,
                                self.fonts.small,
                                dim_fg,
                                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                            );
                            right_edge = (nrc.left - px_d(12)).max(x);
                        } else if is_selected {
                            let ck_w = px_d(18);
                            let ck_rc = RECT {
                                left: (right_edge - ck_w).max(x),
                                top: row_rc.top,
                                right: right_edge,
                                bottom: row_rc.bottom,
                            };
                            let ck_col = if hc && is_active { p.on_accent } else { p.accent };
                            if let Some(ifont) = self.fonts.icons_small {
                                text(
                                    dc,
                                    &crate::icons::CHECK.to_string(),
                                    ck_rc,
                                    ifont,
                                    ck_col,
                                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                                );
                            } else {
                                text(
                                    dc,
                                    "✓",
                                    ck_rc,
                                    self.fonts.body_strong,
                                    ck_col,
                                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                                );
                            }
                            right_edge = (ck_rc.left - px_d(6)).max(x);
                        }

                        let lbl_font = if is_selected {
                            self.fonts.body_strong
                        } else {
                            self.fonts.body
                        };
                        let lrc = RECT {
                            left: x,
                            top: row_rc.top,
                            right: right_edge.max(x),
                            bottom: row_rc.bottom,
                        };
                        text(
                            dc,
                            &item.label,
                            lrc,
                            lbl_font,
                            fg,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                    }
                }
            }

            if self.max_scroll > 0 {
                let view_h = (ch - 2 * self.pad_y).max(1);
                let total_h = view_h + self.max_scroll;
                let thumb_h = (view_h * view_h / total_h.max(1)).max(px_d(20)).min(view_h);
                let travel = (view_h - thumb_h).max(1);
                let top = self.pad_y + travel * self.scroll / self.max_scroll.max(1);
                let w = px_d(3);
                let bar = RECT {
                    left: cw - w - px_d(3),
                    top,
                    right: cw - px_d(3),
                    bottom: top + thumb_h,
                };
                g.fill_round(bar, w as f32 / 2.0, p.toggle_off);
            }

            let border_col = if hc {
                p.text
            } else if dark {
                p.border
            } else {
                p.hairline
            };
            let bw = if hc { px_d(2).max(2) } else { 1 };
            let e = bw / 2;
            let edge_rc = RECT {
                left: e,
                top: e,
                right: (cw - 1 - e).max(e + 1),
                bottom: (ch - 1 - e).max(e + 1),
            };
            g.stroke_round(edge_rc, pxf_d(theme::radii::SURFACE as f32), bw as f32, border_col);
        }

        if let Some(old) = old {
            let _ = BitBlt(hdc, 0, 0, cw, ch, dc, 0, 0, SRCCOPY);
            SelectObject(mem, old);
        }
        if !bmp.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(bmp.0));
        }
        if !mem.is_invalid() {
            let _ = DeleteDC(mem);
        }
    }
}

thread_local! {
    static POPUP_STATE: RefCell<Option<PopupMenuState>> = const { RefCell::new(None) };
}

fn ensure_popup_class() -> PCWSTR {
    static CLASS_INIT: OnceLock<()> = OnceLock::new();
    let name = windows::core::w!("RightTypeMenuPopup");
    let _ = POPUP_MENU_CLASS;
    CLASS_INIT.get_or_init(|| unsafe {
        let wc = WNDCLASSW {
            style: CS_DROPSHADOW | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_menu_proc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    });
    name
}

unsafe extern "system" fn popup_menu_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    const VK_RETURN: usize = 0x0D;
    const VK_ESCAPE: usize = 0x1B;
    const VK_SPACE: usize = 0x20;
    const VK_END: usize = 0x23;
    const VK_HOME: usize = 0x24;
    const VK_UP: usize = 0x26;
    const VK_DOWN: usize = 0x28;
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_invalid() {
                POPUP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        st.paint(hdc);
                    }
                });
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_TIMER if w.0 == POPUP_FADE_TIMER_ID => {
            let finish = POPUP_STATE.with(|cell| {
                let mut b = cell.borrow_mut();
                let st = b.as_mut()?;
                let started = st.fade_start?;
                let elapsed = started.elapsed().as_millis() as f32;
                let t = (elapsed / motion::DUR_INSTANT_MS as f32).clamp(0.0, 1.0);
                let alpha = (t * 255.0).round() as u8;
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
                if t >= 1.0 {
                    st.fade_start = None;
                    Some(())
                } else {
                    None
                }
            });
            if finish.is_some() {
                let _ = KillTimer(hwnd, POPUP_FADE_TIMER_ID);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let my = ((l.0 >> 16) & 0xFFFF) as i16 as i32;
            let (need_track, changed) = POPUP_STATE.with(|cell| {
                let mut b = cell.borrow_mut();
                let Some(st) = b.as_mut() else {
                    return (false, false);
                };
                let track = !st.tracking_leave;
                st.tracking_leave = true;
                let next = st.row_at_y(my);
                let changed = st.active != next;
                st.active = next;
                (track, changed)
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = POPUP_STATE.with(|cell| {
                let mut b = cell.borrow_mut();
                let Some(st) = b.as_mut() else {
                    return false;
                };
                st.tracking_leave = false;
                let changed = st.active.is_some();
                st.active = None;
                changed
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let my = ((l.0 >> 16) & 0xFFFF) as i16 as i32;
            POPUP_STATE.with(|cell| {
                let mut b = cell.borrow_mut();
                if let Some(st) = b.as_mut() {
                    if let Some(idx) = st.row_at_y(my) {
                        st.result = Some(idx);
                        st.done = true;
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((w.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let changed = POPUP_STATE.with(|cell| {
                let mut b = cell.borrow_mut();
                let Some(st) = b.as_mut() else {
                    return false;
                };
                if st.max_scroll <= 0 {
                    return false;
                }
                let step = -(delta as f32 / 120.0 * px_at(48, st.dpi) as f32).round() as i32;
                let next = (st.scroll + step).clamp(0, st.max_scroll);
                let changed = next != st.scroll;
                st.scroll = next;
                changed
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let repainted = POPUP_STATE.with(|cell| {
                let mut b = cell.borrow_mut();
                let Some(st) = b.as_mut() else {
                    return false;
                };
                match w.0 {
                    VK_ESCAPE => {
                        st.result = None;
                        st.done = true;
                        false
                    }
                    VK_RETURN | VK_SPACE => {
                        if let Some(idx) = st.active.or(st.selected) {
                            st.result = Some(idx);
                            st.done = true;
                        }
                        false
                    }
                    VK_UP | VK_DOWN | VK_HOME | VK_END => {
                        let next = match w.0 {
                            VK_UP => st.step_item(-1),
                            VK_DOWN => st.step_item(1),
                            VK_HOME => st.rows.iter().find_map(|r| match r.kind {
                                PopupRowKind::Item(i) => Some(i),
                                _ => None,
                            }),
                            _ => st.rows.iter().rev().find_map(|r| match r.kind {
                                PopupRowKind::Item(i) => Some(i),
                                _ => None,
                            }),
                        };
                        if let Some(idx) = next {
                            let changed = st.active != Some(idx);
                            st.active = Some(idx);
                            st.ensure_item_visible(idx);
                            return changed;
                        }
                        false
                    }
                    _ => false,
                }
            });
            if repainted {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (w.0 & 0xFFFF) == 0 {
                POPUP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.done = true;
                    }
                });
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_CLOSE => {
            POPUP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.done = true;
                }
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// Show a themed popup menu anchored to `anchor` (in screen pixels), returning
/// the picked item index or `None` if dismissed.
pub fn show_popup_menu(
    owner: HWND,
    anchor: RECT,
    min_w_dev: i32,
    items: &[MenuItemSpec],
    selected: Option<usize>,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let mon = unsafe { MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST) };
    let dpi = monitor_dpi(mon).max(96);
    let ts = text_scale_pct();
    let prev_dpi = DPI.swap(dpi, Ordering::Relaxed);
    let fonts = Fonts::new();
    let (rows, content_h, item_h) = popup_layout_rows(items, dpi, ts);
    let has_swatch = items.iter().any(|i| i.swatch.is_some());
    let mut ideal_w = min_w_dev;
    unsafe {
        let dc_hwnd = if owner.0.is_null() {
            HWND::default()
        } else {
            owner
        };
        let hdc = windows::Win32::Graphics::Gdi::GetDC(dc_hwnd);
        if !hdc.is_invalid() {
            let sw_extra = if has_swatch { px_at(20, dpi) } else { 0 };
            let note_gap = px_at(18, dpi);
            let check_w = if selected.is_some() { px_at(22, dpi) } else { 0 };
            for item in items {
                if let Some(hdr) = &item.group_header {
                    let hw = px_at(28, dpi) + measure_width(hdc, hdr, fonts.micro);
                    ideal_w = ideal_w.max(hw);
                }
                let lw = measure_width(hdc, &item.label, fonts.body_strong);
                let nw = if item.note.is_empty() {
                    0
                } else {
                    note_gap + measure_width(hdc, &item.note, fonts.small)
                };
                let right_extra = if item.note.is_empty() {
                    if selected.is_some() { check_w } else { 0 }
                } else {
                    nw
                };
                let rw = px_at(28, dpi) + sw_extra + lw + right_extra + px_at(8, dpi);
                ideal_w = ideal_w.max(rw);
            }
            windows::Win32::Graphics::Gdi::ReleaseDC(dc_hwnd, hdc);
        }
    }

    let pad_y = px_at(6, dpi);
    let metrics = PopupMetrics {
        item_h,
        pad_y,
        gap: px_at(2, dpi),
        wa_margin: px_at(8, dpi),
    };
    let wa = work_area(mon);
    let (pre_rect, _) = popup_place_rect(anchor, ideal_w, content_h, metrics, wa);
    let scroll_pad = if content_h > (pre_rect.bottom - pre_rect.top) - 2 * pad_y {
        px_at(8, dpi)
    } else {
        0
    };
    let (win_rc, max_scroll) =
        popup_place_rect(anchor, ideal_w + scroll_pad, content_h, metrics, wa);

    let animate = animations_on();
    let ex_flags = if animate {
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED
    } else {
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW
    };
    let class_name = ensure_popup_class();
    let hwnd = unsafe {
        CreateWindowExW(
            ex_flags,
            class_name,
            windows::core::w!(""),
            WS_POPUP | WINDOW_STYLE(WS_CLIPSIBLINGS),
            win_rc.left,
            win_rc.top,
            win_rc.right - win_rc.left,
            win_rc.bottom - win_rc.top,
            owner,
            None,
            GetModuleHandleW(None).unwrap_or_default(),
            None,
        )
    }
    .unwrap_or_default();
    if hwnd.0.is_null() {
        DPI.store(prev_dpi, Ordering::Relaxed);
        return None;
    }

    unsafe {
        let dark: i32 = is_dark() as i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as _,
            4,
        );
        let round: i32 = 2; // DWMWCP_ROUND
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const i32 as _,
            4,
        );
        let p = pal();
        let bcol = colorref(if is_high_contrast() {
            p.text
        } else if is_dark() {
            p.border
        } else {
            p.hairline
        });
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(34), // DWMWA_BORDER_COLOR
            &bcol as *const COLORREF as _,
            4,
        );
    }

    POPUP_STATE.with(|cell| {
        *cell.borrow_mut() = Some(PopupMenuState {
            hwnd,
            dpi,
            items: items.to_vec(),
            rows,
            selected,
            active: None,
            scroll: 0,
            max_scroll,
            pad_y,
            has_swatch,
            fonts,
            fade_start: animate.then(std::time::Instant::now),
            tracking_leave: false,
            result: None,
            done: false,
        });
    });

    unsafe {
        if animate {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                hwnd,
                None,
                None,
                windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                    | windows::Win32::Graphics::Gdi::RDW_UPDATENOW,
            );
            let _ = SetTimer(hwnd, POPUP_FADE_TIMER_ID, 16, None);
        } else {
            const DWMWA_CLOAK: i32 = 13;
            let on: i32 = 1;
            let cloaked = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(DWMWA_CLOAK),
                &on as *const i32 as _,
                4,
            )
            .is_ok();
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                hwnd,
                None,
                None,
                windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                    | windows::Win32::Graphics::Gdi::RDW_UPDATENOW,
            );
            if cloaked {
                let off: i32 = 0;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWINDOWATTRIBUTE(DWMWA_CLOAK),
                    &off as *const i32 as _,
                    4,
                );
            }
        }

        let mut msg = MSG::default();
        while POPUP_STATE.with(|cell| cell.borrow().as_ref().is_some_and(|st| !st.done)) {
            let ret = GetMessageW(&mut msg, None, 0, 0);
            if ret.0 <= 0 {
                if ret.0 == 0 {
                    PostQuitMessage(msg.wParam.0 as i32);
                }
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(hwnd, POPUP_FADE_TIMER_ID);
        let was_active = windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() == hwnd;
        if was_active && !owner.0.is_null() {
            let _ = SetActiveWindow(owner);
            let _ = SetFocus(owner);
        }
        let _ = DestroyWindow(hwnd);
    }

    let picked = POPUP_STATE.with(|cell| cell.borrow_mut().take().and_then(|st| st.result));
    DPI.store(prev_dpi, Ordering::Relaxed);
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gdi_face_of(font: HFONT) -> String {
        unsafe {
            let hdc = windows::Win32::Graphics::Gdi::GetDC(None);
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            let mut got = [0u16; 64];
            let n = windows::Win32::Graphics::Gdi::GetTextFaceW(hdc, Some(&mut got));
            SelectObject(hdc, old);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc);
            let n = (n.max(1) as usize - 1).min(got.len());
            String::from_utf16_lossy(&got[..n])
        }
    }

    #[test]
    fn embedded_looped_and_loopless_fonts_load_in_gdi() {
        load_fonts();
        assert!(FONTS_LOADED.load(Ordering::Relaxed), "AddFontMemResourceEx failed");

        for (size, weight, looped, expected) in [
            (type_scale::BODY, 400, true, FACE_LOOPED_REGULAR),
            (type_scale::BODY, 600, true, FACE_LOOPED_SEMIBOLD),
            (type_scale::TITLE, 600, false, FACE_SEMIBOLD),
        ] {
            let font = make_font_styled(size, weight, looped, 96, 100);
            let face = gdi_face_of(font);
            unsafe {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
            assert_eq!(face, expected, "GDI resolved {face:?} instead of {expected:?}");
        }
    }

    #[test]
    fn draw_text_wordbreak_wraps_thai_with_stacked_marks() {
        load_fonts();
        let font = make_font_styled(type_scale::CAPTION, 400, true, 96, 100);
        let sample = "ผู้ใหญ่ ญี่ปุ่น ฐิติ ฏู ปิ่น น้ำ กู้";
        unsafe {
            let hdc = windows::Win32::Graphics::Gdi::GetDC(None);
            let single = measure(hdc, sample, 600, font);
            let wrapped = measure(hdc, sample, 100, font);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc);
            let _ = DeleteObject(HGDIOBJ(font.0));
            assert!(
                single >= 20,
                "expected natural ~1.65em line height >= 20 px at 13 px, got {single}"
            );
            assert!(
                wrapped > single,
                "expected DT_WORDBREAK to wrap Thai string at 100 px (single={single}, wrapped={wrapped})"
            );
        }
    }

    #[test]
    fn to96_and_menu_item_spec_preserve_metrics_and_fields() {
        assert_eq!(to96(0, 96), 0);
        assert_eq!(to96(144, 144), 96);
        assert_eq!(to96(10, 144), 7);
        let item = MenuItemSpec::new("Underline")
            .note("Default")
            .swatch(0x2F45B5)
            .group_header("Stable")
            .separator_before(true);
        assert_eq!(item.label, "Underline");
        assert_eq!(item.note, "Default");
        assert_eq!(item.swatch, Some(0x2F45B5));
        assert_eq!(item.group_header.as_deref(), Some("Stable"));
        assert!(item.separator_before);
    }

    #[test]
    fn paint_figure_and_layout_bands_render_safely_on_memory_dc() {
        load_fonts();
        let fonts = Fonts::new();
        let spec = FigureSpec {
            parts: vec![
                FigurePart::Cell(FigureCell {
                    label: "You typed".into(),
                    content: "l;ylfu".into(),
                    underline_content: false,
                    dim_content: true,
                    note: None,
                }),
                FigurePart::Arrow {
                    via_key: Some("Tab".into()),
                },
                FigurePart::Cell(FigureCell {
                    label: "Fixed".into(),
                    content: "สวัสดี".into(),
                    underline_content: true,
                    dim_content: false,
                    note: Some("Thai".into()),
                }),
                FigurePart::States(vec![
                    FigureState {
                        label: "Off".into(),
                        content: "abcd".into(),
                        note: None,
                        chosen: false,
                    },
                    FigureState {
                        label: "On (chosen)".into(),
                        content: "ฟหกด".into(),
                        note: Some("Active".into()),
                        chosen: true,
                    },
                ]),
            ],
        };
        let bands = vec![
            Band {
                kind: BandKind::SegmentTrack,
                rc: (10, 10, 200, 32),
                tag: 1,
            },
            Band {
                kind: BandKind::Figure,
                rc: (10, 50, 520, 84),
                tag: 2,
            },
            Band {
                kind: BandKind::Warning,
                rc: (10, 140, 520, 60),
                tag: 3,
            },
            Band {
                kind: BandKind::MoreBar,
                rc: (10, 210, 2, 36),
                tag: 4,
            },
        ];
        let rules = vec![RuleLine { x: 10, y: 46, w: 520 }];
        unsafe {
            let screen = windows::Win32::Graphics::Gdi::GetDC(None);
            let mem = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, 600, 260);
            let old = SelectObject(mem, HGDIOBJ(bmp.0));
            if let Some(g) = Gfx::new(mem) {
                paint_layout_bands(&g, mem, &bands, &rules, 0);
                paint_figure(
                    &g,
                    mem,
                    RECT {
                        left: 10,
                        top: 50,
                        right: 530,
                        bottom: 134,
                    },
                    &spec,
                    &fonts,
                );
            }
            SelectObject(mem, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(mem);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, screen);
        }
    }

    #[test]
    fn empty_string_text_measurement_does_not_crash() {
        load_fonts();
        assert_eq!(text_width_at("", type_scale::BODY, 400, 96), 0);
        let font = make_font_styled(type_scale::BODY, 400, true, 96, 100);
        unsafe {
            let hdc = windows::Win32::Graphics::Gdi::GetDC(None);
            assert_eq!(measure_width(hdc, "", font), 0);
            assert_eq!(measure(hdc, "", 200, font), 0);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc);
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
    }

    #[test]
    fn popup_placement_flips_above_and_clamps_to_work_area() {
        let wa = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        let items = vec![
            MenuItemSpec::new("Alpha"),
            MenuItemSpec::new("Beta").group_header("Group").separator_before(true),
            MenuItemSpec::new("Gamma"),
        ];
        let (rows, content_h, item_h) = popup_layout_rows(&items, 96, 100);
        assert_eq!(rows.len(), 5);
        assert!(content_h > item_h * 3);

        let metrics = PopupMetrics {
            item_h,
            pad_y: 6,
            gap: 2,
            wa_margin: 8,
        };

        // Plenty of space below anchor -> opens below.
        let (rc_below, max_s1) = popup_place_rect(
            RECT {
                left: 100,
                top: 100,
                right: 260,
                bottom: 130,
            },
            200,
            content_h,
            metrics,
            wa,
        );
        assert_eq!(rc_below.top, 132);
        assert_eq!(max_s1, 0);

        // Anchor near bottom-right corner -> flips above anchor.top and clamps X inside work area.
        let (rc_above, max_s2) = popup_place_rect(
            RECT {
                left: 720,
                top: 540,
                right: 790,
                bottom: 570,
            },
            200,
            content_h,
            metrics,
            wa,
        );
        assert!(rc_above.bottom <= 540);
        assert!(rc_above.right <= 800 - 8);
        assert!(rc_above.top >= 8);
        assert_eq!(max_s2, 0);
    }
}
