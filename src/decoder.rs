//! Subsystem C: Speculative Dual-Hypothesis Decoder & Boundary Invariant Engine.

use crate::dict;
use crate::domain::{DOMAIN_PROGRAMMING, DOMAIN_STATISTICS};
use crate::english;
use crate::layout::{en_to_th, th_to_en};
use crate::momentum::LanguageBias;
use crate::segment;
use crate::thai_text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeAction {
    KeepAsIs,
    ConvertBoundary {
        before: String,
        after: String,
        target_layout_is_thai: bool,
    },
    ImmediateHardCorrection {
        replace_len: usize,
        insert: String,
        target_layout_is_thai: bool,
    },
}

pub struct DualHypothesisDecoder {}

impl DualHypothesisDecoder {
    pub fn new() -> Self {
        Self {}
    }

    pub fn evaluate(
        &self,
        token: &str,
        at_boundary: bool,
        bias: LanguageBias,
        domain: u32,
    ) -> DecodeAction {
        if token.is_empty() {
            return DecodeAction::KeepAsIs;
        }

        // 1. Protected tokens: mathematical/statistical formulas (e.g. "ร = 5", "ก = 1")
        if is_protected_token(token) {
            return DecodeAction::KeepAsIs;
        }

        // 1.1 Developer & CLI Syntax Shield:
        // CLI flags (-v, -rf, --version), paths (./build, /etc, ~\), env vars ($PATH, %TEMP%),
        // operators (|, &&, >), and core CLI commands (git, docker, npm, cargo, etc.)
        // 1.1b Markdown & Knowledge Base Prose Syntax Shield:
        // Headers (#), task lists (- [ ]), blockquotes (>), links, and frontmatter (---)
        if crate::code::is_cli_syntax_token(token) || crate::code::is_markdown_syntax_token(token) {
            return DecodeAction::KeepAsIs;
        }

        // 1.2 Smart Paired Delimiter Recovery:
        // Recovers cross-layout slips on closing paired delimiters ("OAuth. -> "OAuth", (Meetingจ -> (Meeting), etc.)
        if let Some(recovered) = crate::policy::recover_asymmetric_delimiters(token) {
            let replace_len = token.chars().count();
            if at_boundary {
                return DecodeAction::ConvertBoundary {
                    before: token.to_string(),
                    after: recovered,
                    target_layout_is_thai: false,
                };
            } else {
                return DecodeAction::ImmediateHardCorrection {
                    replace_len,
                    insert: recovered,
                    target_layout_is_thai: false,
                };
            }
        }

        // 2. Intra-Thai Orthotactic Healing:
        // Before checking impossible Thai clusters, heal intra-Thai typos (mark inversions,
        // Sara Am variations, chatter mark deduplication, or Kedmanee shift slips).
        // Only tokens that do not start with a floating mark (which are English slips) are candidates.
        if !token.is_ascii() && !starts_with_floating_mark(token) {
            let healed = thai_text::heal_orthotactics(token);
            if healed != token {
                if !at_boundary && crate::policy::has_pending_joined_prose(token, dict::thai()) {
                    return DecodeAction::KeepAsIs;
                }
                let replace_len = token.chars().count();
                if at_boundary {
                    return DecodeAction::ConvertBoundary {
                        before: token.to_string(),
                        after: healed,
                        target_layout_is_thai: true,
                    };
                } else {
                    return DecodeAction::ImmediateHardCorrection {
                        replace_len,
                        insert: healed,
                        target_layout_is_thai: true,
                    };
                }
            }
        }

        // 3. Hard Orthotactic Invariant:
        // Impossible Thai clusters immediately trigger ImmediateHardCorrection even when at_boundary == false.
        if !token.is_ascii() && is_impossible_thai_cluster(token) {
            if !at_boundary && crate::policy::has_pending_joined_prose(token, dict::thai()) {
                return DecodeAction::KeepAsIs;
            }
            let insert = th_to_en(token);
            let replace_len = token.chars().count();
            if at_boundary {
                return DecodeAction::ConvertBoundary {
                    before: token.to_string(),
                    after: insert,
                    target_layout_is_thai: false,
                };
            } else {
                return DecodeAction::ImmediateHardCorrection {
                    replace_len,
                    insert,
                    target_layout_is_thai: false,
                };
            }
        }

        // 3. Deferred Boundary Invariant:
        // Mid-word (at_boundary == false), all non-violating ambiguous tokens MUST stay as-is!
        if !at_boundary {
            return DecodeAction::KeepAsIs;
        }

        // 4. Boundary Scoring:
        // At word boundary (at_boundary == true), evaluate dual hypotheses using dictionaries,
        // language bias, and semantic domain.
        self.evaluate_boundary(token, bias, domain)
    }

