//! Invariants the Auto pipeline must keep on any input, checked on random
//! typing through the hook replay (`sim::Engine`):
//!
//! * one step never injects more backspaces than the token on screen holds,
//!   so a correction cannot eat the previous word or the user's space. The one
//!   exception is the look-back (`policy::lookback_reading`): when a word ends
//!   as Thai, the 1-4 key word right before it, one plain space away, is put
//!   right in the same edit, so that step may delete that word, the space and
//!   the token, exactly;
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

/// The characters of the word before the token at the end of `screen`, plus
/// the one space between them, when the look-back could read that word: 1 to 4
/// keys, a single plain space, on the same line.
fn lookback_span(screen: &str) -> Option<usize> {
    let before_token = &screen[..screen.len() - screen.chars().rev().take_while(|c| !c.is_whitespace()).map(char::len_utf8).sum::<usize>()];
    let before_space = before_token.strip_suffix(' ')?;
    let word: String = before_space
        .chars()
        .rev()
        .take_while(|c| !c.is_whitespace())
        .collect();
    let rest = &before_space[..before_space.len() - word.len()];
    ((1..=4).contains(&word.chars().count()) && word.is_ascii() && !rest.ends_with(|c: char| !c.is_whitespace()))
        .then(|| word.chars().count() + 1)
}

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
            let look_back = lookback_span(&e.screen);
            let before = e.counters.injected_backspaces;
            let mut at_boundary = false;
            match rng.below(10) {
                0 => {
                    e.boundary(' ');
                    at_boundary = true;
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
            // Strict: the token, or exactly previous word + space + token at a
            // Space (the look-back); nothing in between and nothing more.
            let allowed = deleted <= tail
                || (at_boundary && look_back.is_some_and(|extra| deleted == tail + extra));
            assert!(
                allowed,
                "deleted {deleted} but only {tail} chars of token on screen; seed {seed}, keys {log}, screen {:?}",
                e.screen
            );
        }
        corrections += e.counters.injected_backspaces;
    }
    assert!(corrections > 0, "the random input never made RightType delete anything");
}

#[test]
fn the_reported_edit_reproduces_the_screen() {
    let keys: Vec<char> = KEYS.chars().collect();
    for seed in 0..300u64 {
        let mut rng = Lcg(seed + 7);
        let layout = if seed % 2 == 0 {
            InputLayout::UsQwerty
        } else {
            InputLayout::ThaiKedmanee
        };
        let mut e = Engine::new(dict::english(), dict::thai(), layout);
        let mut shell = String::new();
        for _ in 0..120 {
            let mut typed_backspace = false;
            match rng.below(10) {
                0 => e.boundary(' '),
                1 => {
                    e.backspace();
                    typed_backspace = true;
                }
                _ => e.key(keys[rng.below(keys.len())]),
            }
            let edit = e.take_edit();
            for _ in 0..edit.backspaces {
                shell.pop();
            }
            shell.push_str(&edit.insert);
            if typed_backspace && !edit.consumed {
                shell.pop();
            }
            // What is left is the key the shell delivers itself (none if consumed).
            let tail = e.screen.strip_prefix(shell.as_str());
            assert!(
                tail.is_some_and(|t| t.chars().count() <= 1 && (!edit.consumed || t.is_empty())),
                "seed {seed}: shell {shell:?} vs screen {:?}, edit {edit:?}",
                e.screen
            );
            shell = e.screen.clone();
        }
    }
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

#[test]
fn lookback_and_first_word_stay_at_space_and_out_of_address_fields() {
    use righttype::ledger::Field;

    let en = dict::english();
    let th = dict::thai();

    let type_str = |e: &mut Engine, s: &str| {
        for c in s.chars() {
            if matches!(c, ' ' | '\n' | '\t') {
                e.boundary(c);
            } else {
                e.key(c);
            }
        }
    };

    // Enter / Tab must not run look-back or emit a FirstWord offer.
    for end in ['\n', '\t'] {
        let mut e = Engine::new(en, th, InputLayout::UsQwerty);
        type_str(&mut e, "df ");
        for c in "l;ylfu".chars() {
            e.key(c);
        }
        e.boundary(end);
        assert!(
            e.screen.starts_with("df "),
            "lookback fired on boundary {end:?}: {:?}",
            e.screen
        );
        assert!(
            e.offer().is_none(),
            "first-word offer fired on boundary {end:?}"
        );
    }

    // Field::Address must not run look-back or emit a FirstWord offer even on Space.
    let mut addr = Engine::new(en, th, InputLayout::UsQwerty);
    addr.field = Field::Address;
    type_str(&mut addr, "df l;ylfu ");
    assert!(
        addr.screen.starts_with("df "),
        "lookback fired in Field::Address: {:?}",
        addr.screen
    );
    assert!(
        addr.offer().is_none(),
        "first-word offer fired in Field::Address"
    );

    // NameVerdict::Offer populates sim::Engine::offer() and take/accept works.
    let mut names = Engine::new(en, th, InputLayout::ThaiKedmanee);
    type_str(&mut names, "usr_cfg ");
    assert_eq!(
        names.offer(),
        Some(("ีหพ๘แดเ".to_string(), "usr_cfg".to_string()))
    );
    names.accept_offer();
    assert_eq!(names.screen, "usr_cfg ");
}
