use righttype::liquid_ink::{
    get_virtual_screen_bounds, LiquidInkController, MorphMetrics, MorphStatus, ScreenRect,
    CARET_JUMP_THRESHOLD_PX, LIQUID_INK_WINDOW_EX_FLAGS,
};

#[test]
fn test_morph_metrics_properties() {
    let m1 = MorphMetrics {
        caret_x: 100,
        caret_y: 200,
        line_height: 24.0,
    };
    let m2 = MorphMetrics::new(100, 200, 24.0);

    assert_eq!(m1, m2);
    assert_eq!(m1.caret_x, 100);
    assert_eq!(m1.caret_y, 200);
    assert_eq!(m1.line_height, 24.0);

    // Test clone and copy
    let copied = m1;
    assert_eq!(copied, m1);

    // Test debug formatting
    let debug_str = format!("{:?}", m1);
    assert!(debug_str.contains("caret_x: 100"));
    assert!(debug_str.contains("caret_y: 200"));

    // Distance calculation
    let m3 = MorphMetrics::new(130, 240, 24.0);
    // dx = 30, dy = 40 => dist = 50.0
    let dist = m1.distance_to(&m3);
    assert!((dist - 50.0).abs() < 1e-4);
}

#[test]
fn test_morph_status_enum_transitions() {
    let s_idle = MorphStatus::Idle;
    let s_active = MorphStatus::Active;
    let s_cancelled = MorphStatus::Cancelled;

    assert_eq!(s_idle, MorphStatus::Idle);
    assert_ne!(s_idle, s_active);
    assert_ne!(s_active, s_cancelled);

    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");

    // Starts in Idle status
    assert_eq!(controller.status(), MorphStatus::Idle);

    let metrics = MorphMetrics::new(300, 400, 22.0);

    // Trigger morph transitions Idle -> Active
    controller.trigger_morph("g", "เ", metrics);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Cancel transitions Active -> Cancelled
    controller.cancel();
    assert_eq!(controller.status(), MorphStatus::Cancelled);

    // Triggering again transitions Cancelled -> Active
    controller.trigger_morph("d", "ก", metrics);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Multiple cancels are idempotent and safe
    controller.cancel();
    assert_eq!(controller.status(), MorphStatus::Cancelled);
    controller.cancel();
    assert_eq!(controller.status(), MorphStatus::Cancelled);
}

#[test]
fn test_window_scaffold_extended_flags() {
    const WS_EX_TRANSPARENT: u32 = 0x00000020;
    const WS_EX_TOOLWINDOW: u32 = 0x00000080;
    const WS_EX_LAYERED: u32 = 0x00080000;
    const WS_EX_NOREDIRECTIONBITMAP: u32 = 0x00200000;
    const WS_EX_NOACTIVATE: u32 = 0x08000000;

    let flags = LIQUID_INK_WINDOW_EX_FLAGS;

    // Verify all 5 required flags are present
    assert_ne!(
        flags & WS_EX_NOREDIRECTIONBITMAP,
        0,
        "Must have WS_EX_NOREDIRECTIONBITMAP (0x00200000)"
    );
    assert_ne!(
        flags & WS_EX_LAYERED,
        0,
        "Must have WS_EX_LAYERED (0x00080000)"
    );
    assert_ne!(
        flags & WS_EX_TRANSPARENT,
        0,
        "Must have WS_EX_TRANSPARENT (0x00000020)"
    );
    assert_ne!(
        flags & WS_EX_TOOLWINDOW,
        0,
        "Must have WS_EX_TOOLWINDOW (0x00000080)"
    );
    assert_ne!(
        flags & WS_EX_NOACTIVATE,
        0,
        "Must have WS_EX_NOACTIVATE (0x08000000)"
    );

    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    let controller_flags = controller.window_ex_flags();
    assert_eq!(controller_flags, flags);
}