    fn evaluate_boundary(&self, token: &str, bias: LanguageBias, domain: u32) -> DecodeAction {
        let has_th = has_thai(token);
        let has_lt = has_latin(token);

        // Mixed script or non-alphabetic tokens: keep as-is
        if (has_th && has_lt) || (!has_th && !has_lt) {
            return DecodeAction::KeepAsIs;
        }

        if has_th {
            // As-is layout is Thai; converted is English
            let as_is = token;
            let converted = th_to_en(as_is);

            let score_th = score_thai(as_is);
            let score_en = score_english(&converted, domain);

            let weighted_th = (score_th * bias.th_weight as i32) / 50;
            let weighted_en = (score_en * bias.en_weight as i32) / 50;

            if weighted_en > weighted_th {
                DecodeAction::ConvertBoundary {
                    before: as_is.to_string(),
                    after: converted,
                    target_layout_is_thai: false,
                }
            } else {
                DecodeAction::KeepAsIs
            }
        } else {
            // As-is layout is English; converted is Thai
            let as_is = token;
            let converted = en_to_th(as_is);

            let score_en = score_english(as_is, domain);
            let score_th = score_thai(&converted);

            let weighted_en = (score_en * bias.en_weight as i32) / 50;
            let weighted_th = (score_th * bias.th_weight as i32) / 50;

            if weighted_th > weighted_en {
                DecodeAction::ConvertBoundary {
                    before: as_is.to_string(),
                    after: converted,
                    target_layout_is_thai: true,
                }
            } else {
                DecodeAction::KeepAsIs
            }
        }
    }
}

impl Default for DualHypothesisDecoder {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn has_thai(s: &str) -> bool {
    s.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
}

#[inline]
fn has_latin(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_alphabetic())
}

#[inline]
fn is_thai_consonant(c: char) -> bool {
    ('\u{0E01}'..='\u{0E2E}').contains(&c)
}

#[inline]
fn is_leading_vowel(c: char) -> bool {
    matches!(c, '\u{0E40}' | '\u{0E41}' | '\u{0E42}' | '\u{0E43}' | '\u{0E44}')
}

#[inline]
fn is_upper_vowel(c: char) -> bool {
    matches!(c, '\u{0E31}' | '\u{0E34}'..='\u{0E37}' | '\u{0E47}' | '\u{0E4D}')
}

#[inline]
fn is_lower_vowel(c: char) -> bool {
    matches!(c, '\u{0E38}' | '\u{0E39}' | '\u{0E3A}')
}

#[inline]
fn is_tone(c: char) -> bool {
    matches!(c, '\u{0E48}'..='\u{0E4B}')
}

#[inline]
fn is_diacritic(c: char) -> bool {
    matches!(c, '\u{0E4C}' | '\u{0E4E}')
}

#[inline]
fn starts_with_floating_mark(s: &str) -> bool {
    if let Some(first) = s.chars().find(|&c| ('\u{0E00}'..='\u{0E7F}').contains(&c)) {
        is_tone(first)
            || is_upper_vowel(first)
            || is_lower_vowel(first)
            || is_diacritic(first)
            || is_following_vowel(first)
            || is_repetition_or_abbrev(first)
    } else {
        false
    }
}

fn is_following_vowel(c: char) -> bool {
    matches!(c, '\u{0E30}' | '\u{0E32}' | '\u{0E33}' | '\u{0E45}')
}

#[inline]
fn is_repetition_or_abbrev(c: char) -> bool {
    matches!(c, '\u{0E46}' | '\u{0E2F}')
}

