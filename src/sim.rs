//! An OS-free replay of the Windows keyboard hook in **Auto** mode.
//!
//! [`Engine`] makes exactly the decisions `hook.rs` makes for each keystroke,
//! in the same order, using the same core calls — `WordBuffer`,
//! [`policy::live_reading`], [`render::delta`], the [`policy::COMMIT_HORIZON`]
//! anchor, [`policy::revise_converted`] / [`policy::detect_token`] at the
//! boundary, the seed-phrase guard, and the layout switch RightType requests
//! after a correction — but applies them to a `String` standing in for the
//! focused text box instead of calling `SendInput`.
//!
//! It exists to measure the whole pipeline on long, realistic input (the
//! typing benchmark in `examples/typing_benchmark.rs`) and to regression-test
//! it. It does not model what only Windows can show: injection timing, apps
//! that drop or reorder injected input, focus changes, or learning.

use crate::buffer::{Key, WordBuffer};
use crate::dict::Dictionary;
use crate::layout::en_to_th;
use crate::ledger::{Cause, Direction, Ending, Field, Len, Outcome, Path};
use crate::policy::{self, InputLayout, Reading};
use crate::render;
use crate::secret::SeedTracker;

/// Whether a token is RightType's to reinterpret (`hook::TokenMark`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Plain,
    /// Anchored mid-word (D-009): the boundary judges the whole token again.
    Converted,
    LiveEnglish,
}

/// A run RightType is currently rendering (`hook::OwnedRun`).
struct Owned {
    rendered: String,
    stable: usize,
}

/// An alternative reading held for the Accept key: the text stays as typed.
struct HeldOffer {
    /// Where the word starts on the screen (a byte offset).
    start: usize,
    original: String,
    corrected: String,
}

/// What RightType did while typing, for reports.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Counters {
    /// Words converted at a boundary (either direction).
    pub boundary_corrections: usize,
    /// Runs anchored mid-word into Thai.
    pub live_anchors: usize,
    /// Thai-layout runs converted to English before a boundary.
    pub live_english: usize,
    /// Mid-word renderings later withdrawn (the keys spelled English after all).
    pub withdrawals: usize,
    /// Backspaces and characters RightType injected.
    pub injected_backspaces: usize,
    pub injected_chars: usize,
    /// Layout switches RightType requested.
    pub layout_switches: usize,
    /// Alternative-reading offers held (the text left as typed).
    pub offers: usize,
}

/// What one call to the engine asks its shell to do, on top of the key itself.
///
/// A shell (the Windows hook, a macOS event tap, the FFI) deletes
/// `backspaces` characters before the cursor, types `insert`, and — when
/// `consumed` — does not deliver the original key (the insert already
/// carries it). `screen` stays a simulation of the same edits for tests.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Edit {
    pub backspaces: usize,
    pub insert: String,
    pub consumed: bool,
}

/// The hook's Auto-mode pipeline driving a simulated text box.
pub struct Engine<'d> {
    en: &'d Dictionary,
    th: &'d Dictionary,
    /// Whether RightType is running at all (off = the keys reach the app raw).
    pub enabled: bool,
    layout: InputLayout,
    buf: WordBuffer,
    owned: Option<Owned>,
    mark: Mark,
    seed: SeedTracker,
    context_start: usize,
    /// The word before the one being typed, when the look-back may read it:
    /// typed on the US layout, left as typed, ended by one plain Space, with
    /// nothing done to it or after it since.
    prev_word: Option<String>,
    /// The last word was a number RightType just converted from the Thai-layout
    /// digit keys, ended by one plain Space, with nothing done since: the next
    /// short word may be read as Thai (`policy::after_number_reading`).
    after_number: bool,
    /// The layout the word being typed started on.
    word_layout: InputLayout,
    /// The focused text box.
    pub screen: String,
    /// Names the engine would have offered instead of writing (Tab takes
    /// one): the English, as typed.
    pub offered: Vec<String>,
    pub counters: Counters,
    /// Hold alternative-reading offers (`policy::alternative_reading`). Off, the
    /// engine never makes one: the text is the same either way.
    pub holds_offers: bool,
    held: std::collections::VecDeque<HeldOffer>,
    /// What became of each rewrite, by cause (no text).
    pub ledger: crate::ledger::Ledger,
    /// CapsLock is on: letters on the English layout show in the other case.
    pub caps: bool,
    /// Render Thai while the word is still being typed. Off = judge each word
    /// only at its boundary (a word-end mode).
    pub live: bool,
    /// Opt in to adjacent-key healing at word boundaries.
    pub spelling_healing: bool,
    pending: Edit,
    /// The kind of field being typed in, as the ledger names it.
    pub field: Field,
}

impl<'d> Engine<'d> {
    /// The edit the last call(s) asked for; resets it.
    pub fn take_edit(&mut self) -> Edit {
        std::mem::take(&mut self.pending)
    }

    /// Delete `backspaces` characters, then type `insert`, on the simulated
    /// screen and in the pending edit (later edits compose with earlier ones).
    fn edit(&mut self, backspaces: usize, insert: &str) {
        for _ in 0..backspaces {
            self.screen.pop();
        }
        self.context_start = self.context_start.min(self.screen.len());
        self.screen.push_str(insert);
        let mut rest = backspaces;
        while rest > 0 && self.pending.insert.pop().is_some() {
            rest -= 1;
        }
        self.pending.backspaces += rest;
        self.pending.insert.push_str(insert);
    }

    pub fn new(en: &'d Dictionary, th: &'d Dictionary, layout: InputLayout) -> Self {
        Engine {
            en,
            th,
            enabled: true,
            layout,
            buf: WordBuffer::new(),
            owned: None,
            mark: Mark::Plain,
            seed: SeedTracker::new(),
            context_start: 0,
            prev_word: None,
            after_number: false,
            word_layout: layout,
            screen: String::new(),
            offered: Vec::new(),
            counters: Counters::default(),
            holds_offers: true,
            held: std::collections::VecDeque::new(),
            ledger: crate::ledger::Ledger::new(),
            caps: false,
            live: true,
            spelling_healing: false,
            pending: Edit::default(),
            field: Field::Edit,
        }
    }

    /// The newest held offer: the word as typed and the reading offered.
    pub fn offer(&self) -> Option<(String, String)> {
        self.held
            .front()
            .map(|o| (o.original.clone(), o.corrected.clone()))
    }

    /// Take the newest held offer (the Accept key). Nothing happens when the
    /// word is no longer on the screen as it was.
    pub fn accept_offer(&mut self) {
        let Some(offer) = self.held.pop_front() else {
            return;
        };
        if !self.screen.get(offer.start..).is_some_and(|t| t.starts_with(&offer.original)) {
            return;
        }
        self.screen
            .replace_range(offer.start..offer.start + offer.original.len(), &offer.corrected);
        let delta = offer.corrected.len() as isize - offer.original.len() as isize;
        if offer.start < self.context_start {
            self.context_start = self
                .context_start
                .saturating_add_signed(delta)
                .min(self.screen.len());
        }
        for o in &mut self.held {
            if o.start > offer.start {
                o.start = o.start.saturating_add_signed(delta);
            }
        }
    }

    /// The active keyboard layout.
    pub fn layout(&self) -> InputLayout {
        self.layout
    }

    /// The typist switches layout themselves (Alt+Shift / Win+Space).
    ///
    /// The hook sees the chord's modifier first: it withdraws a run it owns
    /// and drops the token, then Windows changes the layout.
    pub fn switch_layout(&mut self, to: InputLayout) {
        if self.enabled {
            self.withdraw_owned_run();
            self.buf.clear();
            self.mark = Mark::Plain;
            self.prev_word = None;
            self.after_number = false;
            self.context_start = self.screen.len();
        }
        self.layout = to;
    }

