//! Subsystem A: Asymmetric Leaky Momentum & Fast-Track Technical Engine.
//!
//! Provides continuous language prior estimation with:
//! - Pure integer arithmetic (ZERO float operations in the hot path).
//! - 5-token sliding window tracking Markov transitions.
//! - Asymmetric leaky decay: 50% reduction towards neutral (50/50) at word/sentence boundaries.
//! - Static zero-allocation technical term bypass (API, PR, id, Docker, Git, NULL, etc.).

pub const WINDOW_CAPACITY: usize = 5;

/// Output weight representation for Thai and English language likelihood (0..=100).
/// Invariant: `th_weight + en_weight == 100`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageBias {
    pub th_weight: u8,
    pub en_weight: u8,
}

impl Default for LanguageBias {
    #[inline]
    fn default() -> Self {
        Self {
            th_weight: 50,
            en_weight: 50,
        }
    }
}

/// Token observation recorded in the sliding window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenObservation {
    pub is_thai: bool,
    pub is_technical: bool,
    pub len: u8,
}

/// Trait defining the momentum tracker contract.
pub trait MomentumTracker: Send + Sync {
    /// Observe a boundary delimiter (Space, Enter, punctuation) and decay accumulated momentum.
    fn observe_boundary(&mut self, delimiter: char);
    /// Observe a completed token with its detected language.
    fn observe_token(&mut self, token: &str, is_thai: bool);
    /// Compute current language bias prior (Zero-allocation, <= 1 µs).
    fn current_bias(&self) -> LanguageBias;
}

/// Engine managing continuous language momentum and fast-track bypass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MomentumEngine {
    /// Momentum offset from neutral (0).
    /// Range: [-50, 50], where +50 is 100% Thai and -50 is 100% English.
    momentum: i16,
    /// Fixed-capacity sliding window of the last 5 tokens (newest at index 0).
    window: [Option<TokenObservation>; WINDOW_CAPACITY],
    /// Number of active tokens in the sliding window (0..=5).
    window_count: usize,
}

impl MomentumEngine {
    /// Creates a new `MomentumEngine` at 50/50 neutral bias with an empty window.
    pub fn new() -> Self {
        Self {
            momentum: 0,
            window: [None; WINDOW_CAPACITY],
            window_count: 0,
        }
    }

    /// Resets the engine back to neutral 50/50 state and clears history.
    pub fn reset(&mut self) {
        self.momentum = 0;
        self.window = [None; WINDOW_CAPACITY];
        self.window_count = 0;
    }

    /// Observes a boundary delimiter.
    /// If the character is a recognized boundary (Space, Enter, Tab, punctuation),
    /// decays the accumulated momentum by 50% towards neutral 50/50.
    pub fn observe_boundary(&mut self, delimiter: char) {
        if is_boundary_delimiter(delimiter) {
            // Integer division by 2 truncates towards zero (neutral 50/50)
            self.momentum /= 2;
        }
    }

    /// Observes a token and its language classification.
    /// Updates sliding window and accumulates language momentum.
    pub fn observe_token(&mut self, token: &str, is_thai: bool) {
        if token.is_empty() {
            return;
        }

        let is_technical = self.is_fast_track_technical(token);

        if is_technical {
            // Technical terms fast-track bypass: immediately breaks Thai momentum
            if self.momentum > 0 {
                // Flip immediately to English dominance
                self.momentum = -25;
            } else {
                // Reinforce existing English bias
                self.momentum = (self.momentum - 25).max(-50);
            }
        } else if is_thai {
            // Markov transition check: examine previous token
            let prev_was_thai = self.window[0].map(|w| w.is_thai).unwrap_or(false);
            let step = if prev_was_thai {
                25 // Markov reinforcement for consecutive Thai
            } else {
                15 // Language switch / cold start
            };
            self.momentum = (self.momentum + step).min(50);
        } else {
            // English token
            let prev_was_english = self.window[0]
                .map(|w| !w.is_thai || w.is_technical)
                .unwrap_or(false);
            let step = if prev_was_english {
                -25 // Markov reinforcement for consecutive English
            } else if self.window[0].is_some() {
                -20 // Cross-language transition from Thai to English
            } else {
                -15 // Cold start
            };
            self.momentum = (self.momentum + step).max(-50);
        }

        // Shift sliding window to insert newest token at index 0
        let obs = TokenObservation {
            is_thai: if is_technical { false } else { is_thai },
            is_technical,
            len: token.len().min(255) as u8,
        };

        for i in (1..WINDOW_CAPACITY).rev() {
            self.window[i] = self.window[i - 1];
        }
        self.window[0] = Some(obs);

        if self.window_count < WINDOW_CAPACITY {
            self.window_count += 1;
        }
    }

    /// Computes the current language bias prior.
    /// Guaranteed pure integer math, zero heap allocation, <= 5 ns.
    #[inline]
    pub fn current_bias(&self) -> LanguageBias {
        let th = (50 + self.momentum).clamp(0, 100) as u8;
        let en = 100 - th;
        LanguageBias {
            th_weight: th,
            en_weight: en,
        }
    }

    /// Checks whether the token matches a known technical term that should bypass Thai bias.
    ///
    /// Recognizes terms such as: API, PR, id, Docker, Git, NULL, SQL, JSON, HTTP, URL, ID, UUID, etc.
    /// Case-insensitive, zero allocation, O(log N) binary search over static slice.
    pub fn is_fast_track_technical(&self, token: &str) -> bool {
        let cleaned = token.trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
        if cleaned.is_empty() || cleaned.len() > 32 || !cleaned.is_ascii() {
            return false;
        }

        TECHNICAL_TERMS
            .binary_search_by(|&term| cmp_ascii_case_insensitive(term, cleaned))
            .is_ok()
    }

