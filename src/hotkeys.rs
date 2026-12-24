//! RightType's hotkeys: what they are, how they are written, and which ones
//! are safe to use.
//!
//! A hotkey is a key plus an exact set of Ctrl / Shift / Alt. The defaults are
//! the 1.x chords; each can be changed in Settings → Hotkeys. A chord must not
//! be something people type (a letter with only Shift, a bare Space), and two
//! actions may not share one.

/// Windows virtual-key codes used here.
pub mod vk {
    pub const BACK: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const PAUSE: u16 = 0x13;
    pub const CAPITAL: u16 = 0x14;
    pub const ESCAPE: u16 = 0x1B;
    pub const SPACE: u16 = 0x20;
    pub const PRIOR: u16 = 0x21;
    pub const NEXT: u16 = 0x22;
    pub const END: u16 = 0x23;
    pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const INSERT: u16 = 0x2D;
    pub const DELETE: u16 = 0x2E;
    pub const F1: u16 = 0x70;
    pub const F24: u16 = 0x87;
    pub const SCROLL: u16 = 0x91;
}

/// Something a hotkey does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Action {
    /// Fix or flip back the last word (again: the word before).
    Flip,
    /// Convert the selected text.
    Selection,
    /// Cycle Manual → Auto → Suggest.
    Cycle,
    /// Undo the last fix.
    Undo,
    /// Use the Suggest hint.
    Accept,
    /// Turn RightType off / on.
    Panic,
    /// Open the command palette.
    Palette,
    /// Open (or close) the keyboard map.
    KeyMap,
}

impl Action {
    pub const ALL: [Action; 8] = [
        Action::Flip,
        Action::Selection,
        Action::Cycle,
        Action::Undo,
        Action::Accept,
        Action::Panic,
        Action::Palette,
        Action::KeyMap,
    ];

    /// The config name.
    pub fn name(self) -> &'static str {
        match self {
            Action::Flip => "flip",
            Action::Selection => "selection",
            Action::Cycle => "cycle",
            Action::Undo => "undo",
            Action::Accept => "accept",
            Action::Panic => "panic",
            Action::Palette => "palette",
            Action::KeyMap => "keymap",
        }
    }

    pub fn from_name(name: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.name() == name)
    }
}

/// A key with an exact set of modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: u16,
}

impl Chord {
    pub const fn new(ctrl: bool, shift: bool, alt: bool, key: u16) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            key,
        }
    }

    pub fn matches(&self, key: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
        self.key == key && self.ctrl == ctrl && self.shift == shift && self.alt == alt
    }

    /// Would this chord get in the way of typing (or of Windows)? Plain keys
    /// that type text or move the caret need Ctrl or Alt; Shift alone is only
    /// enough on keys that type nothing (CapsLock, Backspace, F-keys, …).
    pub fn is_usable(&self) -> bool {
        if key_name(self.key).is_none() {
            return false;
        }
        if self.ctrl || self.alt {
            return true;
        }
        let quiet = matches!(self.key, vk::CAPITAL | vk::PAUSE | vk::SCROLL | vk::INSERT)
            || (vk::F1..=vk::F24).contains(&self.key);
        quiet || (self.shift && self.key == vk::BACK)
    }

    /// `Ctrl + Shift + CapsLock`.
    pub fn format(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".into());
        }
        if self.alt {
            parts.push("Alt".into());
        }
        if self.shift {
            parts.push("Shift".into());
        }
        parts.push(key_name(self.key).unwrap_or_else(|| format!("0x{:02X}", self.key)));
        parts.join(" + ")
    }

    /// Parse `Ctrl + Shift + CapsLock` (any case, `+` with or without spaces).
    pub fn parse(text: &str) -> Option<Chord> {
        let mut chord = Chord::new(false, false, false, 0);
        let mut key = None;
        for part in text.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" => chord.alt = true,
                other => {
                    if key.is_some() {
                        return None;
                    }
                    key = Some(key_from_name(other)?);
                }
            }
        }
        chord.key = key?;
        Some(chord)
    }
}

