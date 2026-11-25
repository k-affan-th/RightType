//! Drawing a full keyboard ([`righttype::keyboard::KEYS`]) — Windows only.
//! Shared by cleaning, the key tester and typing practice: each says how
//! each key looks.

use righttype::d2d::{Align, FontFace, VAlign};
use righttype::keyboard::{self, KEYS};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::HDC;

use crate::ui::{self, pal, Gfx, Rgb};

/// How one key is drawn.
pub struct Look {
    pub fill: Rgb,
    pub ink: Rgb,
    /// The big label (`None`: the key's own, `Space` for the space bar).
    pub label: Option<String>,
    /// A small character in the bottom-right corner (what it types).
    pub corner: Option<String>,
}

impl Look {
    /// A plain key cap.
    pub fn plain() -> Look {
        Look {
            fill: pal().keycap,
            ink: pal().text,
            label: None,
            corner: None,
        }
    }

    pub fn lit(fill: Rgb) -> Look {
        Look {
            fill,
            ink: pal().on_accent,
            label: None,
            corner: None,
        }
    }
}

/// The drawing's size for a key `unit` (96-DPI units).
pub fn size(unit: i32) -> (i32, i32) {
    (
        (keyboard::WIDTH * unit as f32) as i32,
        (keyboard::HEIGHT * unit as f32) as i32,
    )
}

/// Draw the keyboard with its top-left at (`x0`, `y0`) (96-DPI units), each
/// key looking as `look` says.
pub fn draw(g: &Gfx, _hdc: HDC, x0: i32, y0: i32, unit: i32, look: impl Fn(usize) -> Look) {
    let p = pal();
    let cap_px = ui::text_px(12).max(1) as f32;
    let small_px = ui::text_px(10).max(1) as f32;
    let key_r = ui::pxf(5.0);
    let stroke_w = ui::pxf(1.0).max(1.0);
    for (i, k) in KEYS.iter().enumerate() {
        let r = ui::rect(
            x0 + (k.x * unit as f32) as i32 + 2,
            y0 + (k.y * unit as f32) as i32 + 2,
            (k.w * unit as f32) as i32 - 4,
            (k.h * unit as f32) as i32 - 4,
        );
        let l = look(i);
        let edge = if l.fill == p.keycap || l.fill == p.inset {
            p.keycap_border
        } else {
            l.fill
        };
        g.fill_and_stroke_round(r, key_r, l.fill, edge, stroke_w);
        let label = l
            .label
            .unwrap_or_else(|| if k.label.is_empty() { "Space" } else { k.label }.to_string());
        let (face, size_px) = if label.chars().count() > 3 {
            (FontFace::Body, small_px)
        } else {
            (FontFace::BodyBold, cap_px)
        };
        g.draw_text(
            &label,
            r,
            size_px,
            face,
            l.ink,
            Align::Center,
            VAlign::Center,
            false,
            true,
        );
        if let Some(corner) = l.corner {
            let rc = RECT {
                left: r.right - ui::px(16),
                top: r.bottom - ui::px(16),
                right: r.right - ui::px(2),
                bottom: r.bottom - ui::px(1),
            };
            let dim = if l.ink == p.text { p.text_dim } else { l.ink };
            g.draw_text(
                &corner,
                rc,
                small_px,
                FontFace::Body,
                dim,
                Align::Center,
                VAlign::Bottom,
                false,
                false,
            );
        }
    }
}

/// The Thai character a key types on the keyboard in use, as drawn in a
/// corner (`None` when it types its own character).
pub fn thai_corner(us: Option<char>) -> Option<String> {
    let c = us?;
    let (typed, shown) = crate::keymap::thai_of(c);
    (typed != c.to_string()).then_some(shown)
}
