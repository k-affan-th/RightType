//! How the overlay pill and controls move: Windows motion durations and cubic
//! Bezier curves (no spring or overshoot).
//!
//! Every frame is computed from the time since the phase started, not by
//! stepping a counter, so a late timer tick (Windows timers run at ~15.6 ms
//! and can slip) only skips a frame instead of slowing the whole animation.

/// Opacity-only micro-interactions: hover, text cross-fade in a capsule, quick dismiss.
pub const DUR_INSTANT_MS: u32 = 83;
/// Quick transitions: capsule entrance/exit.
pub const DUR_QUICK_MS: u32 = 120;
/// Standard control motion: switch knob, segment thumb, nav bar, capsule resize.
pub const DUR_BASE_MS: u32 = 167;
/// Transient surface entrance: corner messages, popovers, dialogs.
pub const DUR_GENTLE_MS: u32 = 250;
/// Upper limit for user-caused motion: onboarding step transitions.
pub const DUR_SLOW_MS: u32 = 333;

/// How long the pill takes to appear.
pub const ENTER_MS: u32 = crate::offer_pill::FADE_MS;
/// How long it takes to fade away.
pub const EXIT_MS: u32 = crate::offer_pill::FADE_MS;
/// How far below its place it starts (96-DPI pixels).
pub const RISE_PX: f32 = crate::offer_pill::RISE_PX as f32;
/// How far to the right of its place a corner pill starts (96-DPI pixels):
/// at most 2, nothing slides in (spec rule 4); the fade stays.
pub const SLIDE_PX: f32 = 2.0;
/// How long a fade takes for someone who turned animation off in Windows
/// (`dock` fades quickly without moving).
pub const CALM_MS: u32 = 90;

/// Evaluate a CSS-style 1D cubic Bezier curve `cubic-bezier(x1, y1, x2, y2)` at
/// normalized time `t` using 16-step bisection on curve parameter `u`.
pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let sample = |p1: f32, p2: f32, u: f32| -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
    };
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        if sample(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sample(y1, y2, 0.5 * (lo + hi)).clamp(0.0, 1.0)
}

/// Windows fast-in decelerate curve: `cubic-bezier(0, 0, 0, 1)`.
#[inline]
pub fn ease_enter(t: f32) -> f32 {
    bezier(0.0, 0.0, 0.0, 1.0, t)
}

/// Windows soft-out accelerate curve: `cubic-bezier(1, 0, 1, 1)`.
#[inline]
pub fn ease_exit(t: f32) -> f32 {
    bezier(1.0, 0.0, 1.0, 1.0, t)
}

/// Windows point-to-point move curve: `cubic-bezier(0.55, 0.55, 0, 1)`.
#[inline]
pub fn ease_move(t: f32) -> f32 {
    bezier(0.55, 0.55, 0.0, 1.0, t)
}

/// Where in its life the pill is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Enter,
    Hold,
    Exit,
}

/// One frame: opacity (0–255), how far below its resting place the pill is
/// drawn and how far to the right of it (96-DPI pixels), `elapsed_ms` into
/// `phase`. `done` is true when the phase is over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub alpha: u8,
    pub drop_px: f32,
    pub slide_px: f32,
    pub done: bool,
}

pub fn frame(phase: Phase, elapsed_ms: u32) -> Frame {
    frame_for(phase, elapsed_ms, false)
}

/// [`frame`], or with `calm` the version for reduced motion: instant show/hide
/// with zero travel.
pub fn frame_for(phase: Phase, elapsed_ms: u32, calm: bool) -> Frame {
    frame_with_durations(phase, elapsed_ms, ENTER_MS, EXIT_MS, calm)
}

/// [`frame_for`] with explicit enter and exit durations (e.g. `250 ms` toast
/// entrance, `83 ms` quick exit after Tab or cursor approach).
pub fn frame_with_durations(
    phase: Phase,
    elapsed_ms: u32,
    enter_ms: u32,
    exit_ms: u32,
    calm: bool,
) -> Frame {
    if calm {
        return match phase {
            Phase::Enter => Frame {
                alpha: 255,
                drop_px: 0.0,
                slide_px: 0.0,
                done: true,
            },
            Phase::Hold => Frame {
                alpha: 255,
                drop_px: 0.0,
                slide_px: 0.0,
                done: false,
            },
            Phase::Exit => Frame {
                alpha: 0,
                drop_px: 0.0,
                slide_px: 0.0,
                done: true,
            },
        };
    }
    match phase {
        Phase::Enter => {
            let t = progress(elapsed_ms, enter_ms.max(1));
            let e = ease_enter(t);
            Frame {
                alpha: (255.0 * e).round() as u8,
                drop_px: RISE_PX * (1.0 - e),
                slide_px: SLIDE_PX * (1.0 - e),
                done: t >= 1.0,
            }
        }
        Phase::Hold => Frame {
            alpha: 255,
            drop_px: 0.0,
            slide_px: 0.0,
            done: false,
        },
        Phase::Exit => {
            let t = progress(elapsed_ms, exit_ms.max(1));
            let e = ease_exit(t);
            Frame {
                alpha: (255.0 * (1.0 - e)).round() as u8,
                drop_px: 0.0,
                slide_px: 0.0,
                done: t >= 1.0,
            }
        }
    }
}

