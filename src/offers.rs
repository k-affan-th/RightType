//! Held offers (2.7.0, spec 6.2): a Suggest-mode hint outlives its four-second
//! Tab window. Up to three are kept, newest first, for two minutes; the Accept
//! hotkey takes the newest later, even after the typist kept typing.
//!
//! Pure logic, no OS calls: the keyboard hook owns the queue and does the
//! editing. Every offer is zeroized when dropped.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use zeroize::Zeroize;

/// How many offers are kept (the newest).
pub const MAX_HELD: usize = 3;

/// How long an offer is kept.
pub const HELD_FOR: Duration = Duration::from_secs(120);

/// A wrong-layout word offered as `corrected`, still on screen as `original`.
#[derive(Debug)]
pub struct Offer {
    /// The word as it is on screen.
    pub original: String,
    /// What taking the offer writes.
    pub corrected: String,
    /// When it was made.
    pub at: Instant,
    /// The window it was made in.
    pub hwnd: isize,
    /// The focus generation it was made in (a new field is a new generation).
    pub generation: u64,
    /// A word typed with CapsLock on by accident: taking it also turns
    /// CapsLock off.
    pub caps: bool,
    /// The key that ended the word (it is on screen right after it).
    pub boundary_vk: u16,
    /// Characters on screen after the word, the key that ended it included.
    pub after: usize,
    /// What `after` was when the offer was made: Tab takes the offer only
    /// while nothing was typed since (`after == made_after`).
    pub made_after: usize,
    /// Whether Tab may take it. An offer that can be a real key of the
    /// typist's (a dash, a slash, a digit key) is taken by the Accept hotkey
    /// only: a Tab typed to move to the next cell must stay a Tab.
    pub tab: bool,
}

impl Offer {
    /// An offer made now, with the boundary key as its only text after it.
    pub fn new(
        original: impl Into<String>,
        corrected: impl Into<String>,
        hwnd: isize,
        generation: u64,
    ) -> Self {
        Self {
            original: original.into(),
            corrected: corrected.into(),
            at: Instant::now(),
            hwnd,
            generation,
            caps: false,
            boundary_vk: 0,
            after: 1,
            made_after: 1,
            tab: true,
        }
    }

    /// Taken by the Accept hotkey only, never by Tab.
    pub fn hotkey_only(mut self) -> Self {
        self.tab = false;
        self
    }

    /// Whether the Tab key, pressed now, takes this offer: it allows Tab,
    /// the window is still open, and nothing was typed since it was made.
    /// (The caller also checks the window and field it was made in.)
    pub fn tab_takes(&self, window: Duration) -> bool {
        self.tab && self.at.elapsed() < window && self.after == self.made_after
    }

    /// An offer for a word before the one just ended: `after` characters
    /// follow it (the word after it, the space between and the key that ended
    /// that word).
    pub fn for_earlier_word(mut self, after: usize) -> Self {
        self.after = after;
        self.made_after = after;
        self
    }
}

impl Drop for Offer {
    fn drop(&mut self) {
        self.original.zeroize();
        self.corrected.zeroize();
    }
}

/// The held offers, newest first.
#[derive(Debug, Default)]
pub struct OfferQueue {
    held: VecDeque<Offer>,
}

impl OfferQueue {
    pub const fn new() -> Self {
        Self {
            held: VecDeque::new(),
        }
    }

    /// Hold `offer` as the newest; the oldest beyond [`MAX_HELD`] is dropped.
    pub fn push(&mut self, offer: Offer) {
        self.held.push_front(offer);
        self.held.truncate(MAX_HELD);
    }

    pub fn newest(&self) -> Option<&Offer> {
        self.held.front()
    }

    pub fn take_newest(&mut self) -> Option<Offer> {
        self.held.pop_front()
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }

    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Drop the offers older than [`HELD_FOR`].
    pub fn expire(&mut self, now: Instant) {
        self.held
            .retain(|o| now.saturating_duration_since(o.at) < HELD_FOR);
    }

    /// A character, a space, Enter or Tab went in after every held word.
    pub fn typed(&mut self) {
        for o in &mut self.held {
            o.after += 1;
        }
    }

    /// Backspace: an offer whose word it would reach is ended, the others
    /// have one character less after them.
    pub fn backspaced(&mut self) {
        self.held.retain(|o| o.after > 0);
        for o in &mut self.held {
            o.after -= 1;
        }
    }

    /// The newest offer was taken and its text changed length by `delta`:
    /// what is on screen after the older words moved with it.
    pub fn shift_after(&mut self, delta: isize) {
        for o in &mut self.held {
            o.after = o.after.saturating_add_signed(delta);
        }
    }
}

/// How to take `offer` when `typed_after` (the boundary key and everything
/// typed since) is on screen after the word: delete the word and what
/// followed, and write the corrected word and what followed again. Returns the
/// number of backspaces and the text. `None` when the word and its tail no
/// longer fit what the hook keeps before the caret ([`crate::ghost::TAIL`]).
pub fn retype_plan(offer: &Offer, typed_after: &str) -> Option<(usize, String)> {
    let word = offer.original.chars().count();
    let after = typed_after.chars().count();
    if word == 0 || after > crate::ghost::TAIL.saturating_sub(word) {
        return None;
    }
    let mut text = String::with_capacity(offer.corrected.len() + typed_after.len());
    text.push_str(&offer.corrected);
    text.push_str(typed_after);
    Some((word + after, text))
}