/// Detects impossible Thai clusters violating phonotactics and orthotactic rules.
pub fn is_impossible_thai_cluster(s: &str) -> bool {
    let mut thai_chars = s
        .chars()
        .filter(|&c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
    let Some(first) = thai_chars.next() else {
        return false;
    };

    // Rule 1: Floating marks / vowels at the start of the token
    if is_tone(first)
        || is_upper_vowel(first)
        || is_lower_vowel(first)
        || is_diacritic(first)
        || is_following_vowel(first)
        || is_repetition_or_abbrev(first)
    {
        return true;
    }

    // Rule 2: Examine adjacent Thai character sequences
    for (c1, c2) in std::iter::once(first).chain(thai_chars.clone()).zip(thai_chars) {

        // Duplicate following vowels: ะะ, าา, ำำ, ๅๅ, ๆๆ, ์์
        if (c1 == '\u{0E30}' && c2 == '\u{0E30}')
            || (c1 == '\u{0E32}' && c2 == '\u{0E32}')
            || (c1 == '\u{0E33}' && c2 == '\u{0E33}')
            || (c1 == '\u{0E45}' && c2 == '\u{0E45}')
            || (c1 == '\u{0E46}' && c2 == '\u{0E46}')
            || (c1 == '\u{0E4C}' && c2 == '\u{0E4C}')
        {
            return true;
        }

        // Consecutive tone marks: e.g. ่่, ้้, ่้, ้่
        if is_tone(c1) && is_tone(c2) {
            return true;
        }

        // Consecutive upper vowels: e.g. ิิ, ีี, ัั, ิี
        if is_upper_vowel(c1) && is_upper_vowel(c2) {
            return true;
        }

        // Consecutive lower vowels: e.g. ุุ, ูู
        if is_lower_vowel(c1) && is_lower_vowel(c2) {
            return true;
        }

        // Upper vowel + lower vowel or lower vowel + upper vowel
        if (is_upper_vowel(c1) && is_lower_vowel(c2)) || (is_lower_vowel(c1) && is_upper_vowel(c2))
        {
            return true;
        }

        // Leading vowel followed by tone mark, upper/lower vowel, or following vowel
        if is_leading_vowel(c1)
            && (is_tone(c2)
                || is_upper_vowel(c2)
                || is_lower_vowel(c2)
                || is_following_vowel(c2)
                || is_diacritic(c2)
                || is_repetition_or_abbrev(c2)
                || (is_leading_vowel(c2) && !(c1 == '\u{0E40}' && c2 == '\u{0E40}')))
        {
            return true;
        }

        // Following vowel 'ะ' followed by tone or another vowel/diacritic
        if c1 == '\u{0E30}'
            && (is_tone(c2)
                || is_upper_vowel(c2)
                || is_lower_vowel(c2)
                || is_following_vowel(c2)
                || is_diacritic(c2))
        {
            return true;
        }

        // Following vowel 'า' followed by tone or upper/lower vowel (าะ is allowed for เอาะ)
        if c1 == '\u{0E32}'
            && (is_tone(c2)
                || is_upper_vowel(c2)
                || is_lower_vowel(c2)
                || is_diacritic(c2)
                || (is_following_vowel(c2) && c2 != '\u{0E30}'))
        {
            return true;
        }

        // Following vowel 'ำ' followed by tone, vowel, or diacritic
        if c1 == '\u{0E33}'
            && (is_tone(c2)
                || is_upper_vowel(c2)
                || is_lower_vowel(c2)
                || is_following_vowel(c2)
                || is_diacritic(c2))
        {
            return true;
        }

        // Thanthakhat '์' followed by tone or vowel
        if c1 == '\u{0E4C}'
            && (is_tone(c2)
                || is_upper_vowel(c2)
                || is_lower_vowel(c2)
                || is_following_vowel(c2))
        {
            return true;
        }

        // Tone mark followed by upper vowel or lower vowel
        if is_tone(c1) && (is_upper_vowel(c2) || is_lower_vowel(c2)) {
            return true;
        }
    }

    false
}

fn is_protected_token(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() {
        return false;
    }

    // Pattern: "ร = 5", "ก = 1", "ร < 10", etc.
    let parts: Vec<&str> = t.split_whitespace().collect();
    if parts.len() == 3 {
        let var = parts[0];
        let op = parts[1];
        let val = parts[2];
        if matches!(op, "=" | "<" | ">" | "<=" | ">=" | "==" | "!=")
            && is_valid_number(val)
            && (var.chars().all(is_thai_consonant) || var == "R^2" || var == "chi^2")
        {
            return true;
        }
    } else {
        for op in ["<=", ">=", "==", "!=", "=", "<", ">"] {
            if let Some((var, val)) = t.split_once(op) {
                let var = var.trim();
                let val = val.trim();
                if !var.is_empty()
                    && !val.is_empty()
                    && is_valid_number(val)
                    && var.chars().all(is_thai_consonant)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn is_valid_number(s: &str) -> bool {
    let s = s.strip_prefix('+').or_else(|| s.strip_prefix('-')).unwrap_or(s);
    if s.is_empty() {
        return false;
    }
    s.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn score_thai(text: &str) -> i32 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if is_impossible_thai_cluster(trimmed) {
        return -1000;
    }

    let th_dict = dict::thai();
    if th_dict.contains(trimmed) {
        return 100 + (trimmed.chars().count() as i32 * 5);
    }

    if segment::is_fully_known(trimmed, th_dict) {
        return 85 + (trimmed.chars().count() as i32 * 4);
    }

    let segs = segment::segment(trimmed, th_dict);
    let total_chars = trimmed.chars().count();
    let known_chars: usize = segs
        .iter()
        .filter(|s| s.known)
        .map(|s| s.text.chars().count())
        .sum();

    if total_chars > 0 && known_chars > 0 {
        let ratio = (known_chars as f32) / (total_chars as f32);
        if ratio >= 0.75 {
            return 50 + (ratio * 30.0) as i32;
        }
    }

    0
}

fn score_english(text: &str, domain: u32) -> i32 {
    let trimmed = text.trim_matches(|c: char| !c.is_alphanumeric());
    if trimmed.is_empty() {
        return 0;
    }
    let lower = trimmed.to_lowercase();

    // 1. Statistics domain bonus
    if (domain & DOMAIN_STATISTICS) != 0 && is_statistics_term(&lower) {
        return 130 + (trimmed.len() as i32 * 2);
    }

    // 2. Programming domain bonus
    if (domain & DOMAIN_PROGRAMMING) != 0 && is_programming_term(&lower) {
        return 120 + (trimmed.len() as i32 * 2);
    }

    // 3. Fast-track technical terms (Docker, Git, API, PR, ID, etc.)
    if is_fast_track_technical(&lower) {
        return 115 + (trimmed.len() as i32 * 2);
    }

    // 4. Standard English dictionary lookup
    let en_dict = dict::english();
    if en_dict.contains(&lower) {
        // Short obscure abbreviation / fragment check:
        // Words with <= 3 characters that are NOT frequent common words (e.g. "sd", "tio", "dao")
        // receive a lower score in general domain to avoid false positive conversions against common Thai words.
        if lower.len() <= 3 && !english::is_common(&lower) {
            return 50;
        }
        return 100 + (trimmed.len() as i32 * 5);
    }

    0
}

fn is_statistics_term(s: &str) -> bool {
    matches!(
        s,
        "sd" | "df"
            | "ci"
            | "se"
            | "or"
            | "rr"
            | "auc"
            | "aic"
            | "bic"
            | "ph"
            | "anova"
            | "regression"
            | "mean"
            | "median"
            | "mode"
            | "var"
            | "variance"
            | "cov"
            | "covariance"
            | "std"
            | "norm"
            | "dist"
            | "stat"
            | "stats"
    )
}

fn is_programming_term(s: &str) -> bool {
    is_fast_track_technical(s)
        || matches!(
            s,
            "fn" | "let"
                | "mut"
                | "pub"
                | "struct"
                | "impl"
                | "enum"
                | "trait"
                | "type"
                | "async"
                | "await"
                | "var"
                | "val"
                | "def"
                | "class"
                | "import"
                | "return"
                | "int"
                | "str"
                | "bool"
                | "char"
                | "usize"
                | "i32"
                | "u32"
                | "i64"
                | "u64"
                | "f32"
                | "f64"
                | "const"
                | "if"
                | "else"
                | "while"
                | "for"
                | "loop"
                | "break"
                | "continue"
                | "match"
                | "case"
                | "package"
                | "mod"
                | "use"
                | "crate"
                | "super"
                | "self"
                | "this"
        )
}

fn is_fast_track_technical(s: &str) -> bool {
    matches!(
        s,
        "api"
            | "pr"
            | "id"
            | "docker"
            | "git"
            | "null"
            | "nil"
            | "json"
            | "yaml"
            | "toml"
            | "http"
            | "https"
            | "ssh"
            | "sql"
            | "db"
            | "code"
            | "diff"
            | "grep"
            | "rust"
            | "cargo"
            | "linux"
            | "macos"
            | "windows"
            | "ci"
            | "cd"
            | "cpu"
            | "ram"
            | "gpu"
            | "io"
            | "os"
            | "uri"
            | "url"
            | "html"
            | "css"
            | "js"
            | "ts"
            | "wasm"
    )
}