    /// One printable key, named by the character it types on US QWERTY
    /// (upper case and symbols mean Shift is held).
    pub fn key(&mut self, key: char) {
        let produced = match self.layout {
            // CapsLock swaps the case of letters on the English layout.
            InputLayout::UsQwerty if self.caps && key.is_ascii_alphabetic() => {
                if key.is_ascii_uppercase() {
                    key.to_ascii_lowercase()
                } else {
                    key.to_ascii_uppercase()
                }
            }
            InputLayout::UsQwerty => key,
            // On the Thai layout CapsLock acts as Shift on every key (CI:
            // l;ylfu with CapsLock on types ศซํศโ๊).
            InputLayout::ThaiKedmanee if self.caps => en_to_th(&toggle_shift(key).to_string())
                .chars()
                .next()
                .unwrap_or(key),
            InputLayout::ThaiKedmanee => en_to_th(&key.to_string()).chars().next().unwrap_or(key),
        };
        if !self.enabled {
            self.screen.push(produced);
            return;
        }
        // The hook keeps the key as if CapsLock were off: what was meant.
        let meant = match self.layout {
            InputLayout::UsQwerty => key,
            InputLayout::ThaiKedmanee => en_to_th(&key.to_string()).chars().next().unwrap_or(key),
        };
        if self.buf.current().is_empty() {
            self.word_layout = self.layout;
        }
        self.buf.observe(Key::Char(meant));
        if self.live
            && self.mark == Mark::Plain
            && self.layout == InputLayout::UsQwerty
            && self.reconcile_run()
        {
            return;
        }
        if self.mark == Mark::Plain
            && self.layout == InputLayout::ThaiKedmanee
            && !self.caps
            && !self.seed.guarding()
        {
            let run = self.buf.current();
            if let Some(english) = policy::live_english(run, self.en, self.th) {
                let backspaces = run.chars().count() - 1;
                for _ in 0..backspaces {
                    self.screen.pop();
                }
                self.screen.push_str(&english);
                self.buf.replace(&english);
                self.mark = Mark::LiveEnglish;
                self.counters.live_english += 1;
                self.counters.injected_backspaces += backspaces;
                self.counters.injected_chars += english.len();
                self.request_layout(InputLayout::UsQwerty);
                return;
            }
        }
        if self.buf.is_poisoned() || self.buf.current().is_empty() {
            self.mark = Mark::Plain;
        }
        self.screen.push(produced);
    }

    /// CapsLock pressed on its own: the hook drops the word in progress (it
    /// keeps words as if CapsLock were off, so one typed across a toggle is
    /// left alone).
    pub fn toggle_caps(&mut self) {
        if self.enabled {
            self.buf.clear();
            self.owned = None;
            self.mark = Mark::Plain;
            self.prev_word = None;
            self.after_number = false;
            self.context_start = self.screen.len();
        }
        self.caps = !self.caps;
    }

    fn note(&mut self, path: Path, direction: Direction, end: Option<char>, word: &str) {
        self.note_outcome(path, direction, end, word, Outcome::Kept);
    }

    fn note_outcome(
        &mut self,
        path: Path,
        direction: Direction,
        end: Option<char>,
        word: &str,
        outcome: Outcome,
    ) {
        let ending = match end {
            Some(c) if c == char::from(10u8) => Ending::Enter,
            Some(c) if c == char::from(9u8) => Ending::Tab,
            Some(_) => Ending::Space,
            None => Ending::None,
        };
        let cause = Cause {
            path,
            direction,
            ending,
            field: self.field,
            len: Len::of(word.chars().count()),
        };
        self.ledger.record(cause, outcome);
    }

    /// The caret may have moved: a click, an arrow key, Escape or a Ctrl/Alt
    /// chord. `hook::caret_may_have_moved`: the word in progress is dropped and
    /// a run we own is left on screen as it is, never judged at a boundary.
    pub fn caret_moved(&mut self) {
        self.held.clear();
        if self.enabled {
            if let Some(run) = &self.owned {
                let word = run.rendered.clone();
                self.note_outcome(
                    Path::LiveKept,
                    Direction::EnglishToThai,
                    None,
                    &word,
                    Outcome::CaretMovedWhileLive,
                );
            }
            self.buf.clear();
            self.owned = None;
            self.mark = Mark::Plain;
            self.prev_word = None;
            self.after_number = false;
            self.context_start = self.screen.len();
        }
    }

    /// The caret moved by the keyboard (an arrow key, Home/End, Escape,
    /// Delete, a Ctrl/Alt chord): `hook::keyboard_caret_move`. Unlike a click,
    /// the keys typed are still known, so a live reading that would not be
    /// kept at a word end is put back to them rather than left behind
    /// unjudged; one that would be kept stays, counted as never judged.
    pub fn caret_moved_by_key(&mut self) {
        self.held.clear();
        if self.enabled {
            if let Some(run) = &self.owned {
                let word = self.buf.current().to_string();
                let rendered = run.rendered.clone();
                if !self.buf.is_poisoned()
                    && !word.is_empty()
                    && policy::run_goes_back(&word, &rendered, self.en, self.th)
                {
                    self.note(Path::LiveWithdrawn, Direction::EnglishToThai, None, &word);
                    self.withdraw_owned_run_to(&word);
                }
            }
        }
        self.caret_moved();
    }

    /// Backspace.
    pub fn backspace(&mut self) {
        if !self.enabled {
            self.screen.pop();
            self.context_start = self.context_start.min(self.screen.len());
            return;
        }
        if self.buf.current().is_empty() {
            // It deletes text before the word: the look-back lets go of it.
            self.prev_word = None;
            self.after_number = false;
        }
        self.buf.observe(Key::Backspace);
        if self.live
            && self.owned.is_some()
            && self.mark == Mark::Plain
            && self.layout == InputLayout::UsQwerty
            && self.reconcile_run()
        {
            return;
        }
        if self.buf.is_poisoned() || self.buf.current().is_empty() {
            self.mark = Mark::Plain;
        }
        self.screen.pop();
        self.context_start = self.context_start.min(self.screen.len());
    }