#[test]
fn test_screen_bounds_geometry_and_clamping() {
    let screen = ScreenRect::new(0, 0, 1920, 1080);

    // Within bounds: coordinates remain identical
    let normal = MorphMetrics::new(500, 300, 20.0);
    assert_eq!(screen.clamp_metrics(normal), normal);

    // Outside negative bounds: clamped to screen origin
    let out_negative = MorphMetrics::new(-200, -50, 20.0);
    let clamped_neg = screen.clamp_metrics(out_negative);
    assert_eq!(clamped_neg.caret_x, 0);
    assert_eq!(clamped_neg.caret_y, 0);

    // Outside positive bounds: clamped to screen dimensions
    let out_positive = MorphMetrics::new(2500, 1400, 20.0);
    let clamped_pos = screen.clamp_metrics(out_positive);
    assert_eq!(clamped_pos.caret_x, 1920);
    assert_eq!(clamped_pos.caret_y, 1080);

    // Zero or degenerate line height clamped safely
    let zero_lh = MorphMetrics::new(500, 300, -5.0);
    let clamped_lh = screen.clamp_metrics(zero_lh);
    assert!(clamped_lh.line_height >= 1.0);

    // Virtual screen bounds query returns valid rect
    let bounds = get_virtual_screen_bounds();
    assert!(bounds.width > 0);
    assert!(bounds.height > 0);

    // Controller clamp_metrics uses virtual screen bounds
    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    let controller_clamped = controller.clamp_metrics(MorphMetrics::new(-9999, -9999, 18.0));
    assert!(controller_clamped.caret_x >= bounds.x);
    assert!(controller_clamped.caret_y >= bounds.y);
}

#[test]
fn test_caret_jump_cancellation_threshold() {
    assert_eq!(
        CARET_JUMP_THRESHOLD_PX, 50.0,
        "Caret jump cancellation threshold must be 50.0 px"
    );

    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    let start_metrics = MorphMetrics::new(400, 400, 20.0);

    controller.trigger_morph("hello", "สวัสดี", start_metrics);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Small caret jitter (dx=15, dy=20 => dist=25px <= 50px)
    let small_move = MorphMetrics::new(415, 420, 20.0);
    let moved_ok = controller.update_caret(small_move);
    assert!(moved_ok, "Small caret shift <= 50px must not cancel morph");
    assert_eq!(controller.status(), MorphStatus::Active);

    // Sudden jump (dx=40, dy=40 => dist=56.57px > 50px)
    let jump = MorphMetrics::new(455, 460, 20.0);
    let jump_ok = controller.update_caret(jump);
    assert!(!jump_ok, "Caret jump > 50px must return false and cancel");
    assert_eq!(
        controller.status(),
        MorphStatus::Cancelled,
        "Caret jump > 50px must transition status to Cancelled"
    );
}

#[test]
fn test_active_window_blur_cancellation() {
    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    let metrics = MorphMetrics::new(250, 350, 18.0);

    controller.trigger_morph("test", "ทดสอบ", metrics);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Window blur event arrives
    controller.on_active_window_blur();
    assert_eq!(
        controller.status(),
        MorphStatus::Cancelled,
        "Active window blur must immediately cancel in-flight morph"
    );
}

#[test]
fn test_rapid_consecutive_burst_updates() {
    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");

    // Rapid consecutive morph triggers should collapse state safely
    for i in 0..50 {
        let metrics = MorphMetrics::new(100 + i, 200, 20.0);
        controller.trigger_morph("old", "new", metrics);
        assert_eq!(controller.status(), MorphStatus::Active);
    }

    controller.cancel();
    assert_eq!(controller.status(), MorphStatus::Cancelled);
}

#[test]
fn test_direct_composition_scaffold_probe() {
    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");

    // Must be able to query whether DirectComposition is supported without panicking
    let _dcomp_ok = controller.is_direct_composition_supported();

    // Query window handle safely
    let _hwnd = controller.window_handle();
}