/// The name of a key RightType lets you bind, or `None`.
pub fn key_name(key: u16) -> Option<String> {
    Some(match key {
        vk::BACK => "Backspace".into(),
        vk::TAB => "Tab".into(),
        vk::RETURN => "Enter".into(),
        vk::PAUSE => "Pause".into(),
        vk::CAPITAL => "CapsLock".into(),
        vk::SPACE => "Space".into(),
        vk::PRIOR => "PageUp".into(),
        vk::NEXT => "PageDown".into(),
        vk::END => "End".into(),
        vk::HOME => "Home".into(),
        vk::LEFT => "Left".into(),
        vk::UP => "Up".into(),
        vk::RIGHT => "Right".into(),
        vk::DOWN => "Down".into(),
        vk::INSERT => "Insert".into(),
        vk::DELETE => "Delete".into(),
        vk::SCROLL => "ScrollLock".into(),
        0x30..=0x39 | 0x41..=0x5A => char::from(key as u8).to_string(),
        k if (vk::F1..=vk::F24).contains(&k) => format!("F{}", k - vk::F1 + 1),
        _ => return None,
    })
}

fn key_from_name(name: &str) -> Option<u16> {
    let key = match name {
        "backspace" => vk::BACK,
        "tab" => vk::TAB,
        "enter" | "return" => vk::RETURN,
        "pause" => vk::PAUSE,
        "capslock" | "caps" => vk::CAPITAL,
        "space" => vk::SPACE,
        "pageup" => vk::PRIOR,
        "pagedown" => vk::NEXT,
        "end" => vk::END,
        "home" => vk::HOME,
        "left" => vk::LEFT,
        "up" => vk::UP,
        "right" => vk::RIGHT,
        "down" => vk::DOWN,
        "insert" | "ins" => vk::INSERT,
        "delete" | "del" => vk::DELETE,
        "scrolllock" => vk::SCROLL,
        _ => {
            let bytes = name.as_bytes();
            if bytes.len() == 1 && bytes[0].is_ascii_alphanumeric() {
                bytes[0].to_ascii_uppercase() as u16
            } else {
                let n = name.strip_prefix('f')?.parse::<u16>().ok()?;
                if !(1..=24).contains(&n) {
                    return None;
                }
                vk::F1 + n - 1
            }
        }
    };
    Some(key)
}

/// Every action's chord (`None` = disabled).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkeys {
    chords: [Option<Chord>; Action::ALL.len()],
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            chords: Action::ALL.map(|a| Some(default_chord(a))),
        }
    }
}

/// The 1.x chords, plus Ctrl+Alt+Space for the palette.
pub fn default_chord(action: Action) -> Chord {
    match action {
        Action::Flip => Chord::new(false, true, false, vk::BACK),
        Action::Selection => Chord::new(false, true, false, vk::CAPITAL),
        Action::Cycle => Chord::new(true, false, false, vk::CAPITAL),
        Action::Undo => Chord::new(true, true, false, vk::CAPITAL),
        Action::Accept => Chord::new(false, false, true, vk::CAPITAL),
        Action::Panic => Chord::new(true, false, true, vk::CAPITAL),
        Action::Palette => Chord::new(true, false, true, vk::SPACE),
        Action::KeyMap => Chord::new(true, false, true, 0x4B), // K
    }
}

fn index(action: Action) -> usize {
    Action::ALL.iter().position(|a| *a == action).unwrap_or(0)
}

/// Why a chord cannot be used for an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It would get in the way of typing.
    Unusable,
    /// Another action already uses it.
    Taken(Action),
}

impl Hotkeys {
    pub fn binding(&self, action: Action) -> Option<Chord> {
        self.chords[index(action)]
    }

    /// Backwards-compatible accessor returning the bound chord (or its default when disabled).
    pub fn chord(&self, action: Action) -> Chord {
        self.binding(action).unwrap_or_else(|| default_chord(action))
    }