fn progress(elapsed_ms: u32, total_ms: u32) -> f32 {
    (elapsed_ms as f32 / total_ms as f32).clamp(0.0, 1.0)
}

/// The welcome window lifts a hair, then flies into the tray icon.
pub const DOCK_LIFT_MS: u32 = 110;
pub const DOCK_FLY_MS: u32 = 380;
pub const DOCK_MS: u32 = DOCK_LIFT_MS + DOCK_FLY_MS;
/// How much bigger the window gets while it gathers itself to leave.
const DOCK_LIFT_SCALE: f32 = 0.025;
/// How small it is when it arrives (a fraction of its size).
const DOCK_END_SCALE: f32 = 0.05;

/// One frame of the flight: how far along the way to the tray the window's
/// centre is, per axis (0 = where it was, 1 = at the tray), its size as a
/// fraction of the original, and its opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dock {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub alpha: u8,
    pub done: bool,
}

/// The flight, `elapsed_ms` after it began. The sideways and the downward
/// moves are eased differently, so the path curves like a thing being drawn
/// in rather than sliding along a ruler; it picks up speed as it goes (ease-in)
/// and fades only over the last part. With `calm` (animation turned off in
/// Windows) it does not move at all: it just fades, quickly.
pub fn dock(elapsed_ms: u32, calm: bool) -> Dock {
    if calm {
        let t = progress(elapsed_ms, CALM_MS);
        return Dock {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            alpha: (255.0 * (1.0 - ease_in_quad(t))).round() as u8,
            done: t >= 1.0,
        };
    }
    if elapsed_ms < DOCK_LIFT_MS {
        let e = ease_out_cubic(progress(elapsed_ms, DOCK_LIFT_MS));
        return Dock {
            x: 0.0,
            y: 0.0,
            scale: 1.0 + DOCK_LIFT_SCALE * e,
            alpha: 255,
            done: false,
        };
    }
    let t = progress(elapsed_ms - DOCK_LIFT_MS, DOCK_FLY_MS);
    let fade = ((t - 0.6) / 0.4).clamp(0.0, 1.0);
    Dock {
        x: ease_in_out_quad(t),
        y: ease_in_cubic(t),
        scale: (1.0 + DOCK_LIFT_SCALE)
            + ((DOCK_END_SCALE - (1.0 + DOCK_LIFT_SCALE)) * ease_in_quad(t)),
        alpha: (255.0 * (1.0 - ease_in_quad(fade))).round() as u8,
        done: t >= 1.0,
    }
}

fn ease_in_cubic(t: f32) -> f32 {
    t * t * t
}

fn ease_in_out_quad(t: f32) -> f32 {
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}

/// How long a selection, knob, or thumb takes to move to its new place.
pub const SLIDE_MS: u32 = DUR_BASE_MS;

