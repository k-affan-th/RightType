//! Property-style invariant tests for the OS-free `sim::Engine` pipeline.
//!
//! Verifies:
//! 1. Bounded deletion and panic-free UTF-8 handling across randomized mixed
//!    keystroke, boundary, backspace, caret, CapsLock, and layout-switch streams.
//! 2. Disabled-mode isolation (`enabled = false` never injects edits or switches layout).
//! 3. Word-end mode (`live = false` never anchors mid-word into Thai before a boundary).
//! 4. Deterministic replay across independent `Engine` instances.

use righttype::dict;
use righttype::policy::InputLayout;
use righttype::sim::{Counters, Engine};

#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const PRINTABLE_KEYS: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789,./;'[]\\-=`<>?:\"{}|_+~!@#$%^&*()";

#[test]
fn invariant_bounded_deletion_and_utf8_safety() {
    righttype::english::warm();
    let en = dict::english();
    let th = dict::thai();
    let mut rng = Rng(0x5EED_2026_1110_0001);

    for trial in 0..500 {
        let start_layout = if trial % 2 == 0 {
            InputLayout::UsQwerty
        } else {
            InputLayout::ThaiKedmanee
        };
        let mut engine = Engine::new(en, th, start_layout);
        engine.live = trial % 3 != 0;

        let steps = 25 + rng.below(60);
        for _ in 0..steps {
            let chars_before = engine.screen.chars().count();
            let roll = rng.below(100);
            if roll < 68 {
                let k = PRINTABLE_KEYS[rng.below(PRINTABLE_KEYS.len())] as char;
                engine.key(k);
            } else if roll < 82 {
                let sep = match rng.below(3) {
                    0 => ' ',
                    1 => '\n',
                    _ => '\t',
                };
                engine.boundary(sep);
            } else if roll < 90 {
                engine.backspace();
            } else if roll < 94 {
                engine.toggle_caps();
            } else if roll < 97 {
                if rng.below(2) == 0 {
                    engine.caret_moved();
                } else {
                    engine.caret_moved_by_key();
                }
            } else {
                let next_layout = match engine.layout() {
                    InputLayout::UsQwerty => InputLayout::ThaiKedmanee,
                    InputLayout::ThaiKedmanee => InputLayout::UsQwerty,
                };
                engine.switch_layout(next_layout);
            }

            let edit = engine.take_edit();
            assert!(
                edit.backspaces <= chars_before + 1,
                "trial {trial}: edit requested {} backspaces with only {chars_before} chars on screen",
                edit.backspaces
            );
            assert!(
                engine.screen.is_char_boundary(engine.screen.len()),
                "trial {trial}: screen UTF-8 boundary corrupted"
            );
        }
    }
}

#[test]
fn invariant_disabled_engine_is_strictly_passthrough() {
    righttype::english::warm();
    let en = dict::english();
    let th = dict::thai();
    let mut rng = Rng(0x5EED_2026_1110_0002);

    for trial in 0..200 {
        let start_layout = if trial % 2 == 0 {
            InputLayout::UsQwerty
        } else {
            InputLayout::ThaiKedmanee
        };
        let mut engine = Engine::new(en, th, start_layout);
        engine.enabled = false;

        for _ in 0..40 {
            let roll = rng.below(100);
            if roll < 70 {
                let k = PRINTABLE_KEYS[rng.below(PRINTABLE_KEYS.len())] as char;
                engine.key(k);
            } else if roll < 85 {
                engine.boundary(' ');
            } else if roll < 95 {
                engine.backspace();
            } else {
                engine.toggle_caps();
            }
            let edit = engine.take_edit();
            assert_eq!(edit.backspaces, 0);
            assert!(edit.insert.is_empty());
            assert!(!edit.consumed);
        }

        assert_eq!(engine.counters, Counters::default());
    }
}

#[test]
fn invariant_word_end_mode_never_anchors_mid_word() {
    righttype::english::warm();
    let en = dict::english();
    let th = dict::thai();

    for sample in ["l;ylfu", "9kik'", ";yfpHdjvog9b,NaCl", "rb0kiIkethnography"] {
        let mut engine = Engine::new(en, th, InputLayout::UsQwerty);
        engine.live = false;
        for ch in sample.chars() {
            engine.key(ch);
            assert_eq!(
                engine.counters.live_anchors, 0,
                "live=false must never anchor mid-word on {sample:?}"
            );
            assert!(
                engine.screen.is_ascii(),
                "live=false must keep ASCII screen before boundary on {sample:?}, got {:?}",
                engine.screen
            );
        }
        engine.boundary(' ');
        assert_eq!(engine.counters.live_anchors, 0);
        assert!(
            engine.screen.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)),
            "word-end boundary should convert {sample:?} to Thai, got {:?}",
            engine.screen
        );
    }
}

#[test]
fn invariant_deterministic_replay() {
    righttype::english::warm();
    let en = dict::english();
    let th = dict::thai();

    let run_once = |seed: u64| {
        let mut rng = Rng(seed);
        let mut engine = Engine::new(en, th, InputLayout::UsQwerty);
        for _ in 0..300 {
            let roll = rng.below(100);
            if roll < 65 {
                let k = PRINTABLE_KEYS[rng.below(PRINTABLE_KEYS.len())] as char;
                engine.key(k);
            } else if roll < 80 {
                engine.boundary(' ');
            } else if roll < 90 {
                engine.backspace();
            } else if roll < 95 {
                engine.caret_moved_by_key();
            } else {
                let next = match engine.layout() {
                    InputLayout::UsQwerty => InputLayout::ThaiKedmanee,
                    InputLayout::ThaiKedmanee => InputLayout::UsQwerty,
                };
                engine.switch_layout(next);
            }
        }
        let layout = engine.layout();
        (engine.screen, engine.counters, layout)
    };

    for seed in [0xA11CE_u64, 0xB0B_u64, 0xC0FFEE_u64] {
        let a = run_once(seed);
        let b = run_once(seed);
        assert_eq!(a, b, "replay diverged for seed {seed:#x}");
    }
}