    pub fn is_disabled(&self, action: Action) -> bool {
        self.binding(action).is_none()
    }

    /// Turn off the hotkey for `action`.
    pub fn clear(&mut self, action: Action) {
        self.chords[index(action)] = None;
    }

    pub fn format_binding(&self, action: Action, off_label: &str) -> String {
        match self.binding(action) {
            Some(c) => c.format(),
            None => off_label.to_string(),
        }
    }

    /// Bind `chord` to `action`, unless it is unusable or taken.
    pub fn set(&mut self, action: Action, chord: Chord) -> Result<(), Refusal> {
        if !chord.is_usable() {
            return Err(Refusal::Unusable);
        }
        if let Some(other) = Action::ALL
            .into_iter()
            .find(|a| *a != action && self.binding(*a) == Some(chord))
        {
            return Err(Refusal::Taken(other));
        }
        self.chords[index(action)] = Some(chord);
        Ok(())
    }

    /// The action a key press triggers, if any.
    pub fn action_for(&self, key: u16, ctrl: bool, shift: bool, alt: bool) -> Option<Action> {
        Action::ALL.into_iter().find(|a| {
            self.binding(*a)
                .is_some_and(|c| c.matches(key, ctrl, shift, alt))
        })
    }

    /// Is `key` the key of any hotkey (whatever the modifiers)?
    pub fn uses_key(&self, key: u16) -> bool {
        self.chords.iter().flatten().any(|c| c.key == key)
    }

    /// From the config (`action = "Ctrl + Alt + Space"` or `"off"`). The saved
    /// chords are applied together so two actions that swapped chords survive a
    /// restart; unknown actions and bad or unusable chords are dropped, and if
    /// two actions share a chord the saved ones among them fall back to their
    /// defaults until none do.
    pub fn from_config<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut hotkeys = Hotkeys::default();
        let mut saved = [false; Action::ALL.len()];
        for (name, text) in entries {
            let Some(action) = Action::from_name(name) else {
                continue;
            };
            let trimmed = text.trim();
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("off")
                || trimmed.eq_ignore_ascii_case("none")
            {
                hotkeys.chords[index(action)] = None;
                saved[index(action)] = true;
            } else if let Some(chord) = Chord::parse(trimmed) {
                if chord.is_usable() {
                    hotkeys.chords[index(action)] = Some(chord);
                    saved[index(action)] = true;
                }
            }
        }
        loop {
            let n = Action::ALL.len();
            let clash = (0..n).find(|&i| {
                let Some(ci) = hotkeys.chords[i] else {
                    return false;
                };
                (0..n).any(|j| j != i && hotkeys.chords[j] == Some(ci)) && saved[i]
            });
            let Some(i) = clash else {
                break;
            };
            hotkeys.chords[i] = Some(default_chord(Action::ALL[i]));
            saved[i] = false;
        }
        hotkeys
    }

    /// The entries that differ from the defaults, for the config.
    pub fn to_config(&self) -> Vec<(&'static str, String)> {
        Action::ALL
            .into_iter()
            .filter_map(|a| {
                let b = self.binding(a);
                if b == Some(default_chord(a)) {
                    None
                } else {
                    let v = match b {
                        Some(c) => c.format(),
                        None => "off".to_string(),
                    };
                    Some((a.name(), v))
                }
            })
            .collect()
    }
}

