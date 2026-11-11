//! Integration tests for Auto-Bracket hook behavior, editor suppression,
//! and caret synchronization.

use righttype::bracket::{BracketAction, BracketTracker, VK_0};
use righttype::code::should_suppress_auto_bracket;
use righttype::domain::{DOMAIN_GENERAL, DOMAIN_PROGRAMMING};

/// Synthetic action emitted by the hook pipeline for paired delimiters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookSyntheticAction {
    None,
    InjectPair { close: char, step_back: bool },
    SkipOver,
    SymmetricDelete,
}

/// Simulated hook state coordinating config, domain context, suppression, and delimiter tracking.
pub struct AutoBracketHookState {
    pub auto_bracket: bool,
    pub bracket_tracker: BracketTracker,
    pub domain: u32,
    pub app_exe: String,
}

impl AutoBracketHookState {
    pub fn new(auto_bracket: bool, domain: u32, app_exe: &str) -> Self {
        Self {
            auto_bracket,
            bracket_tracker: BracketTracker::new(),
            domain,
            app_exe: app_exe.to_string(),
        }
    }

    pub fn on_char(&mut self, c: char) -> HookSyntheticAction {
        if !self.auto_bracket || should_suppress_auto_bracket(self.domain, &self.app_exe) {
            return HookSyntheticAction::None;
        }

        match self.bracket_tracker.on_char(c) {
            BracketAction::InjectPair { close } => HookSyntheticAction::InjectPair {
                close,
                step_back: true,
            },
            BracketAction::SkipOver => HookSyntheticAction::SkipOver,
            BracketAction::None => HookSyntheticAction::None,
        }
    }

    pub fn on_physical_overtype(&mut self, vk: u16, shift: bool) -> HookSyntheticAction {
        if !self.auto_bracket || should_suppress_auto_bracket(self.domain, &self.app_exe) {
            return HookSyntheticAction::None;
        }

        if self.bracket_tracker.on_physical_overtype(vk, shift).is_some() {
            HookSyntheticAction::SkipOver
        } else {
            HookSyntheticAction::None
        }
    }

    pub fn on_backspace(&mut self) -> HookSyntheticAction {
        if !self.auto_bracket || should_suppress_auto_bracket(self.domain, &self.app_exe) {
            return HookSyntheticAction::None;
        }

        if self.bracket_tracker.on_backspace() {
            HookSyntheticAction::SymmetricDelete
        } else {
            HookSyntheticAction::None
        }
    }

    pub fn on_reset(&mut self) {
        self.bracket_tracker.reset();
    }
}

#[test]
fn test_auto_bracket_disabled_produces_no_synthetic_input() {
    let mut state = AutoBracketHookState::new(false, DOMAIN_GENERAL, "notepad.exe");
    assert!(!state.auto_bracket);

    let action = state.on_char('(');
    assert_eq!(action, HookSyntheticAction::None);
    assert_eq!(state.bracket_tracker.depth(), 0);

    // Overtyping produces nothing when disabled
    let action = state.on_char(')');
    assert_eq!(action, HookSyntheticAction::None);

    // Backspace produces nothing
    let bs = state.on_backspace();
    assert_eq!(bs, HookSyntheticAction::None);
}

#[test]
fn test_auto_bracket_enabled_in_notepad_triggers_pair_and_step_back() {
    let mut state = AutoBracketHookState::new(true, DOMAIN_GENERAL, "notepad.exe");
    assert!(state.auto_bracket);
    assert!(!should_suppress_auto_bracket(DOMAIN_GENERAL, "notepad.exe"));

    // Typing '(' triggers InjectPair + VK_LEFT
    let action = state.on_char('(');
    assert_eq!(
        action,
        HookSyntheticAction::InjectPair {
            close: ')',
            step_back: true
        }
    );
    assert_eq!(state.bracket_tracker.depth(), 1);
    assert!(state.bracket_tracker.is_empty_pair());

    // Typing matching ')' triggers SkipOver (swallow + VK_RIGHT)
    let action = state.on_char(')');
    assert_eq!(action, HookSyntheticAction::SkipOver);
    assert_eq!(state.bracket_tracker.depth(), 0);
}

#[test]
fn test_auto_bracket_suppressed_in_code_editors() {
    let editors = [
        "code.exe",
        "code - insiders.exe",
        "devenv.exe",
        "idea64.exe",
        "sublime_text.exe",
        "nvim.exe",
        "zed.exe",
        "fleet.exe",
    ];

    for editor in editors {
        assert!(
            should_suppress_auto_bracket(DOMAIN_GENERAL, editor),
            "Editor '{editor}' must be suppressed"
        );

        let mut state = AutoBracketHookState::new(true, DOMAIN_GENERAL, editor);
        let action = state.on_char('(');
        assert_eq!(
            action,
            HookSyntheticAction::None,
            "Editor '{editor}' must not trigger auto-brackets"
        );
        assert_eq!(state.bracket_tracker.depth(), 0);

        let overtype = state.on_char(')');
        assert_eq!(overtype, HookSyntheticAction::None);

        let bs = state.on_backspace();
        assert_eq!(bs, HookSyntheticAction::None);
    }
}

#[test]
fn test_auto_bracket_suppressed_in_programming_domain() {
    // When window context or process sets DOMAIN_PROGRAMMING bit, auto_bracket is suppressed even in notepad.exe
    assert!(should_suppress_auto_bracket(DOMAIN_PROGRAMMING, "notepad.exe"));

    let mut state = AutoBracketHookState::new(true, DOMAIN_PROGRAMMING, "notepad.exe");
    let action = state.on_char('(');
    assert_eq!(action, HookSyntheticAction::None);
    assert_eq!(state.bracket_tracker.depth(), 0);
}

#[test]
fn test_auto_bracket_symmetric_backspace_hook() {
    let mut state = AutoBracketHookState::new(true, DOMAIN_GENERAL, "notepad.exe");
    let action = state.on_char('(');
    assert_eq!(
        action,
        HookSyntheticAction::InjectPair {
            close: ')',
            step_back: true
        }
    );
    assert!(state.bracket_tracker.is_empty_pair());

    // Backspace immediately after empty pair triggers symmetric delete: [VK_RIGHT, 2x VK_BACK]
    let bs = state.on_backspace();
    assert_eq!(bs, HookSyntheticAction::SymmetricDelete);
    assert_eq!(state.bracket_tracker.depth(), 0);

    // Second backspace has no empty pair
    let bs2 = state.on_backspace();
    assert_eq!(bs2, HookSyntheticAction::None);
}

#[test]
fn test_auto_bracket_physical_overtype_hook() {
    let mut state = AutoBracketHookState::new(true, DOMAIN_GENERAL, "notepad.exe");
    state.on_char('(');
    assert_eq!(state.bracket_tracker.depth(), 1);

    // User types Thai Kedmanee '๗' via Shift + VK_0: physical overtype
    let action = state.on_physical_overtype(VK_0, true);
    assert_eq!(action, HookSyntheticAction::SkipOver);
    assert_eq!(state.bracket_tracker.depth(), 0);
}

#[test]
fn test_auto_bracket_navigation_and_mouse_reset() {
    let mut state = AutoBracketHookState::new(true, DOMAIN_GENERAL, "notepad.exe");
    state.on_char('(');
    assert_eq!(state.bracket_tracker.depth(), 1);

    // Navigation key (arrow, Home, End) or mouse click resets
    state.on_reset();
    assert_eq!(state.bracket_tracker.depth(), 0);

    // Typing ')' now is treated as a regular character, not SkipOver
    let action = state.on_char(')');
    assert_eq!(action, HookSyntheticAction::None);
}