    /// Space, Enter or Tab (`boundary` is the character it types).
    pub fn boundary(&mut self, boundary: char) {
        let prev_word = self.prev_word.take();
        let after_number = std::mem::take(&mut self.after_number);
        if !self.enabled {
            self.screen.push(boundary);
            return;
        }
        let completed = self.buf.observe(Key::Boundary);
        let Some(word) = completed else {
            self.screen.push(boundary);
            return;
        };
        let mark = std::mem::replace(&mut self.mark, Mark::Plain);
        if !self.caps && !self.seed.guarding() {
            let shown = self
                .owned
                .as_ref()
                .map_or(word.as_str(), |o| o.rendered.as_str());
            let context = self
                .screen
                .get(self.context_start..)
                .and_then(|tail| tail.strip_suffix(shown))
                .and_then(|tail| tail.strip_suffix(' '))
                .and_then(|tail| tail.rsplit(['\n', '\r', '\t']).next());
            if let Some(context) = context {
                let mut words = context.rsplit(' ');
                if let Some(edit) =
                    policy::contextual_reading([words.next(), words.next()], shown, self.th)
                {
                    self.seed
                        .observe_candidate(&word, edit.after.rsplit(' ').next());
                    self.edit(
                        edit.before.chars().count(),
                        &format!("{}{boundary}", edit.after.as_str()),
                    );
                    self.pending.consumed = true;
                    self.owned = None;
                    self.counters.boundary_corrections += 1;
                    self.counters.injected_backspaces += edit.before.chars().count();
                    self.counters.injected_chars += edit.after.chars().count();
                    self.request_layout(
                        if edit
                            .after
                            .trim_end_matches(|c: char| c.is_ascii_punctuation())
                            .chars()
                            .next_back()
                            .is_some_and(is_thai)
                        {
                            InputLayout::ThaiKedmanee
                        } else {
                            InputLayout::UsQwerty
                        },
                    );
                    return;
                }
            }
        }
        if mark == Mark::LiveEnglish {
            self.seed.observe_candidate(&word, None);
            self.screen.push(boundary);
            return;
        }

        // A boundary ends a run we own: its reading is already on screen.
        if self.owned.is_some() {
            let rendered = self
                .owned
                .as_ref()
                .map(|o| o.rendered.clone())
                .unwrap_or_default();
            if !policy::run_goes_back(&word, &rendered, self.en, self.th) {
                let mut shown = rendered.clone();
                if let Some(fixed) = policy::closing_mark_for_live_run(&word, &rendered, self.th) {
                    let delta = render::delta(&rendered, &fixed);
                    self.edit(delta.backspaces, &delta.insert);
                    shown = fixed;
                }
                if let Some(edit) = self.lookback(prev_word.as_deref(), &shown, &shown, boundary) {
                    self.apply_lookback(&edit);
                } else {
                    self.offer_first_word(prev_word.as_deref(), &shown, &shown, boundary);
                }
                self.owned = None;
                self.caps = false;
                self.counters.live_anchors += 1;
                self.note(
                    Path::LiveKept,
                    Direction::EnglishToThai,
                    Some(boundary),
                    &word,
                );
                self.request_layout(InputLayout::ThaiKedmanee);
                self.screen.push(boundary);
                return;
            }
            // The word cannot end as Thai after all: put the keys back and
            // judge it like any other word.
            self.note(
                Path::LiveWithdrawn,
                Direction::EnglishToThai,
                Some(boundary),
                &word,
            );
            self.withdraw_owned_run_to(&word);
        }

        let converted = mark == Mark::Converted;
        let mut detection = if converted {
            policy::revise_converted(&word, self.en, self.th)
        } else {
            policy::detect_token(&word, self.layout, self.en, self.th)
        };
        let corrected = detection.as_ref().map(|d| d.corrected.as_str());
        let seed_run = self.seed.observe_candidate(&word, corrected);
        if seed_run {
            detection = None;
        }
        // A name typed on the Thai keyboard (`user_profile_id`): put back as
        // English when sure, offered when not.
        if detection.is_none() && !seed_run && !converted && self.names_apply(&word, boundary, mark)
        {
            match policy::name_reading(&word, self.en, self.th) {
                policy::NameVerdict::Fix(english) => {
                    detection = Some(crate::detect::Detection {
                        corrected: english,
                        confidence: crate::detect::Confidence::High,
                        evidence: crate::detect::Evidence::Name,
                    });
                }
                policy::NameVerdict::Offer(english) => {
                    let start = self.screen.len().saturating_sub(word.len());
                    self.hold_offer(start, &word, &english);
                    self.offered.push(english);
                }
                policy::NameVerdict::No => {}
            }
        }
        if let Some(d) = detection.as_mut() {
            d.corrected = policy::shown_with_caps(&d.corrected, self.caps);
        }
        // Thai typed in a wrong order (เเ for แ): the word put right.
        if detection.is_none() && self.layout == InputLayout::ThaiKedmanee {
            if let Some(fixed) = policy::thai_spelling(&word, self.th) {
                self.edit(word.chars().count(), &format!("{fixed}{boundary}"));
                self.pending.consumed = true;
                return;
            }
        }
        // CapsLock left on by accident: the word as meant, and CapsLock off.
        if detection.is_none() && self.caps {
            if let Some(meant) = policy::caps_accident(&word, self.layout, self.th) {
                self.edit(word.chars().count(), &format!("{meant}{boundary}"));
                self.pending.consumed = true;
                self.caps = false;
                return;
            }
        }
        if detection.is_none()
            && self.spelling_healing
            && !seed_run
            && !converted
            && !self.caps
            && self.field == Field::Edit
        {
            if let Some(fixed) =
                policy::adjacent_key_spelling(&word, self.layout, self.en, self.th)
            {
                self.edit(word.chars().count(), &format!("{fixed}{boundary}"));
                self.pending.consumed = true;
                return;
            }
        }
        match detection {
            Some(d) => {
                // Every character of the token reached the app; the boundary
                // was swallowed and is re-emitted after the correction.
                let n = word.chars().count();
                let thai = d
                    .corrected
                    .trim_end_matches(|c: char| c.is_ascii_punctuation())
                    .chars()
                    .last()
                    .map_or_else(|| d.corrected.chars().any(is_thai), is_thai);
                // A short Thai word just before it, still as typed, is Thai too.
                let lookback = if thai && !converted {
                    self.lookback(prev_word.as_deref(), &word, &d.corrected, boundary)
                } else {
                    None
                };
                if thai && !converted && lookback.is_none() {
                    self.offer_first_word(prev_word.as_deref(), &word, &d.corrected, boundary);
                }
                // The screen shows `<previous> <word as typed>`; the edit's
                // `before` is `<previous> <corrected>`.
                let back = n + lookback.as_ref().map_or(0, |e| {
                    e.before.chars().count() - d.corrected.chars().count()
                });
                let insert = match &lookback {
                    Some(e) => format!("{}{boundary}", e.after.as_str()),
                    None => format!("{}{boundary}", d.corrected),
                };
                self.edit(back, &insert);
                self.pending.consumed = true;
                self.counters.boundary_corrections += 1;
                self.counters.injected_backspaces += back;
                self.counters.injected_chars += insert.chars().count();
                if thai {
                    self.caps = false;
                }
                let path = if converted {
                    Path::Revised
                } else {
                    Path::Boundary
                };
                let direction = if thai {
                    Direction::EnglishToThai
                } else {
                    Direction::ThaiToEnglish
                };
                self.note(path, direction, Some(boundary), &word);
                self.request_layout(if thai {
                    InputLayout::ThaiKedmanee
                } else {
                    InputLayout::UsQwerty
                });
                // A number typed on the Thai layout and written as digits: the
                // layout is English now, and the next short word may still be
                // Thai (`policy::after_number_reading`).
                self.after_number = boundary == ' ' && !thai && policy::is_number_text(&d.corrected);
            }
            None => {
                if let Some(reading) = self.after_number_reading(after_number, &word, boundary, mark) {
                    self.edit(word.chars().count(), &format!("{reading}{boundary}"));
                    self.pending.consumed = true;
                    self.counters.boundary_corrections += 1;
                    self.counters.injected_backspaces += word.chars().count();
                    self.counters.injected_chars += reading.chars().count() + 1;
                    self.caps = false;
                    self.note(
                        Path::Boundary,
                        Direction::EnglishToThai,
                        Some(boundary),
                        &word,
                    );
                    self.request_layout(InputLayout::ThaiKedmanee);
                    return;
                }
                if !converted {
                    self.offer_other_reading(after_number, &word, boundary, mark);
                }
                if converted {
                    self.caps = false;
                    if let Some(edit) = self.lookback(prev_word.as_deref(), &word, &word, boundary) {
                        self.apply_lookback(&edit);
                    } else {
                        self.offer_first_word(prev_word.as_deref(), &word, &word, boundary);
                    }
                } else if boundary == ' '
                    && !self.caps
                    && !self.seed.guarding()
                    && self.word_layout == InputLayout::UsQwerty
                    && self.layout == InputLayout::UsQwerty
                    && word.is_ascii()
                    && word.len() <= policy::LOOKBACK_MAX_KEYS
                {
                    self.prev_word = Some(word.clone());
                }
                self.screen.push(boundary);
            }
        }
    }

    /// Whether a name may be read (`policy::name_reading`) in the word ending
    /// now: only at a Space, typed whole on the Thai layout and left as typed,
    /// not under CapsLock or the seed guard, not in a field that completes
    /// inline.
    fn names_apply(&self, word: &str, boundary: char, mark: Mark) -> bool {
        boundary == ' '
            && mark == Mark::Plain
            && !self.caps
            && !self.seed.guarding()
            && self.word_layout == InputLayout::ThaiKedmanee
            && self.layout == InputLayout::ThaiKedmanee
            && self.field != Field::Address
            && self.screen.ends_with(word)
    }

    /// The reading after a number (`policy::after_number_reading`) for the
    /// word ending now: only at a Space, as the first word after a number
    /// RightType converted (`after_number`), typed on the English layout and
    /// left as typed, not under CapsLock or the seed guard, not in a field that
    /// completes inline.
    fn after_number_reading(
        &self,
        after_number: bool,
        word: &str,
        boundary: char,
        mark: Mark,
    ) -> Option<String> {
        if !after_number
            || boundary != ' '
            || mark != Mark::Plain
            || self.caps
            || self.seed.guarding()
            || self.word_layout != InputLayout::UsQwerty
            || self.layout != InputLayout::UsQwerty
            || self.field == Field::Address
            || !self.screen.ends_with(word)
        {
            return None;
        }
        policy::after_number_reading(word, self.en, self.th)
    }

    /// The look-back (`policy::lookback_reading`) for the word ending now, if
    /// the previous word may be read. `on_screen` is what the current word
    /// looks like on the screen; `current` is its Thai reading (the same text
    /// when it is already shown as Thai).
    fn lookback(
        &self,
        previous: Option<&str>,
        on_screen: &str,
        current: &str,
        boundary: char,
    ) -> Option<policy::ContextEdit> {
        let previous = previous?;
        self.lookback_start(previous, on_screen, boundary)?;
        policy::lookback_reading(previous, current, self.en, self.th)
    }

