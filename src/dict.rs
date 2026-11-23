//! Word dictionaries used to decide whether a token is a real word.
//!
//! Hashed membership. The words are borrowed from the program itself (the
//! bundled lists are compiled in), not copied one by one: a word is copied
//! only when its lookup form differs (an English word with capitals), and
//! that copy lives as long as the program, as the dictionary does. This
//! took the dictionaries' heap from 10.2 MB to about 6
//! (`examples/startup_cost.rs`, docs/TYPING_BENCHMARK.md).

use std::collections::HashSet;
use std::sync::{OnceLock, RwLock};

/// A set of known words for one language, normalized for case-insensitive lookup.
///
/// Alongside the membership set it keeps the same words sorted, so it can also
/// answer *"could this token still grow into a word?"* — the question the live
/// correction path has to ask before it may destroy an in-flight token.
pub struct Dictionary {
    words: HashSet<&'static str>,
    /// Built on first prefix query only. Membership never needs it, and only
    /// the English list is ever asked for continuations, so the Thai list never
    /// pays for an index nobody reads — which matters against the resident-memory
    /// target in `docs/archive/PLAN.md`.
    sorted: OnceLock<Vec<&'static str>>,
    /// Words the user taught at runtime (auto-learn). Kept apart from the
    /// bundled list so they can be forgotten wholesale and so the sorted
    /// prefix index never has to be rebuilt; the overlay stays small enough
    /// that scanning it for continuations is cheaper than any index.
    overlay: RwLock<HashSet<String>>,
}

impl Dictionary {
    /// Build a dictionary from any iterator of words. The words are kept
    /// for the life of the program: meant for fixed lists (and tests), not
    /// for words that come and go (those are learned, see [`Self::learn`]).
    pub fn from_words<I, S>(iter: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self::from_keys(iter.into_iter().map(|s| {
            let key = normalize(s.as_ref());
            &*Box::leak(key.into_boxed_str())
        }))
    }

    /// Build a dictionary from words that live as long as the program (the
    /// bundled lists): borrowed, not copied, when already in lookup form.
    pub fn from_static(iter: impl IntoIterator<Item = &'static str>) -> Self {
        Self::from_keys(iter.into_iter().map(|s| {
            let t = s.trim();
            if t.chars().any(char::is_uppercase) {
                &*Box::leak(normalize(t).into_boxed_str())
            } else {
                t
            }
        }))
    }

    fn from_keys(keys: impl Iterator<Item = &'static str>) -> Self {
        Self {
            words: keys.filter(|s| !s.is_empty()).collect(),
            sorted: OnceLock::new(),
            overlay: RwLock::new(HashSet::new()),
        }
    }

    /// Is `word` a known word (case-insensitive)? Learned words count.
    pub fn contains(&self, word: &str) -> bool {
        with_normalized(word, |key| !key.is_empty() && self.contains_normalized(key))
    }

    /// Lookup for callers that already have a trimmed, lowercase token.
    pub(crate) fn contains_normalized(&self, key: &str) -> bool {
        self.words.contains(key) || self.overlay_contains(key)
    }

    /// Teach this dictionary a word at runtime. Returns `true` if it was new.
    pub fn learn(&self, word: &str) -> bool {
        let key = normalize(word);
        if key.is_empty() || self.words.contains(key.as_str()) {
            return false;
        }
        self.overlay
            .write()
            .map(|mut o| o.insert(key))
            .unwrap_or(false)
    }

    /// Forget every runtime-learned word; the bundled list is untouched.
    pub fn forget_learned(&self) {
        if let Ok(mut o) = self.overlay.write() {
            o.clear();
        }
    }

    /// Was this word learned at runtime (rather than bundled)?
    pub fn is_learned(&self, word: &str) -> bool {
        with_normalized(word, |key| !key.is_empty() && self.overlay_contains(key))
    }

    fn overlay_contains(&self, key: &str) -> bool {
        self.overlay
            .read()
            .map(|o| !o.is_empty() && o.contains(key))
            .unwrap_or(false)
    }

