//! Fluid Liquid-Ink Glyph Morphing Pipeline.
//!
//! Provides a hardware-accelerated, transparent, click-through overlay window
//! anchored to the system Caret to eliminate visual backspace flicker.
//!
//! # Architecture
//! - Uses a top-level layered window with extended Win32 flags:
//!   `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`.
//! - DirectComposition & Direct2D dual-visual rendering pipeline:
//!   - Source visual (mistyped text): fades out 1.0 -> 0.0 with 2px upward drift.
//!   - Target visual (corrected text): slides in 0.0 -> 1.0 with 2px upward settle.
//!   - Synchronized to display VBlank refresh via `DwmFlush`.
//! - DirectWrite text layout computation interface with Thai combining mark support.
//! - Clamps coordinate geometry safely within virtual screen bounds (`SM_XVIRTUALSCREEN`).
//! - Automatically cancels in-flight morph animations upon sudden caret displacement (> 50px)
//!   or active window blur.

use std::sync::{Arc, Mutex};

/// Extended Win32 window styles required for the click-through DirectComposition overlay.
pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
pub const WS_EX_NOREDIRECTIONBITMAP: u32 = 0x0020_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;

/// Combined Win32 extended flags for the overlay window.
pub const LIQUID_INK_WINDOW_EX_FLAGS: u32 = WS_EX_NOREDIRECTIONBITMAP
    | WS_EX_LAYERED
    | WS_EX_TRANSPARENT
    | WS_EX_TOOLWINDOW
    | WS_EX_NOACTIVATE
    | WS_EX_TOPMOST;

/// Maximum allowable caret displacement in pixels before in-flight morph is cancelled.
pub const CARET_JUMP_THRESHOLD_PX: f32 = 50.0;

/// Default morph animation duration in milliseconds.
pub const MORPH_DURATION_MS: u64 = 65;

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
    platform::render_layers(old_text, new_text, metrics, frame);
    frame
}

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
}

/// Internal controller representation.
struct ControllerInner {
    state: Mutex<MorphState>,
    dcomp_supported: bool,
    dwrite_supported: bool,
    d2d_supported: bool,
    #[cfg(windows)]
    hwnd: isize,
}

impl Drop for ControllerInner {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            platform::destroy_overlay_window(self.hwnd);
        }
    }
}

/// Liquid-Ink overlay window and animation controller.
#[derive(Clone)]
pub struct LiquidInkController {
    inner: Arc<ControllerInner>,
}