/// Shortcuts most apps already use: a RightType hotkey on one of these
/// takes it from every app (the keyboard hook sees it first), so Settings
/// says so. `(ctrl, shift, alt, key)` and what the shortcut does.
const COMMON: &[(bool, bool, bool, u16, crate::i18n::T)] = {
    use crate::i18n::T;
    &[
        (true, false, false, b'C' as u16, T::ScCopy),
        (true, false, false, b'V' as u16, T::ScPaste),
        (true, false, false, b'X' as u16, T::ScCut),
        (true, false, false, b'Z' as u16, T::ScUndo),
        (true, false, false, b'Y' as u16, T::ScRedo),
        (true, false, false, b'A' as u16, T::ScSelectAll),
        (true, false, false, b'S' as u16, T::ScSave),
        (true, false, false, b'F' as u16, T::ScFind),
        (true, false, false, b'P' as u16, T::ScPrint),
        (true, false, false, b'N' as u16, T::ScNew),
        (true, false, false, b'T' as u16, T::ScNewTab),
        (true, false, false, b'W' as u16, T::ScCloseTab),
        (true, true, false, b'T' as u16, T::ScReopenTab),
        (true, true, false, 0x1B, T::ScTaskManager),
        (false, false, true, 0x73, T::ScCloseWindow),
        (false, false, true, 0x09, T::ScSwitchWindow),
        (false, false, true, vk::SPACE, T::ScWindowMenu),
        (true, false, false, vk::SPACE, T::ScAutocomplete),
        (true, true, false, b'P' as u16, T::ScCommandPalette),
        (true, true, false, vk::SPACE, T::ScInputSwitch),
    ]
};