    /// Is there a known word that **starts with** `prefix` but is longer than it?
    ///
    /// This is the "live continuation" test. A token that can still grow into a
    /// real word is not yet evidence of anything: `diffe` is not an English word,
    /// but it is on the way to `different`, so converting it is destructive
    /// rather than helpful. Answered by binary search over the sorted words, so
    /// it costs a handful of comparisons and no extra allocation per query.
    pub fn has_extension(&self, prefix: &str) -> bool {
        with_normalized(prefix, |prefix| {
            if prefix.is_empty() {
                return false;
            }
            let sorted = self.sorted();
            let from = sorted.partition_point(|w| *w < prefix);
            sorted[from..]
                .iter()
                .take_while(|w| w.starts_with(prefix))
                .any(|w| *w != prefix)
                || self.overlay.read().is_ok_and(|o| {
                    !o.is_empty()
                        && o.iter()
                            .any(|w| w.len() > prefix.len() && w.starts_with(prefix))
                })
        })
    }

    /// The one known word that starts with `prefix` when **exactly one** word
    /// matches and it has at least `at_least` more characters after `prefix`.
    /// Two or more matching words (even if they share a longer common prefix)
    /// return `None`. Never blocks if the learned-words lock is contended.
    pub fn sure_completion(&self, prefix: &str, at_least: usize) -> Option<String> {
        with_normalized(prefix, |key| self.sure_completion_normalized(key, at_least))
    }

    pub(crate) fn sure_completion_normalized(
        &self,
        prefix: &str,
        at_least: usize,
    ) -> Option<String> {
        if prefix.is_empty() {
            return None;
        }
        let need = prefix.chars().count() + at_least;
        let sorted = self.sorted();
        let from = sorted.partition_point(|w| *w < prefix);
        let mut unique: Option<&str> = None;
        if let Some(&first) = sorted.get(from).filter(|w| w.starts_with(prefix)) {
            // Two or more bundled words match `prefix`: never offer a common
            // prefix when multiple words remain possible.
            if sorted.get(from + 1).is_some_and(|w| w.starts_with(prefix)) {
                return None;
            }
            if first.chars().count() < need {
                return None;
            }
            unique = Some(first);
        }
        let Ok(overlay) = self.overlay.try_read() else {
            return None;
        };
        if !overlay.is_empty() {
            for w in overlay.iter() {
                if !w.starts_with(prefix) {
                    continue;
                }
                if let Some(prev) = unique {
                    if prev != w.as_str() {
                        return None;
                    }
                } else {
                    unique = Some(w.as_str());
                }
            }
        }
        unique
            .filter(|c| c.chars().count() >= need)
            .map(str::to_string)
    }

    /// The words in order, for prefix questions (built on the first).
    fn sorted(&self) -> &[&'static str] {
        self.sorted.get_or_init(|| {
            let mut v: Vec<&'static str> = self.words.iter().copied().collect();
            v.sort_unstable();
            v
        })
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// Normalize a word for lookup: trim and lowercase. Lowercasing is a no-op for
/// Thai script, and folds English case so `Correct` matches `correct`.
fn normalize(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Run `f` on the trimmed, lowercased form of `s` without heap allocation for
/// already-lowercase tokens (including all Thai text) or ASCII tokens up to
/// 256 bytes.
fn with_normalized<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return f("");
    }
    if !trimmed.bytes().any(|b| b.is_ascii_uppercase())
        && (trimmed.is_ascii() || !trimmed.chars().any(char::is_uppercase))
    {
        return f(trimmed);
    }
    if trimmed.is_ascii() && trimmed.len() <= 256 {
        let mut buf = [0u8; 256];
        let len = trimmed.len();
        for (i, &b) in trimmed.as_bytes().iter().enumerate() {
            buf[i] = b.to_ascii_lowercase();
        }
        if let Ok(key) = std::str::from_utf8(&buf[..len]) {
            return f(key);
        }
    }
    let key = normalize(trimmed);
    f(&key)
}

/// Bundled English dictionary (common words).
pub fn english() -> &'static Dictionary {
    static D: OnceLock<Dictionary> = OnceLock::new();
    D.get_or_init(|| {
        Dictionary::from_static(
            include_str!("../assets/en_words.txt")
                .lines()
                .chain(tech_terms()),
        )
    })
}