    /// Where the previous word starts on the screen, when the look-back may
    /// read it: only at Space, never in an address/inline field, nothing but
    /// one plain space between it and `on_screen`, the same line, no CapsLock
    /// or seed guard, typed on the English layout.
    fn lookback_start(&self, previous: &str, on_screen: &str, boundary: char) -> Option<usize> {
        if boundary != ' '
            || self.field == Field::Address
            || self.caps
            || self.seed.guarding()
            || self.word_layout != InputLayout::UsQwerty
        {
            return None;
        }
        let tail = self
            .screen
            .strip_suffix(on_screen)?
            .strip_suffix(' ')?
            .strip_suffix(previous)?;
        // Only the previous word itself: one plain space, the same line.
        (tail.is_empty() || tail.ends_with([' ', '\n', '\r', '\t'])).then_some(tail.len())
    }

    /// Hold `corrected` as the other reading of the `original` that starts at
    /// `start` on the screen. The text stays as typed.
    fn hold_offer(&mut self, start: usize, original: &str, corrected: &str) {
        if !self.holds_offers {
            return;
        }
        self.held.push_front(HeldOffer {
            start,
            original: original.to_owned(),
            corrected: corrected.to_owned(),
        });
        self.held.truncate(crate::offers::MAX_HELD);
        self.counters.offers += 1;
    }

    /// The look-back stopped short for ambiguity (`sd` before Thai): offer the
    /// word before as Thai (`policy::alternative_reading`, `FirstWord`).
    fn offer_first_word(
        &mut self,
        previous: Option<&str>,
        on_screen: &str,
        current: &str,
        boundary: char,
    ) {
        let Some(previous) = previous.filter(|_| self.holds_offers) else {
            return;
        };
        let Some(start) = self.lookback_start(previous, on_screen, boundary) else {
            return;
        };
        let offer = policy::alternative_reading(
            Some(previous),
            current,
            policy::OfferContext::FirstWord,
            self.en,
            self.th,
        );
        if let Some(edit) = offer {
            self.hold_offer(start, &edit.before, &edit.after);
        }
    }

    /// The word ending now, left as typed, may read another way that no rule
    /// may choose (`policy::alternative_reading`): a lone number-row key, or
    /// a short Thai word whose keys are English, between words on the Thai
    /// layout; the word after a number. Only at a Space, where the rules that
    /// change text may act; under the same guards.
    fn offer_other_reading(&mut self, after_number: bool, word: &str, boundary: char, mark: Mark) {
        if !self.holds_offers
            || boundary != ' '
            || mark != Mark::Plain
            || self.caps
            || self.seed.guarding()
            || self.field == Field::Address
            || !self.screen.ends_with(word)
        {
            return;
        }
        let start = self.screen.len() - word.len();
        let head_from = self
            .screen
            .get(self.context_start.min(start)..start)
            .map_or(start, |_| self.context_start.min(start));
        let head = &self.screen[head_from..start];
        // The word before it: one plain space away, on the same line.
        let previous = head
            .strip_suffix(' ')
            .filter(|h| !h.ends_with(' '))
            .and_then(|h| h.rsplit([' ', '\n', '\r', '\t']).next())
            .filter(|w| !w.is_empty())
            .map(str::to_owned);
        let both = |layout| self.word_layout == layout && self.layout == layout;
        let contexts: &[policy::OfferContext] = if both(InputLayout::ThaiKedmanee) {
            &[policy::OfferContext::LoneDigit, policy::OfferContext::AfterThaiWord]
        } else if both(InputLayout::UsQwerty) && after_number {
            &[policy::OfferContext::AfterNumber]
        } else {
            &[]
        };
        for &context in contexts {
            let edit = policy::alternative_reading(previous.as_deref(), word, context, self.en, self.th);
            if let Some(edit) = edit {
                self.hold_offer(start, &edit.before, &edit.after);
                return;
            }
        }
    }

    /// Put the look-back right when the current word already shows as Thai:
    /// replace `<previous> <current>` with the previous word's reading.
    fn apply_lookback(&mut self, edit: &policy::ContextEdit) {
        let backspaces = edit.before.chars().count();
        self.edit(backspaces, &edit.after);
        self.counters.boundary_corrections += 1;
        self.counters.injected_backspaces += backspaces;
        self.counters.injected_chars += edit.after.chars().count();
    }

    /// `hook::reconcile_run`, including its idea of what the screen shows;
    /// the edit it computes is applied to the real screen. Returns whether the
    /// key was consumed (it then never reaches the app).
    fn reconcile_run(&mut self) -> bool {
        let run = self.buf.current().to_string();
        let holding = self.owned.is_some();
        if self.buf.is_poisoned() {
            if holding {
                self.owned = None;
            }
            return false;
        }
        if !holding && run.is_empty() {
            return false;
        }
        let mut reading = policy::live_reading(&run, holding, self.en, self.th);
        if matches!(reading, Reading::Thai(_)) && self.seed.guarding() {
            reading = Reading::AsTyped;
        }
        let target = match &reading {
            Reading::AsTyped => policy::shown_with_caps(&run, self.caps),
            Reading::Thai(thai) => thai.clone(),
        };
        // The hook's model of the screen: what it rendered, or — before it
        // owns the run — the run minus the key that has not reached the app.
        let assumed = match &self.owned {
            Some(o) => o.rendered.clone(),
            None => {
                if matches!(reading, Reading::AsTyped) {
                    return false;
                }
                run.chars()
                    .take(run.chars().count().saturating_sub(1))
                    .collect()
            }
        };
        let delta = render::delta(&assumed, &target);
        self.edit(delta.backspaces, &delta.insert);
        self.pending.consumed = true;
        self.counters.injected_backspaces += delta.backspaces;
        self.counters.injected_chars += delta.insert.chars().count();

        match reading {
            Reading::AsTyped => {
                self.owned = None;
                self.counters.withdrawals += 1;
            }
            Reading::Thai(_) => {
                let stable = self.owned.as_ref().map_or(0, |o| o.stable) + 1;
                if stable >= policy::COMMIT_HORIZON {
                    // D-009: release the run, keep the token.
                    self.owned = None;
                    self.buf.replace(&target);
                    self.mark = Mark::Converted;
                    self.counters.live_anchors += 1;
                    self.request_layout(InputLayout::ThaiKedmanee);
                } else {
                    self.owned = Some(Owned {
                        rendered: target,
                        stable,
                    });
                }
            }
        }
        true
    }

    /// `hook::withdraw_owned_run`: put the raw keystrokes back.
    fn withdraw_owned_run(&mut self) {
        let run = self.buf.current().to_string();
        self.withdraw_owned_run_to(&run);
    }

    /// Put `run` (the keys as typed) back in place of the run we own.
    fn withdraw_owned_run_to(&mut self, run: &str) {
        let Some(owned) = self.owned.take() else {
            return;
        };
        let shown = policy::shown_with_caps(run, self.caps);
        let delta = render::delta(&owned.rendered, &shown);
        self.edit(delta.backspaces, &delta.insert);
        self.counters.withdrawals += 1;
    }

    fn request_layout(&mut self, to: InputLayout) {
        if self.layout != to {
            self.layout = to;
            self.counters.layout_switches += 1;
        }
    }
}

/// The same key with Shift toggled, named as on US QWERTY.
fn toggle_shift(key: char) -> char {
    const PAIRS: &[(char, char)] = &[
        ('`', '~'),
        ('1', '!'),
        ('2', '@'),
        ('3', '#'),
        ('4', '$'),
        ('5', '%'),
        ('6', '^'),
        ('7', '&'),
        ('8', '*'),
        ('9', '('),
        ('0', ')'),
        ('-', '_'),
        ('=', '+'),
        ('[', '{'),
        (']', '}'),
        ('\\', '|'),
        (';', ':'),
        ('\'', '"'),
        (',', '<'),
        ('.', '>'),
        ('/', '?'),
    ];
    if key.is_ascii_alphabetic() {
        return if key.is_ascii_uppercase() {
            key.to_ascii_lowercase()
        } else {
            key.to_ascii_uppercase()
        };
    }
    PAIRS
        .iter()
        .find_map(|&(a, b)| (key == a).then_some(b).or((key == b).then_some(a)))
        .unwrap_or(key)
}

fn is_thai(c: char) -> bool {
    ('\u{0E00}'..='\u{0E7F}').contains(&c)
}