/// A character that is part of a word: a letter or digit, or a mark that
/// joins the letter before it (Thai vowel and tone marks, combining accents).
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            c,
            '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' | '\u{0300}'..='\u{036F}'
        )
}

/// Which place of `word` in `text` an offer was made for, counted the way
/// UI Automation's `FindText` counts them (each search starts where the last
/// hit ended, so hits never overlap; `select_in_field(word, nth)` takes this
/// number). The place is the last one that is a whole word (no letter or
/// mark against an edge that is itself a letter) and has exactly `after`
/// characters after it, as the offer's own place had. `None` when there is
/// no such place: the offer is then dropped.
pub fn find_place(text: &str, word: &str, after: usize) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let first_word = word.chars().next().is_some_and(is_word_char);
    let last_word = word.chars().next_back().is_some_and(is_word_char);
    let mut found = None;
    for (nth, (at, hit)) in text.match_indices(word).enumerate() {
        let before = text[..at].chars().next_back();
        let rest = &text[at + hit.len()..];
        let whole = !(first_word && before.is_some_and(is_word_char))
            && !(last_word && rest.chars().next().is_some_and(is_word_char));
        if whole {
            found = Some((nth, rest.chars().count()));
        }
    }
    found
        .filter(|&(_, following)| following == after)
        .map(|(nth, _)| nth)
}

/// What the manual worker did when it took an offer, handed back to the hook
/// thread together with where it was queued. Wiped when dropped.
pub struct WorkerTook {
    pub original: zeroize::Zeroizing<String>,
    pub corrected: zeroize::Zeroizing<String>,
    /// The text after the word, when it was rewritten with it (Undo).
    pub retyped_after: Option<zeroize::Zeroizing<String>>,
    /// The window and focus generation the take was queued in.
    pub hwnd: isize,
    pub generation: u64,
}

/// What of a finished take still applies where the hook is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplyPlan {
    /// The count and learning: they happened, wherever the focus is now.
    pub count: bool,
    /// The older offers' places, Undo and the keyboard language: only for the
    /// field the take was made in.
    pub here: bool,
    /// Set Undo for it: only in the field it was made in, and only if no key
    /// was typed again after it (the record would count from the wrong end).
    pub undo: bool,
}

/// Decide what applies for `took`, given the window and focus generation now.
pub fn apply_plan(took: &WorkerTook, now: (isize, u64), keys_in_play: bool) -> ApplyPlan {
    let here = (took.hwnd, took.generation) == now;
    ApplyPlan {
        count: true,
        here,
        undo: here && !keys_in_play,
    }
}

/// How long keys are held while an offer is being taken.
pub const HOLD_LONGEST: Duration = Duration::from_millis(1600);

/// How many keys are held before the hold is given up (the take is abandoned
/// and the keys are typed again while more may still arrive).
pub const HOLD_KEYS: usize = 64;

/// Most keys a hold keeps at all; past it a key goes straight on.
pub const HOLD_HARD_CAP: usize = 256;

/// Modifier state of a key event, as a bit set.
pub const MOD_CTRL: u8 = 1;
pub const MOD_ALT: u8 = 2;
pub const MOD_SHIFT: u8 = 4;
pub const MOD_WIN: u8 = 8;

/// A key the typist pressed while an offer was being taken, kept to be typed
/// after the edit, in the order it came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeldKey {
    /// A character, resolved when it was pressed (with the Shift and CapsLock
    /// it was pressed with, on the keyboard it was typed on): typed again as
    /// that character, with no Shift events.
    Char(char),
    /// A key event as it came (a chord, or a key that makes no character).
    /// `mods` is what was held with it; typing it again presses them around
    /// it. `chord`: pressed with Ctrl, Alt or Win.
    Raw {
        vk: u16,
        scan: u16,
        extended: bool,
        up: bool,
        chord: bool,
        mods: u8,
    },
}

/// Shift, Ctrl, Alt and Win keys (either side). They are never held.
pub fn is_modifier_vk(vk: u16) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0xA0..=0xA5 | 0x5B | 0x5C)
}

/// What to keep of a key event during a hold, if anything. A lone modifier
/// passes (it is never held or typed again: a held Shift would not shape the
/// characters pressed meanwhile, which are resolved when pressed). `ch` is
/// the character the key makes now, when it makes one. The release of a key
/// is kept only if its press was (the caller checks `has_down`).
pub fn to_held(
    vk: u16,
    scan: u16,
    extended: bool,
    up: bool,
    mods: u8,
    ch: Option<char>,
) -> Option<HeldKey> {
    if is_modifier_vk(vk) {
        return None;
    }
    let chord = mods & (MOD_CTRL | MOD_ALT | MOD_WIN) != 0;
    if !up && !chord {
        if let Some(c) = ch {
            return Some(HeldKey::Char(c));
        }
    }
    Some(HeldKey::Raw {
        vk,
        scan,
        extended,
        up,
        chord: chord && !up,
        mods,
    })
}

/// What to do with the key just offered to a [`KeyHold`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldVerdict {
    /// Kept: the hook swallows it.
    Held,
    /// The hold is over (or full): the key goes on to the app.
    Release,
}