    /// Returns the number of tokens currently recorded in the sliding window (0..=5).
    #[inline]
    pub fn window_count(&self) -> usize {
        self.window_count
    }

    /// Returns the active sliding window slice (newest at index 0).
    #[inline]
    pub fn window(&self) -> &[Option<TokenObservation>; WINDOW_CAPACITY] {
        &self.window
    }
}

impl Default for MomentumEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MomentumTracker for MomentumEngine {
    #[inline]
    fn observe_boundary(&mut self, delimiter: char) {
        MomentumEngine::observe_boundary(self, delimiter);
    }

    #[inline]
    fn observe_token(&mut self, token: &str, is_thai: bool) {
        MomentumEngine::observe_token(self, token, is_thai);
    }

    #[inline]
    fn current_bias(&self) -> LanguageBias {
        MomentumEngine::current_bias(self)
    }
}

/// Checks if a character is a boundary delimiter (whitespace, ASCII/Thai punctuation).
#[inline]
pub fn is_boundary_delimiter(c: char) -> bool {
    c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, 'ฯ' | 'ๆ' | '๏' | '๚' | '๛')
}

/// Case-insensitive ASCII comparison between static lowercase term and token.
#[inline]
fn cmp_ascii_case_insensitive(term: &str, token: &str) -> core::cmp::Ordering {
    let mut b_term = term.bytes();
    let mut b_tok = token.bytes().map(|b| b.to_ascii_lowercase());

    loop {
        match (b_term.next(), b_tok.next()) {
            (Some(x), Some(y)) => match x.cmp(&y) {
                core::cmp::Ordering::Equal => continue,
                other => return other,
            },
            (None, None) => return core::cmp::Ordering::Equal,
            (None, Some(_)) => return core::cmp::Ordering::Less,
            (Some(_), None) => return core::cmp::Ordering::Greater,
        }
    }
}

/// Static sorted list of ASCII lowercase technical terms for fast-track bypass.
/// MUST be kept in strict alphabetical order (verified by unit tests).
static TECHNICAL_TERMS: &[&str] = &[
    "ai",
    "ajax",
    "api",
    "app",
    "arg",
    "args",
    "ascii",
    "async",
    "auth",
    "await",
    "aws",
    "azure",
    "bin",
    "bitbucket",
    "bool",
    "branch",
    "bug",
    "byte",
    "cargo",
    "cd",
    "char",
    "ci",
    "clang",
    "class",
    "cli",
    "commit",
    "config",
    "const",
    "cors",
    "cpu",
    "crud",
    "css",
    "csv",
    "db",
    "debian",
    "debug",
    "def",
    "dev",
    "diff",
    "dist",
    "div",
    "dns",
    "docker",
    "dom",
    "enum",
    "env",
    "error",
    "export",
    "false",
    "fetch",
    "fix",
    "fixme",
    "float",
    "fn",
    "from",
    "ftp",
    "func",
    "gcc",
    "gcp",
    "git",
    "github",
    "gitlab",
    "gpu",
    "graphql",
    "grpc",
    "gui",
    "guid",
    "hash",
    "hdd",
    "href",
    "html",
    "http",
    "https",
    "i16",
    "i32",
    "i64",
    "i8",
    "id",
    "ide",
    "impl",
    "import",
    "index",
    "info",
    "init",
    "int",
    "io",
    "ip",
    "isize",
    "issue",
    "js",
    "json",
    "jsx",
    "jwt",
    "k8s",
    "key",
    "kubernetes",
    "let",
    "lib",
    "linux",
    "llm",
    "localhost",
    "macos",
    "main",
    "merge",
    "ml",
    "mr",
    "namespace",
    "nan",
    "nil",
    "nlp",
    "none",
    "nosql",
    "npm",
    "null",
    "oauth",
    "orm",
    "os",
    "package",
    "param",
    "params",
    "patch",
    "pip",
    "pnpm",
    "pr",
    "prop",
    "props",
    "public",
    "pull",
    "push",
    "py",
    "query",
    "ram",
    "rebase",
    "regex",
    "release",
    "repo",
    "req",
    "res",
    "rest",
    "return",
    "rom",
    "rpc",
    "rs",
    "rsa",
    "rustc",
    "schema",
    "sdk",
    "sha",
    "span",
    "sql",
    "src",
    "ssd",
    "ssh",
    "ssl",
    "static",
    "stdin",
    "stdout",
    "str",
    "struct",
    "svn",
    "table",
    "tcp",
    "tls",
    "todo",
    "token",
    "toml",
    "trait",
    "true",
    "ts",
    "tsx",
    "u16",
    "u32",
    "u64",
    "u8",
    "ubuntu",
    "udp",
    "undefined",
    "unicode",
    "uri",
    "url",
    "usize",
    "utf8",
    "uuid",
    "var",
    "vm",
    "void",
    "warn",
    "windows",
    "xml",
    "yaml",
    "yarn",
    "yield",
];

#[cfg(test)]
mod internal_tests {
    use super::*;

    #[test]
    fn test_technical_terms_are_strictly_sorted() {
        for window in TECHNICAL_TERMS.windows(2) {
            let a = window[0];
            let b = window[1];
            assert!(
                a < b,
                "TECHNICAL_TERMS must be strictly sorted: '{}' is not < '{}'",
                a,
                b
            );
        }
    }
}
