//! Subsystem B: Hierarchical Domain Context Extractor.
//!
//! Provides lock-free atomic domain bitmask retrieval (<= 5 ns) and hierarchical
//! context classification:
//! - L1: Process name classification
//! - L2: Window title classification
//! - L3: Idle surrounding text classification with phrase co-occurrence guards

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const DOMAIN_GENERAL: u32 = 1 << 0;
pub const DOMAIN_PROGRAMMING: u32 = 1 << 1;
pub const DOMAIN_STATISTICS: u32 = 1 << 2;
pub const DOMAIN_CHAT: u32 = 1 << 3;
pub const DOMAIN_TERMINAL: u32 = 1 << 4;

/// Contract for domain context providers.
pub trait DomainContext: Send + Sync {
    /// Lock-free atomic load (<= 5 ns) of the active domain bitmask.
    fn current_domain(&self) -> u32;
    /// Update context when foreground focus changes (L1 Process -> L2 Title).
    fn on_focus_changed(&self, process_name: &str, window_title: &str);
    /// Update context when machine is idle via background surrounding text scan (L3).
    fn on_idle_context_scanned(&self, surrounding_text: &str);
}

#[derive(Debug)]
pub struct DomainManager {
    domain: AtomicU32,
    focus_domain: AtomicU32,
    focus_epoch: AtomicU64,
}

impl DomainManager {
    pub fn new() -> Self {
        Self {
            domain: AtomicU32::new(DOMAIN_GENERAL),
            focus_domain: AtomicU32::new(DOMAIN_GENERAL),
            focus_epoch: AtomicU64::new(0),
        }
    }

    /// Lock-free atomic load of active domain bitmask (<= 5 ns, zero allocations).
    #[inline(always)]
    pub fn current_domain(&self) -> u32 {
        self.domain.load(Ordering::Relaxed)
    }

    /// Update context when foreground focus changes (L1 Process -> L2 Title).
    pub fn update_focus_l1_l2(&self, process_name: &str, window_title: &str) {
        let l1 = classify_l1_process(process_name);
        let l2 = classify_l2_title(window_title);
        let specialized = l1 | l2;
        let new_focus = if specialized != 0 {
            specialized
        } else {
            DOMAIN_GENERAL
        };

        self.focus_epoch.fetch_add(1, Ordering::SeqCst);
        self.focus_domain.store(new_focus, Ordering::Release);
        self.domain.store(new_focus, Ordering::Release);
    }

    /// Update context when machine is idle via background surrounding text scan (L3).
    pub fn update_idle_context_l3(&self, surrounding_text: &str) {
        let epoch = self.focus_epoch.load(Ordering::Acquire);
        let l3 = classify_l3_idle_text(surrounding_text);
        let focus = self.focus_domain.load(Ordering::Acquire);

        let new_domain = if l3 != 0 {
            if focus == DOMAIN_GENERAL {
                l3
            } else {
                focus | l3
            }
        } else {
            focus
        };

        // Guard against stale update if focus changed while scanning
        if self.focus_epoch.load(Ordering::Acquire) == epoch {
            self.domain.store(new_domain, Ordering::Release);
        }
    }

    /// Alias for `update_focus_l1_l2` conforming to DomainContext trait.
    #[inline]
    pub fn on_focus_changed(&self, process_name: &str, window_title: &str) {
        self.update_focus_l1_l2(process_name, window_title);
    }

    /// Alias for `update_idle_context_l3` conforming to DomainContext trait.
    #[inline]
    pub fn on_idle_context_scanned(&self, surrounding_text: &str) {
        self.update_idle_context_l3(surrounding_text);
    }
}

impl DomainContext for DomainManager {
    fn current_domain(&self) -> u32 {
        self.current_domain()
    }

    fn on_focus_changed(&self, process_name: &str, window_title: &str) {
        self.update_focus_l1_l2(process_name, window_title);
    }

    fn on_idle_context_scanned(&self, surrounding_text: &str) {
        self.update_idle_context_l3(surrounding_text);
    }
}

impl Default for DomainManager {
    fn default() -> Self {
        Self::new()
    }
}

// --- Classification Helpers (Zero Heap Allocations) ---