/// The bundled technical terms (`assets/tech_terms.txt`) in their usual
/// casing: programming languages, frameworks, models, products, acronyms.
pub fn tech_terms() -> impl Iterator<Item = &'static str> {
    include_str!("../assets/tech_terms.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Short English abbreviations and names that are never read back as Thai
/// (`assets/en_short_keep.txt`); see [`crate::english::is_short_keep`].
pub fn en_short_keep() -> impl Iterator<Item = &'static str> {
    include_str!("../assets/en_short_keep.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Developer short forms (`assets/dev_short_forms.txt`: `id`, `url`, `cfg`,
/// `btn`...) that count as words in a name; see [`crate::english::is_dev_short_form`].
pub fn dev_short_forms() -> impl Iterator<Item = &'static str> {
    include_str!("../assets/dev_short_forms.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// The everyday Thai words (`assets/th_common.txt`), most useful first.
pub fn th_common() -> impl Iterator<Item = &'static str> {
    include_str!("../assets/th_common.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// The bundled Thai words, as listed (practice text is made from them).
pub fn thai_words() -> impl Iterator<Item = &'static str> {
    include_str!("../assets/th_words.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// The bundled English words, as listed.
pub fn english_words() -> impl Iterator<Item = &'static str> {
    include_str!("../assets/en_words.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Bundled Thai dictionary.
pub fn thai() -> &'static Dictionary {
    static D: OnceLock<Dictionary> = OnceLock::new();
    D.get_or_init(|| Dictionary::from_static(include_str!("../assets/th_words.txt").lines()))
}

/// Minimum characters remaining for a long-word completion offer (spec 6.4).
pub const MIN_COMPLETION_LEFT: usize = 5;

/// The rest of a long word (`run` has 3 or more letters, is not itself a
/// word, contains no uppercase ASCII letters, and **exactly one** word in
/// `en` or `th` starts with it with at least [`MIN_COMPLETION_LEFT`] more
/// characters): what Tab types to finish it.
pub fn completion_for(run: &str, en: &Dictionary, th: &Dictionary) -> Option<String> {
    let mut chars = run.chars();
    let first = chars.next()?;
    if ('\u{0E01}'..='\u{0E4E}').contains(&first) {
        let mut typed = 1usize;
        for c in chars {
            if !('\u{0E01}'..='\u{0E4E}').contains(&c) {
                return None;
            }
            typed += 1;
        }
        if typed < 3 || th.words.contains(run) {
            return None;
        }
        let whole = th.sure_completion_normalized(run, MIN_COMPLETION_LEFT)?;
        Some(whole.chars().skip(typed).collect())
    } else if first.is_ascii_lowercase() {
        let typed = run.len();
        if typed < 3 || !run.bytes().all(|b| b.is_ascii_lowercase()) || en.words.contains(run) {
            return None;
        }
        let whole = en.sure_completion_normalized(run, MIN_COMPLETION_LEFT)?;
        Some(whole.chars().skip(typed).collect())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_is_case_insensitive() {
        let d = Dictionary::from_words(["Correct", "hello"]);
        assert!(d.contains("correct"));
        assert!(d.contains("CORRECT"));
        assert!(!d.contains("nope"));
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn has_extension_finds_live_continuations() {
        let d = Dictionary::from_words(["different", "differ", "hello", "ok"]);
        // On the way to a longer word.
        assert!(d.has_extension("diffe"));
        assert!(d.has_extension("differ")); // exact word that still extends
        assert!(d.has_extension("hell"));
        // Complete and terminal: nothing longer starts with these.
        assert!(!d.has_extension("different"));
        assert!(!d.has_extension("hello"));
        assert!(!d.has_extension("ok"));
        // Not on the way to anything.
        assert!(!d.has_extension("zzz"));
        assert!(!d.has_extension(""));
        // Case-insensitive, like membership.
        assert!(d.has_extension("DIFFE"));
    }

    #[test]
    fn has_extension_matches_the_bundled_english_list() {
        let en = english();
        assert!(en.has_extension("diffe"));
        assert!(en.has_extension("compu"));
        assert!(en.has_extension("wri"));
        assert!(!en.has_extension("qqqq"));
    }

    #[test]
    fn learned_words_join_membership_and_continuations() {
        let d = Dictionary::from_words(["hello"]);
        assert!(!d.contains("kubernetes"));
        assert!(d.learn("Kubernetes"));
        assert!(!d.learn("kubernetes"), "learning twice is a no-op");
        assert!(!d.learn("hello"), "bundled words are never re-learned");
        assert!(d.contains("kubernetes"));
        assert!(d.is_learned("kubernetes"));
        assert!(d.has_extension("kuber"));
        d.forget_learned();
        assert!(!d.contains("kubernetes"));
        assert!(!d.has_extension("kuber"));
        assert!(d.contains("hello"));
    }

    #[test]
    fn bundled_lists_load_and_contain_basics() {
        assert!(english().contains("correct"));
        assert!(english().len() > 1000);
        assert!(thai().len() > 1000);
        assert!(thai().contains("สวัสดี"));
    }

    #[test]
    fn completion_is_only_what_every_word_shares() {
        let d = Dictionary::from_words(["ประชาสัมพันธ์", "สวัสดี", "สวัสดิการ", "hello"]);
        assert_eq!(
            d.sure_completion("ประชาสัมพั", 2).as_deref(),
            Some("ประชาสัมพันธ์")
        );
        assert_eq!(d.sure_completion("สวัส", 2), None);
        assert_eq!(d.sure_completion("hel", 5), None);
        assert_eq!(d.sure_completion("hel", 2).as_deref(), Some("hello"));
        assert_eq!(d.sure_completion("xyz", 1), None);
        // With the bundled list: a long word, a common start.
        let th = thai();
        assert!(th.sure_completion("ประชาสัมพั", 2).is_some());
        assert_eq!(th.sure_completion("สวัส", 2), None);
    }

    #[test]
    fn a_long_thai_prefix_is_completed() {
        let en = Dictionary::from_words(["hello"]);
        let th = Dictionary::from_words(["ประชาสัมพันธ์", "สวัสดี"]);
        assert_eq!(
            completion_for("ประชาสั", &en, &th).as_deref(),
            Some("มพันธ์")
        );
        assert_eq!(
            completion_for("ประชาสัม", &en, &th).as_deref(),
            Some("พันธ์")
        );
        assert_eq!(
            completion_for("ประชาสั", english(), thai()).as_deref(),
            Some("มพันธ์")
        );
        assert_eq!(
            completion_for("ประชาสัม", english(), thai()).as_deref(),
            Some("พันธ์")
        );
    }

    #[test]
    fn a_finished_word_is_not_completed() {
        let en = Dictionary::from_words(["inter", "internationalization"]);
        let th = Dictionary::from_words(["ประชา", "ประชาสัมพันธ์"]);
        assert_eq!(completion_for("ประชา", &en, &th), None);
        assert_eq!(completion_for("ประชาสัมพันธ์", &en, &th), None);
        assert_eq!(completion_for("inter", &en, &th), None);
        assert_eq!(completion_for("internationalization", &en, &th), None);
        assert_eq!(completion_for("ประชา", english(), thai()), None);
        assert_eq!(completion_for("สวัสดี", english(), thai()), None);
    }

    #[test]
    fn fewer_than_five_left_gives_nothing() {
        let en = Dictionary::from_words(["international", "hello"]);
        let th = Dictionary::from_words(["ประชาสัมพันธ์"]);
        assert_eq!(completion_for("ประชาสัมพ", &en, &th), None);
        assert_eq!(completion_for("ประชาสัมพั", &en, &th), None);
        assert_eq!(completion_for("internati", &en, &th), None);
        assert_eq!(completion_for("hel", &en, &th), None);
        assert_eq!(
            completion_for("ประชาสัม", &en, &th).as_deref(),
            Some("พันธ์")
        );
        assert_eq!(
            completion_for("internat", &en, &th).as_deref(),
            Some("ional")
        );
    }

    #[test]
    fn english_prefix_with_one_way_on_is_completed() {
        let en = Dictionary::from_words(["internationalization"]);
        let th = Dictionary::from_words(["สวัสดี"]);
        assert_eq!(
            completion_for("internation", &en, &th).as_deref(),
            Some("alization")
        );
        let learned = Dictionary::from_words(["hello"]);
        learned.learn("microarchitecture");
        assert_eq!(
            completion_for("microarch", &learned, &th).as_deref(),
            Some("itecture")
        );
        assert_eq!(
            completion_for("wangchan", english(), thai()).as_deref(),
            Some("berta")
        );
    }

    #[test]
    fn two_ways_on_gives_nothing() {
        let en = Dictionary::from_words(["international", "interpretation"]);
        let th =
            Dictionary::from_words(["ประชาสัมพันธ์", "ประชาสงเคราะห์", "สวัสดี", "สวัสดิการ"]);
        assert_eq!(completion_for("inter", &en, &th), None);
        assert_eq!(completion_for("ประชาส", &en, &th), None);
        assert_eq!(completion_for("สวัส", &en, &th), None);
        assert_eq!(completion_for("ประชาส", english(), thai()), None);
        assert_eq!(completion_for("สวัส", english(), thai()), None);
    }

    #[test]
    fn two_candidates_sharing_long_prefix_gives_nothing() {
        let en = Dictionary::from_words(["internationalism", "internationalize"]);
        let th = Dictionary::from_words(["สวัสดี"]);
        // Both words share `internationali` (8 chars past `intern`), but two
        // candidates remain so neither `sure_completion` nor `completion_for`
        // may offer their common prefix.
        assert_eq!(en.sure_completion("intern", 5), None);
        assert_eq!(completion_for("intern", &en, &th), None);

        // Unique candidate with >= 5 left completes; once a second matching
        // candidate is learned, it stops completing.
        let single = Dictionary::from_words(["internationalism"]);
        assert_eq!(
            single.sure_completion("intern", 5).as_deref(),
            Some("internationalism")
        );
        assert_eq!(
            completion_for("intern", &single, &th).as_deref(),
            Some("ationalism")
        );
        single.learn("internationalize");
        assert_eq!(single.sure_completion("intern", 5), None);
        assert_eq!(completion_for("intern", &single, &th), None);

        // Two learned candidates sharing >= 5 chars also give nothing.
        let learned = Dictionary::from_words(["hello"]);
        learned.learn("microarchitecture");
        assert_eq!(
            completion_for("micro", &learned, &th).as_deref(),
            Some("architecture")
        );
        learned.learn("microarchitectures");
        assert_eq!(completion_for("micro", &learned, &th), None);
    }

    #[test]
    fn uppercase_english_run_is_not_completed() {
        let en = Dictionary::from_words(["international"]);
        let th = Dictionary::from_words(["สวัสดี"]);
        assert_eq!(
            completion_for("internat", &en, &th).as_deref(),
            Some("ional")
        );
        assert_eq!(completion_for("INTERNAT", &en, &th), None);
        assert_eq!(completion_for("Internat", &en, &th), None);
        assert_eq!(completion_for("interNat", &en, &th), None);
    }

    #[test]
    fn contended_overlay_skips_completion_without_blocking() {
        let en = Dictionary::from_words(["international"]);
        let th = Dictionary::from_words(["สวัสดี"]);
        let _write = en.overlay.write().unwrap();
        assert_eq!(en.sure_completion("internat", 5), None);
        assert_eq!(completion_for("internat", &en, &th), None);
    }

    #[test]
    fn per_key_no_completion_cost_stays_small_over_10k_calls() {
        use std::time::{Duration, Instant};
        let en = english();
        let th = thai();
        let _ = en.has_extension("warm");
        let _ = th.has_extension("warm");
        let started = Instant::now();
        for _ in 0..10_000 {
            assert_eq!(completion_for("xxxxxxxxxx", en, th), None);
            assert_eq!(completion_for("สวัส", en, th), None);
            assert_eq!(completion_for("xx", en, th), None);
        }
        assert!(
            started.elapsed() < Duration::from_millis(250),
            "10k no-completion lookups took {:?}",
            started.elapsed()
        );
    }
}