/// The keys held while an offer is being taken (pure: no clock of its own, no
/// OS). One hold is one take: its `id` is the take's, and only that take's
/// guard, worker and replay act on it. The hook owns at most one and never
/// waits on it.
#[derive(Debug)]
pub struct KeyHold {
    id: u64,
    begun: Instant,
    held: Vec<HeldKey>,
    abandoned: bool,
    had_keys: bool,
    replaying: bool,
    finished: bool,
}

impl Drop for KeyHold {
    fn drop(&mut self) {
        for k in &mut self.held {
            if let HeldKey::Char(c) = k {
                *c = '\0';
            }
        }
        self.held.clear();
    }
}

impl KeyHold {
    pub fn new(id: u64, now: Instant) -> Self {
        Self {
            id,
            begun: now,
            held: Vec::new(),
            abandoned: false,
            had_keys: false,
            replaying: false,
            finished: false,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// The hold has lasted [`HOLD_LONGEST`].
    pub fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.begun) >= HOLD_LONGEST
    }

    /// The keys have been typed again for twice [`HOLD_LONGEST`] and it is not
    /// over: the typing again is stuck (the hook ends the hold).
    pub fn stuck(&self, now: Instant) -> bool {
        self.replaying && now.saturating_duration_since(self.begun) >= HOLD_LONGEST * 2
    }

    /// Time is up, or [`HOLD_KEYS`] are held: the keys must be typed again now.
    pub fn overdue(&self, now: Instant) -> bool {
        self.expired(now) || self.held.len() >= HOLD_KEYS
    }

    /// Keep a key. A hold that is over (finished) or full gives it back
    /// (`Release`). Past [`HOLD_LONGEST`] or [`HOLD_KEYS`], or for a chord,
    /// the take is abandoned; the key is kept, in its place.
    pub fn push(&mut self, key: HeldKey, now: Instant) -> HoldVerdict {
        if self.finished || self.held.len() >= HOLD_HARD_CAP {
            return HoldVerdict::Release;
        }
        if self.overdue(now) || matches!(key, HeldKey::Raw { chord: true, .. }) {
            self.abandoned = true;
        }
        self.held.push(key);
        self.had_keys = true;
        HoldVerdict::Held
    }

    /// The last held event of `vk` is a key-down (its release must follow it).
    pub fn has_down(&self, vk: u16) -> bool {
        self.held
            .iter()
            .rev()
            .find_map(|k| match k {
                HeldKey::Raw { vk: v, up, .. } if *v == vk => Some(!*up),
                _ => None,
            })
            .unwrap_or(false)
    }

    /// Give the take up (the worker stops at its next step).
    pub fn abandon(&mut self) {
        self.abandoned = true;
    }

    pub fn is_abandoned(&self) -> bool {
        self.abandoned
    }

    /// Some key was held during this take (even if typed again already).
    pub fn had_keys(&self) -> bool {
        self.had_keys
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Claim the typing again of the held keys: true once.
    pub fn start_replay(&mut self) -> bool {
        !std::mem::replace(&mut self.replaying, true)
    }

    pub fn is_replaying(&self) -> bool {
        self.replaying
    }

    /// The held keys, in the order they came; none are left.
    pub fn drain(&mut self) -> Vec<HeldKey> {
        std::mem::take(&mut self.held)
    }

    /// If nothing is held, end the hold, at once, so that a key can neither be
    /// lost between the last drain and the end nor overtake a held one: true
    /// when it ended. (Call with the hold's lock held, drop the hold after.)
    pub fn finish_if_empty(&mut self) -> bool {
        if self.held.is_empty() {
            self.finished = true;
        }
        self.finished
    }
}

/// Tags the key events the replay types again (not Unicode packets, which
/// carry the hook's own tag): the hook handles them like the typist's own.
pub const HOLD_REPLAY_TAG: usize = 0x5254_5951;

/// Whether a key event was typed by RightType itself (`inject_tag` is the
/// hook's tag): never held again, so a replay cannot be held and typed twice.
pub fn is_own_replay(tag: usize, inject_tag: usize) -> bool {
    tag == inject_tag || tag == HOLD_REPLAY_TAG
}

/// One event of the typing again of held keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayEvent {
    /// A character as that character (Unicode), down or up.
    Unicode { ch: char, up: bool },
    /// A key event.
    Key {
        vk: u16,
        scan: u16,
        extended: bool,
        up: bool,
    },
    /// A modifier the replay itself presses or releases.
    Mod { vk: u16, up: bool },
}

fn mod_vks(mods: u8) -> impl Iterator<Item = u16> {
    [
        (MOD_CTRL, 0x11u16),
        (MOD_ALT, 0x12),
        (MOD_SHIFT, 0x10),
        (MOD_WIN, 0x5B),
    ]
    .into_iter()
    .filter(move |(bit, _)| mods & bit != 0)
    .map(|(_, vk)| vk)
}