fn classify_l1_process(process_name: &str) -> u32 {
    let stem = process_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(process_name)
        .trim();

    // Programming IDEs / editors
    const PROGRAMMING_EXES: &[&str] = &[
        "code.exe",
        "code - insiders.exe",
        "windsurf.exe",
        "cursor.exe",
        "trae.exe",
        "antigravity.exe",
        "idea64.exe",
        "pycharm64.exe",
        "clion64.exe",
        "webstorm64.exe",
        "rustrover64.exe",
        "devenv.exe",
    ];

    for &exe in PROGRAMMING_EXES {
        if stem.eq_ignore_ascii_case(exe) {
            return DOMAIN_PROGRAMMING;
        }
    }

    // Terminal and command shell apps
    const TERMINAL_EXES: &[&str] = &[
        "windowsterminal.exe",
        "wt.exe",
        "powershell.exe",
        "pwsh.exe",
        "cmd.exe",
        "wezterm-gui.exe",
        "alacritty.exe",
        "mintty.exe",
        "conhost.exe",
        "warp.exe",
        "tabby.exe",
        "git-bash.exe",
    ];

    for &exe in TERMINAL_EXES {
        if stem.eq_ignore_ascii_case(exe) {
            return DOMAIN_TERMINAL | DOMAIN_PROGRAMMING;
        }
    }

    // Chat apps
    const CHAT_EXES: &[&str] = &[
        "line.exe",
        "discord.exe",
        "slack.exe",
        "telegram.exe",
        "whatsapp.exe",
        "teams.exe",
    ];

    for &exe in CHAT_EXES {
        if stem.eq_ignore_ascii_case(exe) {
            return DOMAIN_CHAT;
        }
    }

    0
}

fn classify_l2_title(title: &str) -> u32 {
    let mut domain = 0;

    // Check programming file extensions: .rs, .py, .ts, .js
    // Guarded so that .rss is NOT matched as .rs
    const PROG_EXTS: &[&str] = &[".rs", ".py", ".ts", ".js"];
    for &ext in PROG_EXTS {
        if has_extension(title, ext) {
            domain |= DOMAIN_PROGRAMMING;
            break;
        }
    }

    // Check programming keywords
    const PROG_KEYWORDS: &[&str] = &["visual studio code", "github", "gitlab"];
    for &kw in PROG_KEYWORDS {
        if contains_ignore_ascii_case(title, kw) {
            domain |= DOMAIN_PROGRAMMING;
            break;
        }
    }

    // Check statistics keywords in window title
    const STATS_KEYWORDS: &[&str] = &["rstudio", "spss", "stata", "jasp", "prism", "anova"];
    for &kw in STATS_KEYWORDS {
        if contains_ignore_ascii_case(title, kw) {
            domain |= DOMAIN_STATISTICS;
            break;
        }
    }

    // Check terminal keywords in window title
    const TERMINAL_KEYWORDS: &[&str] = &[
        "windows powershell", "command prompt", "terminal", "bash", "zsh", "fish", "pwsh"
    ];
    for &kw in TERMINAL_KEYWORDS {
        if contains_ignore_ascii_case(title, kw) {
            domain |= DOMAIN_TERMINAL | DOMAIN_PROGRAMMING;
            break;
        }
    }

    domain
}

/// Checks whether `title` contains a file extension `ext` where the character
/// immediately following `ext` is not ASCII alphabetic (e.g. ".rs" matches
/// "main.rs" or "main.rs - Code", but NOT "feeds.rss").
fn has_extension(title: &str, ext: &str) -> bool {
    let bytes = title.as_bytes();
    let ext_bytes = ext.as_bytes();
    if bytes.len() < ext_bytes.len() {
        return false;
    }
    for i in 0..=(bytes.len() - ext_bytes.len()) {
        if bytes[i..i + ext_bytes.len()].eq_ignore_ascii_case(ext_bytes) {
            let after = i + ext_bytes.len();
            if after == bytes.len() || !bytes[after].is_ascii_alphabetic() {
                return true;
            }
        }
    }
    false
}

/// Case-insensitive substring search without heap allocation.
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let h_bytes = haystack.as_bytes();
    let n_bytes = needle.as_bytes();
    if h_bytes.len() < n_bytes.len() {
        return false;
    }
    h_bytes
        .windows(n_bytes.len())
        .any(|w| w.eq_ignore_ascii_case(n_bytes))
}

#[derive(Clone, Copy)]
struct MatchRecord {
    pos: usize,
    weight: u8,
}

/// Maximum distance (in bytes) between two signals to be considered co-occurring.
const MAX_CO_OCCURRENCE_DISTANCE: usize = 150;

fn classify_l3_idle_text(text: &str) -> u32 {
    let mut domain = 0;

    if evaluate_statistics_co_occurrence(text) {
        domain |= DOMAIN_STATISTICS;
    }

    if evaluate_programming_co_occurrence(text) {
        domain |= DOMAIN_PROGRAMMING;
    }

    domain
}

fn evaluate_statistics_co_occurrence(text: &str) -> bool {
    let mut matches = [MatchRecord { pos: 0, weight: 0 }; 32];
    let mut count = 0;

    // Compound phrases / strong statistical indicators (weight 2)
    const STRONG_STATS: &[&str] = &[
        "p-value",
        "p_value",
        "f-statistic",
        "f_statistic",
        "null hypothesis",
        "alternative hypothesis",
        "confidence interval",
        "standard deviation",
    ];

    for &phrase in STRONG_STATS {
        collect_substring_matches(text, phrase, 2, &mut matches, &mut count);
    }

    // Single words (weight 1) - guarded against isolated / distant appearance
    const SINGLE_STATS: &[&str] = &[
        "anova",
        "hypothesis",
        "t-test",
        "chi-square",
        "regression",
        "variance",
    ];

    for &word in SINGLE_STATS {
        collect_word_boundary_matches(text, word, 1, &mut matches, &mut count);
    }

    check_co_occurrence_threshold(&mut matches[..count], 2)
}