/// What most apps already do with `chord`, if anything.
pub fn common_use(chord: Chord) -> Option<crate::i18n::T> {
    COMMON
        .iter()
        .find(|(c, s, a, k, _)| (*c, *s, *a, *k) == (chord.ctrl, chord.shift, chord.alt, chord.key))
        .map(|(.., what)| *what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_1x_chords() {
        let h = Hotkeys::default();
        assert_eq!(h.chord(Action::Flip).format(), "Shift + Backspace");
        assert_eq!(h.chord(Action::Undo).format(), "Ctrl + Shift + CapsLock");
        assert_eq!(h.chord(Action::Panic).format(), "Ctrl + Alt + CapsLock");
        assert_eq!(
            h.action_for(vk::CAPITAL, true, false, false),
            Some(Action::Cycle)
        );
        // Modifiers must match exactly.
        assert_eq!(h.action_for(vk::CAPITAL, true, true, true), None);
        assert!(h.to_config().is_empty());
    }

    #[test]
    fn chords_parse_and_format() {
        let c = Chord::parse("ctrl+alt + f9").unwrap();
        assert_eq!(c, Chord::new(true, false, true, vk::F1 + 8));
        assert_eq!(c.format(), "Ctrl + Alt + F9");
        assert_eq!(Chord::parse(&c.format()), Some(c));
        for bad in ["", "Ctrl", "Ctrl + A + B", "Ctrl + F25", "Ctrl + ~"] {
            assert_eq!(Chord::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn chords_that_would_break_typing_are_refused() {
        let mut h = Hotkeys::default();
        for text in [
            "A",
            "Shift + A",
            "Space",
            "Shift + Space",
            "Tab",
            "Backspace",
        ] {
            let chord = Chord::parse(text).unwrap();
            assert_eq!(
                h.set(Action::Palette, chord),
                Err(Refusal::Unusable),
                "{text}"
            );
        }
        for text in ["F8", "Ctrl + Shift + K", "Alt + Q", "Shift + CapsLock"] {
            assert!(Chord::parse(text).unwrap().is_usable(), "{text}");
        }
    }

    #[test]
    fn two_actions_cannot_share_a_chord() {
        let mut h = Hotkeys::default();
        let cycle = h.chord(Action::Cycle);
        assert_eq!(
            h.set(Action::Palette, cycle),
            Err(Refusal::Taken(Action::Cycle))
        );
        assert!(h.set(Action::Palette, Chord::parse("F8").unwrap()).is_ok());
        assert_eq!(h.to_config(), vec![("palette", "F8".to_string())]);
    }

    #[test]
    fn the_config_round_trips_and_ignores_junk() {
        let h = Hotkeys::from_config([
            ("palette", "F8"),
            ("undo", "nonsense"),
            ("nope", "F9"),
            ("flip", "A"),
        ]);
        assert_eq!(h.chord(Action::Palette).format(), "F8");
        assert_eq!(h.chord(Action::Undo), default_chord(Action::Undo));
        assert_eq!(h.chord(Action::Flip), default_chord(Action::Flip));
        let saved = h.to_config();
        let again = Hotkeys::from_config(saved.iter().map(|(k, v)| (*k, v.as_str())));
        assert_eq!(again, h);
    }

    #[test]
    fn swapped_chords_survive_a_restart() {
        let mut h = Hotkeys::default();
        let flip = h.chord(Action::Flip);
        let selection = h.chord(Action::Selection);
        h.set(Action::Flip, Chord::parse("F8").unwrap()).unwrap();
        h.set(Action::Selection, flip).unwrap();
        h.set(Action::Flip, selection).unwrap();
        let saved = h.to_config();
        let again = Hotkeys::from_config(saved.iter().map(|(k, v)| (*k, v.as_str())));
        assert_eq!(again, h);
    }

    #[test]
    fn a_saved_clash_falls_back_to_the_defaults() {
        let h = Hotkeys::from_config([("palette", "Ctrl + CapsLock")]);
        assert_eq!(h.chord(Action::Palette), default_chord(Action::Palette));
        assert_eq!(h.chord(Action::Cycle), default_chord(Action::Cycle));
    }

    #[test]
    fn common_shortcuts_are_named() {
        use crate::i18n::T;
        assert_eq!(
            common_use(Chord::new(true, false, false, b'C' as u16)),
            Some(T::ScCopy)
        );
        assert_eq!(
            common_use(Chord::new(false, false, true, 0x73)),
            Some(T::ScCloseWindow)
        );
        assert_eq!(common_use(Chord::new(true, true, false, 0x08)), None);
        // RightType's own defaults take nothing apps commonly use.
        for action in Action::ALL {
            let chord = Hotkeys::default().chord(action);
            assert_eq!(common_use(chord), None, "{action:?}");
        }
    }

    #[test]
    fn actions_can_be_disabled_and_round_trip_as_off() {
        let mut h = Hotkeys::default();
        assert!(!h.is_disabled(Action::Palette));
        h.clear(Action::Palette);
        assert!(h.is_disabled(Action::Palette));
        assert_eq!(h.binding(Action::Palette), None);
        assert_eq!(h.format_binding(Action::Palette, "Off"), "Off");
        assert_eq!(h.action_for(vk::SPACE, true, false, true), None);
        assert!(!h.uses_key(vk::SPACE));
        assert_eq!(h.to_config(), vec![("palette", "off".to_string())]);

        let loaded = Hotkeys::from_config([("palette", "off"), ("keymap", "none")]);
        assert!(loaded.is_disabled(Action::Palette));
        assert!(loaded.is_disabled(Action::KeyMap));
        assert_eq!(loaded.action_for(0x4B, true, false, true), None);

        // Rebinding after clear works cleanly.
        let mut rebound = loaded.clone();
        rebound
            .set(Action::Palette, Chord::parse("F13").unwrap())
            .unwrap();
        assert_eq!(
            rebound.action_for(vk::F1 + 12, false, false, false),
            Some(Action::Palette)
        );
    }

    #[test]
    fn launcher_and_editor_conflict_chords_are_named() {
        use crate::i18n::T;
        assert_eq!(
            common_use(Chord::new(false, false, true, vk::SPACE)),
            Some(T::ScWindowMenu)
        );
        assert_eq!(
            common_use(Chord::new(true, false, false, vk::SPACE)),
            Some(T::ScAutocomplete)
        );
        assert_eq!(
            common_use(Chord::new(true, true, false, b'P' as u16)),
            Some(T::ScCommandPalette)
        );
        assert_eq!(
            common_use(Chord::new(true, true, false, vk::SPACE)),
            Some(T::ScInputSwitch)
        );
    }
}