/// The US-QWERTY key that types `c`, and the layout it must be typed on.
/// `None` for a character neither layout has.
pub fn key_for(c: char) -> Option<(char, InputLayout)> {
    if is_thai(c) {
        let key = crate::layout::th_to_en(&c.to_string()).chars().next()?;
        (key != c).then_some((key, InputLayout::ThaiKedmanee))
    } else if c.is_ascii_graphic() {
        Some((c, InputLayout::UsQwerty))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_bilingual_paragraphs_keep_every_character() {
        let corpus = include_str!("../examples/data/continuous_typing.txt");
        let mut engine = Engine::new(
            crate::dict::english(),
            crate::dict::thai(),
            InputLayout::ThaiKedmanee,
        );
        for (i, paragraph) in corpus.split("\n\n").enumerate() {
            let (english, thai) = paragraph.trim().split_once('\n').unwrap();
            for (text, layout) in [
                (english, InputLayout::UsQwerty),
                (thai, InputLayout::ThaiKedmanee),
            ] {
                // Start each English paragraph with the Thai layout still on.
                // Switch deliberately for the Thai control paragraphs.
                let keys = if layout == InputLayout::ThaiKedmanee {
                    engine.switch_layout(layout);
                    crate::layout::th_to_en(text)
                } else {
                    text.to_owned()
                };
                let start = engine.screen.len();
                for key in keys.chars() {
                    if key == ' ' {
                        engine.boundary(key);
                    } else {
                        engine.key(key);
                    }
                }
                engine.boundary('\n');
                assert_eq!(
                    &engine.screen[start..],
                    format!("{text}\n"),
                    "paragraph {}",
                    i + 1
                );
            }
            engine.boundary('\n');
        }
        assert_eq!(engine.screen.trim_end(), corpus.trim_end());
        assert!(engine.counters.live_english >= 5, "{:?}", engine.counters);
    }

    #[test]
    fn english_is_corrected_before_a_boundary_and_continues_in_english() {
        for (keys, before, after) in [
            ("hello", "hello", "hello!"),
            ("youtube", "youtube", "youtubers"),
            ("automati", "automati", "automation"),
        ] {
            let mut engine = Engine::new(
                crate::dict::english(),
                crate::dict::thai(),
                InputLayout::ThaiKedmanee,
            );
            for key in keys.chars() {
                engine.key(key);
            }
            assert_eq!(engine.screen, before);
            assert_eq!(engine.layout(), InputLayout::UsQwerty);
            for key in after[keys.len()..].chars() {
                engine.key(key);
            }
            engine.boundary('\n');
            assert_eq!(engine.screen, format!("{after}\n"));
            assert_eq!(engine.counters.boundary_corrections, 0);
        }
    }

    #[test]
    fn live_english_preserves_thai_prefixes_and_seed_phrases() {
        let en = crate::dict::english();
        let th = crate::dict::thai();
        let mut engine = Engine::new(en, th, InputLayout::ThaiKedmanee);
        for key in crate::layout::th_to_en("เพนียด").chars() {
            engine.key(key);
            assert_eq!(engine.layout(), InputLayout::ThaiKedmanee);
        }
        assert_eq!(engine.screen, "เพนียด");

        let mut engine = Engine::new(en, th, InputLayout::ThaiKedmanee);
        for word in ["cat", "ski", "cat"] {
            for key in word.chars() {
                engine.key(key);
            }
            engine.boundary(' ');
        }
        for key in "hello".chars() {
            engine.key(key);
        }
        assert_eq!(engine.counters.live_english, 0);
        assert!(engine.screen.ends_with("้ำสสน"));
        engine.boundary(' ');
        assert!(engine.screen.ends_with("้ำสสน "));
    }
    use crate::dict;

    /// Type `text` without ever switching layout by hand, starting on `start`.
    fn type_blind(text: &str, start: InputLayout) -> String {
        let mut e = Engine::new(dict::english(), dict::thai(), start);
        for c in text.chars() {
            if c == ' ' || c == '\n' {
                e.boundary(c);
            } else {
                let (key, _) = key_for(c).expect("typeable");
                e.key(key);
            }
        }
        e.screen
    }

    #[test]
    fn a_caret_move_leaves_a_live_run_on_screen_unjudged() {
        // The live reading stays as it is (no boundary check ever runs on it),
        // and the next word starts clean.
        let en = crate::dict::Dictionary::from_words(["log"]);
        let th = crate::dict::Dictionary::from_words(["พำสนเร", "พำสนเรือ"]);
        let mut e = Engine::new(&en, &th, InputLayout::UsQwerty);
        for c in "relogi".chars() {
            e.key(c);
        }
        assert_eq!(e.screen, "พำสนเร");
        e.caret_moved();
        e.boundary(' ');
        assert_eq!(
            e.screen, "พำสนเร ",
            "nothing is put back after the caret moved"
        );
    }

    #[test]
    fn a_caret_move_by_key_puts_back_a_reading_that_would_not_be_kept() {
        // `relogin` shows พำสนเรื, which at a word end would go back to the
        // keys. An arrow key is such an end: the keys come back, nothing
        // unverified is left in the box.
        let en = crate::dict::Dictionary::from_words(["log"]);
        let th = crate::dict::Dictionary::from_words(["พำสนเร", "พำสนเรือ"]);
        let mut e = Engine::new(&en, &th, InputLayout::UsQwerty);
        for c in "relogin".chars() {
            e.key(c);
        }
        assert_eq!(e.screen, "พำสนเรื");
        e.caret_moved_by_key();
        assert_eq!(e.screen, "relogin");
        assert_eq!(e.counters.withdrawals, 1);
        let c = e.ledger.sum(|c| c.path == Path::LiveWithdrawn);
        assert_eq!((c.kept, c.caret_moved_while_live), (1, 0));
        assert_eq!(e.ledger.sum(|_| true).total(), 1);
    }

    #[test]
    fn a_caret_move_by_key_keeps_a_reading_that_would_be_kept() {
        let en = crate::dict::Dictionary::from_words(["log"]);
        let th = crate::dict::Dictionary::from_words(["พำสนเร", "สวัสดี"]);
        let mut e = Engine::new(&en, &th, InputLayout::UsQwerty);
        for c in "relogin".chars() {
            e.key(c);
        }
        let shown = e.screen.clone();
        assert!(!shown.is_empty());
        e.owned = Some(Owned {
            rendered: "สวัสดี".into(),
            stable: 0,
        });
        e.screen = "สวัสดี".into();
        e.caret_moved_by_key();
        assert_eq!(e.screen, "สวัสดี", "a finished Thai word stays");
        let c = e.ledger.sum(|_| true);
        assert_eq!((c.caret_moved_while_live, c.total()), (1, 1));
    }

    #[test]
    fn the_field_kind_reaches_the_ledger() {
        let en = crate::dict::Dictionary::from_words(["log"]);
        let th = crate::dict::Dictionary::from_words(["พำสนเร", "พำสนเรือ"]);
        let mut e = Engine::new(&en, &th, InputLayout::UsQwerty);
        e.field = Field::Search;
        for c in "relogin".chars() {
            e.key(c);
        }
        e.caret_moved_by_key();
        assert!(e.ledger.cells().all(|(c, _)| c.field == Field::Search));
    }

    #[test]
    fn a_question_mark_after_live_thai_is_kept_as_a_question_mark() {
        // `ทำไม?` typed on the English layout: the keys `mew,?` read as the
        // English word `mew` and a comma, and the Shift+/ after the live Thai
        // gives ฦ. The word is Thai and the mark is the mark.
        assert_eq!(type_blind("ทำไม? ", InputLayout::UsQwerty), "ทำไม? ");
        assert_eq!(type_blind("ภาษาไทย: ", InputLayout::UsQwerty), "ภาษาไทย: ");
    }

    #[test]
    fn a_thai_word_on_the_english_layout_arrives_as_thai() {
        assert_eq!(type_blind("สวัสดีครับ ", InputLayout::UsQwerty), "สวัสดีครับ ");
    }

    #[test]
    fn contextual_phrases_survive_language_switches() {
        for layout in [InputLayout::ThaiKedmanee, InputLayout::UsQwerty] {
            for text in ["ใช้focus groupแล้วบันทึกข้อสังเกต", "n = 48, p < 0.05, 95% CI"]
            {
                assert_eq!(
                    type_blind(&format!("{text} "), layout),
                    format!("{text} "),
                    "{layout:?}"
                );
            }
        }
    }

    #[test]
    fn joined_academic_terms_survive_language_switches() {
        for layout in [InputLayout::ThaiKedmanee, InputLayout::UsQwerty] {
            for text in [
                "ค่าHbA1cอยู่",
                "ตรวจqPCRแล้วเก็บตัวอย่าง",
                "ฉลากระบุmg/mLข้างช่องชื่อสาร",
                "รายงานค่า(p-value)แยกตามกลุ่ม",
                "วัดpHก่อนเติมNaCl",
            ] {
                for boundary in [' ', '\n', '\t'] {
                    let mut engine = Engine::new(dict::english(), dict::thai(), layout);
                    for ch in text.chars() {
                        engine.key(key_for(ch).unwrap().0);
                    }
                    engine.boundary(boundary);
                    assert_eq!(engine.screen, format!("{text}{boundary}"), "{layout:?}");
                }
            }
        }
    }

    #[test]
    fn a_word_that_only_starts_like_thai_goes_back_at_space() {
        // `relogi` reads พำสนเร, a known Thai word, so it turns
        // Thai mid-word; with the `n` the reading ends in a stray vowel, and
        // at the space the keys go back to what was typed.
        let en = crate::dict::Dictionary::from_words(["log"]);
        let th = crate::dict::Dictionary::from_words(["พำสนเร", "พำสนเรือ"]);
        let mut e = Engine::new(&en, &th, InputLayout::UsQwerty);
        for c in "relogi".chars() {
            e.key(c);
        }
        assert_eq!(e.screen, "พำสนเร");
        // Still the start of a Thai word (พำสนเรือ), so it stays Thai while typed.
        e.key('n');
        assert_eq!(e.screen, "พำสนเรื");
        e.boundary(' ');
        assert_eq!(e.screen, "relogin ");
        assert_eq!(e.layout(), InputLayout::UsQwerty);
    }

    #[test]
    fn everyday_computer_words_stay_english() {
        assert_eq!(type_blind("relogin ", InputLayout::UsQwerty), "relogin ");
        assert_eq!(type_blind("logout ", InputLayout::UsQwerty), "logout ");
    }

    /// Keys typed with CapsLock on (the keys named as on US QWERTY; upper
    /// case still means Shift).
    fn type_with_caps(keys: &str) -> String {
        let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::UsQwerty);
        e.caps = true;
        for c in keys.chars() {
            if c == ' ' {
                e.boundary(c);
            } else {
                e.key(c);
            }
        }
        e.screen
    }

    #[test]
    fn thai_typed_in_a_wrong_order_is_put_right() {
        // Two เ for แ, nikhahit + า for ำ, a tone mark before the vowel above:
        // they look right on screen, but search and word breaking miss them.
        assert_eq!(type_blind("เเมว ", InputLayout::ThaiKedmanee), "แมว ");
        assert_eq!(type_blind("นํ้า ", InputLayout::ThaiKedmanee), "น้ำ ");
        assert_eq!(type_blind("ท่ี ", InputLayout::ThaiKedmanee), "ที่ ");
        // Right already, or not a word once fixed: left alone.
        assert_eq!(type_blind("แมว ", InputLayout::ThaiKedmanee), "แมว ");
    }

    #[test]
    fn capslock_left_on_by_accident_is_undone() {
        // Shift on the first letter means the typist wanted lower case after
        // it: CapsLock was on by accident. The word is fixed and CapsLock
        // turned off.
        let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::UsQwerty);
        e.caps = true;
        for c in "Hello".chars() {
            e.key(c);
        }
        assert_eq!(e.screen, "hELLO");
        e.boundary(' ');
        assert_eq!(e.screen, "Hello ");
        assert!(!e.caps);

        // Thai has no capitals: CapsLock on the Thai layout is always an
        // accident, and every key comes out shifted.
        let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::ThaiKedmanee);
        e.caps = true;
        for c in "l;ylfu".chars() {
            e.key(c);
        }
        assert_eq!(e.screen, "ศซํศโ๊");
        e.boundary(' ');
        assert_eq!(e.screen, "สวัสดี ");
        assert!(!e.caps);

        // Capitals typed on purpose stay.
        assert_eq!(type_with_caps("nasa "), "NASA ");
    }

    #[test]
    fn thai_typed_with_capslock_on_arrives_as_thai() {
        // CapsLock left on: the English layout shows `L;YLFU`, but the keys
        // are the ones for สวัสดี, and CapsLock is turned off for the next word.
        assert_eq!(type_with_caps("l;ylfu "), "สวัสดี ");
        assert_eq!(type_with_caps("l;ylfu 8iy[ "), "สวัสดี ครับ ");
        assert_eq!(type_with_caps("l;ylfu8iy[ "), "สวัสดีครับ ");
        assert_eq!(type_with_caps("giupo "), "เรียน ");
        assert_eq!(type_blind("นำ้ ", InputLayout::ThaiKedmanee), "น้ำ ");
    }

    #[test]
    fn english_typed_with_capslock_on_stays_as_shown() {
        assert_eq!(type_with_caps("hello world "), "HELLO WORLD ");
        assert_eq!(type_with_caps("select from "), "SELECT FROM ");
        // Converted mid-word, then put back at the space: the keys come back
        // as they were shown.
        let en = crate::dict::Dictionary::from_words(["log"]);
        let th = crate::dict::Dictionary::from_words(["พำสนเร", "พำสนเรือ"]);
        let mut e = Engine::new(&en, &th, InputLayout::UsQwerty);
        e.caps = true;
        for c in "relogin".chars() {
            e.key(c);
        }
        assert_eq!(e.screen, "พำสนเรื");
        e.boundary(' ');
        assert_eq!(e.screen, "RELOGIN ");
    }

    #[test]
    fn english_prefix_or_suffix_on_a_known_word_stays_english() {
        // Not in the dictionary, but a known word with a common prefix or
        // suffix: re + rise, multi + holes, re + sit.
        for word in ["rerise ", "multiholes ", "resit "] {
            assert_eq!(type_blind(word, InputLayout::UsQwerty), word);
        }
    }

    #[test]
    fn english_that_only_reads_as_short_thai_words_stays_english() {
        // Each of these reads, at some point mid-word, as nothing but known
        // Thai words of one or two letters (`reavi` = พำ + ฟ + อ + ร), and
        // used to be rewritten to Thai before the typist could see why.
        for word in ["reavik ", "demerest "] {
            assert_eq!(type_blind(word, InputLayout::UsQwerty), word);
        }
    }

    #[test]
    fn english_on_the_thai_layout_comes_back_at_space() {
        assert_eq!(
            type_blind("correct ", InputLayout::ThaiKedmanee),
            "correct "
        );
    }

    #[test]
    fn english_on_the_english_layout_is_untouched() {
        let text = "the quick frontend codebase middleware ";
        assert_eq!(type_blind(text, InputLayout::UsQwerty), text);
    }

    #[test]
    fn mixed_sentence_needs_no_manual_switch() {
        let text = "ระบบนี้ใช้ middleware สำหรับจัดการข้อมูล ";
        assert_eq!(type_blind(text, InputLayout::UsQwerty), text);
        let joined = "กินKFC ส่งไฟล์report ใช้API ";
        assert_eq!(type_blind(joined, InputLayout::UsQwerty), joined);
    }

    #[test]
    fn with_righttype_off_the_wrong_layout_stays_wrong() {
        let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::UsQwerty);
        e.enabled = false;
        for c in "สวัสดี".chars() {
            e.key(key_for(c).unwrap().0);
        }
        assert_eq!(e.screen, "l;ylfu");
    }

    /// Type keys (US names), with `<` meaning Backspace.
    fn keys(seq: &str) -> String {
        let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::UsQwerty);
        for c in seq.chars() {
            match c {
                '<' => e.backspace(),
                ' ' => e.boundary(' '),
                _ => e.key(c),
            }
        }
        e.screen
    }

    #[test]
    fn backspacing_back_into_a_thai_word_keeps_the_text_consistent() {
        // Whatever RightType decides, the screen after a Backspace must hold
        // either the raw keys or their Thai reading — never a mix of both.
        for (typed, raw, thai) in [
            ("l;ylfux<", "l;ylfu", "สวัสดี"),
            ("l;ylfu8iy[x<", "l;ylfu8iy[", "สวัสดีครับ"),
            ("mujouj1<", "mujouj", "ที่นี่"),
        ] {
            let got = keys(typed);
            assert!(got == raw || got == thai, "{typed:?} -> {got:?}");
        }
    }

    /// The physical keys that type `text` (Thai through Kedmanee, the rest as is).
    fn keys_of(text: &str) -> String {
        text.chars()
            .map(|c| key_for(c).map_or(c, |(k, _)| k))
            .collect()
    }

    #[test]
    fn random_typing_with_backspaces_never_mixes_keys_and_text() {
        // Keys that often spell Thai (home row, vowels, tone marks) mixed with
        // letters that pull toward English, plus Backspace (`<`).
        const ALPHABET: &[u8] = b"l;yfu8i[mjohkdrtgpbnvs<<";
        let mut state: u64 = 0x5eed_1234_abcd_ef01;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..3000 {
            let len = 3 + (next() % 12) as usize;
            let seq: String = (0..len)
                .map(|_| ALPHABET[(next() % ALPHABET.len() as u64) as usize] as char)
                .collect();
            // The keys the typist meant, after their own Backspaces.
            let mut intended = String::new();
            for c in seq.chars() {
                if c == '<' {
                    intended.pop();
                } else {
                    intended.push(c);
                }
            }
            let screen = keys(&format!("{seq} "));
            let word = screen.trim_end_matches(' ');
            assert_eq!(
                keys_of(word),
                intended,
                "round {round}: {seq:?} left {word:?} on screen"
            );
        }
    }

    #[test]
    fn random_multi_word_streams_keep_every_key() {
        // Whole streams: spaces, corrections at the boundary and the layout
        // switches that follow them. The screen may show any mix of raw and
        // converted words, but always exactly the keys that were pressed.
        const ALPHABET: &[u8] = b"l;yfu8i[mjohkdrtgpbnvsaec   <";
        let mut state: u64 = 0x0dd_ba11_c0ff_ee00;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..1500 {
            let len = 10 + (next() % 60) as usize;
            let seq: String = (0..len)
                .map(|_| ALPHABET[(next() % ALPHABET.len() as u64) as usize] as char)
                .collect();
            let mut intended = String::new();
            for c in seq.chars() {
                if c == '<' {
                    intended.pop();
                } else {
                    intended.push(c);
                }
            }
            let screen = keys(&format!("{seq} "));
            assert_eq!(
                keys_of(screen.trim_end_matches(' ')),
                intended.trim_end_matches(' '),
                "round {round}: {seq:?} left {screen:?}"
            );
        }
    }

    #[test]
    fn every_thai_character_used_in_prose_has_a_key() {
        for c in "กขฃคฅฆงจฉชซฌญฎฏฐฑฒณดตถทธนบปผฝพฟภมยรฤลฦวศษสหฬอฮะัาำิีึืุูเแโใไๅๆ็่้๊๋์".chars()
        {
            assert!(key_for(c).is_some(), "{c}");
        }
    }

    /// Type `seq` (US key names; `<` is Backspace, `\n` Enter) on the US
    /// layout, replaying each step's reported edit on a shell text box.
    /// Returns the engine's screen and the shell's, which must agree.
    fn typed_with_edits(text: &str, live: bool) -> (String, String) {
        replay(text, InputLayout::UsQwerty, live)
    }

    fn replay(text: &str, start: InputLayout, live: bool) -> (String, String) {
        let seq = keys_of(text);
        let mut e = Engine::new(dict::english(), dict::thai(), start);
        e.live = live;
        let mut shell = String::new();
        for c in seq.chars() {
            match c {
                '<' => e.backspace(),
                ' ' | '\n' => e.boundary(c),
                _ => e.key(c),
            }
            let edit = e.take_edit();
            for _ in 0..edit.backspaces {
                shell.pop();
            }
            shell.push_str(&edit.insert);
            if !edit.consumed {
                // The key the shell delivers itself: what the engine's screen
                // has after the edit beyond the shell's text.
                let rest = e.screen.strip_prefix(shell.as_str()).unwrap_or("");
                if c == '<' && rest.is_empty() {
                    shell.pop();
                }
                assert!(rest.chars().count() <= 1, "{rest:?} after {c:?} of {seq:?}");
                shell.push_str(rest);
            }
            assert_eq!(shell, e.screen, "after {c:?} of {seq:?} (live {live})");
        }
        (e.screen, shell)
    }

    #[test]
    fn a_short_thai_word_before_a_thai_word_is_read_as_thai() {
        for live in [true, false] {
            // `df` alone is too little; `ปุ่มสีแดง` (ปุ่มสีแดง) proves the layout.
            let (screen, shell) = typed_with_edits("df ปุ่มสีแดง ", live);
            assert_eq!(screen, "กด ปุ่มสีแดง ", "live {live}");
            assert_eq!(shell, screen);
            // Keys that are Thai letters but not ASCII letters.
            let (screen, _) = typed_with_edits(".0 เย็น ", live);
            assert_eq!(screen, "ใจ เย็น ", "live {live}");
        }
    }

    #[test]
    fn the_look_back_reports_one_edit_covering_both_words() {
        let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::UsQwerty);
        e.live = false;
        for c in keys_of("df ปุ่มสีแดง").chars() {
            if c == ' ' {
                e.boundary(' ');
            } else {
                e.key(c);
            }
            let _ = e.take_edit();
        }
        e.boundary(' ');
        let edit = e.take_edit();
        // `df ` + the raw keys of the second word are replaced, boundary included.
        assert_eq!(edit.backspaces, keys_of("df ปุ่มสีแดง").chars().count());
        assert_eq!(edit.insert, "กด ปุ่มสีแดง ");
        assert!(edit.consumed);
        assert_eq!(e.screen, "กด ปุ่มสีแดง ");
    }

    #[test]
    fn the_look_back_leaves_abbreviations_and_old_words_alone() {
        for live in [true, false] {
            // A real abbreviation (keep-list), a frequent English word, a
            // tech-style command: the Thai word after them does not change them.
            for first in ["gdp", "spf", "ivf", "ok", "so", "id", "cfo"] {
                let (screen, _) = typed_with_edits(&format!("{first} ปุ่มสีแดง "), live);
                assert!(
                    screen.starts_with(&format!("{first} ปุ่ม")),
                    "{first} (live {live}): {screen:?}"
                );
            }
            // Enter between the two words: no look-back.
            let (screen, _) = typed_with_edits("df\nปุ่มสีแดง ", live);
            assert_eq!(screen, "df\nปุ่มสีแดง ", "live {live}");
            // Two words back: only the word right before is ever read.
            let (screen, _) = typed_with_edits("df ok ปุ่มสีแดง ", live);
            assert_eq!(screen, "df ok ปุ่มสีแดง ", "live {live}");
            // Two spaces are not one plain space.
            let (screen, _) = typed_with_edits("df  ปุ่มสีแดง ", live);
            assert_eq!(screen, "df  ปุ่มสีแดง ", "live {live}");
            // The typist edited between the words.
            let (screen, _) = typed_with_edits("df <ปุ่มสีแดง ", live);
            assert!(screen.starts_with("df"), "live {live}: {screen:?}");
            assert!(!screen.starts_with("กด"), "live {live}: {screen:?}");
        }
    }

    #[test]
    fn the_short_word_after_a_converted_number_is_read_as_thai() {
        for live in [true, false] {
            for (text, want) in [
                // Two-key number, then a two-letter Thai word (ปี), then more Thai.
                ("พี่ชายอายุ 30 ปี ", "พี่ชายอายุ 30 ปี "),
                // The abbreviation น. (Kedmanee's period is the `"` key); the
                // layout is Thai again after it, so the next word needs no help.
                ("เวลา 08:30 o\" ถึงที่หมาย ", "เวลา 08:30 น. ถึงที่หมาย "),
                ("นัด 14.30 o\" นะ ", "นัด 14.30 น. นะ "),
            ] {
                let (screen, shell) = replay(text, InputLayout::ThaiKedmanee, live);
                assert_eq!(screen, want, "{text:?} (live {live})");
                assert_eq!(shell, screen, "{text:?} (live {live})");
            }
        }
    }

    #[test]
    fn the_reading_after_a_number_is_one_edit_over_the_word() {
        let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::ThaiKedmanee);
        for c in keys_of("อายุ 30 ").chars() {
            if c == ' ' {
                e.boundary(' ');
            } else {
                e.key(c);
            }
            let _ = e.take_edit();
        }
        assert_eq!(e.screen, "อายุ 30 ");
        assert_eq!(e.layout(), InputLayout::UsQwerty);
        e.key('x');
        e.key('u');
        let _ = e.take_edit();
        e.boundary(' ');
        let edit = e.take_edit();
        // The keys `xu` and nothing else are replaced; the Space is consumed
        // and re-sent after the reading.
        assert_eq!((edit.backspaces, edit.insert.as_str(), edit.consumed), (2, "ปี ", true));
        assert_eq!(e.screen, "อายุ 30 ปี ");
        assert_eq!(e.layout(), InputLayout::ThaiKedmanee);
    }

    #[test]
    fn the_word_after_a_number_stays_when_it_may_be_english_or_is_not_next() {
        for live in [true, false] {
            for text in [
                // English words, also those whose keys spell a Thai word.
                "ใช้เวลา 30 min ",
                "ได้ 100 ok ",
                "พนักงาน 30 it ",
                "ผลการแข่งขัน 21 vs 18 ",
                "ครีมกันแดด 50 spf ",
                // Only the word directly after the number is read.
                "อายุ 30 min xu ",
            ] {
                let (screen, shell) = replay(text, InputLayout::ThaiKedmanee, live);
                assert_eq!(shell, screen, "{text:?} (live {live})");
                assert!(!screen.contains("ปี"), "{text:?} (live {live}): {screen:?}");
            }
            // A number the typist wrote as digits on the English layout is not
            // one RightType converted.
            let (screen, _) = replay("age 30 xu ", InputLayout::UsQwerty, live);
            assert_eq!(screen, "age 30 xu ", "live {live}");
            // Enter, two spaces, a click: the number is no longer right before.
            for text in ["อายุ 30
xu ", "อายุ 30  xu "] {
                let (screen, _) = replay(text, InputLayout::ThaiKedmanee, live);
                assert!(!screen.contains("ปี"), "{text:?} (live {live}): {screen:?}");
            }
            let mut e = Engine::new(dict::english(), dict::thai(), InputLayout::ThaiKedmanee);
            e.live = live;
            for c in keys_of("อายุ 30 ").chars() {
                if c == ' ' {
                    e.boundary(' ');
                } else {
                    e.key(c);
                }
            }
            e.caret_moved();
            e.key('x');
            e.key('u');
            e.boundary(' ');
            assert!(e.screen.ends_with(" xu "), "{:?}", e.screen);
        }
    }

    #[test]
    fn contextual_edits_are_reported_by_take_edit() {
        // The fixed-phrase reading edits through the same path as every other,
        // so the reported edits always rebuild the screen.
        for live in [true, false] {
            for (text, start) in [
                ("in vitro ", InputLayout::ThaiKedmanee),
                ("ค่า หก ", InputLayout::UsQwerty),
            ] {
                let (screen, shell) = replay(text, start, live);
                assert_eq!(screen, shell, "{text:?} (live {live})");
            }
        }
    }

    fn typed_on_thai(text: &str) -> Engine<'static> {
        let mut engine = Engine::new(
            crate::dict::english(),
            crate::dict::thai(),
            InputLayout::ThaiKedmanee,
        );
        for key in text.chars() {
            engine.key(key);
        }
        engine.boundary(' ');
        engine
    }

    #[test]
    fn a_name_typed_on_the_thai_keyboard_comes_back_as_english() {
        let engine = typed_on_thai("user_profile_id");
        assert_eq!(engine.screen, "user_profile_id ");
        assert!(engine.offered.is_empty());
    }

    #[test]
    fn an_unsure_name_is_offered_not_written() {
        let engine = typed_on_thai("cfg_xyz2");
        assert_eq!(engine.screen, en_to_th("cfg_xyz2") + " ");
        assert_eq!(engine.offered, ["cfg_xyz2"]);
    }

    /// `text` typed on its own physical keys, never switching layout by hand.
    fn blind(text: &str, start: InputLayout) -> Engine<'static> {
        let mut e = Engine::new(crate::dict::english(), crate::dict::thai(), start);
        for c in text.chars() {
            if c == ' ' {
                e.boundary(c);
            } else {
                let (key, _) = key_for(c).expect("typeable");
                e.key(key);
            }
        }
        e
    }

    #[test]
    fn a_keep_list_word_before_thai_is_offered_not_converted() {
        let mut e = blind("sd ล้มเมื่อเช้านี้ ", InputLayout::UsQwerty);
        // Left as typed: only the second word is Thai.
        assert_eq!(e.screen, "sd ล้มเมื่อเช้านี้ ");
        assert_eq!(e.offer(), Some(("sd".to_owned(), "หก".to_owned())));
        e.accept_offer();
        assert_eq!(e.screen, "หก ล้มเมื่อเช้านี้ ");
        assert_eq!(e.offer(), None);
    }

    #[test]
    fn ok_typed_on_the_thai_layout_after_thai_is_offered_back_as_english() {
        for (text, thai) in [
            ("โอเค ok ตามนั้นเลยครับ ", "โอเค นา ตามนั้นเลยครับ "),
            ("ทีม it ช่วยแก้ให้แล้วครับ ", "ทีม ระ ช่วยแก้ให้แล้วครับ "),
        ] {
            let mut e = blind(text, InputLayout::UsQwerty);
            assert_eq!(e.screen, thai);
            assert!(e.offer().is_some(), "{text}");
            // The typist went on after it: the later text is kept.
            e.accept_offer();
            assert_eq!(e.screen, text);
        }
    }

    #[test]
    fn a_lone_digit_key_between_words_is_offered_as_the_digit() {
        let mut e = blind("ลูกอายุ 3 ขวบแล้ว ", InputLayout::ThaiKedmanee);
        assert_eq!(e.screen, "ลูกอายุ - ขวบแล้ว ");
        assert_eq!(e.offer(), Some(("-".to_owned(), "3".to_owned())));
        e.accept_offer();
        assert_eq!(e.screen, "ลูกอายุ 3 ขวบแล้ว ");
        // Two of them: the newest is taken first, then the one before it.
        let mut e = blind("ซื้อ 3 แถม 1 ", InputLayout::ThaiKedmanee);
        assert_eq!(e.screen, "ซื้อ - แถม ๅ ");
        assert_eq!(e.offer().map(|o| o.1), Some("1".to_owned()));
        e.accept_offer();
        e.accept_offer();
        assert_eq!(e.screen, "ซื้อ 3 แถม 1 ");
        // The parentheses a Thai word was typed between.
        let mut e = blind("ใช้ยา (วันละสองครั้ง) ", InputLayout::ThaiKedmanee);
        assert_eq!(e.offer().map(|o| o.1), Some("(วันละสองครั้ง)".to_owned()));
        e.accept_offer();
        assert_eq!(e.screen, "ใช้ยา (วันละสองครั้ง) ");
    }

    #[test]
    fn no_offer_for_a_frequent_english_word_before_english() {
        for text in ["the dog barks ", "so the dog ", "ok that works ", "it is here "] {
            let e = blind(text, InputLayout::UsQwerty);
            assert_eq!(e.screen, text);
            assert_eq!(e.offer(), None, "{text}");
        }
        // Nor before Thai: a frequent English word stays English, unoffered.
        for first in ["so", "it", "ok"] {
            let e = blind(&format!("{first} ปุ่มสีแดง "), InputLayout::UsQwerty);
            assert!(e.screen.starts_with(&format!("{first} ปุ่ม")), "{first}");
            assert_eq!(e.offer(), None, "{first}");
        }
    }

    #[test]
    fn offers_never_change_the_text_and_are_dropped_when_the_caret_moves() {
        for text in ["sd ล้มเมื่อเช้านี้ ", "โอเค ok ตามนั้นเลยครับ "] {
            let on = blind(text, InputLayout::UsQwerty);
            let mut off = Engine::new(
                crate::dict::english(),
                crate::dict::thai(),
                InputLayout::UsQwerty,
            );
            off.holds_offers = false;
            for c in text.chars() {
                if c == ' ' {
                    off.boundary(c);
                } else {
                    off.key(key_for(c).unwrap().0);
                }
            }
            assert_eq!(on.screen, off.screen);
            assert!(on.offer().is_some());
            assert!(off.offer().is_none());
        }
        let mut e = blind("sd ล้มเมื่อเช้านี้ ", InputLayout::UsQwerty);
        e.caret_moved();
        assert_eq!(e.offer(), None);
    }

    #[test]
    fn a_digit_key_with_nothing_before_it_is_not_offered() {
        let e = blind("3 ขวบ ", InputLayout::ThaiKedmanee);
        assert_eq!(e.offer(), None);
    }
}
