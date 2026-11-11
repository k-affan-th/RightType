//! Fluid Liquid-Ink Glyph Morphing Scaffold.
//!
//! Provides a hardware-accelerated, transparent, click-through overlay window
//! anchored to the system Caret to eliminate visual backspace flicker.
//!
//! # Architecture
//! - Uses a top-level layered window with extended Win32 flags:
//!   `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`.
//! - Scaffolds DirectComposition device initialization with graceful fallback
//!   if DirectComposition is unavailable (remote desktop RDP, VM, headless CI).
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
        let clamped_lh = if metrics.line_height < 1.0 {
            1.0
        } else if metrics.line_height > 1024.0 {
            1024.0
        } else {
            metrics.line_height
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
}

/// Internal controller representation.
struct ControllerInner {
    state: Mutex<MorphState>,
    dcomp_supported: bool,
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
        #[cfg(windows)]
        let hwnd = platform::create_overlay_window();

        let inner = ControllerInner {
            state: Mutex::new(MorphState {
                status: MorphStatus::Idle,
                old_text: String::with_capacity(64),
                new_text: String::with_capacity(64),
                metrics: None,
            }),
            dcomp_supported,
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

    pub fn create_overlay_window() -> isize {
        0
    }

    pub fn destroy_overlay_window(_hwnd: isize) {}

    pub fn hide_window(_hwnd: isize) {}

    pub fn show_window(_hwnd: isize) {}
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
}