/// How far (0 to 1) a slide that started `elapsed_ms` ago has gone,
/// using `ease_move`.
pub fn slide(elapsed_ms: u32) -> f32 {
    ease_move(progress(elapsed_ms, SLIDE_MS))
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_in_quad(t: f32) -> f32 {
    t * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_curves_match_spec_endpoints_and_shapes() {
        for f in [ease_enter, ease_exit, ease_move] {
            assert_eq!(f(-0.2), 0.0);
            assert_eq!(f(0.0), 0.0);
            assert_eq!(f(1.0), 1.0);
            assert_eq!(f(1.5), 1.0);
            let mut prev = -0.1;
            for i in 0..=50 {
                let v = f(i as f32 / 50.0);
                assert!(v >= prev, "monotonic decrease at {i}: {v} < {prev}");
                prev = v;
            }
        }
        assert!(ease_enter(0.5) > 0.8, "fast-in: {}", ease_enter(0.5));
        assert!(ease_exit(0.5) < 0.15, "soft-out: {}", ease_exit(0.5));
        assert!(
            ease_move(0.5) > 0.5,
            "point-to-point leads past midpoint: {}",
            ease_move(0.5)
        );
    }

    #[test]
    fn it_rises_into_place_and_fades_out() {
        let start = frame(Phase::Enter, 0);
        assert_eq!(
            (start.alpha, start.drop_px, start.done),
            (0, RISE_PX, false)
        );
        // Ease-enter: most of the way there early on.
        assert!(frame(Phase::Enter, ENTER_MS / 2).alpha > 200);
        let end = frame(Phase::Enter, ENTER_MS);
        assert_eq!((end.alpha, end.drop_px, end.done), (255, 0.0, true));

        // Ease-exit: barely fading at first, then drops sharply near the end.
        assert!(frame(Phase::Exit, EXIT_MS / 4).alpha > 235);
        assert!(frame(Phase::Exit, EXIT_MS * 9 / 10).alpha < 130);
        let gone = frame(Phase::Exit, EXIT_MS + 50);
        assert_eq!((gone.alpha, gone.done), (0, true));
    }

    #[test]
    fn a_corner_pill_slides_in_from_the_right_and_settles() {
        let start = frame(Phase::Enter, 0);
        assert_eq!(start.slide_px, SLIDE_PX);
        let mut last = SLIDE_PX;
        for ms in 0..=ENTER_MS {
            let s = frame(Phase::Enter, ms).slide_px;
            assert!(s <= last, "never moves back out");
            last = s;
        }
        assert_eq!(last, 0.0);
        assert_eq!(frame(Phase::Hold, 0).slide_px, 0.0);
    }

    #[test]
    fn reduced_motion_only_fades_and_is_quick() {
        let start = frame_for(Phase::Enter, 0, true);
        assert_eq!(
            (start.alpha, start.drop_px, start.slide_px, start.done),
            (255, 0.0, 0.0, true)
        );
        let exit = frame_for(Phase::Exit, 0, true);
        assert_eq!(
            (exit.alpha, exit.drop_px, exit.slide_px, exit.done),
            (0, 0.0, 0.0, true)
        );
        const _: () = assert!(CALM_MS < ENTER_MS && CALM_MS < EXIT_MS);
    }

    #[test]
    fn a_slide_settles() {
        assert_eq!(slide(0), 0.0);
        assert!(slide(SLIDE_MS / 2) > 0.5);
        assert_eq!(slide(SLIDE_MS), 1.0);
        assert_eq!(slide(SLIDE_MS * 4), 1.0);
    }

    #[test]
    fn opacity_never_goes_backwards() {
        let mut last = 0;
        for ms in 0..=ENTER_MS {
            let a = frame(Phase::Enter, ms).alpha;
            assert!(a >= last);
            last = a;
        }
        for ms in 0..=EXIT_MS {
            let a = frame(Phase::Exit, ms).alpha;
            assert!(a <= last);
            last = a;
        }
    }

    #[test]
    fn the_window_gathers_itself_then_flies_in_and_vanishes() {
        // It starts where it was, a hair larger once lifted.
        let first = dock(0, false);
        assert_eq!(
            (first.x, first.y, first.alpha, first.done),
            (0.0, 0.0, 255, false)
        );
        let lifted = dock(DOCK_LIFT_MS, false);
        assert!(lifted.scale > 1.0 && lifted.alpha == 255);
        // Then it arrives, tiny and gone.
        let end = dock(DOCK_MS, false);
        assert_eq!((end.x, end.y, end.alpha, end.done), (1.0, 1.0, 0, true));
        assert!(end.scale < 0.1);
        // It never turns back and only ever gets smaller on the way.
        let (mut px, mut py, mut ps) = (0.0f32, 0.0f32, f32::MAX);
        for ms in DOCK_LIFT_MS..=DOCK_MS {
            let f = dock(ms, false);
            assert!(f.x >= px && f.y >= py, "keeps heading for the tray");
            assert!(f.scale <= ps, "keeps shrinking");
            (px, py, ps) = (f.x, f.y, f.scale);
        }
        // The sideways and downward moves differ: the path curves.
        let mid = dock(DOCK_LIFT_MS + DOCK_FLY_MS / 2, false);
        assert!((mid.x - mid.y).abs() > 0.2);
        // It is still fully visible well into the flight.
        assert_eq!(dock(DOCK_LIFT_MS + DOCK_FLY_MS / 2, false).alpha, 255);
    }

    #[test]
    fn with_animation_off_the_flight_is_only_a_quick_fade() {
        for ms in 0..=CALM_MS + 10 {
            let f = dock(ms, true);
            assert_eq!((f.x, f.y, f.scale), (0.0, 0.0, 1.0));
        }
        assert_eq!(dock(0, true).alpha, 255);
        let gone = dock(CALM_MS, true);
        assert_eq!((gone.alpha, gone.done), (0, true));
    }
}