/// The events that type `held` again, in order. Balanced by construction: a
/// modifier is pressed (if the replay has not pressed it) before a key that was
/// pressed with it, and every modifier the replay pressed is released, once,
/// right after the release of the last key down it was pressed for, or at the
/// end if that key never came up (the typist still holds it: its release
/// arrives live). A modifier release the replay did not press is never sent
/// (the typist's own releases pass live).
pub fn replay_events(held: &[HeldKey]) -> Vec<ReplayEvent> {
    let mut out = Vec::new();
    let mut pressed: Vec<u16> = Vec::new();
    let mut open: Vec<u16> = Vec::new();
    let release = |pressed: &mut Vec<u16>, out: &mut Vec<ReplayEvent>| {
        for vk in pressed.drain(..).rev() {
            out.push(ReplayEvent::Mod { vk, up: true });
        }
    };
    for key in held {
        match key {
            HeldKey::Char(c) => {
                out.push(ReplayEvent::Unicode { ch: *c, up: false });
                out.push(ReplayEvent::Unicode { ch: *c, up: true });
            }
            HeldKey::Raw {
                vk,
                scan,
                extended,
                up: false,
                mods,
                ..
            } => {
                for m in mod_vks(*mods) {
                    if !pressed.contains(&m) {
                        pressed.push(m);
                        out.push(ReplayEvent::Mod { vk: m, up: false });
                    }
                }
                open.push(*vk);
                out.push(ReplayEvent::Key {
                    vk: *vk,
                    scan: *scan,
                    extended: *extended,
                    up: false,
                });
            }
            HeldKey::Raw {
                vk,
                scan,
                extended,
                up: true,
                ..
            } => {
                out.push(ReplayEvent::Key {
                    vk: *vk,
                    scan: *scan,
                    extended: *extended,
                    up: true,
                });
                if let Some(at) = open.iter().rposition(|v| v == vk) {
                    open.remove(at);
                }
                if open.is_empty() {
                    release(&mut pressed, &mut out);
                }
            }
        }
    }
    release(&mut pressed, &mut out);
    out
}

/// What the hook knows of the hold when it decides about Undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldState {
    Off,
    On { had_keys: bool },
    /// The lock was busy: the safe answer is "keys are in play".
    Busy,
}

/// Whether keys were (or are being) typed again around a take: no Undo then.
pub fn keys_in_play(replayed: bool, hold: HoldState) -> bool {
    replayed
        || match hold {
            HoldState::Off => false,
            HoldState::On { had_keys } => had_keys,
            HoldState::Busy => true,
        }
}

/// What dropping a take's guard calls for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardDrop {
    /// Not this take's hold (it ended, or a later take's): nothing.
    Nothing,
    /// Nothing was held: the hold is simply over.
    Ended,
    /// Keys are held: start typing them again (once).
    Replay,
}

/// The one hold of the hook, with the take ids: pure, so the rules a stale
/// guard, worker or replay must keep are tested without any OS.
#[derive(Debug)]
pub struct HoldSlot {
    hold: Option<KeyHold>,
    next_id: u64,
}

impl HoldSlot {
    pub const fn new() -> Self {
        Self {
            hold: None,
            next_id: 1,
        }
    }

    /// Start a take's hold; its id. `None` while a hold exists (a take is in
    /// flight, or its keys are still being typed again).
    pub fn begin(&mut self, now: Instant) -> Option<u64> {
        if self.hold.is_some() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.hold = Some(KeyHold::new(id, now));
        Some(id)
    }

    pub fn hold(&self) -> Option<&KeyHold> {
        self.hold.as_ref()
    }

    pub fn hold_mut(&mut self) -> Option<&mut KeyHold> {
        self.hold.as_mut()
    }

    pub fn is_on(&self) -> bool {
        self.hold.is_some()
    }

    /// Take `id` must stop (given up, its hold ended, or another take's).
    pub fn abandoned(&self, id: u64) -> bool {
        abandoned_for(self.hold.as_ref(), id)
    }

    pub fn state(&self) -> HoldState {
        match &self.hold {
            None => HoldState::Off,
            Some(h) => HoldState::On {
                had_keys: h.had_keys(),
            },
        }
    }

    /// The guard of take `id` was dropped.
    pub fn guard_dropped(&mut self, id: u64) -> GuardDrop {
        let Some(hold) = self.hold.as_mut().filter(|h| h.id() == id) else {
            return GuardDrop::Nothing;
        };
        if hold.is_empty() && !hold.is_replaying() {
            hold.finish_if_empty();
            self.hold = None;
            GuardDrop::Ended
        } else if hold.start_replay() {
            GuardDrop::Replay
        } else {
            GuardDrop::Nothing
        }
    }

    /// The replay of `id` asks for what to type: the held keys, or `None` when
    /// the hold is over (it ended just now, nothing being left, or it is not
    /// `id`'s).
    pub fn next_to_type(&mut self, id: u64) -> Option<Vec<HeldKey>> {
        let hold = self.hold.as_mut().filter(|h| h.id() == id)?;
        let keys = hold.drain();
        if keys.is_empty() && hold.finish_if_empty() {
            self.hold = None;
            return None;
        }
        Some(keys)
    }

    /// End `id`'s hold, whatever is left (a replay that stopped, a hold that
    /// has been replaying far too long). Another take's hold is left alone.
    pub fn end(&mut self, id: u64) {
        if self.hold.as_ref().is_some_and(|h| h.id() == id) {
            self.hold = None;
        }
    }
}

impl Default for HoldSlot {
    fn default() -> Self {
        Self::new()
    }
}