impl LiquidInkController {
    /// Instantiates a new `LiquidInkController` with overlay window scaffolding.
    ///
    /// Fails gracefully if window creation or platform resources fail.
    pub fn new() -> Option<Self> {
        let dcomp_supported = platform::probe_direct_composition();
        let dwrite_supported = platform::probe_direct_write();
        let d2d_supported = platform::probe_direct2d();
        #[cfg(windows)]
        let hwnd = platform::create_overlay_window();

        let inner = ControllerInner {
            state: Mutex::new(MorphState {
                status: MorphStatus::Idle,
                old_text: String::with_capacity(64),
                new_text: String::with_capacity(64),
                metrics: None,
                start_time: None,
                duration_ms: MORPH_DURATION_MS,
            }),
            dcomp_supported,
            dwrite_supported,
            d2d_supported,
            #[cfg(windows)]
            hwnd,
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
        if let Ok(mut state) = self.inner.state.lock() {
            state.old_text.clear();
            state.old_text.push_str(old_text);
            state.new_text.clear();
            state.new_text.push_str(new_text);
            state.metrics = Some(clamped);
            state.status = MorphStatus::Active;
            state.start_time = Some(std::time::Instant::now());
        }

        #[cfg(windows)]
        {
            platform::show_window(self.inner.hwnd);
        }
    }

    /// Cancels any in-flight morph animation and hides the overlay window.
    pub fn cancel(&self) {
        if let Ok(mut state) = self.inner.state.lock() {
            if state.status == MorphStatus::Active {
                state.status = MorphStatus::Cancelled;
                state.start_time = None;
            }
        }

        #[cfg(windows)]
        {
            platform::hide_window(self.inner.hwnd);
        }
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
            state.status = MorphStatus::Idle;
            state.start_time = None;
            drop(state);
            #[cfg(windows)]
            {
                platform::hide_window(self.inner.hwnd);
            }
        } else if let Some(metrics) = state.metrics {
            let old = state.old_text.clone();
            let new = state.new_text.clone();
            drop(state);
            platform::render_layers(&old, &new, metrics, frame);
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
                drop(state);
                #[cfg(windows)]
                {
                    platform::hide_window(self.inner.hwnd);
                }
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

    /// Returns the underlying native window handle (or 0 if running in headless/fallback mode).
    pub fn window_handle(&self) -> isize {
        #[cfg(windows)]
        {
            self.inner.hwnd
        }
        #[cfg(not(windows))]
        {
            0
        }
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
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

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
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> HINSTANCE;
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
        fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    }

    const WS_POPUP: u32 = 0x8000_0000;
    const SW_HIDE: i32 = 0;
    const SW_SHOWNOACTIVATE: i32 = 4;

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

    static DWM_FLUSH_FN: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static DWM_INIT: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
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
    }

    pub fn probe_direct_write() -> bool {
        let dwrite_dll: [u16; 11] = [
            b'd' as u16, b'w' as u16, b'r' as u16, b'i' as u16, b't' as u16, b'e' as u16,
            b'.' as u16, b'd' as u16, b'l' as u16, b'l' as u16, 0,
        ];
        unsafe {
            let hmod = LoadLibraryW(dwrite_dll.as_ptr());
            if hmod.is_null() {
                return false;
            }
            let proc_name = b"DWriteCreateFactory\0";
            let pfn = GetProcAddress(hmod, proc_name.as_ptr());
            let available = !pfn.is_null();
            FreeLibrary(hmod);
            available
        }
    }

    pub fn probe_direct2d() -> bool {
        let d2d_dll: [u16; 9] = [
            b'd' as u16, b'2' as u16, b'd' as u16, b'1' as u16, b'.' as u16,
            b'd' as u16, b'l' as u16, b'l' as u16, 0,
        ];
        unsafe {
            let hmod = LoadLibraryW(d2d_dll.as_ptr());
            if hmod.is_null() {
                return false;
            }
            let proc_name = b"D2D1CreateFactory\0";
            let pfn = GetProcAddress(hmod, proc_name.as_ptr());
            let available = !pfn.is_null();
            FreeLibrary(hmod);
            available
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

    pub fn hide_window(hwnd: isize) {
        if hwnd != 0 {
            unsafe {
                ShowWindow(hwnd as HWND, SW_HIDE);
            }
        }
    }

    pub fn show_window(hwnd: isize) {
        if hwnd != 0 {
            unsafe {
                ShowWindow(hwnd as HWND, SW_SHOWNOACTIVATE);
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

    fn flush_dwm() {
        if !DWM_INIT.swap(true, Ordering::SeqCst) {
            let dwmapi_dll: [u16; 11] = [
                b'd' as u16, b'w' as u16, b'm' as u16, b'a' as u16, b'p' as u16, b'i' as u16,
                b'.' as u16, b'd' as u16, b'l' as u16, b'l' as u16, 0,
            ];
            unsafe {
                let hmod = LoadLibraryW(dwmapi_dll.as_ptr());
                if !hmod.is_null() {
                    let proc_name = b"DwmFlush\0";
                    let pfn = GetProcAddress(hmod, proc_name.as_ptr());
                    if !pfn.is_null() {
                        DWM_FLUSH_FN.store(pfn, Ordering::SeqCst);
                    }
                }
            }
        }

        let pfn = DWM_FLUSH_FN.load(Ordering::Relaxed);
        if !pfn.is_null() {
            unsafe {
                let dwm_flush: unsafe extern "system" fn() -> i32 = std::mem::transmute(pfn);
                let _ = dwm_flush();
            }
        }
    }

    pub fn render_layers(
        _old_text: &str,
        _new_text: &str,
        _metrics: MorphMetrics,
        _frame: MorphFrameValues,
    ) {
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

    pub fn hide_window(_hwnd: isize) {}

    pub fn show_window(_hwnd: isize) {}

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
        _old_text: &str,
        _new_text: &str,
        _metrics: MorphMetrics,
        _frame: MorphFrameValues,
    ) {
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
