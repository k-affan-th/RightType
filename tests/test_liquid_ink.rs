use righttype::liquid_ink::{
    compute_text_layout_bounds, cubic_bezier_ease_out, get_virtual_screen_bounds,
    morph_animation_frame, render_morph_frame, LiquidInkController, MorphFrameValues,
    MorphMetrics, MorphStatus, ScreenRect, TextLayoutBounds, CARET_JUMP_THRESHOLD_PX,
    LIQUID_INK_WINDOW_EX_FLAGS, MORPH_DURATION_MS,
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

#[test]
fn test_cubic_bezier_ease_out_curve() {
    // Clamping limits
    assert_eq!(cubic_bezier_ease_out(-1.0), 0.0);
    assert_eq!(cubic_bezier_ease_out(0.0), 0.0);
    assert_eq!(cubic_bezier_ease_out(1.0), 1.0);
    assert_eq!(cubic_bezier_ease_out(2.0), 1.0);

    // Midpoint ease-out curve verification:
    // With cubic ease-out, progress=0.5 yields ~0.875 (fast acceleration out of gate)
    let mid = cubic_bezier_ease_out(0.5);
    assert!(
        (0.8..=0.9).contains(&mid),
        "Ease-out at t=0.5 must be between 0.8 and 0.9 (got {mid})"
    );

    // Monotonic increase invariant
    let mut prev = 0.0;
    for i in 1..=100 {
        let t = i as f32 / 100.0;
        let cur = cubic_bezier_ease_out(t);
        assert!(
            cur > prev,
            "Cubic bezier must be strictly monotonically increasing: t={t}, cur={cur}, prev={prev}"
        );
        assert!(
            (0.0..=1.0).contains(&cur),
            "Values must stay within [0.0, 1.0]: got {cur}"
        );
        prev = cur;
    }
}

#[test]
fn test_morph_animation_frame_values() {
    // MorphFrameValues derives Clone, Copy, Debug, PartialEq
    let sample = MorphFrameValues {
        old_alpha: 0.5,
        new_alpha: 0.5,
        old_y_offset: -1.0,
        new_y_offset: 1.0,
        is_complete: false,
    };
    let sample_copy = sample;
    assert_eq!(sample, sample_copy);
    let sample_debug = format!("{sample:?}");
    assert!(sample_debug.contains("old_alpha"));

    // At start: t = 0.0
    let f_start = morph_animation_frame(0.0);
    assert_eq!(f_start.old_alpha, 1.0);
    assert_eq!(f_start.new_alpha, 0.0);
    assert_eq!(f_start.old_y_offset, 0.0);
    assert_eq!(f_start.new_y_offset, 2.0);
    assert!(!f_start.is_complete);

    // At midpoint: t = 0.5
    let f_mid = morph_animation_frame(0.5);
    assert!(
        f_mid.old_alpha < 0.2,
        "Old alpha should be nearly faded at t=0.5: got {}",
        f_mid.old_alpha
    );
    assert!(
        f_mid.new_alpha > 0.8,
        "New alpha should be mostly visible at t=0.5: got {}",
        f_mid.new_alpha
    );
    assert!(
        f_mid.old_y_offset < -1.5,
        "Old y_offset should drift upwards: got {}",
        f_mid.old_y_offset
    );
    assert!(
        f_mid.new_y_offset < 0.5,
        "New y_offset should settle close to 0: got {}",
        f_mid.new_y_offset
    );
    assert!(!f_mid.is_complete);

    // At completion: t = 1.0
    let f_end = morph_animation_frame(1.0);
    assert_eq!(f_end.old_alpha, 0.0);
    assert_eq!(f_end.new_alpha, 1.0);
    assert_eq!(f_end.old_y_offset, -2.0);
    assert_eq!(f_end.new_y_offset, 0.0);
    assert!(f_end.is_complete);

    // Past completion: t = 1.5
    let f_past = morph_animation_frame(1.5);
    assert_eq!(f_past.old_alpha, 0.0);
    assert_eq!(f_past.new_alpha, 1.0);
    assert_eq!(f_past.old_y_offset, -2.0);
    assert_eq!(f_past.new_y_offset, 0.0);
    assert!(f_past.is_complete);
}

#[test]
fn test_deterministic_tick_frame_at_progression() {
    assert_eq!(MORPH_DURATION_MS, 65);

    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    let metrics = MorphMetrics::new(200, 300, 24.0);

    // Initially idle
    assert_eq!(controller.status(), MorphStatus::Idle);
    let idle_frame = controller.tick_frame_at(0);
    assert!(idle_frame.is_complete);

    // Trigger morph
    controller.trigger_morph("test", "ทดสอบ", metrics);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Frame at 0ms: starts morph
    let f0 = controller.tick_frame_at(0);
    assert_eq!(f0.old_alpha, 1.0);
    assert_eq!(f0.new_alpha, 0.0);
    assert!(!f0.is_complete);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Frame at 32ms (~halfway through 65ms)
    let f32 = controller.tick_frame_at(32);
    assert!(!f32.is_complete);
    assert!(f32.new_alpha > 0.7);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Frame at 64ms (just before completion)
    let f64 = controller.tick_frame_at(64);
    assert!(!f64.is_complete);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Frame at 65ms: completes!
    let f65 = controller.tick_frame_at(65);
    assert!(f65.is_complete);
    assert_eq!(f65.old_alpha, 0.0);
    assert_eq!(f65.new_alpha, 1.0);
    assert_eq!(
        controller.status(),
        MorphStatus::Idle,
        "Animation must auto-transition to Idle on 65ms completion"
    );

    // Further ticks stay Idle
    let f100 = controller.tick_frame_at(100);
    assert!(f100.is_complete);
    assert_eq!(controller.status(), MorphStatus::Idle);
}

#[test]
fn test_wall_clock_tick_frame_auto_completion() {
    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    let metrics = MorphMetrics::new(150, 250, 20.0);

    controller.trigger_morph("abc", "กขค", metrics);
    assert_eq!(controller.status(), MorphStatus::Active);

    // Immediate tick within 65ms window
    let f_initial = controller.tick_frame();
    // In rare cases on ultra-slow VM it might exceed 65ms, but normally elapsed is <5ms
    if !f_initial.is_complete {
        assert_eq!(controller.status(), MorphStatus::Active);
    }

    // Sleep past the 65ms animation duration
    std::thread::sleep(std::time::Duration::from_millis(70));

    let f_done = controller.tick_frame();
    assert!(f_done.is_complete);
    assert_eq!(
        controller.status(),
        MorphStatus::Idle,
        "Tick after duration must transition status to Idle"
    );
}

#[test]
fn test_directwrite_text_layout_bounds() {
    // Empty text has zero bounds
    let empty_bounds = compute_text_layout_bounds("", 18.0);
    assert_eq!(empty_bounds, TextLayoutBounds::new(0.0, 0.0));

    // Latin text bounds
    let latin_bounds = compute_text_layout_bounds("hello", 16.0);
    assert!(latin_bounds.width > 0.0);
    assert!(latin_bounds.height > 0.0);

    // Font size scaling: doubling font size roughly doubles dimensions
    let latin_bounds_large = compute_text_layout_bounds("hello", 32.0);
    assert!(latin_bounds_large.width > latin_bounds.width * 1.8);
    assert!(latin_bounds_large.height > latin_bounds.height * 1.8);

    // Thai text with base consonants and combining tone marks
    let thai_base = compute_text_layout_bounds("ท", 20.0);
    let thai_combining = compute_text_layout_bounds("ที่", 20.0);
    assert!(thai_base.width > 0.0);
    assert!(thai_combining.width >= thai_base.width);
    assert!(thai_combining.height > 0.0);

    // Layout computation through controller
    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    assert!(controller.compute_layout().is_none());

    controller.trigger_morph("cat", "แมว", MorphMetrics::new(100, 100, 24.0));
    let layout = controller.compute_layout();
    assert!(layout.is_some());
    let (old_b, new_b) = layout.unwrap();
    assert!(old_b.width > 0.0);
    assert!(new_b.width > 0.0);
}

#[test]
fn test_render_morph_frame_hook() {
    let metrics = MorphMetrics::new(100, 200, 20.0);

    // Render hook at t=0.5
    let frame_mid = render_morph_frame(0.5, "mistake", "คำถูก", metrics);
    assert!(!frame_mid.is_complete);
    assert!(frame_mid.new_alpha > 0.7);

    // Render hook at completion t=1.0
    let frame_end = render_morph_frame(1.0, "mistake", "คำถูก", metrics);
    assert!(frame_end.is_complete);
    assert_eq!(frame_end.new_alpha, 1.0);
    assert_eq!(frame_end.old_alpha, 0.0);
}

#[test]
fn test_morph_cancelled_tick_frame() {
    let controller = LiquidInkController::new().expect("LiquidInkController failed to instantiate");
    let metrics = MorphMetrics::new(100, 200, 20.0);

    controller.trigger_morph("a", "b", metrics);
    controller.cancel();
    assert_eq!(controller.status(), MorphStatus::Cancelled);

    // Ticking while cancelled does not re-activate
    let f = controller.tick_frame_at(20);
    assert!(f.is_complete);
    assert_eq!(controller.status(), MorphStatus::Cancelled);
}