/// A take's guard may act on `hold` only if it is that take's own hold.
pub fn owns(hold: Option<&KeyHold>, id: u64) -> bool {
    hold.is_some_and(|h| h.id() == id)
}

/// Whether the take `id` must stop: given up, or its hold is gone or another
/// take's (the hook ended it, or a later take began).
pub fn abandoned_for(hold: Option<&KeyHold>, id: u64) -> bool {
    match hold {
        Some(h) if h.id() == id => h.is_abandoned(),
        _ => true,
    }
}

/// The kinds of offer that can ask for the one pill, most important first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OfferKind {
    Snippet,
    /// A symbol for what was typed (`->` for an arrow).
    Symbol,
    /// The word as meant on the other layout.
    WrongLayout,
    RememberedLine,
    LongWord,
}

/// Which of the offers asking for the pill shows: one at a time, in the order
/// snippet, symbol, wrong layout, remembered line, long word.
pub fn winner(asking: &[OfferKind]) -> Option<OfferKind> {
    asking.iter().copied().min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn took(hwnd: isize, generation: u64, tag: &str) -> WorkerTook {
        WorkerTook {
            original: zeroize::Zeroizing::new(tag.into()),
            corrected: zeroize::Zeroizing::new("c".into()),
            retyped_after: None,
            hwnd,
            generation,
        }
    }

    #[test]
    fn a_take_from_another_field_counts_but_does_not_touch_this_one() {
        let t = took(10, 3, "a");
        let plan = |here| ApplyPlan { count: true, here, undo: here };
        assert_eq!(apply_plan(&t, (10, 3), false), plan(true));
        assert_eq!(apply_plan(&t, (10, 4), false), plan(false));
        assert_eq!(apply_plan(&t, (11, 3), false), plan(false));
    }

    /// What the hook does with a finished take, as a list of effects.
    fn effects(took: &WorkerTook, now: (isize, u64)) -> Vec<String> {
        let plan = apply_plan(took, now, false);
        let mut out = Vec::new();
        if plan.count {
            out.push(format!("count {}", *took.original));
        }
        if plan.here {
            out.push(format!("here {}", *took.original));
        }
        out
    }

    #[test]
    fn two_finished_takes_apply_in_order_and_each_in_its_own_field() {
        let first = took(1, 1, "first");
        let second = took(2, 7, "second");
        let now = (2, 7);
        let all: Vec<String> = [&first, &second]
            .iter()
            .flat_map(|t| effects(t, now))
            .collect();
        // Both are counted, in order; only the second was made where we are.
        assert_eq!(all, ["count first", "count second", "here second"]);
    }

    fn ch(c: char) -> HeldKey {
        HeldKey::Char(c)
    }

    fn raw(vk: u16, up: bool, chord: bool) -> HeldKey {
        HeldKey::Raw {
            vk,
            scan: 0,
            extended: false,
            up,
            chord,
            mods: 0,
        }
    }

    fn hold(t0: Instant) -> KeyHold {
        KeyHold::new(1, t0)
    }

    #[test]
    fn a_hold_keeps_keys_in_order_and_drains_them() {
        let t0 = Instant::now();
        let mut hold = hold(t0);
        assert!(hold.is_empty());
        for c in ['a', 'b', 'c'] {
            assert_eq!(hold.push(ch(c), t0), HoldVerdict::Held);
        }
        assert_eq!(hold.drain(), vec![ch('a'), ch('b'), ch('c')]);
        assert!(hold.is_empty() && !hold.is_abandoned() && hold.had_keys());
    }

    #[test]
    fn the_65th_key_is_kept_in_order_and_the_take_is_abandoned() {
        let t0 = Instant::now();
        let mut hold = hold(t0);
        for i in 0..HOLD_KEYS {
            let c = char::from_u32('A' as u32 + i as u32).unwrap();
            assert_eq!(hold.push(ch(c), t0), HoldVerdict::Held, "key {i}");
        }
        assert!(!hold.is_abandoned());
        assert!(hold.overdue(t0), "64 held: type them again now");
        assert_eq!(hold.push(ch('z'), t0), HoldVerdict::Held);
        assert!(hold.is_abandoned());
        let out = hold.drain();
        assert_eq!(out.len(), HOLD_KEYS + 1);
        assert_eq!(out[0], ch('A'));
        assert_eq!(out[HOLD_KEYS], ch('z'), "the 65th is last, never first");
    }

    #[test]
    fn the_hard_cap_gives_a_key_back() {
        let t0 = Instant::now();
        let mut hold = hold(t0);
        for _ in 0..HOLD_HARD_CAP {
            assert_eq!(hold.push(ch('x'), t0), HoldVerdict::Held);
        }
        assert_eq!(hold.push(ch('y'), t0), HoldVerdict::Release);
    }

    #[test]
    fn expired_is_exactly_1_6_seconds() {
        let t0 = Instant::now();
        let hold = hold(t0);
        assert!(!hold.expired(t0 + Duration::from_millis(1599)));
        assert!(hold.expired(t0 + Duration::from_millis(1600)));
        assert!(hold.expired(t0 + Duration::from_secs(5)));
    }

    #[test]
    fn a_chord_abandons_the_take_and_is_queued_after_the_keys_before_it() {
        let t0 = Instant::now();
        let mut hold = hold(t0);
        assert_eq!(hold.push(ch('x'), t0), HoldVerdict::Held);
        let ctrl_a = HeldKey::Raw {
            vk: 0x41,
            scan: 0,
            extended: false,
            up: false,
            chord: true,
            mods: MOD_CTRL,
        };
        assert_eq!(hold.push(ctrl_a.clone(), t0), HoldVerdict::Held);
        assert!(hold.is_abandoned());
        assert_eq!(hold.push(ch('y'), t0), HoldVerdict::Held);
        assert_eq!(hold.drain(), vec![ch('x'), ctrl_a, ch('y')]);
    }

    #[test]
    fn key_ups_ride_in_order_when_their_down_is_held() {
        let t0 = Instant::now();
        let mut hold = hold(t0);
        assert!(!hold.has_down(0x0D));
        hold.push(raw(0x0D, false, false), t0); // Enter down
        assert!(hold.has_down(0x0D));
        hold.push(ch('a'), t0);
        hold.push(raw(0x0D, true, false), t0); // Enter up
        assert!(!hold.has_down(0x0D), "released");
        assert_eq!(
            hold.drain(),
            vec![raw(0x0D, false, false), ch('a'), raw(0x0D, true, false)]
        );
    }

    #[test]
    fn a_capital_typed_during_a_hold_is_kept_as_the_capital() {
        // The hook resolves the character when the key goes down, with the
        // live Shift: Shift+a is 'A'. Shift itself is not held.
        let a = to_held(0x41, 30, false, false, MOD_SHIFT, Some('A'));
        assert_eq!(a, Some(HeldKey::Char('A')));
        let t0 = Instant::now();
        let mut hold = hold(t0);
        hold.push(a.unwrap(), t0);
        assert_eq!(hold.drain(), vec![ch('A')]);
    }

    #[test]
    fn a_lone_modifier_passes_unheld() {
        for vk in [0x10u16, 0xA0, 0xA1, 0x11, 0xA2, 0x12, 0xA4, 0xA5, 0x5B] {
            assert_eq!(to_held(vk, 0, false, false, 0, None), None, "{vk:#x} down");
            assert_eq!(to_held(vk, 0, false, true, 0, None), None, "{vk:#x} up");
        }
    }

    #[test]
    fn chords_and_keys_without_a_character_are_held_as_key_events() {
        let ctrl_a = to_held(0x41, 30, false, false, MOD_CTRL, Some('a')).unwrap();
        assert!(matches!(ctrl_a, HeldKey::Raw { chord: true, mods: MOD_CTRL, .. }));
        let enter = to_held(0x0D, 28, false, false, 0, None).unwrap();
        assert!(matches!(enter, HeldKey::Raw { chord: false, up: false, .. }));
        let shift_left = to_held(0x25, 75, true, false, MOD_SHIFT, None).unwrap();
        assert!(matches!(shift_left, HeldKey::Raw { chord: false, mods: MOD_SHIFT, .. }));
        let up = to_held(0x41, 30, false, true, MOD_CTRL, Some('a')).unwrap();
        assert!(matches!(up, HeldKey::Raw { up: true, chord: false, .. }));
    }

    #[test]
    fn a_hung_worker_cannot_hold_keys_past_1_6_seconds() {
        // Nobody drains: the worker never answers.
        let t0 = Instant::now();
        let mut hold = hold(t0);
        hold.push(ch('a'), t0 + Duration::from_millis(100));
        hold.push(ch('b'), t0 + Duration::from_millis(900));
        let later = t0 + Duration::from_millis(1700);
        assert!(hold.expired(later), "the hook asks this first on every key");
        // The hook keeps the key too (it joins the list) and types them all.
        assert_eq!(hold.push(ch('c'), later), HoldVerdict::Held);
        assert!(hold.is_abandoned());
        assert_eq!(hold.drain(), vec![ch('a'), ch('b'), ch('c')]);
    }

    #[test]
    fn the_hold_ends_only_when_nothing_is_left_and_then_keys_go_on() {
        let t0 = Instant::now();
        let mut hold = hold(t0);
        hold.push(ch('a'), t0);
        assert!(!hold.finish_if_empty(), "a key is still held");
        // A key arrives while the last batch is being typed.
        assert_eq!(hold.drain(), vec![ch('a')]);
        hold.push(ch('b'), t0);
        assert!(!hold.finish_if_empty(), "b came in after the drain: not lost");
        assert_eq!(hold.drain(), vec![ch('b')]);
        assert!(hold.finish_if_empty());
        // Over: the next key is not kept, it goes on (after everything held).
        assert_eq!(hold.push(ch('c'), t0), HoldVerdict::Release);
    }

    #[test]
    fn typing_again_is_claimed_once() {
        let mut hold = hold(Instant::now());
        assert!(hold.start_replay());
        assert!(!hold.start_replay());
        assert!(hold.is_replaying());
    }

    #[test]
    fn a_take_whose_hold_is_gone_or_is_not_its_own_counts_as_abandoned() {
        let mut hold = KeyHold::new(8, Instant::now());
        assert!(!abandoned_for(Some(&hold), 8));
        hold.abandon();
        assert!(abandoned_for(Some(&hold), 8));
        assert!(abandoned_for(Some(&hold), 9), "a later take's hold is not mine");
        assert!(abandoned_for(None, 8), "the hook already ended it");
    }

    #[test]
    fn keys_replayed_after_a_take_mean_no_undo() {
        let t = took(1, 1, "w");
        let here = (1, 1);
        assert!(apply_plan(&t, here, false).undo);
        assert!(!apply_plan(&t, here, true).undo, "keys were typed again");
        assert!(apply_plan(&t, here, false).count && apply_plan(&t, here, false).here);
    }

    #[test]
    fn keys_in_play_is_decided_when_the_result_is_applied() {
        assert!(!keys_in_play(false, HoldState::Off));
        assert!(!keys_in_play(false, HoldState::On { had_keys: false }));
        assert!(keys_in_play(false, HoldState::On { had_keys: true }), "held after the take");
        assert!(keys_in_play(true, HoldState::Off), "already typed again");
        assert!(keys_in_play(false, HoldState::Busy), "lock busy: the safe side");
    }

    #[test]
    fn two_takes_through_the_same_slot_do_not_leak_into_each_other() {
        let t0 = Instant::now();
        let mut slot = HoldSlot::new();
        let a = slot.begin(t0).unwrap();
        assert!(slot.begin(t0).is_none(), "one hold at a time");
        // A chord abandons take A; its keys are typed again; the hold ends.
        slot.hold_mut().unwrap().push(raw(0x41, false, true), t0);
        assert!(slot.abandoned(a));
        assert_eq!(slot.guard_dropped(a), GuardDrop::Replay);
        assert!(slot.begin(t0).is_none(), "not while A is being typed again");
        assert_eq!(slot.next_to_type(a).map(|k| k.len()), Some(1));
        assert_eq!(slot.next_to_type(a), None, "empty: the hold ends");
        // Take B: its own state, not A's abandon.
        let b = slot.begin(t0).unwrap();
        assert_ne!(a, b);
        assert!(!slot.abandoned(b));
        assert!(slot.abandoned(a), "A's worker still sees itself as over");
        // A's stale guard, replay and end do nothing to B.
        assert_eq!(slot.guard_dropped(a), GuardDrop::Nothing);
        assert_eq!(slot.next_to_type(a), None);
        slot.end(a);
        assert!(slot.is_on() && !slot.abandoned(b));
        assert_eq!(slot.guard_dropped(b), GuardDrop::Ended);
        assert!(!slot.is_on());
    }

    #[test]
    fn a_hung_take_is_cleared_and_its_late_guard_cannot_touch_the_next() {
        let t0 = Instant::now();
        let mut slot = HoldSlot::new();
        let a = slot.begin(t0).unwrap();
        slot.hold_mut().unwrap().push(ch('k'), t0);
        // The worker never answers; the replay started and then got stuck.
        assert!(slot.hold_mut().unwrap().start_replay());
        let late = t0 + HOLD_LONGEST * 2;
        assert!(slot.hold().unwrap().stuck(late));
        slot.end(a);
        let b = slot.begin(late).unwrap();
        // The hung worker finally returns.
        assert!(slot.abandoned(a));
        assert_eq!(slot.guard_dropped(a), GuardDrop::Nothing);
        assert!(slot.is_on() && !slot.abandoned(b));
    }

    #[test]
    fn a_hold_is_stuck_only_when_replaying_for_twice_the_limit() {
        let t0 = Instant::now();
        let mut hold = KeyHold::new(1, t0);
        assert!(!hold.stuck(t0 + HOLD_LONGEST * 3), "not replaying: the watchdog does it");
        hold.start_replay();
        assert!(!hold.stuck(t0 + HOLD_LONGEST * 2 - Duration::from_millis(1)));
        assert!(hold.stuck(t0 + HOLD_LONGEST * 2));
    }

    #[test]
    fn our_own_keys_are_never_held_again() {
        let inject = 0x5254_5950;
        assert!(is_own_replay(inject, inject));
        assert!(is_own_replay(HOLD_REPLAY_TAG, inject));
        assert!(!is_own_replay(0, inject), "the typist's keys");
    }

    fn mod_events(events: &[ReplayEvent]) -> Vec<(u16, bool)> {
        events
            .iter()
            .filter_map(|e| match e {
                ReplayEvent::Mod { vk, up } => Some((*vk, *up)),
                _ => None,
            })
            .collect()
    }

    fn key_raw(vk: u16, up: bool, mods: u8) -> HeldKey {
        HeldKey::Raw {
            vk,
            scan: 0,
            extended: false,
            up,
            chord: mods & (MOD_CTRL | MOD_ALT | MOD_WIN) != 0 && !up,
            mods,
        }
    }

    fn key_ev(vk: u16, up: bool) -> ReplayEvent {
        ReplayEvent::Key {
            vk,
            scan: 0,
            extended: false,
            up,
        }
    }

    #[test]
    fn shift_left_with_shift_lifted_first_ends_with_shift_released_once() {
        // Shift down (passed live), Left down (held, mods Shift), Shift up
        // (passed live), Left up (held, mods none).
        let held = [key_raw(0x25, false, MOD_SHIFT), key_raw(0x25, true, 0)];
        let events = replay_events(&held);
        assert_eq!(
            events,
            vec![
                ReplayEvent::Mod { vk: 0x10, up: false },
                key_ev(0x25, false),
                key_ev(0x25, true),
                ReplayEvent::Mod { vk: 0x10, up: true },
            ]
        );
        assert_eq!(mod_events(&events), vec![(0x10, false), (0x10, true)]);
    }

    #[test]
    fn ctrl_a_with_ctrl_lifted_before_a_comes_up_releases_ctrl_once() {
        let held = [key_raw(0x41, false, MOD_CTRL), key_raw(0x41, true, 0)];
        let events = replay_events(&held);
        assert_eq!(mod_events(&events), vec![(0x11, false), (0x11, true)]);
        assert_eq!(events.last(), Some(&ReplayEvent::Mod { vk: 0x11, up: true }));
    }

    #[test]
    fn a_chord_with_no_key_up_releases_its_modifier_at_the_end() {
        let held = [key_raw(0x41, false, MOD_CTRL | MOD_SHIFT)];
        let events = replay_events(&held);
        assert_eq!(
            events,
            vec![
                ReplayEvent::Mod { vk: 0x11, up: false },
                ReplayEvent::Mod { vk: 0x10, up: false },
                key_ev(0x41, false),
                // The key is still down (its release arrives live); only the
                // modifiers the replay pressed are released, last pressed first.
                ReplayEvent::Mod { vk: 0x10, up: true },
                ReplayEvent::Mod { vk: 0x11, up: true },
            ]
        );
    }

    #[test]
    fn plain_characters_make_no_modifier_events_and_order_is_kept() {
        let events = replay_events(&[ch('a'), ch('B'), ch('c')]);
        assert!(mod_events(&events).is_empty());
        let order: Vec<char> = events
            .iter()
            .filter_map(|e| match e {
                ReplayEvent::Unicode { ch, up: false } => Some(*ch),
                _ => None,
            })
            .collect();
        assert_eq!(order, ['a', 'B', 'c']);
        // A mixed list keeps its order and a bare key-up releases nothing.
        let mixed = replay_events(&[ch('x'), key_raw(0x0D, false, 0), key_raw(0x0D, true, 0), ch('y')]);
        assert!(mod_events(&mixed).is_empty());
        assert_eq!(mixed[0], ReplayEvent::Unicode { ch: 'x', up: false });
        assert_eq!(mixed.last(), Some(&ReplayEvent::Unicode { ch: 'y', up: true }));
        let lone_up = replay_events(&[key_raw(0x25, true, MOD_SHIFT)]);
        assert!(mod_events(&lone_up).is_empty(), "never releases what it did not press");
    }

    #[test]
    fn a_modifier_pressed_for_two_keys_is_released_after_the_last() {
        let held = [
            key_raw(0x41, false, MOD_CTRL),
            key_raw(0x42, false, MOD_CTRL),
            key_raw(0x41, true, 0),
            key_raw(0x42, true, 0),
        ];
        let events = replay_events(&held);
        assert_eq!(mod_events(&events), vec![(0x11, false), (0x11, true)], "once each");
        assert_eq!(events.last(), Some(&ReplayEvent::Mod { vk: 0x11, up: true }));
    }

    #[test]
    fn find_place_wants_a_whole_word() {
        assert_eq!(find_place("the other", "the", 6), Some(0));
        assert_eq!(find_place("x other", "the", 3), None, "the inside other");
        assert_eq!(find_place("big data", "a", 3), None, "a inside data");
        assert_eq!(find_place("big a ", "a", 1), Some(0));
        // The last whole word, counted over every hit (UIA counts them all).
        assert_eq!(find_place("vd other vd the vd", "vd", 0), Some(2));
        assert_eq!(find_place("vd vd end", "vd", 4), Some(1));
        assert_eq!(find_place("abab ab", "ab", 0), Some(2), "hits do not overlap");
        // The text after the word must be what was typed after it.
        assert_eq!(find_place("vd vd", "vd", 9), None);
        assert_eq!(find_place("vd ", "vd", 4), None);
    }

    #[test]
    fn find_place_with_thai_marks() {
        assert_eq!(find_place("เรา สวัสดี ", "สวัสดี", 1), Some(0));
        assert_eq!(find_place("สวัสดีครับ ", "สวัสดี", 1), None, "a longer word");
        assert_eq!(find_place("ก็ ", "ก", 1), None, "a mark joins the letter");
        assert_eq!(find_place("l;ylfu  ", "l;ylfu", 2), Some(0));
    }

    #[test]
    fn one_offer_shows_at_a_time_in_the_agreed_order() {
        use OfferKind::*;
        assert_eq!(winner(&[]), None);
        assert_eq!(winner(&[LongWord]), Some(LongWord));
        assert_eq!(
            winner(&[LongWord, RememberedLine, WrongLayout, Symbol, Snippet]),
            Some(Snippet)
        );
        assert_eq!(
            winner(&[LongWord, RememberedLine, WrongLayout, Symbol]),
            Some(Symbol)
        );
        assert_eq!(
            winner(&[LongWord, RememberedLine, WrongLayout]),
            Some(WrongLayout)
        );
        assert_eq!(winner(&[LongWord, RememberedLine]), Some(RememberedLine));
        assert_eq!(winner(&[RememberedLine, Symbol]), Some(Symbol));
    }
}
