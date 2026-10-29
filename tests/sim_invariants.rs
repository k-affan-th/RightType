//! Invariants the Auto pipeline must keep on any input, checked on random
//! typing through the hook replay (`sim::Engine`):
//!
//! * one step never injects more backspaces than the token on screen holds,
//!   so a correction cannot eat the previous word or the user's space;
//! * with RightType off, the screen is exactly what the keys type.

use righttype::dict;
use righttype::policy::InputLayout;
use righttype::sim::Engine;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const KEYS: &str = "abcdefghijklmnopqrstuvwxyz;,.[]'ABCDEFGHIJ";

fn token_len(screen: &str) -> usize {
    screen
        .chars()
        .rev()
        .take_while(|c| !c.is_whitespace())
        .count()
}

#[test]
fn a_step_never_deletes_more_than_the_token_on_screen() {
    let keys: Vec<char> = KEYS.chars().collect();
    let mut corrections = 0;
    for seed in 0..300u64 {
        let mut rng = Lcg(seed + 1);
        let layout = if seed % 2 == 0 {
            InputLayout::UsQwerty
        } else {
            InputLayout::ThaiKedmanee
        };
        let mut e = Engine::new(dict::english(), dict::thai(), layout);
        let mut log = String::new();
        for _ in 0..120 {
            let tail = token_len(&e.screen);
            let before = e.counters.injected_backspaces;
            match rng.below(10) {
                0 => {
                    e.boundary(' ');
                    log.push('␣');
                }
                1 => {
                    e.backspace();
                    log.push('⌫');
                }
                2 if rng.below(8) == 0 => {
                    let to = if e.layout() == InputLayout::UsQwerty {
                        InputLayout::ThaiKedmanee
                    } else {
                        InputLayout::UsQwerty
                    };
                    e.switch_layout(to);
                    log.push('⇄');
                }
                _ => {
                    let k = keys[rng.below(keys.len())];
                    e.key(k);
                    log.push(k);
                }
            }
            let deleted = e.counters.injected_backspaces - before;
            assert!(
                deleted <= tail,
                "deleted {deleted} but only {tail} chars of token on screen; seed {seed}, keys {log}, screen {:?}",
                e.screen
            );
        }
        corrections += e.counters.injected_backspaces;
    }
    assert!(corrections > 0, "the random input never made RightType delete anything");
}

#[test]
fn with_righttype_off_the_screen_is_what_was_typed() {
    let keys: Vec<char> = KEYS.chars().collect();
    let mut rng = Lcg(7);
    for layout in [InputLayout::UsQwerty, InputLayout::ThaiKedmanee] {
        let mut e = Engine::new(dict::english(), dict::thai(), layout);
        e.enabled = false;
        let mut n = 0usize;
        for _ in 0..500 {
            if rng.below(6) == 0 {
                e.boundary(' ');
            } else {
                e.key(keys[rng.below(keys.len())]);
            }
            n += 1;
        }
        assert_eq!(e.screen.chars().count(), n);
        assert_eq!(e.counters.injected_backspaces, 0);
        assert_eq!(e.counters.injected_chars, 0);
    }
}