fn evaluate_programming_co_occurrence(text: &str) -> bool {
    // 1. Check strong syntax signatures (instant weight 2)
    if contains_ignore_ascii_case(text, "std::")
        || contains_ignore_ascii_case(text, "println!")
        || contains_ignore_ascii_case(text, "console.log")
        || contains_ignore_ascii_case(text, "pub fn ")
        || has_function_definition_syntax(text, "fn ")
        || has_function_definition_syntax(text, "def ")
    {
        return true;
    }

    let mut matches = [MatchRecord { pos: 0, weight: 0 }; 32];
    let mut count = 0;

    // Syntax operators
    const PROG_OPERATORS: &[&str] = &["::", "->", "=>"];
    for &op in PROG_OPERATORS {
        collect_substring_matches(text, op, 1, &mut matches, &mut count);
    }

    // Single words (weight 1)
    const PROG_WORDS: &[&str] = &["fn", "def", "impl", "struct", "class", "return"];
    for &word in PROG_WORDS {
        collect_word_boundary_matches(text, word, 1, &mut matches, &mut count);
    }

    check_co_occurrence_threshold(&mut matches[..count], 2)
}

/// Checks if `kw` (e.g. "fn " or "def ") is followed by an identifier and '(' within 40 bytes.
fn has_function_definition_syntax(text: &str, kw: &str) -> bool {
    let bytes = text.as_bytes();
    let kw_bytes = kw.as_bytes();
    if bytes.len() < kw_bytes.len() {
        return false;
    }
    for i in 0..=(bytes.len() - kw_bytes.len()) {
        if bytes[i..i + kw_bytes.len()].eq_ignore_ascii_case(kw_bytes) {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphabetic();
            if before_ok {
                let start = i + kw_bytes.len();
                let end = (start + 40).min(bytes.len());
                let slice = &bytes[start..end];
                if slice.contains(&b'(') {
                    return true;
                }
            }
        }
    }
    false
}

fn collect_substring_matches(
    text: &str,
    needle: &str,
    weight: u8,
    out: &mut [MatchRecord],
    count: &mut usize,
) {
    let bytes = text.as_bytes();
    let needle_bytes = needle.as_bytes();
    if bytes.len() < needle_bytes.len() {
        return;
    }
    for i in 0..=(bytes.len() - needle_bytes.len()) {
        if bytes[i..i + needle_bytes.len()].eq_ignore_ascii_case(needle_bytes) {
            if *count < out.len() {
                out[*count] = MatchRecord { pos: i, weight };
                *count += 1;
            }
        }
    }
}

fn collect_word_boundary_matches(
    text: &str,
    word: &str,
    weight: u8,
    out: &mut [MatchRecord],
    count: &mut usize,
) {
    let bytes = text.as_bytes();
    let word_bytes = word.as_bytes();
    if bytes.len() < word_bytes.len() {
        return;
    }
    for i in 0..=(bytes.len() - word_bytes.len()) {
        if bytes[i..i + word_bytes.len()].eq_ignore_ascii_case(word_bytes) {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphabetic();
            let after = i + word_bytes.len();
            let after_ok = after == bytes.len() || !bytes[after].is_ascii_alphabetic();
            if before_ok && after_ok {
                if *count < out.len() {
                    out[*count] = MatchRecord { pos: i, weight };
                    *count += 1;
                }
            }
        }
    }
}

/// Checks whether any window of width <= MAX_CO_OCCURRENCE_DISTANCE reaches `threshold` weight.
fn check_co_occurrence_threshold(matches: &mut [MatchRecord], threshold: u32) -> bool {
    if matches.is_empty() {
        return false;
    }

    // Sort matches by position (insertion sort)
    for i in 1..matches.len() {
        let key = matches[i];
        let mut j = i;
        while j > 0 && matches[j - 1].pos > key.pos {
            matches[j] = matches[j - 1];
            j -= 1;
        }
        matches[j] = key;
    }

    for i in 0..matches.len() {
        let mut total_weight = matches[i].weight as u32;
        if total_weight >= threshold {
            return true;
        }
        for j in (i + 1)..matches.len() {
            if matches[j].pos.saturating_sub(matches[i].pos) <= MAX_CO_OCCURRENCE_DISTANCE {
                total_weight += matches[j].weight as u32;
                if total_weight >= threshold {
                    return true;
                }
            } else {
                break;
            }
        }
    }

    false
}
