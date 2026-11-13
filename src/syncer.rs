//! Subsystem D: Zero-Syscall Syncer & In-Flight Key Quenching Engine.
//!
//! When an autonomous layout switch is posted to Windows via `WM_INPUTLANGCHANGEREQUEST`,
//! the OS message loop typically requires 20–50 ms (and up to 100+ ms under heavy load)
//! before the foreground window thread acknowledges the layout change.
//!
//! If a user is typing rapidly (e.g. 120 WPM, keystrokes every 50 ms), keystrokes
//! arriving during this window would otherwise be processed by the OS using the old layout.
//!
//! `KeyQuenchingBuffer` intercepts and quenches in-flight physical keystrokes during
//! this transition window, translates them to the destination layout once the OS confirms
//! the switch, and safely falls back to raw keys if the transition times out.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::decoder::{DecodeAction, DualHypothesisDecoder};
use crate::domain::DomainManager;
use crate::momentum::MomentumEngine;
use zeroize::Zeroize;

/// Default grace window for OS layout acknowledgment (150 ms).
pub const DEFAULT_QUENCH_TIMEOUT: Duration = Duration::from_millis(150);

/// Fully integrated autonomous typing coordinator.
pub struct AutonomousEngine {
    pub momentum: MomentumEngine,
    pub domain: Arc<DomainManager>,
    pub decoder: DualHypothesisDecoder,
    pub quenching: KeyQuenchingBuffer,
}

impl AutonomousEngine {
    pub fn new() -> Self {
        Self {
            momentum: MomentumEngine::new(),
            domain: Arc::new(DomainManager::new()),
            decoder: DualHypothesisDecoder::new(),
            quenching: KeyQuenchingBuffer::new(),
        }
    }

    pub fn with_domain(domain: Arc<DomainManager>) -> Self {
        Self {
            momentum: MomentumEngine::new(),
            domain,
            decoder: DualHypothesisDecoder::new(),
            quenching: KeyQuenchingBuffer::new(),
        }
    }

    /// Evaluates a token through the full autonomous engine pipeline:
    /// Momentum $\times$ Domain Context $\times$ Dual Hypothesis Decoder.
    pub fn evaluate_token(&mut self, token: &str, at_boundary: bool) -> DecodeAction {
        let bias = self.momentum.current_bias();
        let domain_mask = self.domain.current_domain();

        let action = self.decoder.evaluate(token, at_boundary, bias, domain_mask);

        if at_boundary {
            self.momentum.observe_boundary(' ');
            match &action {
                DecodeAction::ConvertBoundary { target_layout_is_thai, .. } => {
                    self.momentum.observe_token(token, *target_layout_is_thai);
                }
                DecodeAction::KeepAsIs => {
                    let is_thai = token.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
                    self.momentum.observe_token(token, is_thai);
                }
                _ => {}
            }
        }

        action
    }
}

impl Default for AutonomousEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// In-flight key quenching and asynchronous layout synchronization buffer.
pub struct KeyQuenchingBuffer {
    quenching: bool,
    target_is_thai: bool,
    sync_started: Option<Instant>,
    timeout: Duration,
    buffer: Vec<char>,
}

impl KeyQuenchingBuffer {
    pub fn new() -> Self {
        Self::with_timeout(DEFAULT_QUENCH_TIMEOUT)
    }

    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            quenching: false,
            target_is_thai: false,
            sync_started: None,
            timeout,
            buffer: Vec::with_capacity(32),
        }
    }

    /// Mark the beginning of an asynchronous layout transition.
    /// In-flight keystrokes arriving before acknowledgment will be quenched.
    pub fn begin_sync(&mut self, target_is_thai: bool) {
        self.cancel();
        self.quenching = true;
        self.target_is_thai = target_is_thai;
        self.sync_started = Some(Instant::now());
    }

    /// A focus change invalidates buffered input for the old field.
    pub fn cancel(&mut self) {
        self.quenching = false;
        self.sync_started = None;
        self.buffer.zeroize();
    }

    /// Check if the buffer is actively quenching in-flight keys.
    /// Auto-expires if the timeout has elapsed without acknowledgment.
    pub fn is_quenching(&self) -> bool {
        if !self.quenching {
            return false;
        }
        if let Some(start) = self.sync_started {
            if start.elapsed() >= self.timeout {
                return false;
            }
        }
        true
    }

    /// Record a keystroke that arrived while the OS layout switch was in flight.
    pub fn push_in_flight(&mut self, key: char) {
        if self.is_quenching() {
            self.buffer.push(key);
        }
    }

    /// Acknowledge that the OS has switched to the target layout.
    /// Drains all in-flight keys, translating them to the destination layout.
    pub fn acknowledge_os_layout(&mut self) -> Vec<char> {
        self.quenching = false;
        self.sync_started = None;

        if self.buffer.is_empty() {
            return Vec::new();
        }

        let raw: String = self.buffer.drain(..).collect();
        let translated = if self.target_is_thai {
            crate::layout::en_to_th(&raw)
        } else {
            crate::layout::th_to_en(&raw)
        };

        translated.chars().collect()
    }

    /// Safety check for expired layout switches.
    /// If the OS failed to acknowledge within `timeout`, returns raw untranslated keys
    /// to avoid dropping typist input or holding state indefinitely.
    pub fn check_timeout(&mut self) -> Option<Vec<char>> {
        if !self.quenching {
            return None;
        }

        if let Some(start) = self.sync_started {
            if start.elapsed() >= self.timeout {
                self.quenching = false;
                self.sync_started = None;
                return Some(std::mem::take(&mut self.buffer));
            }
        }

        None
    }
}

impl Default for KeyQuenchingBuffer {
    fn default() -> Self {
        Self::new()
    }
}
