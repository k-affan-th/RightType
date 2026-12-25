//! Pure, testable policy for automatic boundary correction.
//!
//! The Windows hook supplies the active keyboard-layout identifier and a token
//! completed by whitespace. This module is the single production decision point
//! for whether that token is eligible for automatic correction.

use crate::detect::{self, Confidence, Detection, Evidence};
pub use crate::dict::completion_for;
use crate::dict::Dictionary;
use crate::english;
use crate::layout::{en_to_th, th_to_en, ThaiVariant};
use crate::secret::{self, SecretKind};
use crate::segment;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use zeroize::Zeroizing;

/// Shortest in-flight token the live path will consider at all. Two-character
/// candidates are excluded because valid short words (`สว`) are frequently true
/// prefixes of longer intended words (`สวัสดี`).
pub const MIN_LIVE_COMMIT_CHARS: usize = 3;

/// The English reading of an unfinished Thai-layout token. A longer English
/// prefix can switch the layout before the whole word is known. Only the
/// keys already typed are written.
pub fn live_english(run: &str, en: &Dictionary, th: &Dictionary) -> Option<String> {
    const MIN_ENGLISH_LETTERS: usize = 5;
    const MIN_PREFIX_LETTERS: usize = 7;
    if run.chars().count() < MIN_ENGLISH_LETTERS {
        return None;
    }
    let keys = Zeroizing::new(th_to_en(run));
    if !keys.bytes().all(|c| c.is_ascii_alphabetic())
        // Rare fragments and all-caps key runs collide with Thai typos.
        || !keys.bytes().skip(1).all(|c| c.is_ascii_lowercase())
    {
        return None;
    }
    let known = en.contains(&keys)
        && (keys.len() >= MIN_PREFIX_LETTERS
            || english::is_common(&keys)
            || english::is_tech_term(&keys));
    let has_continuation = keys.len() >= MIN_PREFIX_LETTERS && en.has_extension(&keys);
    if (!known && !has_continuation)
        || th.contains(run)
        || crate::abbrev::reads_as_abbreviation(run, th)
        || segment::is_viable_prefix(run, th)
    {
        return None;
    }
    if has_continuation {
        return Some(keys.to_string());
    }
    let d = detect_token(run, InputLayout::ThaiKedmanee, en, th)?;
    let corrected = Zeroizing::new(d.corrected);
    (d.confidence == Confidence::High && *corrected == *keys).then(|| corrected.to_string())
}

/// D-008: keystrokes a Thai reading must survive before the run is anchored —
/// the layout switched, the run released, and the reading no longer revisable.
///
/// Measured against the bundled dictionaries. At 4, every Thai sentence in the
/// corpus still arrives intact — including ones containing loanwords and names
/// that leave the dictionary — while mistyped English recovers 2.3x more often
/// than under a one-shot commit (2.36% of out-of-vocabulary typos mangled,
/// against 5.45%). At 5 and above the window is long enough that a Thai run
/// containing an unknown word is withdrawn wholesale instead of anchored, which
/// loses whole sentences; at 1 the behaviour degenerates back to D-007.
pub const COMMIT_HORIZON: usize = 4;

/// Exact keyboard layouts whose physical-key tables are bundled in v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputLayout {
    UsQwerty,
    ThaiKedmanee,
}

pub const KLID_US_QWERTY: u32 = 0x0000_0409;
pub const KLID_THAI_KEDMANEE: u32 = 0x0000_041E;

/// Resolve a Windows `HKL` (or KLID) to a layout RightType has a table for.
///
/// The low word is the language, the high word the keyboard (zero, or equal
/// to the language, for the language's default keyboard).
///
/// * **English**: any keyboard the registry knows (US, UK, Dvorak, Colemak;
///   see [`crate::layout::registry`]). Which one is reported by
///   [`english_variant_of`].
/// * **Thai**: any keyboard the registry knows (Kedmanee, Pattachote,
///   Manoonchai), reported by [`thai_variant_of`].
///
/// Anything else (other keyboards, other languages) is `None`: RightType
/// stays out.
pub fn supported_layout_id(hkl: u32) -> Option<InputLayout> {
    use crate::layout::registry::{detect, Language};
    match detect(hkl)?.language {
        Language::English => Some(InputLayout::UsQwerty),
        Language::Thai => Some(InputLayout::ThaiKedmanee),
    }
}

/// The layout a manual flip should read ambiguous symbols as. Exact where the
/// keyboard is one RightType reads keys with ([`supported_layout_id`]); for any
/// other Thai or English keyboard (a handle Windows reports differently) the
/// language alone decides, so `.` is still `"` on a Thai keyboard and `ใ` on an
/// English one rather than silently falling back to English.
pub fn flip_layout_id(hkl: u32) -> Option<crate::layout::LayoutId> {
    use crate::layout::LayoutId;
    match supported_layout_id(hkl) {
        Some(InputLayout::UsQwerty) => Some(LayoutId::QwertyEn),
        Some(InputLayout::ThaiKedmanee) => Some(LayoutId::Kedmanee),
        None => match (hkl & 0xFFFF) & 0x3FF {
            0x1E => Some(LayoutId::Kedmanee),
            0x09 => Some(LayoutId::QwertyEn),
            _ => None,
        },
    }
}

/// Web addresses, email addresses and numbers typed with the Thai keyboard
/// on are put back (on by default; the typist can turn it off).
static FIXES_ADDRESSES: AtomicBool = AtomicBool::new(true);

pub fn fixes_addresses() -> bool {
    FIXES_ADDRESSES.load(Ordering::Relaxed)
}

pub fn set_fixes_addresses(on: bool) {
    FIXES_ADDRESSES.store(on, Ordering::Relaxed);
}

/// Short symbol-only text typed on the Thai keyboard (`-/` for 32, `-` for 3)
/// read as the number. Off by default: such a token is also real Thai
/// punctuation and a lone number-row letter.
static READS_SHORT_NUMBERS: AtomicBool = AtomicBool::new(false);

pub fn reads_short_numbers() -> bool {
    READS_SHORT_NUMBERS.load(Ordering::Relaxed)
}

pub fn set_reads_short_numbers(on: bool) {
    READS_SHORT_NUMBERS.store(on, Ordering::Relaxed);
}

/// Whether `hkl` is the keyboard whose table is in use: the Thai and the
/// English keyboard last seen (both are noted from the keyboard in use).
pub fn is_preferred_layout(hkl: u32) -> bool {
    use crate::layout::{english_variant, thai_variant};
    match crate::layout::registry::detect(hkl) {
        Some(d) => {
            d.table.thai_variant() == Some(thai_variant())
                || d.table.english_variant() == Some(english_variant())
        }
        None => false,
    }
}

/// Which English keyboard an English `HKL` uses, if RightType knows it.
pub fn english_variant_of(hkl: u32) -> Option<crate::layout::EnglishVariant> {
    crate::layout::registry::detect(hkl)?
        .table
        .english_variant()
}

/// Which Thai keyboard a Thai `HKL` uses, if RightType knows it.
pub fn thai_variant_of(hkl: u32) -> Option<ThaiVariant> {
    crate::layout::registry::detect(hkl)?.table.thai_variant()
}

/// Evaluate one token completed by a whitespace boundary.
///
/// "English" here is wider than dictionary membership: compounds of frequent
/// words and user-learned words count too (see [`english`]), in both
/// directions. On the US layout that keeps `middleware` from being rewritten
/// as Thai; on the Thai layout it lets `workflow` typed by mistake come back.
pub fn detect_token(
    token: &str,
    layout: InputLayout,
    en: &Dictionary,
    th: &Dictionary,
) -> Option<Detection> {
    let has_thai = token
        .chars()
        .any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
    let has_latin = token.chars().any(|c| c.is_ascii_alphabetic());
    match layout {
        InputLayout::UsQwerty => {
            if !has_latin && !has_thai {
                return us_layout_letterless(token, th);
            }
            if !has_latin
                || has_thai
                || english::is_measurement_notation(
                    token.trim().trim_matches(['(', ')', '"', ',', '.']),
                )
                || english::is_compound(token.trim())
            {
                return None;
            }
            if let Some(d) = us_layout_abbreviation(token, th) {
                return Some(d);
            }
            if let Some(d) = joined_technical_reading(token, layout, en, th) {
                return Some(d);
            }
            // `!` `?` `)` after a Thai word are meant as typed (no Thai word
            // ends with their Kedmanee letters): read the word without them
            // first, or the whole reading takes the mark as Kedmanee's
            // (`-v[86I,kd8jt!` gave ขอบคุณมากค่ะ+). Not `:`, which is ซ.
            // Only where the Thai layout in use gives that key no letter a
            // word could end with (Pattachote gives some of them letters).
            let trimmed = token.trim_end();
            let mark_is_no_letter = trimmed
                .chars()
                .next_back()
                .filter(|c| ['!', '?', ')'].contains(c))
                .and_then(|c| en_to_th(&c.to_string()).chars().next())
                .is_some_and(|t| !('\u{0E01}'..='\u{0E4E}').contains(&t) || t == 'ฦ');
            if mark_is_no_letter {
                if let Some(d) = us_layout_marks_kept(trimmed, en, th)
                    .filter(|d| !only_short_thai_words(&d.corrected, th))
                {
                    return Some(d);
                }
            }
            detect::detect(token, en, th)
                .or_else(|| us_layout_thai_with_punctuation(token, en, th))
                .filter(|d| !only_short_thai_words(&d.corrected, th))
                // A known English word with a prefix or suffix stays English,
                // unless its Thai reading is itself a Thai word (กำหนด is
                // `desof`, de + sof).
                .filter(|d| !english::is_affixed(token, en) || th.contains(&d.corrected))
                .or_else(|| us_layout_mixed_token(token, en, th))
                .or_else(|| us_layout_tolerant_sentence(token, en, th))
        }
        InputLayout::ThaiKedmanee => {
            if reads_short_numbers() && !has_latin {
                if let Some(d) = thai_layout_short_number(token, th) {
                    return Some(d);
                }
            }
            if !has_thai || has_latin {
                return None;
            }
            let keys = Zeroizing::new(th_to_en(token));
            if let Some(joined) = joined_prose_reading(token, &keys, token, layout, en, th) {
                return Some(joined);
            }
            if is_thai_with_trailing_mark(token, th) {
                return None;
            }
            // Thai text on screen is Thai, whatever its keys spell.
            let is_thai = th.contains(token)
                || segment::is_fully_known(token, th)
                || crate::abbrev::reads_as_abbreviation(token, th);
            // A Thai word and then the letter a closing `:` or `?` gives on this
            // layout: the mark, before the keys are read as an English word
            // (`ทำไม?` has the keys `mew,?`, and `mew` is English).
            (!is_thai)
                .then(|| trailing_mark_after_word(token, th))
                .flatten()
                .or_else(|| {
                    (!is_thai && fixes_addresses())
                        .then(|| {
                            thai_layout_address(token).or_else(|| thai_layout_number(token, th))
                        })
                        .flatten()
                })
                .or_else(|| detect::detect(token, en, th))
                .or_else(|| thai_layout_compound(token, th))
                .or_else(|| thai_layout_technical(token, en, th))
                .or_else(|| thai_layout_trailing_mark(token, th))
                .or_else(|| {
                    (!is_well_formed_thai_chunk(token, th))
                        .then(|| joined_technical_reading(token, layout, en, th))
                        .flatten()
                })
                .or_else(|| {
                    (!is_thai)
                        .then(|| thai_layout_mixed_token(token, en, th))
                        .flatten()
                })
        }
    }
}

/// A Thai abbreviation typed on the English layout: Kedmanee's period is the
/// `"` key, so ก.ค. comes in as `d"8"` and ดร.สมชาย as `fi"l,=kp`. Only a
/// reading made of known abbreviations ([`crate::abbrev`]) counts, so an
/// English word before a closing quote (`it"`, ระ.) stays as typed.
fn us_layout_abbreviation(token: &str, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    if !token.contains('"') || token.starts_with('"') {
        return None;
    }
    let reading = crate::layout::en_to_th(token);
    crate::abbrev::reads_as_abbreviation(&reading, th).then_some(Detection {
        corrected: reading,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// A Thai word typed on the English layout whose keys give no letters at all
/// — `57'` is ถึง, `]'` is ลง, `.0` is ใจ, `[688]` is บุคคล. The whole token
/// must read as one Thai dictionary word. Numbers stay numbers (`86` would
/// read คุ, `5,` in a list จม), with or without punctuation around them, and a
/// run of one repeated key (`''`, `--`) is left alone.
fn us_layout_letterless(token: &str, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    // Punctuation that goes with numbers (`5,` `3.` `50%` `(12)` `$5`); `'`
    // is not among them — on Kedmanee it is ง, and `57'` is ถึง.
    const NUMBER_MARKS: &[char] = &[',', '.', '%', '(', ')', '$', '#', '!', '?', ':', ';', '"'];
    let core = token.trim_matches(NUMBER_MARKS);
    if !core.is_empty() && core.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut chars = token.chars();
    let first = chars.next()?;
    if chars.all(|c| c == first) {
        return None;
    }
    let reading = crate::layout::en_to_th(token);
    if reading.chars().count() < 2 || !th.contains(&reading) {
        return None;
    }
    Some(Detection {
        corrected: reading,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// Punctuation the typist meant as ASCII even when it is typed next to a
/// wrong-layout Thai word. Each of these keys gives a character that almost
/// never ends (or starts) a Thai word — `:` gives ซ, `?` gives ฦ — unlike `,`
/// and `.`, which give the common ม and ใ and are left to the Thai reading.
const TRAILING_ASCII: &[char] = &[':', '?', '!', '"', ')'];
const LEADING_ASCII: &[char] = &['"', '('];

/// A Thai word typed on the English layout next to punctuation typed where
/// it belongs: `grnjvdkixit,;]z]4kKkwmp:` is `เพื่อการประมวลผลภาษาไทย:`. The
/// whole token does not read as Thai (`:` would be ซ), so the word is read
/// without its edges and the edges are kept as typed.
fn us_layout_thai_with_punctuation(
    token: &str,
    en: &Dictionary,
    th: &Dictionary,
) -> Option<Detection> {
    let token = token.trim();
    // An English word in quotes or brackets is just that.
    let ascii_core = token.trim_matches(|c: char| c.is_ascii_punctuation());
    if ascii_core.is_empty() || english::is_word(ascii_core, en) {
        return None;
    }
    // Punctuation typed with the Thai key for it (`W` is `"` on Kedmanee):
    // judge the Thai reading without its edge punctuation.
    let converted = en_to_th(token);
    let thai_core =
        converted.trim_matches(|c: char| c.is_ascii_punctuation() && c != '-' && c != '/');
    if thai_core.len() != converted.len()
        && thai_core.chars().count() >= 2
        && (th.contains(thai_core) || segment::is_fully_known(thai_core, th))
    {
        return Some(Detection {
            corrected: converted,
            confidence: Confidence::High,
            evidence: Evidence::FullSegmentation,
        });
    }
    us_layout_marks_kept(token, en, th)
}

/// The Thai reading of `token` without the ASCII marks at its edges
/// ([`LEADING_ASCII`], [`TRAILING_ASCII`]), which stay as typed.
fn us_layout_marks_kept(token: &str, en: &Dictionary, th: &Dictionary) -> Option<Detection> {
    let core = token.trim_start_matches(LEADING_ASCII);
    let lead = &token[..token.len() - core.len()];
    let inner = core.trim_end_matches(TRAILING_ASCII);
    let trail = &core[inner.len()..];
    if (lead.is_empty() && trail.is_empty()) || lead.len() > 2 || trail.len() > 2 {
        return None;
    }
    let d = detect::detect(inner, en, th)?;
    // Only a Thai reading: an English core would have been left alone anyway.
    if !d
        .corrected
        .chars()
        .any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
    {
        return None;
    }
    Some(Detection {
        corrected: format!("{lead}{}{trail}", d.corrected),
        ..d
    })
}

/// Technical English typed on the Thai layout: numbers (`ๅ/มภคจ` is
/// `12,480`), acronyms, product names, derived and hyphenated terms — see
/// [`english::is_technical`] — optionally wrapped in quotes or brackets.
///
/// Punctuation typed right after a Thai word on the Thai layout, where its key
/// gives a Thai letter instead: `:` (Shift+`;`) is ซ and `?` (Shift+`/`) is ฦ,
/// so `คำสำคัญ:` arrives as `คำสำคัญซ`. Fixed only when the text before that
/// letter is complete, known Thai and the whole token is not — so a real word
/// ending in ซ (`ก๊าซ`) is left alone.
/// An email or web address typed with the Thai keyboard on: `@` is `๑` and
/// `.` is `ใ` there, so `name@gmail.com` shows as `ืฟทำ๑เทฟรสใแนท`. Judged by
/// the keys pressed, not the dictionary: the whole token, read as English
/// keys, is an address.
fn thai_layout_address(token: &str) -> Option<Detection> {
    let keys = crate::layout::th_to_en(token.trim());
    let address = english::is_email(&keys) || english::is_web_address(&keys);
    address.then_some(Detection {
        corrected: keys,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// A number typed with the Thai keyboard on: the number row gives
/// `ๅ / - ภ ถ ุ ึ ค ต จ`, so `100` shows as `ๅจจ` and `10:30` as `ๅจซ-จ`.
/// The keys must make a number — digits (at least two), with `, . : / -`
/// between groups, and an optional `%`, `$` or `฿` — and the screen must
/// not be a Thai word.
fn thai_layout_number(token: &str, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    let keys = crate::layout::th_to_en(token);
    let core = keys
        .strip_prefix(['$', '฿'])
        .unwrap_or(&keys)
        .strip_suffix('%')
        .unwrap_or_else(|| keys.strip_prefix(['$', '฿']).unwrap_or(&keys));
    let digits = core.chars().filter(char::is_ascii_digit).count();
    let no_double_sep = !core
        .as_bytes()
        .windows(2)
        .any(|w| ",.:/-".contains(w[0] as char) && ",.:/-".contains(w[1] as char));
    // On Kedmanee `,` is ม, a very common final consonant (`คุมภ` -> `86,4`),
    // so commas in a number must follow thousands grouping (`1,250`, `12,480`).
    let commas_valid = !core.contains(',') || {
        let whole = core.split(['.', ':', '/', '-']).next().unwrap_or(core);
        let mut parts = whole.split(',');
        let first = parts.next().unwrap_or("");
        !first.is_empty()
            && first.len() <= 3
            && first.chars().all(|c| c.is_ascii_digit())
            && parts.all(|p| p.len() == 3 && p.chars().all(|c| c.is_ascii_digit()))
    };
    let shaped = !core.is_empty()
        && core.starts_with(|c: char| c.is_ascii_digit())
        && core.ends_with(|c: char| c.is_ascii_digit())
        && core
            .chars()
            .all(|c| c.is_ascii_digit() || ",.:/-".contains(c))
        && no_double_sep
        && commas_valid;
    (digits >= 2 && shaped && !th.contains(token)).then_some(Detection {
        corrected: keys,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// Opt-in (see `reads_short_numbers`): one to three number-row keys typed on
/// the Thai keyboard (`-/` is 32, `ๅ` is 1, `ภถ` is 45) read as the digits when
/// the screen is not a Thai word. The keys must all give digits, so no Thai
/// letter outside the number row is ever involved.
fn thai_layout_short_number(token: &str, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    let keys = crate::layout::th_to_en(token);
    let short = (1..=3).contains(&token.chars().count());
    let digits = !keys.is_empty() && keys.chars().all(|c| c.is_ascii_digit());
    let typed_as_is = token.chars().any(|c| c.is_ascii_digit());
    let is_thai = th.contains(token) || segment::is_fully_known(token, th);
    (short && digits && !typed_as_is && !is_thai).then_some(Detection {
        corrected: keys,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// A live Thai reading, still ours at the word's end, that ends in the letter a
/// closing `:` or `?` gives (the keys end in that mark): the reading with the
/// mark in its place (`ทำไมฦ` from the keys `mew,?` becomes `ทำไม?`), or `None`.
pub fn closing_mark_for_live_run(keys: &str, rendered: &str, th: &Dictionary) -> Option<String> {
    if !keys.ends_with([':', '?']) {
        return None;
    }
    trailing_mark_after_word(rendered, th).map(|d| d.corrected)
}

/// [`thai_layout_trailing_mark`] when what comes before the mark's letter is
/// itself a Thai dictionary word: strong enough to outrank the keys reading as
/// an English word.
fn is_thai_with_trailing_mark(token: &str, th: &Dictionary) -> bool {
    let token = token.trim();
    let core = token.trim_end_matches(['?', '!']);
    !core.is_empty()
        && core.len() < token.len()
        && (th.contains(core) || is_well_formed_thai_chunk(core, th))
}

fn trailing_mark_after_word(token: &str, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    let last = token.chars().last()?;
    th.contains(&token[..token.len() - last.len_utf8()])
        .then(|| thai_layout_trailing_mark(token, th))
        .flatten()
}

fn thai_layout_trailing_mark(token: &str, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    let last = token.chars().last()?;
    // Whatever the Thai layout: the character on the key that gives `:` or
    // `?` in English (ซ and ฦ on Kedmanee).
    if !('\u{0E00}'..='\u{0E7F}').contains(&last) {
        return None;
    }
    let mark = match th_to_en(&last.to_string()).as_str() {
        ":" => ':',
        "?" => '?',
        _ => return None,
    };
    let head = &token[..token.len() - last.len_utf8()];
    // Short heads are left alone: a two- or three-letter word plus ซ is as
    // likely a slip of the finger as a colon.
    // A long phrase needs at least three known words: a single misspelt
    // word followed by a stray ซ must not read as a phrase and a colon.
    // Two words are enough when the second is a long one (`คำสำคัญ`): two
    // short words are what a misspelt word most often splits into.
    let head_is_thai = th.contains(head)
        || (segment::is_fully_known(head, th) && {
            let words = segment::segment(head, th);
            words.len() >= 3 || (words.len() == 2 && words[1].text.chars().count() >= 4)
        });
    if head.chars().count() < 4
        || !head_is_thai
        || th.contains(token)
        || segment::is_fully_known(token, th)
    {
        return None;
    }
    Some(Detection {
        corrected: format!("{head}{mark}"),
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// The Thai text must not itself be Thai: not a dictionary word and not a
/// complete segmentation, so a real Thai word whose keys happen to spell such
/// a shape (`จุ` is `06`) is left alone.
fn thai_layout_technical(token: &str, en: &Dictionary, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    let raw = th_to_en(token);
    let exact_core = raw
        .trim_start_matches(['"', '('])
        .trim_end_matches(['"', ')', ':', '?', '!', '.']);
    if english::is_tech_term(&raw) || english::is_tech_term(exact_core) {
        if !th.contains(token) && !is_well_formed_thai_chunk(token, th) {
            return Some(Detection {
                corrected: raw,
                confidence: Confidence::High,
                evidence: Evidence::ExactDictionary,
            });
        }
    }
    // Judge the Thai without punctuation around it: `จึง:` is a Thai word
    // and a colon, not the number `07`.
    // (`/` and `-` are number-row keys on Kedmanee, so `/จ` is `20`: the
    // length check is on the whole token.)
    let thai_core = token.trim_matches(|c: char| c.is_ascii_punctuation());
    if token.chars().count() < 2
        || th.contains(thai_core)
        || (thai_core.chars().count() >= 2 && segment::is_fully_known(thai_core, th))
    {
        return None;
    }
    // Edge punctuation only where its key is not also a Thai letter: `,` is
    // ม, `;` is ว and `'` is ง, so those stay part of the word.
    let core = raw.trim_start_matches(['"', '(']);
    let lead = raw.len() - core.len();
    let core = core.trim_end_matches(['"', ')', ':', '?', '!', '.']);
    let trail = raw.len() - lead - core.len();
    if lead > 2 || trail > 2 {
        return None;
    }
    // A trailing `.` can belong to a number (`3.`).
    let core_ok = english::is_technical(core, en)
        || (trail > 0 && english::is_technical(&raw[lead..lead + core.len() + 1], en));
    if !core_ok {
        return None;
    }
    // A lone acronym typed on the Thai layout never contains a Thai leading
    // vowel (เ แ โ ใ ไ): none of those is on a Shift+letter key except โ
    // (Shift+F), and a Thai syllable built on one (`โฮ๋` reads `FVJ`) is far
    // likelier than an acronym starting with F.
    if english::is_acronym(core)
        && !english::is_tech_term(core)
        && thai_core
            .chars()
            .any(|c| matches!(c, 'เ' | 'แ' | 'โ' | 'ใ' | 'ไ'))
    {
        return None;
    }
    Some(Detection {
        corrected: raw,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// A compound English word typed on the Thai layout.
///
/// Deliberately *not* guarded by "the Thai segments cleanly": with 2-letter
/// Thai words in the dictionary almost anything segments (`middleware` typed
/// on the Thai layout reads as valid Thai), so that guard blocked the very
/// case this exists for — English typed right after a Thai word, while the
/// layout is still Thai. The compound itself is the strong signal: across
/// 200,000 synthetic 2–3-word Thai phrases none had keys spelling a compound.
fn thai_layout_compound(token: &str, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    if th.contains(token) {
        return None;
    }
    let converted = th_to_en(token);
    if !english::is_compound(&converted) {
        return None;
    }
    Some(Detection {
        corrected: converted,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// Common uppercase acronyms often written directly next to a Thai word
/// without an intervening space (`กินKFC`, `ใช้API`, `ไฟล์PDF`, `สายUSB`).
fn is_common_acronym(s: &str) -> bool {
    matches!(
        s,
        "AI" | "API"
            | "APP"
            | "ATM"
            | "AWS"
            | "BIOS"
            | "CDN"
            | "CEO"
            | "CLI"
            | "CORS"
            | "CPU"
            | "CRM"
            | "CSS"
            | "CSV"
            | "DAO"
            | "DNS"
            | "DOM"
            | "DTO"
            | "EMS"
            | "ERP"
            | "ETF"
            | "FAQ"
            | "FTP"
            | "GCC"
            | "GDP"
            | "GDPR"
            | "GIF"
            | "GIS"
            | "GPS"
            | "GPU"
            | "GUI"
            | "HDD"
            | "HDMI"
            | "HTML"
            | "HTTP"
            | "HTTPS"
            | "IDE"
            | "IMAP"
            | "IOS"
            | "IOT"
            | "IPO"
            | "ISBN"
            | "ISP"
            | "JPEG"
            | "JPG"
            | "JSON"
            | "LDL"
            | "NPV"
            | "PCB"
            | "RNA"
            | "JWT"
            | "KFC"
            | "KPI"
            | "LAN"
            | "LCD"
            | "LED"
            | "LINE"
            | "LLM"
            | "LTE"
            | "MAC"
            | "MIME"
            | "MVC"
            | "MVP"
            | "NAS"
            | "NFC"
            | "NLP"
            | "NPM"
            | "NVME"
            | "OCR"
            | "OEM"
            | "OLED"
            | "ORM"
            | "OTP"
            | "PDF"
            | "PDPA"
            | "PHP"
            | "PIN"
            | "PNG"
            | "POS"
            | "PWA"
            | "QHD"
            | "RAM"
            | "REST"
            | "RGB"
            | "ROI"
            | "ROM"
            | "RPC"
            | "RSS"
            | "SDK"
            | "SEO"
            | "SIM"
            | "SLA"
            | "SMB"
            | "SMS"
            | "SMTP"
            | "SOAP"
            | "SQL"
            | "SSD"
            | "SSH"
            | "SSL"
            | "SSO"
            | "SVG"
            | "TCP"
            | "TLS"
            | "TOML"
            | "TTL"
            | "UDP"
            | "UEFI"
            | "UHD"
            | "URL"
            | "URI"
            | "USB"
            | "UTF"
            | "UUID"
            | "VAT"
            | "VGA"
            | "VIP"
            | "VLAN"
            | "VM"
            | "VPN"
            | "VRAM"
            | "VSC"
            | "WAN"
            | "WASM"
            | "WEB"
            | "WIFI"
            | "WSL"
            | "WWW"
            | "XML"
            | "YAML"
            | "ZIP"
    )
}

/// Whether `s` is a well-formed, known Thai word or phrase that starts with a
/// Thai consonant or leading vowel and does not end in a dangling vowel.
fn is_well_formed_thai_chunk(s: &str, th: &Dictionary) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    s.chars().count() >= 3
        && matches!(first, '\u{0E01}'..='\u{0E2E}' | '\u{0E40}'..='\u{0E44}')
        && s.chars().all(|c| ('\u{0E01}'..='\u{0E4E}').contains(&c))
        && !is_unfinished_thai(s)
        && (th.contains(s)
            || (segment::is_fully_known(s, th)
                && !only_short_thai_words(s, th)
                && segment::segment(s, th)
                    .windows(2)
                    .all(|w| w[0].text.chars().count() > 1 || w[1].text.chars().count() > 1)))
}

/// Number of characters in `s` that the Thai segmenter leaves unknown.
fn unknown_thai_chars(s: &str, th: &Dictionary) -> usize {
    segment::segment(s, th)
        .iter()
        .filter(|seg| !seg.known)
        .map(|seg| seg.text.chars().count())
        .sum()
}

/// Whether `s` contains no known Thai word of three or more characters (only
/// unknown characters and 1–2 character fragments).
fn no_real_thai_word(s: &str, th: &Dictionary) -> bool {
    segment::segment(s, th)
        .iter()
        .all(|seg| !seg.known || seg.text.chars().count() <= 2)
}

fn is_hard_secret(token: &str) -> bool {
    matches!(
        secret::classify_token(token),
        Some(
            SecretKind::Hex
                | SecretKind::Base58Wif
                | SecretKind::Bech32
                | SecretKind::ExtendedKey
                | SecretKind::TooLong
        )
    )
}

/// A bounded edit of the verified text before the pending separator.
pub struct ContextEdit {
    pub before: Zeroizing<String>,
    pub after: Zeroizing<String>,
}

/// Most keys in a word the look-back will read back as Thai.
pub const LOOKBACK_MAX_KEYS: usize = 4;

/// A Thai letter, not a digit or a symbol (the keys of a word that spell Thai).
fn is_thai_letter(c: char) -> bool {
    matches!(c, '\u{0E01}'..='\u{0E3A}' | '\u{0E40}'..='\u{0E4E}')
}

/// The everyday Thai words (`assets/th_common.txt`), built once.
fn th_common_words() -> &'static HashSet<&'static str> {
    static WORDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| crate::dict::th_common().collect())
}

/// The word tests the look-back and the reading after a number share: may
/// `keys` (typed on the English layout, 1 to 4 keys) be read as the Thai word
/// `reading`, as far as the English side goes? Not when the lower-case letters
/// are in `assets/en_short_keep.txt` (or the typist kept them as English), a
/// technical term, a learned word, or a frequent English word, unless the
/// reading is an everyday Thai word (`assets/th_common.txt`) and the English
/// form is outside the 1,000 most frequent. Keys without letters pass.
/// `abbreviation`: the keys end in the `"` that is Kedmanee's period, so they
/// are no English word whatever their letters: only the marked ones
/// (keep-list, technical, learned, kept by the typist) are refused.
fn english_form_allows_thai(keys: &str, reading: &str, en: &Dictionary, abbreviation: bool) -> bool {
    english_form(keys, reading, en, abbreviation) == EnglishForm::Allows
}

/// What the English side says about keys read as a Thai word
/// ([`english_form_allows_thai`] is `Allows`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnglishForm {
    /// Nothing says it is English: a rule may read it as Thai.
    Allows,
    /// A real English form that is rare, in the keep-list or a technical term
    /// (`sd`, `ivf`) or a common word that is not among the most frequent: no
    /// rule may choose, an offer may.
    Ambiguous,
    /// One of the most frequent English words (`ok`, `it`, `so`).
    Frequent,
    /// The typist kept it as English, or it is too long to be a short word.
    Refuses,
}

fn english_form(keys: &str, reading: &str, en: &Dictionary, abbreviation: bool) -> EnglishForm {
    let mut lower = [0u8; LOOKBACK_MAX_KEYS];
    let mut letters = 0;
    for b in keys.bytes().filter(u8::is_ascii_alphabetic) {
        if letters == LOOKBACK_MAX_KEYS {
            return EnglishForm::Refuses;
        }
        lower[letters] = b.to_ascii_lowercase();
        letters += 1;
    }
    if letters == 0 {
        return EnglishForm::Allows;
    }
    let Ok(word) = std::str::from_utf8(&lower[..letters]) else {
        return EnglishForm::Refuses;
    };
    let whole = keys.to_ascii_lowercase();
    if en.is_learned(word) || en.is_learned(keys) {
        return EnglishForm::Refuses;
    }
    if english::is_short_keep(word)
        || english::is_short_keep(&whole)
        || english::is_tech_term(keys)
        || english::is_tech_term(word)
    {
        return EnglishForm::Ambiguous;
    }
    if abbreviation {
        return EnglishForm::Allows;
    }
    if english::is_common(word) {
        if english::is_top_word(word) {
            return EnglishForm::Frequent;
        }
        if !th_common_words().contains(reading) {
            return EnglishForm::Ambiguous;
        }
    }
    EnglishForm::Allows
}

/// Look back one word. The word just ended is Thai typed on the English
/// layout (`current`, as it now shows, at least three Thai letters); the word
/// before it (`previous`, one plain space away, on the same line, as typed) is
/// read as Thai too when its Thai reading is one dictionary word and nothing
/// says it is English: a short Thai word at the start of a sentence has too
/// little evidence of its own (`df` for `กด`), and the next word proves the
/// typist is on the wrong layout.
///
/// The caller guarantees the rest of the rule: this is the US-layout path, the
/// word before was left as typed (not converted, not changed or kept by an
/// explicit user action), nothing but one space separates the two, there was no
/// Enter or Tab between them, and only that one word is looked at.
///
/// `previous` must be 1 to 4 keys: ASCII letters, plus the keys that are Thai
/// letters on Kedmanee (`,.;/'[]` and digits, as in `.0` ใจ, `8,` คม, `5,` ถม;
/// never digits alone). Its reading must be exactly one word of the Thai
/// dictionary of at least two letters, and either
/// * its lower-case English form is not a frequent English word (or a learned
///   one), not a technical term and not in `assets/en_short_keep.txt`
///   (`gdp`, `spf`, `ivf`, `sd`...); or
/// * the reading is an everyday Thai word (`assets/th_common.txt`) and the
///   English form is outside the 1,000 most frequent English words, not
///   learned, not technical and not in the keep-list.
///
/// The edit replaces `<previous> <current>` with `<previous as Thai> <current>`.
pub fn lookback_reading(
    previous: &str,
    current: &str,
    en: &Dictionary,
    th: &Dictionary,
) -> Option<ContextEdit> {
    if !us_layout_on_kedmanee() || current.chars().filter(|&c| is_thai_letter(c)).count() < 3 {
        return None;
    }
    let reading = lookback_candidate(previous, th)?;
    if !english_form_allows_thai(previous, &reading, en, false) {
        return None;
    }
    Some(ContextEdit {
        before: Zeroizing::new(format!("{previous} {current}")),
        after: Zeroizing::new(format!("{reading} {current}")),
    })
}

/// The rules read keys as the Thai of Kedmanee typed on the US layout.
fn us_layout_on_kedmanee() -> bool {
    use crate::layout::{english_variant, thai_variant, EnglishVariant};
    english_variant() == EnglishVariant::Us && thai_variant() == ThaiVariant::Kedmanee
}

/// The shape the look-back reads: `previous` is 1 to 4 keys (letters, the
/// keys that are Thai letters on Kedmanee, digits among them but never
/// alone) that spell exactly one Thai dictionary word of at least two
/// letters. Returns that word. Nothing about the English side is asked.
fn lookback_candidate(previous: &str, th: &Dictionary) -> Option<String> {
    if previous.is_empty() || previous.len() > LOOKBACK_MAX_KEYS {
        return None;
    }
    let mut not_only_digits = false;
    for b in previous.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' => not_only_digits = true,
            b',' | b'.' | b';' | b'/' | b'\'' | b'[' | b']' => not_only_digits = true,
            b'0'..=b'9' => {}
            _ => return None,
        }
    }
    if !not_only_digits {
        return None;
    }
    let reading = en_to_th(previous);
    (reading.chars().count() >= 2 && reading.chars().all(is_thai_letter) && th.contains(&reading))
        .then_some(reading)
}

/// Most keys in the word read right after a number.
pub const AFTER_NUMBER_MAX_KEYS: usize = 4;

/// A number as RightType writes one it converted from the Thai-layout digit
/// keys: digits, joined by `, . : / -` (`08:30`, `1,500`, `9:00-18:00`,
/// `081-234-5678`), and a closing `%`.
pub fn is_number_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_digit)
        && bytes
            .last()
            .is_some_and(|b| b.is_ascii_digit() || *b == b'%')
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b',' | b'.' | b':' | b'/' | b'-' | b'%'))
}

/// The word right after a number RightType just converted from Thai-layout
/// digit keys (`30`, `08:30`): the typist goes on in Thai, but the layout is
/// English now, and a short Thai word has too little evidence of its own
/// (`xu` for ปี, `o"` for น.). `word` is what the keys typed on the English
/// layout spell, at its Space, still unconverted.
///
/// Returns its Thai reading when that is exactly one Thai dictionary word of
/// at least two letters, or one Thai abbreviation (`assets/th_abbrev.txt`,
/// `o"` is น.: Kedmanee's period is the `"` key), and the English side allows
/// it: the same tests as the look-back ([`english_form_allows_thai`]), so
/// `ok`, `so`, `id`, `it`, `me`, `vs`, the keep-list (`cm`, `gdp`...), technical
/// terms and learned words stay as typed.
///
/// `word` is 2 to 4 keys: at least one ASCII letter, the keys that are Thai
/// letters on Kedmanee (`,.;/'[]`), and no digits (`4k`, `5g`, `3d` are
/// units), plus a closing `"`.
///
/// The caller guarantees the rest of the rule: the US-layout path, the word
/// was typed on that layout and is unconverted, the Space is the first key
/// after the number and nothing but it separates the two on the same line (no
/// Enter, no Tab), and only this one word is looked at.
pub fn after_number_reading(word: &str, en: &Dictionary, th: &Dictionary) -> Option<String> {
    let (reading, period) = after_number_candidate(word, th)?;
    english_form_allows_thai(word, &reading, en, period).then_some(reading)
}

/// The shape the reading after a number takes ([`after_number_reading`]): the
/// Thai reading of `word` and whether it ended in Kedmanee's period, when it
/// is one Thai dictionary word or one Thai abbreviation. Nothing about the
/// English side is asked.
fn after_number_candidate(word: &str, th: &Dictionary) -> Option<(String, bool)> {
    if !(2..=AFTER_NUMBER_MAX_KEYS).contains(&word.len()) || !us_layout_on_kedmanee() {
        return None;
    }
    let (keys, period) = match word.strip_suffix('"') {
        Some(keys) => (keys, true),
        None => (word, false),
    };
    let mut letters = false;
    for b in keys.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' => letters = true,
            b',' | b'.' | b';' | b'/' | b'\'' | b'[' | b']' => {}
            _ => return None,
        }
    }
    if !letters {
        return None;
    }
    let reading = en_to_th(word);
    let body = reading.strip_suffix('.').filter(|_| period).unwrap_or(&reading);
    if body.chars().count() < 1 || !body.chars().all(is_thai_letter) {
        return None;
    }
    let known = if period {
        crate::abbrev::is_abbreviation(&reading)
    } else {
        reading.chars().count() >= 2 && th.contains(&reading)
    };
    known.then_some((reading, period))
}

/// Which rule stopped short for ambiguity (see [`alternative_reading`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferContext {
    /// A word typed on the Thai keyboard after Thai text whose keys also spell
    /// a frequent English word (`นา` and `ok`).
    AfterThaiWord,
    /// The word after a number written as digits ([`after_number_reading`]).
    AfterNumber,
    /// A key of the Thai number row typed alone between words (`-` is the
    /// key 3), or the keys of a pair of parentheses around Thai.
    LoneDigit,
    /// The word before a word read as Thai ([`lookback_reading`]).
    FirstWord,
}

impl OfferContext {
    /// Whether Tab may take an offer of this kind. A lone number-row key (a
    /// dash, a slash) or a short Thai word may be exactly what the typist
    /// meant, and Tab typed next may be meant as Tab: only the Accept hotkey
    /// takes those. The look-back and the after-number offers keep Tab.
    pub fn tab_may_take(self) -> bool {
        matches!(self, OfferContext::AfterNumber | OfferContext::FirstWord)
    }
}

/// The other reading of a word no rule may decide: the typed text stays and
/// the other reading is offered (held offers, `crate::offers`).
///
/// `context` names the rule that stopped short; the same English-side tests
/// that made it stop decide here, inverted: an offer is made only when the
/// Thai and the English reading are both real, never when the typist kept the
/// word as English, and never when no word reads the other way.
///
/// * `FirstWord`: `previous` is the word as typed (1 to 4 keys, one plain space
///   before `current`), `current` the Thai word after it, as it shows now (at
///   least three Thai letters). Offered when the keys spell one Thai word and
///   the English form is a keep-list word, a technical term or an ordinary
///   English word (not one of the most frequent: those stay English).
/// * `AfterNumber`: `previous` is the number written as digits, `current` the
///   word typed after it on the English layout. Offered when the keys spell
///   one Thai word or abbreviation, whichever the English form is, unless the
///   typist kept it.
/// * `LoneDigit`: `previous` is the word before (it must exist), `current` a
///   token of 1 to 3 keys of the number row typed on the Thai layout (the
///   digits), or `๖` Thai text `๗` (the parentheses).
/// * `AfterThaiWord`: `previous` is the word before, with Thai in it,
///   `current` a Thai word of 2 to 4 letters that is not an everyday word
///   (`assets/th_common.txt`) and whose keys are a frequent English word.
///
/// `before` is the word the offer is about as it shows on screen (the first
/// word for `FirstWord`, `current` otherwise) and `after` what taking the offer
/// writes in its place; the neighbours are not part of the edit.
pub fn alternative_reading(
    previous: Option<&str>,
    current: &str,
    context: OfferContext,
    en: &Dictionary,
    th: &Dictionary,
) -> Option<ContextEdit> {
    let (before, after) = match context {
        OfferContext::FirstWord => {
            let previous = previous?;
            if !us_layout_on_kedmanee()
                || current.chars().filter(|&c| is_thai_letter(c)).count() < 3
            {
                return None;
            }
            let reading = lookback_candidate(previous, th)?;
            (english_form(previous, &reading, en, false) == EnglishForm::Ambiguous)
                .then(|| (previous.to_string(), reading))?
        }
        OfferContext::AfterNumber => {
            if !previous.is_some_and(is_number_text) {
                return None;
            }
            let (reading, period) = after_number_candidate(current, th)?;
            matches!(
                english_form(current, &reading, en, period),
                EnglishForm::Ambiguous | EnglishForm::Frequent
            )
            .then(|| (current.to_string(), reading))?
        }
        OfferContext::LoneDigit => {
            if !previous.is_some_and(|p| !p.is_empty()) || !thai_kedmanee_layout() {
                return None;
            }
            (current.to_string(), lone_digit_reading(current, th)?)
        }
        OfferContext::AfterThaiWord => {
            if !previous.is_some_and(|p| p.chars().any(is_thai_letter)) {
                return None;
            }
            (current.to_string(), english_reading_of_thai(current, en, th)?)
        }
    };
    Some(ContextEdit {
        before: Zeroizing::new(before),
        after: Zeroizing::new(after),
    })
}

fn thai_kedmanee_layout() -> bool {
    crate::layout::thai_variant() == ThaiVariant::Kedmanee
}

/// The digits (or parentheses) the keys of `token` give when typed on the
/// Thai layout: one to three keys of the number row, or `๖` Thai text `๗`
/// (the keys of `(` and `)`).
fn lone_digit_reading(token: &str, th: &Dictionary) -> Option<String> {
    let keys = th_to_en(token);
    let count = token.chars().count();
    if (1..=3).contains(&count)
        && !keys.is_empty()
        && keys.chars().all(|c| c.is_ascii_digit())
        && !token.chars().any(|c| c.is_ascii_digit())
    {
        return Some(keys);
    }
    let inner = token.strip_prefix('\u{0E56}')?.strip_suffix('\u{0E57}')?;
    let thai = inner.chars().any(is_thai_letter)
        && inner.chars().all(|c| is_thai_letter(c) || c == '\u{0E46}');
    (thai && (th.contains(inner) || segment::is_fully_known(inner, th))).then(|| format!("({inner})"))
}

/// The English word the keys of a short Thai word spell, when it is a
/// frequent English word and the Thai word is no everyday one.
fn english_reading_of_thai(word: &str, en: &Dictionary, th: &Dictionary) -> Option<String> {
    let count = word.chars().count();
    if !(2..=LOOKBACK_MAX_KEYS).contains(&count)
        || !thai_kedmanee_layout()
        || !word.chars().all(is_thai_letter)
        || !th.contains(word)
        || th_common_words().contains(word)
    {
        return None;
    }
    let keys = th_to_en(word);
    (keys.len() == count
        && keys.bytes().all(|b| b.is_ascii_lowercase())
        && en.contains(&keys)
        && english::is_common(&keys)
        && !en.is_learned(&keys))
    .then_some(keys)
}

/// What a name typed on the Thai keyboard becomes ([`name_reading`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameVerdict {
    /// Sure: put it back as English, exactly as the keys typed it.
    Fix(String),
    /// The shape of a name, but a part is unknown: offer it, do not write it.
    Offer(String),
    No,
}

/// How much of a name's Thai may be Thai words of three letters or more, in
/// percent: keys that spell a name seldom spell more than a short one.
pub const NAME_MAX_THAI_WORD_PERCENT: usize = 30;

/// Longest word (in keys) read as a name.
pub const NAME_MAX_KEYS: usize = 48;

/// A name typed on the Thai keyboard outside a code editor (`user_profile_id`
/// is `ีหำพ๘ยพนดรสำ๘รก`), at a word boundary. `word` is the Thai as typed.
///
/// A name candidate has a clear shape (a `_` or `-` between letter parts, a
/// lower-to-upper step, or a `.` between two parts), at least two letter
/// parts, and Thai that is not Thai text ([`segment::is_fully_known`]). Digits
/// end a part (`usr_cfg2`).
///
/// * [`NameVerdict::Fix`] when every letter part is an English word
///   ([`english::is_word`], three letters or more; two letters only when one
///   of the 1,000 most frequent words) or a developer short form
///   (`assets/dev_short_forms.txt`), and no part is a single letter, except in
///   `a.b.c`: letters joined by dots, three or more;
/// * [`NameVerdict::Offer`] when the shape holds and at least one part is
///   known, but another is not (`usr_cfg2`), the unknown ones two letters or
///   more. A shape whose parts are all unknown, or with a lone unknown letter,
///   is never offered: Thai typos have that shape by chance.
///
/// Names this leaves alone on purpose (safe misses, a typist can use the
/// manual flip): `getId`, `isOk` (a part of two letters after a capital in a
/// short name), `__init__`, `HTMLElement` (no lower-to-upper step before the
/// second capital run), `v1.2.3` (digits), and a name with a trailing `,`, `(`
/// or `;`: those keys are Thai letters that no name is made of.
///
/// Capitals and separators come out exactly as the keys typed them. The shape
/// is tested on the stack before any dictionary is asked, so a Thai word that
/// is no name costs one pass over its characters and no allocation.
pub fn name_reading(word: &str, en: &Dictionary, th: &Dictionary) -> NameVerdict {
    let mut keys = [0u8; NAME_MAX_KEYS];
    let Some(len) = name_keys(word, &mut keys) else {
        return NameVerdict::No;
    };
    let keys = &keys[..len];
    if !name_has_shape(keys) || segment::is_fully_known(word, th) {
        return NameVerdict::No;
    }
    if word.bytes().any(|b| b.is_ascii_punctuation())
        && word
            .split(|c: char| c.is_ascii_punctuation())
            .all(|part| part.is_empty() || segment::is_fully_known(part, th))
    {
        return NameVerdict::No;
    }
    // Thai text with a typo has this shape by chance (`ditCud` is `กระฉีก`
    // with one letter wrong): most of a name's Thai is no Thai word at all.
    let in_words: usize = segment::segment(word, th)
        .iter()
        .filter(|seg| seg.known && seg.text.chars().count() >= 3)
        .map(|seg| seg.text.chars().count())
        .sum();
    if in_words * 100 > word.chars().count() * NAME_MAX_THAI_WORD_PERCENT {
        return NameVerdict::No;
    }
    // Letter parts: split at everything that is not a letter and at each
    // lower-to-upper step.
    let (mut parts, mut known, mut unknown, mut short_unknown) = (0, 0, 0, 0);
    let separated = keys.iter().any(|k| matches!(k, b'_' | b'-' | b'.'));
    // A long name has room for a part of two letters (`setIsLoading`).
    let roomy = keys.len() >= 9;
    let mut start = 0;
    for i in 0..=keys.len() {
        let ends = i == keys.len()
            || !keys[i].is_ascii_alphabetic()
            || (i > start && keys[i - 1].is_ascii_lowercase() && keys[i].is_ascii_uppercase());
        if !ends {
            continue;
        }
        if i > start {
            let part = std::str::from_utf8(&keys[start..i]).unwrap_or("");
            parts += 1;
            if name_part_is_known(part, en, separated, roomy, parts == 1) {
                known += 1;
            } else {
                unknown += 1;
                short_unknown += usize::from(part.len() < 2);
            }
        }
        // The key that ended the part starts the next one when it is a letter.
        start = if i < keys.len() && keys[i].is_ascii_alphabetic() {
            i
        } else {
            i + 1
        };
    }
    // Only a capital marks the parts (`getUserName`): Thai typos have that by
    // chance, so a short part is too little (`dbUm` is `กิ๊ท`).
    if parts < 2 || (!separated && keys.len() < 6) {
        return NameVerdict::No;
    }
    let english = || String::from_utf8_lossy(keys).into_owned();
    if unknown == 0 {
        NameVerdict::Fix(english())
    } else if known >= 1 && short_unknown == 0 {
        NameVerdict::Offer(english())
    } else if short_unknown == unknown
        && parts >= 3
        && keys.iter().all(|&k| k.is_ascii_alphabetic() || k == b'.')
        && keys.split(|&k| k == b'.').all(|p| p.len() == 1)
    {
        // `a.b.c`: single letters joined by dots are a member path.
        NameVerdict::Fix(english())
    } else {
        NameVerdict::No
    }
}

/// Is `part`, a run of letters of a name, a word to a developer: a developer
/// short form, a frequent English word of three letters or more (the 30,000
/// most frequent, a compound of them, or a technical term), or one of the
/// thousand most frequent English words when it has two (`is`, `to`, `on`).
/// A single letter is never one. (The long tail of the bundled English list is
/// full of fragments that Thai typos spell by chance.)
fn name_part_is_known(
    part: &str,
    en: &Dictionary,
    separated: bool,
    roomy: bool,
    first: bool,
) -> bool {
    let lower = part.to_ascii_lowercase();
    match part.len() {
        0 | 1 => false,
        // Parts of two letters need a separator, a long name or the first place.
        2 => {
            (separated || roomy || first)
                && (english::is_dev_short_form(&lower) || english::is_top_word(&lower))
        }
        _ => {
            english::is_dev_short_form(&lower)
                || english::is_common(&lower)
                || english::is_compound(part)
                || english::is_tech_term(part)
                || (part.len() >= 5 && en.contains(part))
                || (separated && (english::is_affixed(part, en) || english::is_derived(part, en)))
        }
    }
}

/// The cheap test the hook asks first, for every word typed on the Thai
/// keyboard: could `word` be the keys of a name at all (only the characters
/// of a name, and its shape)? No dictionary, no allocation.
pub fn name_may_apply(word: &str) -> bool {
    let mut keys = [0u8; NAME_MAX_KEYS];
    name_keys(word, &mut keys).is_some_and(|len| name_has_shape(&keys[..len]))
}

/// The English keys of Thai `word` into `out`, or `None` when they are not all
/// the characters a name is made of (letters, digits, `_ - .`), or too many.
fn name_keys(word: &str, out: &mut [u8; NAME_MAX_KEYS]) -> Option<usize> {
    use crate::layout::{english_table, thai_table, thai_variant};
    let (thai, english) = (thai_table(thai_variant()), english_table());
    let mut n = 0;
    let mut any_thai = false;
    for c in word.chars() {
        any_thai |= is_thai_letter(c);
        let key = thai.key_of(c).and_then(|k| english.char_of(k))?;
        if !(key.is_ascii_alphanumeric() || matches!(key, '_' | '-' | '.')) || n == out.len() {
            return None;
        }
        out[n] = key as u8;
        n += 1;
    }
    (any_thai && n >= 3).then_some(n)
}

/// The cheap test of a name: it starts with a letter or `_`, `-` and `.` only
/// sit between a letter or digit and a letter, and one of them holds: a `_`
/// or `-` between letter parts, a lower-to-upper step, a `.` between two parts.
fn name_has_shape(keys: &[u8]) -> bool {
    let first = keys[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    let mut shape = false;
    for (i, &k) in keys.iter().enumerate() {
        match k {
            b'-' | b'.' => {
                let before = i.checked_sub(1).map(|j| keys[j]);
                let after = keys.get(i + 1).copied();
                if !before.is_some_and(|b| b.is_ascii_alphanumeric())
                    || !after.is_some_and(|a| a.is_ascii_alphabetic())
                {
                    return false;
                }
                shape = true;
            }
            b'_' => {
                if keys.get(i + 1).is_some_and(|a| a.is_ascii_alphabetic())
                    && i > 0
                    && keys[i - 1].is_ascii_alphanumeric()
                {
                    shape = true;
                }
            }
            b'A'..=b'Z' => {
                if i > 0 && keys[i - 1].is_ascii_lowercase() {
                    shape = true;
                }
            }
            _ => {}
        }
    }
    shape
}

/// Read a complete two-word expression or a three-token statistical expression.
/// Prior tokens are in reverse order and must have a single Space between them.
pub fn contextual_reading(
    [previous, older]: [Option<&str>; 2],
    current: &str,
    th: &Dictionary,
) -> Option<ContextEdit> {
    let previous = previous?;
    if current.is_empty() {
        return None;
    }
    if let Some(older) = older {
        if let Some(after) = statistical_expression(older, previous, current, th) {
            let before = Zeroizing::new(format!("{older} {previous} {current}"));
            if *before != *after {
                return Some(ContextEdit { before, after });
            }
        }
    }
    const PHRASES: [(&str, &str); 16] = [
        ("focus", "group"),
        ("purposive", "sampling"),
        ("social", "capital"),
        ("social", "class"),
        ("sample", "size"),
        ("real", "wage"),
        ("cash", "flow"),
        ("supply", "chain"),
        ("human", "capital"),
        ("prima", "facie"),
        ("Western", "blot"),
        ("stare", "decisis"),
        ("obiter", "dictum"),
        ("ratio", "decidendi"),
        ("in", "vitro"),
        ("in", "vivo"),
    ];
    static KEDMANEE_US_KEYS: OnceLock<[(String, String); PHRASES.len()]> = OnceLock::new();
    let thai_keys = (crate::layout::english_variant() == crate::layout::EnglishVariant::Us
        && crate::layout::thai_variant() == ThaiVariant::Kedmanee)
        .then(|| {
            KEDMANEE_US_KEYS.get_or_init(|| {
                let en = crate::layout::us_table();
                let th = crate::layout::thai_table(ThaiVariant::Kedmanee);
                PHRASES.map(|(left, right)| {
                    (
                        crate::layout::convert(left, en, th),
                        crate::layout::convert(right, en, th),
                    )
                })
            })
        });
    for (index, (left, right)) in PHRASES.into_iter().enumerate() {
        let left_keys = thai_keys.map(|keys| keys[index].0.as_str());
        let right_keys = thai_keys.map(|keys| keys[index].1.as_str());
        let Some(prefix) = phrase_flank(previous, left, left_keys, true, th) else {
            continue;
        };
        let Some(suffix) = phrase_flank(current, right, right_keys, false, th) else {
            continue;
        };
        let before = Zeroizing::new(format!("{previous} {current}"));
        let after = Zeroizing::new(format!("{prefix}{left} {right}{suffix}"));
        if *before != *after {
            return Some(ContextEdit { before, after });
        }
        if prefix.is_empty() && suffix.is_empty() {
            if let Some(older) = older {
                if older.is_ascii()
                    && older.len() == 3
                    && !english::is_common(&older.to_ascii_lowercase())
                {
                    let older_th = en_to_th(older);
                    if is_well_formed_thai_chunk(&older_th, th) {
                        return Some(ContextEdit {
                            before: Zeroizing::new(format!("{older} {previous} {current}")),
                            after: Zeroizing::new(format!("{older_th} {left} {right}")),
                        });
                    }
                }
            }
        }
    }
    // Contrast acronym pair: e.g. `SQL และ หๆส` -> `SQL และ sql`, `OK กับ นา` -> `OK กับ ok`, `USD และ ีหก` -> `USD และ usd`
    if let Some(older) = older {
        if matches!(previous, "และ" | "กับ" | "หรือ" | "c]t" | "dy[" | "siือ") {
            let cur_en = th_to_en(current);
            if (2..=6).contains(&older.len())
                && older.chars().all(|c| c.is_ascii_uppercase())
                && cur_en.eq_ignore_ascii_case(older)
            {
                let before = Zeroizing::new(format!("{older} {previous} {current}"));
                let prev_th = if previous.is_ascii() { en_to_th(previous) } else { previous.to_owned() };
                let after = Zeroizing::new(format!("{older} {prev_th} {cur_en}"));
                return Some(ContextEdit { before, after });
            }
        }
    }
    // Statistical metric: e.g. `ค่า หก ของ...` -> `ค่า sd ของ...` (keys `sd` on Thai Kedmanee spell `หก`)
    if matches!(previous, "ค่า" | "8jk") && current == "หก" {
        let before = Zeroizing::new(format!("{previous} {current}"));
        let prev_th = if previous.is_ascii() { en_to_th(previous) } else { previous.to_owned() };
        let after = Zeroizing::new(format!("{prev_th} sd"));
        return Some(ContextEdit { before, after });
    }
    joined_contextual_span(previous, current, th)
}

fn joined_contextual_span(previous: &str, current: &str, th: &Dictionary) -> Option<ContextEdit> {
    // 1. Joined citation page across space: e.g. `แยกคำอ้าง(p. 7)ออกจากบทวิเคราะห์`
    if let Some(prefix) = previous
        .strip_suffix("(p.")
        .or_else(|| previous.strip_suffix("๖ยใ"))
    {
        let prefix_th = if is_well_formed_thai_chunk(prefix, th) {
            Some(prefix.to_owned())
        } else {
            let mapped = en_to_th(prefix);
            is_well_formed_thai_chunk(&mapped, th).then_some(mapped)
        };
        if let Some(prefix_th) = prefix_th {
            for (idx, c) in current.char_indices() {
                if c == ')' || c == '๗' {
                    let num_part = &current[..idx];
                    let num_en = if num_part.bytes().all(|b| b.is_ascii_digit()) {
                        num_part.to_owned()
                    } else {
                        th_to_en(num_part)
                    };
                    let tail = &current[idx + c.len_utf8()..];
                    let tail_th = if is_well_formed_thai_chunk(tail, th) {
                        Some(tail.to_owned())
                    } else {
                        let mapped = en_to_th(tail);
                        is_well_formed_thai_chunk(&mapped, th).then_some(mapped)
                    };
                    if !num_en.is_empty()
                        && num_en.len() <= 4
                        && num_en.bytes().all(|b| b.is_ascii_digit())
                    {
                        if let Some(tail_th) = tail_th {
                            let before = Zeroizing::new(format!("{previous} {current}"));
                            let after = Zeroizing::new(format!("{prefix_th}(p. {num_en}){tail_th}"));
                            if *before != *after {
                                return Some(ContextEdit { before, after });
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
    // 2. Joined temperature/unit across space: e.g. `วัดที่20 Cแล้วเปรียบเทียบค่า`
    if let Some(rest_curr) = current
        .strip_prefix('C')
        .or_else(|| current.strip_prefix('ฉ'))
    {
        if !is_well_formed_thai_chunk(previous, th) {
            let tail_th = if is_well_formed_thai_chunk(rest_curr, th) {
                Some(rest_curr.to_owned())
            } else {
                let mapped = en_to_th(rest_curr);
                is_well_formed_thai_chunk(&mapped, th).then_some(mapped)
            };
            if let Some(tail_th) = tail_th {
                for (idx, _) in previous.char_indices().skip(3) {
                    let (head, num_raw) = previous.split_at(idx);
                    let num_en = if num_raw.bytes().all(|b| b.is_ascii_digit()) {
                        num_raw.to_owned()
                    } else {
                        th_to_en(num_raw)
                    };
                    if (2..=3).contains(&num_en.len()) && num_en.bytes().all(|b| b.is_ascii_digit()) {
                    let head_th = if is_well_formed_thai_chunk(head, th) {
                        Some(head.to_owned())
                    } else {
                        let mapped = en_to_th(head);
                        is_well_formed_thai_chunk(&mapped, th).then_some(mapped)
                    };
                        if let Some(head_th) = head_th {
                            let before = Zeroizing::new(format!("{previous} {current}"));
                            let after = Zeroizing::new(format!("{head_th}{num_en} C{tail_th}"));
                            if *before != *after {
                                return Some(ContextEdit { before, after });
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn phrase_flank(
    token: &str,
    term: &str,
    thai_keys: Option<&str>,
    at_end: bool,
    th: &Dictionary,
) -> Option<String> {
    let strip = |word: &str| {
        if at_end {
            token.strip_suffix(word)
        } else {
            token.strip_prefix(word)
        }
    };
    let flank = strip(term).or_else(|| {
        if token.is_ascii() {
            return None;
        }
        let flank = match thai_keys {
            Some(keys) => strip(keys),
            None => strip(&Zeroizing::new(en_to_th(term))),
        };
        flank.filter(|_| !segment::is_fully_known(token, th))
    })?;
    if flank.is_empty() || is_well_formed_thai_chunk(flank, th) {
        return Some(flank.to_owned());
    }
    let thai = en_to_th(flank);
    is_well_formed_thai_chunk(&thai, th).then_some(thai)
}

fn statistical_expression(
    older: &str,
    previous: &str,
    current: &str,
    th: &Dictionary,
) -> Option<Zeroizing<String>> {
    // 1. Delimiter handling on older (open prefix e.g. "(", "[")
    let (open_prefix, older_core) = if let Some(rest) = older.strip_prefix('(') {
        ("(", rest)
    } else if let Some(rest) = older.strip_prefix('[') {
        ("[", rest)
    } else {
        ("", older)
    };
    if older_core.is_empty() || older_core.len() > 16 {
        return None;
    }

    // If older_core is a standalone Thai dictionary word, protect it (e.g. "กด", "มี", "หก")
    if th.contains(older_core) {
        return None;
    }

    // 2. Resolve Identifier
    let var_reading = Zeroizing::new(th_to_en(older_core));
    let (var_en, is_group1) = match older_core {
        // Group 1: Impossible Thai marks / unambiguous variables
        "q" | "n" | "N" | "F" | "t" | "w" | "y" | "u" | "b" | "c" | "k" | "h" | "j"
        | "ๆ" | "ื" | "์" | "โ" | "ะ" | "ไ" | "ั" | "ี" | "ิ" | "แ" | "า" | "้" | "่"
        | "R^2" | "chi^2" | "t_1" | "P-04" => {
            let name = match older_core {
                "ๆ" => "q",
                "ื" => "n",
                "์" => "N",
                "โ" => "F",
                "ะ" => "t",
                "ไ" => "w",
                "ั" => "y",
                "ี" => "u",
                "ิ" => "b",
                "แ" => "c",
                "า" => "k",
                "้" => "h",
                "่" => "j",
                other => other,
            };
            (name, true)
        }
        // Group 2: Guarded consonants and standard abbreviations
        "p" | "d" | "r" | "i" | "l" | "m" | "x" | "v" | "s" | "z"
        | "ย" | "ก" | "พ" | "ร" | "ส" | "ท" | "ป" | "อ" | "ห" | "ผ" => {
            let name = match older_core {
                "ย" => "p",
                "ก" => "d",
                "พ" => "r",
                "ร" => "i",
                "ส" => "l",
                "ท" => "m",
                "ป" => "x",
                "อ" => "v",
                "ห" => "s",
                "ผ" => "z",
                other => other,
            };
            (name, false)
        }
        _ => {
            let candidate = var_reading.as_str();
            match candidate {
                "df" | "CI" | "SE" | "SD" | "OR" | "RR" | "AUC" | "AIC" | "BIC" | "pH" => {
                    (candidate, false)
                }
                _ => return None,
            }
        }
    };

    // 3. Resolve Relational Operator
    let op_reading = Zeroizing::new(th_to_en(previous));
    let op_en = if matches!(previous, "=" | "<" | ">" | "<=" | ">=" | "==" | "!=") {
        previous
    } else {
        match op_reading.as_str() {
            "=" | "<" | ">" | "<=" | ">=" | "==" | "!=" => op_reading.as_str(),
            _ => return None,
        }
    };

    // 4. Delimiter and Trailing Punctuation on current (e.g. ")", "]", ",", ".", ";")
    // First strip literal close bracket/parenthesis directly from current string
    // because in Thai layouts (e.g. Kedmanee Shift+X) ')' is already an ASCII character
    // which th_to_en would otherwise map to 'X'.
    let (current_num_part, close_bracket) = if let Some(rest) = current.strip_suffix(')') {
        (rest, ")")
    } else if let Some(rest) = current.strip_suffix(']') {
        (rest, "]")
    } else {
        (current, "")
    };

    let current_reading = Zeroizing::new(th_to_en(current_num_part));
    let (val_en_core, punct_suffix) = {
        let cr = current_reading.as_str();
        if let Some(rest) = cr.strip_suffix(',') {
            (rest, ",")
        } else if let Some(rest) = cr.strip_suffix('.') {
            (rest, ".")
        } else if let Some(rest) = cr.strip_suffix(';') {
            (rest, ";")
        } else {
            (cr, "")
        }
    };

    if !is_valid_numeric_literal(val_en_core) {
        return None;
    }

    let close_suffix = format!("{punct_suffix}{close_bracket}");

    // 5. Guard for Group 2 consonants:
    // If identifier is an ambiguous consonant (e.g. 'p' / 'ย'), we ONLY convert if the operator
    // or value was typed on the Thai layout. This prevents converting Thai textbook variables
    // such as "ร = 5" or "ก = 1" where '=' and '5' are standard English keys.
    if !is_group1 && previous == op_en && current == current_reading.as_str() {
        return None;
    }

    Some(Zeroizing::new(format!(
        "{open_prefix}{var_en} {op_en} {val_en_core}{close_suffix}"
    )))
}

fn is_valid_numeric_literal(s: &str) -> bool {
    let s = s.strip_prefix('+').or_else(|| s.strip_prefix('-')).unwrap_or(s);
    if s.is_empty() || s.len() > 16 {
        return false;
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some((base, exp)) = s.split_once(['e', 'E']) {
        let exp = exp.strip_prefix('+').or_else(|| exp.strip_prefix('-')).unwrap_or(exp);
        if exp.is_empty() || exp.len() > 4 || !exp.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        return is_valid_decimal_or_int(base);
    }
    is_valid_decimal_or_int(s)
}

fn is_valid_decimal_or_int(s: &str) -> bool {
    if let Some((integral, fractional)) = s.split_once('.') {
        integral.bytes().all(|b| b.is_ascii_digit())
            && !fractional.is_empty()
            && fractional.len() <= 6
            && fractional.bytes().all(|b| b.is_ascii_digit())
    } else {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    }
}

#[cfg(test)]
#[test]
fn contextual_reading_keeps_ambiguous_or_correct_text() {
    let th = crate::dict::thai();
    for (context, current) in [
        ([Some("ใช้focus"), None], "groupแล้ว"),
        ([Some("ใช้focus"), None], "groups"),
        ([Some("หก"), None], "กลุ่ม"),
        ([Some("="), Some("p")], "2"),
        ([Some("<"), Some("q")], "0.05"),
    ] {
        assert!(
            contextual_reading(context, current, th).is_none(),
            "{context:?} {current}"
        );
    }
}

#[cfg(test)]
#[test]
fn contextual_reading_recognizes_extended_scientific_expressions() {
    let th = crate::dict::thai();
    // Test q < 0.05 from Thai keys "ๆ", "ฒ", "จใจถ"
    let edit = contextual_reading([Some("ฒ"), Some("ๆ")], "จใจถ", th);
    assert!(edit.is_some(), "Should recognize q < 0.05");
    assert_eq!(*edit.unwrap().after, "q < 0.05");

    // Test N = 0007 from Thai keys "์", "ช", "จจจึ"
    let edit = contextual_reading([Some("ช"), Some("์")], "จจจึ", th);
    assert!(edit.is_some(), "Should recognize N = 0007");
    assert_eq!(*edit.unwrap().after, "N = 0007");

    // Test p = 2 from Thai keys "ย", "ช", "/"
    let edit = contextual_reading([Some("ช"), Some("ย")], "/", th);
    assert!(edit.is_some(), "Should recognize p = 2");
    assert_eq!(*edit.unwrap().after, "p = 2");

    // Test with trailing comma: "จใจถม" -> "0.05,"
    let edit = contextual_reading([Some("ฒ"), Some("ๆ")], "จใจถม", th);
    assert!(edit.is_some(), "Should recognize q < 0.05, with comma");
    assert_eq!(*edit.unwrap().after, "q < 0.05,");

    // Test with enclosing parentheses: "(ย" + "ฒ" + "จใจถ)" -> "(p < 0.05)"
    let edit = contextual_reading([Some("ฒ"), Some("(ย")], "จใจถ)", th);
    assert!(edit.is_some(), "Should recognize (p < 0.05)");
    assert_eq!(*edit.unwrap().after, "(p < 0.05)");
}

#[cfg(test)]
#[test]
fn contextual_reading_protects_thai_consonant_variables_and_dictionary_words() {
    let th = crate::dict::thai();
    // Thai "ร = 5" where "=" and "5" are typed on English layout: must NOT turn into "i = 5"
    assert!(contextual_reading([Some("="), Some("ร")], "5", th).is_none());

    // Thai "ก = 1" where "=" and "1" are English: must NOT turn into "d = 1"
    assert!(contextual_reading([Some("="), Some("ก")], "1", th).is_none());

    // Thai word "กด = 1" where "กด" is a Thai word in dictionary: must NOT turn into "df = 1"
    assert!(contextual_reading([Some("="), Some("กด")], "1", th).is_none());

    // Thai phrase with "หก"
    assert!(contextual_reading([Some("หก"), None], "กลุ่ม", th).is_none());
}

#[cfg(test)]
#[test]
fn contextual_reading_handles_curated_academic_phrases() {
    let th = crate::dict::thai();
    let left = crate::layout::en_to_th("social");
    let right = crate::layout::en_to_th("class");
    let edit = contextual_reading([Some(&left), None], &right, th);
    assert!(edit.is_some(), "Should recognize social class");
    assert_eq!(*edit.unwrap().after, "social class");

    let left = crate::layout::en_to_th("sample");
    let right = crate::layout::en_to_th("size");
    let edit = contextual_reading([Some(&left), None], &right, th);
    assert!(edit.is_some(), "Should recognize sample size");
    assert_eq!(*edit.unwrap().after, "sample size");
}

const JOINED_PROSE_TERMS: [&str; 3] = ["bug", "PR", "Wi-Fi"];

fn joined_prose_reading(
    token: &str,
    keys: &str,
    thai: &str,
    layout: InputLayout,
    en: &Dictionary,
    th: &Dictionary,
) -> Option<Detection> {
    if !(5..=64).contains(&keys.len()) || !keys.is_ascii() {
        return None;
    }
    let mut matches = JOINED_PROSE_TERMS
        .into_iter()
        .flat_map(|term| keys.match_indices(term))
        .filter(|(start, _)| *start >= 3);
    let (start, term) = matches.next()?;
    if matches.next().is_some()
        || is_hard_secret(keys)
        || crate::safety::is_high_entropy_secret(keys)
        || english::is_word(keys, en)
        || english::is_email(keys)
        || english::is_web_address(keys)
    {
        return None;
    }

    let end = start + term.len();
    let byte_at = |index| thai.char_indices().nth(index).map_or(thai.len(), |(byte, _)| byte);
    let prefix = &thai[..byte_at(start)];
    let known_flank = |span: &str, from: usize, to: usize| {
        is_well_formed_thai_chunk(span, th)
            && (layout == InputLayout::ThaiKedmanee
                || !(keys[from..to].len() > 3 && en.contains(&keys[from..to])
                    || english::is_common(&keys[from..to].to_ascii_lowercase())))
    };
    if !known_flank(prefix, 0, start) {
        return None;
    }
    let core_end = keys.trim_end_matches(['!', '?']).len();
    let (suffix, marks) = [keys.len(), core_end]
        .into_iter()
        .filter(|&last| last >= end)
        .find_map(|last| {
            let suffix = &thai[byte_at(end)..byte_at(last)];
            (suffix.is_empty() || known_flank(suffix, end, last))
                .then_some((suffix, &keys[last..]))
        })?;
    if is_well_formed_thai_chunk(thai, th) {
        return None;
    }
    let corrected = format!("{prefix}{term}{suffix}{marks}");
    (corrected != token).then_some(Detection {
        corrected,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

/// Preserve raw keys for boundary recovery if a complete Thai prefix is
/// followed by a partial or complete joined prose anchor.
pub(crate) fn has_pending_joined_prose(token: &str, th: &Dictionary) -> bool {
    if token.is_ascii() || token.chars().count() < 4 {
        return false;
    }
    let keys = Zeroizing::new(th_to_en(token));
    if !keys.is_ascii() || keys.len() != token.chars().count() {
        return false;
    }
    token
        .char_indices()
        .enumerate()
        .skip(3)
        .any(|(start, (byte, _))| {
            let tail = &keys[start..];
            JOINED_PROSE_TERMS
                .into_iter()
                .chain(["KFC"])
                .any(|term| term.starts_with(tail) || tail.starts_with(term))
                && is_well_formed_thai_chunk(&token[..byte], th)
        })
}

/// Match exact technical spans separated by complete Thai chunks. Work in
/// physical-key order so the same rule applies on either starting layout.
/// Multiple complete readings are ambiguous and are left to the usual policy.
pub fn joined_technical_reading(
    token: &str,
    layout: InputLayout,
    en: &Dictionary,
    th: &Dictionary,
) -> Option<Detection> {
    let token = token.trim();
    let keys = match layout {
        InputLayout::ThaiKedmanee => th_to_en(token),
        InputLayout::UsQwerty => token.to_owned(),
    };
    const MAX_JOINED_KEYS: usize = 64;
    const MAX_TERM_KEYS: usize = 24;
    if !(5..=MAX_JOINED_KEYS).contains(&keys.len())
        || !keys.is_ascii()
        || is_hard_secret(&keys)
        || english::is_word(&keys, en)
        || english::is_email(&keys)
        || english::is_web_address(&keys)
    {
        return None;
    }
    let thai = match layout {
        InputLayout::ThaiKedmanee => token.to_owned(),
        InputLayout::UsQwerty => en_to_th(&keys),
    };
    if let Some(joined) = joined_prose_reading(token, &keys, &thai, layout, en, th) {
        return Some(joined);
    }
    if is_well_formed_thai_chunk(&thai, th) {
        return None;
    }
    let offsets: Vec<_> = thai
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(thai.len()))
        .collect();
    let thai_span = |from, to| &thai[offsets[from]..offsets[to]];
    let known_thai = |from, to| {
        let s = thai_span(from, to);
        let chunk_ok = is_well_formed_thai_chunk(s, th)
            || s.strip_suffix("ค่าพีก")
                .is_some_and(|head| head.is_empty() || is_well_formed_thai_chunk(head, th));
        chunk_ok
            && (layout == InputLayout::ThaiKedmanee
                || !(keys[from..to].len() > 3 && en.contains(&keys[from..to])
                    || english::is_common(&keys[from..to].to_ascii_lowercase())))
    };
    let mut readings = vec![Vec::new(); keys.len() + 1];
    let mut result = Vec::new();
    for start in 0..keys.len() {
        let has_prior_term = readings.iter().take(start).skip(1).any(|r| !r.is_empty());
        let mut terms = (start + 2..=keys.len().min(start + MAX_TERM_KEYS))
            .filter_map(|end| {
                if start == 0 && end == keys.len() {
                    return None;
                }
                let span = &keys[start..end];
                let term = span
                    .strip_prefix('(')
                    .and_then(|core| core.strip_suffix(')'))
                    .unwrap_or(span);
                let exact = english::is_tech_term(term)
                    || english::is_measurement_notation(term)
                    || (term.len() >= 3 && is_common_acronym(term))
                    || is_joined_notation(span)
                    || (start > 0 && end < keys.len() && term == "SD")
                    || (has_prior_term && end == keys.len() && term == "mean");
                (exact
                    && (layout == InputLayout::UsQwerty
                        || !is_well_formed_thai_chunk(thai_span(start, end), th)))
                .then_some((end, span))
            })
            .peekable();
        if terms.peek().is_some() {
            let mut prefixes = Vec::new();
            if start == 0 || known_thai(0, start) {
                keep_distinct_reading(&mut prefixes, thai_span(0, start).to_owned());
            }
            for (previous, prior) in readings.iter().enumerate().take(start).skip(1) {
                if !prior.is_empty() && known_thai(previous, start) {
                    for reading in prior {
                        keep_distinct_reading(
                            &mut prefixes,
                            format!("{reading}{}", thai_span(previous, start)),
                        );
                    }
                }
            }
            for (end, term) in terms {
                if readings[end].iter().any(|r: &String| r.ends_with(term)) {
                    continue;
                }
                for prefix in &prefixes {
                    keep_distinct_reading(&mut readings[end], format!("{prefix}{term}"));
                }
            }
        }
        if !readings[start].is_empty() && known_thai(start, keys.len()) {
            for reading in &readings[start] {
                keep_distinct_reading(
                    &mut result,
                    format!("{reading}{}", thai_span(start, keys.len())),
                );
            }
        }
    }
    for reading in readings.pop().unwrap_or_default() {
        keep_distinct_reading(&mut result, reading);
    }
    if result.len() != 1 {
        return None;
    }
    let corrected = result.pop()?;
    (corrected != token).then_some(Detection {
        corrected,
        confidence: Confidence::High,
        evidence: Evidence::ExactDictionary,
    })
}

fn keep_distinct_reading(readings: &mut Vec<String>, candidate: String) {
    if readings.len() < 2 && !readings.contains(&candidate) {
        readings.push(candidate);
    }
}

/// Compact, delimited notation inside Thai prose, e.g. (F=ma) or 12(a).
/// Delimiters are part of the anchor and must survive the replacement.
fn is_joined_notation(span: &str) -> bool {
    if let Some((label, serial)) = span.split_once('-') {
        let prefix_len = label.bytes().take_while(|b| b.is_ascii_lowercase()).count();
        let prefix = &label[..prefix_len];
        let code = &label[prefix_len..];
        let prefix_ok = prefix.is_empty() || (prefix.len() >= 3 && english::is_common(prefix));
        return prefix_ok
            && (3..=8).contains(&code.len())
            && code.bytes().all(|b| b.is_ascii_uppercase())
            && (2..=6).contains(&serial.len())
            && serial.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some(initial) = span.strip_suffix('.') {
        return initial.len() == 1 && initial.bytes().all(|b| b.is_ascii_uppercase());
    }
    let Some(body) = span.strip_suffix(')') else {
        return false;
    };
    if let Some(equation) = body.strip_prefix('(') {
        return equation.split_once('=').is_some_and(|(lhs, rhs)| {
            lhs.len() == 1
                && lhs.bytes().all(|b| b.is_ascii_alphabetic())
                && (1..=4).contains(&rhs.len())
                && rhs.bytes().all(|b| b.is_ascii_alphabetic())
        });
    }
    body.split_once('(').is_some_and(|(number, item)| {
        (1..=4).contains(&number.len())
            && number.bytes().all(|b| b.is_ascii_digit())
            && item.len() == 1
            && item.bytes().all(|b| b.is_ascii_lowercase())
    })
}

/// A Thai word and an English word typed together without a space while on
/// the Thai layout (or after the Thai prefix was anchored by `reconcile_run`):
/// `ส่งไฟล์พำยนพะ` → `ส่งไฟล์report`, `กินษโฉ` → `กินKFC`.
fn thai_layout_mixed_token(token: &str, en: &Dictionary, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    if token.chars().count() < 6 || is_hard_secret(&th_to_en(token)) {
        return None;
    }
    if segment::segment(token, th)
        .iter()
        .all(|s| s.known && s.text.chars().count() >= 3)
    {
        return None;
    }
    for (idx, _) in token.char_indices().skip(3) {
        let (head, tail) = token.split_at(idx);
        if tail.chars().count() < 3 {
            break;
        }
        // Thai prefix + wrong-layout English tail (`ส่งไฟล์report`, `กินKFC`).
        if is_well_formed_thai_chunk(head, th) && !th.contains(tail) {
            let en_tail = th_to_en(tail);
            let exact_technical =
                english::is_tech_term(&en_tail) && !segment::is_fully_known(tail, th);
            let is_acro = !segment::is_fully_known(tail, th)
                && en_tail.len() >= 3
                && en_tail.chars().all(|c| c.is_ascii_uppercase())
                && is_common_acronym(&en_tail);
            let is_word = en_tail.len() >= 6
                && en_tail.chars().all(|c| c.is_ascii_lowercase())
                && ((unknown_thai_chars(tail, th) >= 2
                    && (en.contains(&en_tail) || english::is_compound(&en_tail)))
                    || (!segment::is_fully_known(tail, th)
                        && no_real_thai_word(tail, th)
                        && english::is_common(&en_tail)));
            if exact_technical || is_acro || is_word {
                return Some(Detection {
                    corrected: format!("{head}{en_tail}"),
                    confidence: Confidence::High,
                    evidence: Evidence::ExactDictionary,
                });
            }
        }
        // Wrong-layout English prefix + Thai tail (`KFCอร่อยมาก`, `reportสรุปผล`).
        if !th.contains(head) && tail.chars().count() >= 3 && is_well_formed_thai_chunk(tail, th) {
            let en_head = th_to_en(head);
            let exact_technical =
                english::is_tech_term(&en_head) && !segment::is_fully_known(head, th);
            let is_acro = !segment::is_fully_known(head, th)
                && en_head.len() >= 3
                && en_head.chars().all(|c| c.is_ascii_uppercase())
                && is_common_acronym(&en_head);
            let is_word = en_head.len() >= 6
                && en_head.chars().all(|c| c.is_ascii_lowercase())
                && ((unknown_thai_chars(head, th) >= 2
                    && (en.contains(&en_head) || english::is_compound(&en_head)))
                    || (!segment::is_fully_known(head, th)
                        && no_real_thai_word(head, th)
                        && english::is_common(&en_head)));
            if exact_technical || is_acro || is_word {
                return Some(Detection {
                    corrected: format!("{en_head}{tail}"),
                    confidence: Confidence::High,
                    evidence: Evidence::ExactDictionary,
                });
            }
        }
    }
    None
}

/// A long Thai run typed on the US layout that segments into mostly known words
/// (names and loanwords included): `ผมชื่อแอฟฟาน`.
fn us_layout_tolerant_sentence(token: &str, en: &Dictionary, th: &Dictionary) -> Option<Detection> {
    let converted = en_to_th(token);
    if detect::is_tolerant_thai_segmentation(token, &converted, en, th) {
        Some(Detection {
            corrected: converted,
            confidence: Confidence::High,
            evidence: Evidence::FullSegmentation,
        })
    } else {
        None
    }
}

/// A Thai word and an English word typed together without a space while on
/// the US layout: `dboKFC` → `กินKFC`, `lj'report` → `ส่งreport`,
/// `KFCvijvp,kd` → `KFCอร่อยมาก`, `APIit[[` → `APIระบบ`.
fn us_layout_mixed_token(token: &str, en: &Dictionary, th: &Dictionary) -> Option<Detection> {
    let token = token.trim();
    let ascii_core = token.trim_matches(|c: char| c.is_ascii_punctuation());
    if token.chars().count() < 6
        || ascii_core.is_empty()
        || english::is_word(token, en)
        || english::is_word(ascii_core, en)
        || english::is_compound(ascii_core)
        || english::is_affixed(ascii_core, en)
        || is_hard_secret(token)
    {
        return None;
    }
    for (idx, _) in token.char_indices().skip(3) {
        let (head, tail) = token.split_at(idx);
        if tail.chars().count() < 3 {
            break;
        }
        // Wrong-layout Thai prefix + English tail (`dboKFC`, `.=hAPI`, `lj'report`).
        let thai_head = en_to_th(head);
        if is_well_formed_thai_chunk(&thai_head, th) && !en.contains(&head.to_ascii_lowercase()) {
            let is_acro = tail.len() >= 3
                && tail.chars().all(|c| c.is_ascii_uppercase())
                && is_common_acronym(tail)
                && !head.chars().all(|c| c.is_ascii_uppercase())
                && (head.chars().any(|c| !c.is_ascii_alphabetic())
                    || (thai_head.chars().count() >= 3 && th.contains(&thai_head)));
            let is_word = tail.len() >= 5
                && tail.chars().all(|c| c.is_ascii_lowercase())
                && (en.contains(tail) || english::is_compound(tail))
                && head.chars().any(|c| !c.is_ascii_alphabetic());
            if is_acro || is_word {
                return Some(Detection {
                    corrected: format!("{thai_head}{tail}"),
                    confidence: Confidence::High,
                    evidence: Evidence::ExactDictionary,
                });
            }
        }
        // English prefix + wrong-layout Thai tail (`KFCvijvp,kd`, `APIit[[`, `reportli6xz]`).
        let thai_tail = en_to_th(tail);
        if is_well_formed_thai_chunk(&thai_tail, th) && !en.contains(&tail.to_ascii_lowercase()) {
            let is_acro = head.len() >= 3
                && head.chars().all(|c| c.is_ascii_uppercase())
                && is_common_acronym(head)
                && !tail.chars().all(|c| c.is_ascii_uppercase())
                && (tail.chars().any(|c| !c.is_ascii_alphabetic())
                    || (thai_tail.chars().count() >= 3 && th.contains(&thai_tail)));
            let is_word = head.len() >= 5
                && head.chars().all(|c| c.is_ascii_lowercase())
                && (en.contains(head) || english::is_compound(head))
                && tail.chars().any(|c| !c.is_ascii_alphabetic());
            if is_acro || is_word {
                return Some(Detection {
                    corrected: format!("{head}{thai_tail}"),
                    confidence: Confidence::High,
                    evidence: Evidence::ExactDictionary,
                });
            }
        }
    }
    None
}

/// A Thai word typed in an order that looks right but is not: two เ for แ,
/// nikhahit + า for ำ, a tone mark before the vowel above or below it, the
/// same mark twice. Search and word breaking miss such words. `Some` with the
/// word put right only when that is a Thai dictionary word (one word, not a
/// split of several: random keys can split into short words).
pub fn thai_spelling(word: &str, th: &Dictionary) -> Option<String> {
    const TONES: &[char] = &['\u{0E48}', '\u{0E49}', '\u{0E4A}', '\u{0E4B}', '\u{0E4C}'];
    const ABOVE_BELOW: &[char] = &[
        '\u{0E31}', '\u{0E34}', '\u{0E35}', '\u{0E36}', '\u{0E37}', '\u{0E38}', '\u{0E39}',
    ];
    if word.is_empty() || !word.chars().all(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)) {
        return None;
    }
    let mut c: Vec<char> = word.replace("เเ", "แ").chars().collect();
    let mut i = 0;
    while i + 1 < c.len() {
        if c[i] == c[i + 1] && (TONES.contains(&c[i]) || ABOVE_BELOW.contains(&c[i])) {
            c.remove(i + 1);
            continue;
        } else if c[i] == '\u{0E4D}' && c[i + 1] == '\u{0E32}' {
            // ํ + า is ำ (a tone mark may sit between: นํ้า, or follow: นํา้).
            c[i] = '\u{0E33}';
            c.remove(i + 1);
            continue;
        } else if c[i] == '\u{0E4D}'
            && i + 2 < c.len()
            && TONES.contains(&c[i + 1])
            && c[i + 2] == '\u{0E32}'
        {
            let tone = c[i + 1];
            c[i] = tone;
            c[i + 1] = '\u{0E33}';
            c.remove(i + 2);
        } else if c[i] == '\u{0E33}' && TONES.contains(&c[i + 1]) {
            // ำ + tone mark -> tone mark + ำ (นำ้ -> น้ำ).
            c.swap(i, i + 1);
            i = i.saturating_sub(1);
            continue;
        } else if TONES.contains(&c[i]) && ABOVE_BELOW.contains(&c[i + 1]) {
            c.swap(i, i + 1);
        }
        i += 1;
    }
    let fixed: String = c.into_iter().collect();
    (fixed != word && th.contains(&fixed)).then_some(fixed)
}

/// Same-layout fallback after the boundary detectors ruled out a layout fix.
pub fn adjacent_key_spelling(
    word: &str,
    layout: InputLayout,
    en: &Dictionary,
    th: &Dictionary,
) -> Option<String> {
    if crate::code::is_cli_syntax_token(word) || crate::code::is_markdown_syntax_token(word) {
        return None;
    }
    let mut healed = Zeroizing::new(match layout {
        InputLayout::UsQwerty => {
            if english::is_word(word, en) || english::is_derived(word, en) {
                return None;
            }
            crate::keycap_physics::heal(word, crate::layout::english_table(), en)
                .filter(|candidate| english::is_common(candidate))
        }
        InputLayout::ThaiKedmanee => {
            if is_well_formed_thai_chunk(word, th) || crate::abbrev::reads_as_abbreviation(word, th) {
                return None;
            }
            crate::keycap_physics::heal(
                word,
                crate::layout::thai_table(crate::layout::thai_variant()),
                th,
            )
        }
    }?);
    // The switch score uses a conservative binary model. Any complete
    // opposite-layout reading vetoes spelling, even when a caller's other
    // boundary rules would have declined to switch.
    let has_switch_reading = match layout {
        InputLayout::UsQwerty => {
            let opposite = Zeroizing::new(en_to_th(word));
            th.contains(&opposite) || is_well_formed_thai_chunk(&opposite, th)
        }
        InputLayout::ThaiKedmanee => {
            let opposite = Zeroizing::new(th_to_en(word));
            english::is_word(&opposite, en) || english::is_technical(&opposite, en)
        }
    };
    if has_switch_reading {
        return None;
    }
    Some(std::mem::take(&mut *healed))
}

/// A word typed with CapsLock left on by accident, as the typist meant it
/// (`intended` is the word as if CapsLock were off), or `None`.
///
/// - English: Shift on the first letter and lower case after it (`Hello`,
///   shown as `hELLO`) — nobody means that; `HELLO` in capitals may be meant
///   and is left alone.
/// - Thai has no capitals: on the Thai layout CapsLock shifts every key
///   (`สวัสดี` comes out `ศซํศโ๊`), so a word whose keys spell known Thai is
///   put right.
pub fn caps_accident(intended: &str, layout: InputLayout, th: &Dictionary) -> Option<String> {
    let mut chars = intended.chars();
    let ok = match layout {
        InputLayout::UsQwerty => {
            chars.next().is_some_and(|c| c.is_ascii_uppercase())
                && intended.chars().count() >= 2
                && chars.all(|c| c.is_ascii_lowercase())
        }
        InputLayout::ThaiKedmanee => {
            !intended.is_empty()
                && intended
                    .chars()
                    .all(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
                && crate::segment::segment(intended, th)
                    .iter()
                    .all(|s| s.known)
        }
    };
    ok.then(|| intended.to_string())
}

/// `keys` as the English layout shows them with CapsLock on: letters in the
/// other case. RightType keeps the keys as if CapsLock were off, so a Thai
/// word typed with CapsLock left on still reads as Thai; text it puts back
/// "as typed" is shown this way.
pub fn shown_with_caps(keys: &str, caps: bool) -> String {
    if !caps {
        return keys.to_string();
    }
    keys.chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c.to_ascii_uppercase()
            }
        })
        .collect()
}

/// The boundary decision for a token RightType itself converted to Thai while
/// it was being typed (D-009).
///
/// Once a run is anchored the layout is switched and the rest of the word
/// arrives as native Thai, so the finished token on screen is entirely Thai.
/// The typist started it on the English layout, though, and only now is the
/// whole token visible. If its keystrokes spell English — a dictionary word, a
/// learned word or a compound — the early reading was wrong and the *whole*
/// token goes back, not just the part typed after the anchor. So does a
/// token that cannot end as Thai ([`is_unfinished_thai`]), and one whose keys
/// are a known English word with a prefix or suffix ([`english::is_affixed`])
/// unless the Thai itself is a dictionary word.
pub fn revise_converted(token: &str, en: &Dictionary, th: &Dictionary) -> Option<Detection> {
    if let Some(d) = trailing_mark_after_word(token, th) {
        return Some(d);
    }
    if is_thai_with_trailing_mark(token, th) {
        return None;
    }
    let raw = th_to_en(token.trim());
    // Trailing sentence punctuation may follow a word (`middleware,`), but on
    // this layout most ASCII punctuation is a Thai letter (`[` is บ, `;` is น),
    // so only a short trailing run is set aside and the rest must be letters.
    let core = raw.trim_end_matches(|c: char| c.is_ascii_punctuation());
    if raw.len() - core.len() <= 2
        && core.chars().count() >= 3
        && core.chars().all(|c| c.is_ascii_alphabetic())
        && (english::is_word(core, en)
            || is_unfinished_thai(token.trim())
            || (english::is_affixed(core, en) && !th.contains(token.trim())))
    {
        return Some(Detection {
            corrected: raw,
            confidence: Confidence::High,
            evidence: Evidence::ExactDictionary,
        });
    }
    joined_technical_reading(token, InputLayout::ThaiKedmanee, en, th)
        .or_else(|| thai_layout_mixed_token(token, en, th))
        .or_else(|| thai_layout_trailing_mark(token, th))
}

/// Learning is allowed only for ordinary text produced under exact US QWERTY
/// when the same production decision found no wrong-layout correction. Shape,
/// dictionary and repeat-count guards remain in the learning module itself.
pub fn allows_learning(layout: Option<InputLayout>, correction_proposed: bool) -> bool {
    layout == Some(InputLayout::UsQwerty) && !correction_proposed
}

/// What the live (D-006) path may do with a token that is still being typed.
///
/// D-004 made destructive live-prefix conversion conditional on exactly this
/// three-state machine existing; before it the live path had only "convert" and
/// "do nothing", so a token that merely *looked* finished was converted as if
/// it were finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveDecision {
    /// No candidate — leave the token alone.
    None,
    /// A candidate exists, but the token can still grow into a different valid
    /// reading, so converting now would destroy text the typist is still in the
    /// middle of producing. Hold non-destructively and re-decide on the next key.
    Ambiguous,
    /// Evidence is decisive and no live alternative remains: safe to convert.
    Commit,
}

/// D-006: EN→TH commits without waiting for whitespace.
///
/// Thai prose has no inter-word spaces, so a whitespace trigger would never
/// fire during natural typing and would fabricate English-style gaps when it
/// did. A growing US-QWERTY token may therefore commit as soon as its complete
/// conversion is a fully-known High-confidence Thai candidate. TH→EN keeps the
/// whitespace contract — English really is space-delimited — and Suggest/
/// Manual paths are unchanged.
///
/// **The live path evaluates prefixes, so the completed-word guards in
/// [`detect`] do not protect it.** `detect` refuses to convert a token that is
/// already an English word, but `diffe` — on the way to `different` — is not a
/// word, so that guard is silent exactly where it is needed. The invariant
/// enforced here is therefore about the token's *future*, not its present:
/// never convert destructively while the token can still grow into a valid
/// reading in the language it is already written in.
pub fn live_decision(
    layout: Option<InputLayout>,
    token: &str,
    d: &Detection,
    en: &Dictionary,
) -> LiveDecision {
    if layout != Some(InputLayout::UsQwerty)
        || d.confidence != detect::Confidence::High
        || token.chars().count() < MIN_LIVE_COMMIT_CHARS
        || d.corrected
            .chars()
            .any(|c| c.is_ascii_whitespace() || c.is_ascii_alphabetic())
    {
        return LiveDecision::None;
    }
    // The token is still on its way to an English word, so the Thai reading is
    // one of at least two live readings. Hold: the next keystroke either kills
    // the English continuation (and this becomes a Commit) or completes an
    // English word (which `detect` then refuses outright). Either way the
    // typist's text survives, which a destructive commit here would not.
    if english::has_continuation(token, en) || english::is_compound(token) {
        return LiveDecision::Ambiguous;
    }
    LiveDecision::Commit
}

/// Is `thai` nothing but three or more known words of one or two letters?
///
/// Thai has many such words (พำ, สน, ฟ, อ, ร, …), so almost any English
/// letters read as a chain of them for a while: `reavi` is พำ + ฟ + อ + ร.
/// That alone is too little evidence to rewrite a word, mid-way or at its
/// boundary. Measured on 20,000 unknown
/// English and 20,000 unknown Thai words (`examples/live_thai_study.rs`):
/// English wrongly turned Thai drops from 246 to 170, Thai kept from 5,502
/// to 5,501.
pub fn only_short_thai_words(thai: &str, th: &Dictionary) -> bool {
    let segs = segment::segment(thai, th);
    segs.len() >= 3 && segs.iter().all(|s| s.known && s.text.chars().count() <= 2)
}

/// How an in-flight run should currently read on screen (D-008).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// Leave the run exactly as the keystrokes produced it.
    AsTyped,
    /// Show this Thai text in place of the run.
    Thai(String),
}

/// The best reading of an un-anchored run typed on the US layout.
///
/// `holding_thai` is what RightType is currently showing for this run, and it
/// deliberately changes the question being asked:
///
/// * **Not holding** — the bar is a full [`LiveDecision::Commit`]: decisive
///   evidence and no live English continuation. Starting to rewrite text is a
///   visible act and must not be done on a maybe.
/// * **Holding** — the bar drops to "is the Thai reading still alive"
///   ([`segment::is_viable_prefix`]). A Thai run is invalid at almost every
///   intermediate keystroke, so demanding a complete parse here would make the
///   text flicker on every character. The reading is withdrawn only when Thai
///   genuinely dies, or when the raw keystrokes have become an English word.
///
/// The asymmetry is the point: entering the Thai reading is hard, staying in it
/// is easy, and leaving it is cheap and automatic. That is what lets a run be
/// re-decided instead of committed.
/// Thai that cannot be the end of a word: it ends in a leading vowel
/// (เ แ โ ใ ไ) or in a vowel that must be followed by a consonant (ั ึ ื),
/// tone marks aside.
///
/// While a word is typed its Thai reading only has to be a viable start of
/// Thai, so an English word RightType does not know can pass for Thai until
/// its last keys: `relogi` reads as three known Thai words (พำ + สน + เร),
/// and `relogin` then ends in a bare ื (พำสนเรื). At the boundary such a
/// reading goes back to the keys as typed. A Thai word that merely is not in
/// the dictionary (a name, a typo) is still well formed and stays Thai.
pub fn is_unfinished_thai(text: &str) -> bool {
    let core = text.trim_end_matches(|c| ('\u{0E48}'..='\u{0E4B}').contains(&c));
    matches!(
        core.chars().last(),
        Some('เ' | 'แ' | 'โ' | 'ใ' | 'ไ' | '\u{0E31}' | '\u{0E36}' | '\u{0E37}')
    )
}

/// At a boundary: whether a run shown as Thai while it was typed goes back to
/// the keys. Only when its reading cannot end as Thai
/// ([`is_unfinished_thai`]) and every key was a letter, as in an English word
/// (Thai typed on the English layout nearly always uses punctuation keys too,
/// which carry ง ว น บ ล ใ ม ฝ ฃ).
pub fn goes_back_to_keys(keys: &str, reading: &str) -> bool {
    is_unfinished_thai(reading) && keys.chars().all(|c| c.is_ascii_alphabetic())
}

/// At a boundary, with the dictionaries: [`goes_back_to_keys`], or the keys
/// make a known English word with a prefix or suffix ([`english::is_affixed`]:
/// `rerise`, shown as Thai since `reris`) and the reading is not itself a Thai
/// word.
pub fn run_goes_back(keys: &str, reading: &str, en: &Dictionary, th: &Dictionary) -> bool {
    goes_back_to_keys(keys, reading) || (english::is_affixed(keys, en) && !th.contains(reading))
}

/// Auto, mid-word, before anything is rewritten: the Thai the keys typed so
/// far are heading for, to show next to the cursor (`l;ylf` → `สวัสด`), or
/// `None`.
///
/// Auto rewrites a word only once it is sure (see [`live_reading`]), which
/// takes a few keys; until then the typist sees English and cannot tell
/// whether a fix is coming. The preview says so without touching the text.
/// It needs three keys or more that all turn into Thai and start real Thai
/// words, and is not shown for keys that are (or can still become) an
/// English word, a secret's shape, or once Auto is already rewriting.
pub fn preview(run: &str, en: &Dictionary, th: &Dictionary) -> Option<String> {
    if run.chars().count() < 3
        || english::is_word(run, en)
        || en.has_extension(run)
        || secret::classify_token(run).is_some()
        || matches!(live_reading(run, false, en, th), Reading::Thai(_))
    {
        return None;
    }
    let thai = en_to_th(run);
    let all_thai = thai.chars().all(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
    (all_thai && segment::is_viable_prefix(&thai, th)).then_some(thai)
}

pub fn live_reading(run: &str, holding_thai: bool, en: &Dictionary, th: &Dictionary) -> Reading {
    if run.is_empty() {
        return Reading::AsTyped;
    }
    if !holding_thai {
        let Some(d) = detect_token(run, InputLayout::UsQwerty, en, th) else {
            return Reading::AsTyped;
        };
        return match live_decision(Some(InputLayout::UsQwerty), run, &d, en) {
            LiveDecision::Commit => Reading::Thai(d.corrected),
            LiveDecision::Ambiguous | LiveDecision::None => Reading::AsTyped,
        };
    }

    // Already showing Thai. Withdraw only on real evidence against it.
    if english::is_word(run, en) {
        return Reading::AsTyped;
    }
    if matches!(
        secret::classify_token(run),
        Some(
            SecretKind::Hex | SecretKind::Base58Wif | SecretKind::Bech32 | SecretKind::ExtendedKey
        )
    ) {
        return Reading::AsTyped;
    }
    let converted = en_to_th(run);
    if converted.ends_with(['?', '!']) {
        let core = converted.trim_end_matches(['?', '!']);
        if !core.is_empty() && segment::is_viable_prefix(core, th) {
            return Reading::Thai(converted);
        }
    }
    if run.ends_with(['?', '!']) {
        let inner = run.trim_end_matches(['?', '!']);
        let trail = &run[inner.len()..];
        if !inner.is_empty() {
            let inner_th = en_to_th(inner);
            if segment::is_viable_prefix(&inner_th, th) {
                return Reading::Thai(format!("{inner_th}{trail}"));
            }
        }
    }
    if segment::is_viable_prefix(&converted, th) {
        Reading::Thai(converted)
    } else {
        Reading::AsTyped
    }
}

/// Recovers mismatched closing delimiters caused by cross-layout typing (e.g. "OAuth. -> "OAuth", (Meetingจ -> (Meeting), (Meeting๗ -> (Meeting))
pub fn recover_asymmetric_delimiters(token: &str) -> Option<String> {
    let mut chars = token.char_indices();
    let (_, first) = chars.next()?;

    let (_expected_open, expected_close, thai_slip_matches): (char, char, &[char]) = match first {
        '"' => ('"', '"', &['.', 'ง']),
        '\'' => ('\'', '\'', &['ง']),
        '(' => ('(', ')', &['จ', '๗']),
        '[' => ('[', ']', &['ล']),
        '{' => ('{', '}', &['ฅ', 'ซ']),
        '<' => ('<', '>', &['ฒ']),
        _ => return None,
    };

    let (end, last) = chars.next_back()?;
    if thai_slip_matches.contains(&last) && chars.next().is_some() {
        let mut recovered = String::with_capacity(end + expected_close.len_utf8());
        recovered.push_str(&token[..end]);
        recovered.push(expected_close);
        return Some(recovered);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_shows_where_the_keys_are_heading() {
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        // On the way to สวัสดี, before Auto is sure.
        assert_eq!(preview("l;yl", en, th).as_deref(), Some("สวัส"));
        // Too short to say; English (or its beginning); Auto already on it.
        assert_eq!(preview("l;", en, th), None);
        assert_eq!(preview("hell", en, th), None);
        assert_eq!(preview("hello", en, th), None);
        assert_eq!(preview("l;ylfu", en, th), None);
    }

    fn dicts() -> (Dictionary, Dictionary) {
        (
            Dictionary::from_words(["correct", "hello"]),
            Dictionary::from_words(["สวัสดี"]),
        )
    }

    #[test]
    fn thai_that_cannot_end_a_word() {
        // A bare ื, ึ or ั, or a leading vowel, cannot close a word.
        assert!(is_unfinished_thai("พำสนเรื"));
        assert!(is_unfinished_thai("กั"));
        assert!(is_unfinished_thai("ขึ้"));
        assert!(is_unfinished_thai("สวัสดีเ"));
        // Well-formed words, known or not, can.
        for word in ["สวัสดี", "เรือ", "ก็", "จันทร์", "ทำ", "ศุภวิชญ์"]
        {
            assert!(!is_unfinished_thai(word), "{word}");
        }
        // Only when every key was a letter: Thai typed on the English layout
        // usually needs punctuation keys too.
        assert!(goes_back_to_keys("relogin", "พำสนเรื"));
        assert!(!goes_back_to_keys("l;ylf", "สวัสด"));
        assert!(!goes_back_to_keys("relogin", "พำสนเรือ"));
    }

    #[test]
    fn a_colon_or_question_mark_after_a_thai_word_comes_back() {
        let en = crate::dict::english();
        let th = crate::dict::thai();
        let fix = |t: &str| detect_token(t, InputLayout::ThaiKedmanee, en, th).map(|d| d.corrected);
        assert_eq!(
            fix("เพื่อการประมวลผลภาษาไทยซ").as_deref(),
            Some("เพื่อการประมวลผลภาษาไทย:")
        );
        assert_eq!(
            fix("เขาไปโรงเรียนหรือไม่ฦ").as_deref(),
            Some("เขาไปโรงเรียนหรือไม่?")
        );
        // Two short known words before the ซ are not enough: a misspelt word
        // often splits that way too (the audit's unknown-Thai budget holds the
        // line). A long second word is: `คำสำคัญ:` is a heading.
        assert_eq!(fix("คำสำคัญซ").as_deref(), Some("คำสำคัญ:"));
        // The keys of ทำไม spell the English word `mew`, which must not win.
        assert_eq!(fix("ทำไมฦ").as_deref(), Some("ทำไม?"));
        assert_eq!(fix("ขอบคุณซ").as_deref(), Some("ขอบคุณ:"));
        // Real words that end in ซ stay.
        assert_eq!(fix("ก๊าซ"), None);
        // Not a known word before the ซ: no guess.
        assert_eq!(fix("กขฃซ"), None);
    }

    #[test]
    fn shell_commands_and_dev_names_typed_on_english_are_not_read_as_thai() {
        let en = crate::dict::english();
        let th = crate::dict::thai();
        let fix = |t: &str| detect_token(t, InputLayout::UsQwerty, en, th).map(|d| d.corrected);
        // These were rewritten as Thai that is not a phrase: `mkdir` is the
        // keys of ทาก + รพ, `dist` of กร + หะ, `docx` of กน + แป.
        for word in [
            "mkdir", "mkdirs", "tmp", "dist", "pkgs", "imgs", "docx", "avif", "lsmod",
            "iostat", "socat", "iptables", "vimdiff",
        ] {
            assert_eq!(fix(word), None, "{word} must stay as typed");
        }
        // Their neighbours that were never converted stay put too.
        for word in [
            "chmod", "chown", "grep", "sudo", "npm", "src", "cfg", "img", "btn", "ctrl", "rmdir",
        ] {
            assert_eq!(fix(word), None, "{word} must stay as typed");
        }
        // The same keys on the Thai layout come back as the command.
        let on_thai = |t: &str| detect_token(t, InputLayout::ThaiKedmanee, en, th);
        assert_eq!(on_thai("ทากรพ").unwrap().corrected, "mkdir");
        assert_eq!(on_thai("กรหะ").unwrap().corrected, "dist");
        // Real wrong-layout Thai is still read as Thai.
        assert_eq!(fix("l;ylfu").as_deref(), Some("สวัสดี"));
    }

    #[test]
    fn thai_words_typed_without_letters_come_back_but_numbers_stay() {
        let en = crate::dict::english();
        let th = crate::dict::thai();
        let fix = |t: &str| detect_token(t, InputLayout::UsQwerty, en, th).map(|d| d.corrected);
        assert_eq!(fix("57'").as_deref(), Some("ถึง"));
        assert_eq!(fix("]'").as_deref(), Some("ลง"));
        assert_eq!(fix("0[").as_deref(), Some("จบ"));
        assert_eq!(fix("=,").as_deref(), Some("ชม"));
        assert_eq!(fix("[688]").as_deref(), Some("บุคคล"));
        for keep in [
            "86", "90", "469", "5,", "86,", "(97)", "''", "--", "3.14", "10:30", ":)",
        ] {
            assert_eq!(fix(keep), None, "{keep}");
        }
    }

    #[test]
    fn exact_layout_gate_rejects_unsupported_variants() {
        assert_eq!(
            supported_layout_id(KLID_US_QWERTY),
            Some(InputLayout::UsQwerty)
        );
        assert_eq!(
            supported_layout_id(KLID_THAI_KEDMANEE),
            Some(InputLayout::ThaiKedmanee)
        );
        assert_eq!(
            supported_layout_id(0x0409_0409),
            Some(InputLayout::UsQwerty)
        );
        assert_eq!(
            supported_layout_id(0x041E_041E),
            Some(InputLayout::ThaiKedmanee)
        );
        use crate::layout::EnglishVariant::{Uk, Us};
        // UK English, and English of other countries on the US keyboard.
        assert_eq!(
            supported_layout_id(0x0000_0809),
            Some(InputLayout::UsQwerty)
        );
        assert_eq!(english_variant_of(0x0809_0809), Some(Uk));
        // Australia (on the US keyboard, and its own default).
        assert_eq!(english_variant_of(0x0409_0C09), Some(Us));
        assert_eq!(english_variant_of(0x0C09_0C09), Some(Us));
        // Canada set to the US keyboard; its default may be Canadian French.
        assert_eq!(english_variant_of(0x0409_1009), Some(Us));
        assert_eq!(english_variant_of(0x1009_1009), None);
        // A keyboard installed from a file that is not known, and Japanese.
        assert_eq!(supported_layout_id(0xF002_0409), None);
        assert_eq!(supported_layout_id(0x0000_0411), None);
        // Thai keyboards that are not Windows' default one are unknown until
        // the Windows layer says which table they follow.
        assert_eq!(supported_layout_id(0x0001_041E), None);
        assert_eq!(supported_layout_id(0xF001_041E), None);
    }

    #[test]
    fn boundary_policy_handles_both_supported_directions() {
        let (en, th) = dicts();
        let to_thai = detect_token("l;ylfu", InputLayout::UsQwerty, &en, &th).unwrap();
        assert_eq!(to_thai.corrected, "สวัสดี");
        let to_english = detect_token("แนพพำแะ", InputLayout::ThaiKedmanee, &en, &th).unwrap();
        assert_eq!(to_english.corrected, "correct");
    }

    #[test]
    fn boundary_policy_rejects_wrong_layout_direction() {
        let (en, th) = dicts();
        assert!(detect_token("l;ylfu", InputLayout::ThaiKedmanee, &en, &th).is_none());
        assert!(detect_token("แนพพำแะ", InputLayout::UsQwerty, &en, &th).is_none());
    }

    #[test]
    fn learning_gate_rejects_candidates_and_non_us_layouts() {
        assert!(allows_learning(Some(InputLayout::UsQwerty), false));
        assert!(!allows_learning(Some(InputLayout::UsQwerty), true));
        assert!(!allows_learning(Some(InputLayout::ThaiKedmanee), false));
        assert!(!allows_learning(None, false));
    }

    #[test]
    fn live_thai_commit_only_on_us_layout_high_confidence() {
        let (en, th) = dicts();
        let d = detect_token("l;ylfu", InputLayout::UsQwerty, &en, &th).unwrap();
        assert_eq!(
            live_decision(Some(InputLayout::UsQwerty), "l;ylfu", &d, &en),
            LiveDecision::Commit
        );
        assert_eq!(
            live_decision(Some(InputLayout::ThaiKedmanee), "l;ylfu", &d, &en),
            LiveDecision::None
        );
        assert_eq!(live_decision(None, "l;ylfu", &d, &en), LiveDecision::None);

        let to_en = detect_token("แนพพำแะ", InputLayout::ThaiKedmanee, &en, &th).unwrap();
        assert_eq!(
            live_decision(Some(InputLayout::ThaiKedmanee), "แนพพำแะ", &to_en, &en),
            LiveDecision::None
        );
    }

    #[test]
    fn a_fresh_run_needs_a_full_commit_to_start_reading_as_thai() {
        let (en, th) = dicts();
        assert_eq!(
            live_reading("l;ylfu", false, &en, &th),
            Reading::Thai("สวัสดี".to_string())
        );
        // `wri` is on its way to an English word: Ambiguous, so AsTyped.
        let en_full = crate::dict::english();
        let th_full = crate::dict::thai();
        assert_eq!(
            live_reading("wri", false, en_full, th_full),
            Reading::AsTyped
        );
    }

    #[test]
    fn a_held_thai_reading_survives_mid_word_keystrokes() {
        let en = crate::dict::english();
        let th = crate::dict::thai();
        // `l;ylfud` is `สวัสดีก` — not a phrase, but still going somewhere.
        assert!(matches!(
            live_reading("l;ylfud", true, en, th),
            Reading::Thai(_)
        ));
    }

    #[test]
    fn a_held_thai_reading_is_withdrawn_when_thai_dies() {
        let en = Dictionary::from_words(["adavnce"]);
        let th = Dictionary::from_words(["สวัสดี"]);
        // Nothing in this Thai dictionary can continue the run.
        assert_eq!(live_reading("zzqq", true, &en, &th), Reading::AsTyped);
    }

    #[test]
    fn live_commit_needs_min_length() {
        let (en, th) = dicts();
        let d = detect_token("l;ylfu", InputLayout::UsQwerty, &en, &th).unwrap();
        assert_eq!(
            live_decision(Some(InputLayout::UsQwerty), "l;", &d, &en),
            LiveDecision::None
        );
    }

    fn on_thai(token: &str) -> Option<String> {
        detect_token(
            token,
            InputLayout::ThaiKedmanee,
            crate::dict::english(),
            crate::dict::thai(),
        )
        .map(|d| d.corrected)
    }

    fn on_us(token: &str) -> Option<String> {
        detect_token(
            token,
            InputLayout::UsQwerty,
            crate::dict::english(),
            crate::dict::thai(),
        )
        .map(|d| d.corrected)
    }

    #[test]
    fn technical_english_typed_on_the_thai_layout_comes_back() {
        for english in [
            "40",
            "12,480",
            "0.912",
            "64%",
            "2e-5",
            "GPU",
            "NVIDIA",
            "A100",
            "fine-tuning",
            "code-switching",
            "F1-score",
            "TF-IDF",
            "bag-of-words",
            "retrieval-augmented",
            "parameter-efficient",
            "tokenization",
            "(LLM)",
            "\"so-so\"",
        ] {
            let typed = crate::layout::en_to_th(english);
            assert_eq!(on_thai(&typed).as_deref(), Some(english), "{typed}");
        }
    }

    #[test]
    fn thai_that_only_looks_technical_stays_thai() {
        // Real words, a word with a colon after it, a Thai syllable whose
        // Shift keys read as capitals, and number-row Thai words.
        for thai in ["จุ", "ถึง:", "คำสำคัญ", "โฮ๋", "ภูมิ", "กรวว", "แบบ", "ก๊าซ"]
        {
            assert_eq!(on_thai(thai), None, "{thai}");
        }
    }

    #[test]
    fn english_with_punctuation_on_the_english_layout_stays_english() {
        for english in ["\"it\"", "adc:", "(me)", "hello?", "\"so\""] {
            assert_eq!(on_us(english), None, "{english}");
        }
    }

    #[test]
    fn a_closing_colon_after_live_thai_comes_back() {
        // Typed on the English layout, the heading turns Thai while it is typed
        // and Windows then gives ซ for the Shift+; that follows.
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        let back = |t: &str| revise_converted(t, en, th).map(|d| d.corrected);
        assert_eq!(back("คำสำคัญซ").as_deref(), Some("คำสำคัญ:"));
        assert_eq!(back("ทำไมฦ").as_deref(), Some("ทำไม?"));
        assert_eq!(
            back("เขาไปโรงเรียนหรือไม่ฦ").as_deref(),
            Some("เขาไปโรงเรียนหรือไม่?")
        );
        // A real word ending in ซ, and a head that is not Thai, get no colon.
        assert_ne!(back("ก๊าซ").as_deref(), Some("ก๊า:"));
        assert_ne!(back("กขฃซ").as_deref(), Some("กขฃ:"));
    }

    #[test]
    fn thai_on_the_english_layout_keeps_punctuation_typed_in_english() {
        // `:` typed where it belongs after a Thai word typed on the wrong
        // layout, and Kedmanee's own `"` (the W key).
        let typed = format!("{}:", crate::layout::th_to_en("ภาษาไทย"));
        assert_eq!(on_us(&typed).as_deref(), Some("ภาษาไทย:"));
        let typed = crate::layout::th_to_en("ดีมาก\"");
        assert_eq!(on_us(&typed).as_deref(), Some("ดีมาก\""));
        // Thai typed on the English layout whose keys are punctuation.
        assert_eq!(on_us("c[[").as_deref(), Some("แบบ"));
    }

    #[test]
    fn addresses_typed_on_the_thai_keyboard_come_back() {
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        for address in [
            "name@gmail.com",
            "www.google.co.th",
            "https://chula.ac.th",
            "example.com",
        ] {
            let typed = crate::layout::en_to_th(address);
            let d = detect_token(&typed, InputLayout::ThaiKedmanee, en, th);
            assert_eq!(d.map(|d| d.corrected).as_deref(), Some(address), "{typed}");
        }
        // Numbers come back as typed on the number row.
        for number in [
            "100",
            "1,250",
            "3.50",
            "100%",
            "10:30",
            "2/10",
            "081-234-5678",
            "$5.99",
        ] {
            let typed = crate::layout::en_to_th(number);
            let d = detect_token(&typed, InputLayout::ThaiKedmanee, en, th);
            assert_eq!(d.map(|d| d.corrected).as_deref(), Some(number), "{typed}");
        }
        // One digit, or a Thai word made of number-row letters, stays.
        for word in [
            crate::layout::en_to_th("1"),
            "ภาค".to_string(),
            "จุด".to_string(),
            "คุมภ".to_string(),
            "คมขุ".to_string(),
        ] {
            assert!(thai_layout_number(&word, th).is_none(), "{word}");
        }
        // The opt-in short-number reading leaves them alone too.
        for word in ["ภาค", "จุด", "คุมภ", "คมขุ", "ที่"] {
            assert!(thai_layout_short_number(word, th).is_none(), "{word}");
        }
        for (typed, digits) in [("-/", "32"), ("-", "3"), ("ถ", "5"), ("ภถ", "45")] {
            let d = thai_layout_short_number(typed, th);
            assert_eq!(d.map(|d| d.corrected).as_deref(), Some(digits), "{typed}");
        }
        // No Thai dictionary word reads as an address or a number (the
        // other Thai keyboards: examples/false_positive_audit.rs).
        for word in include_str!("../assets/th_words.txt").lines() {
            let d = detect_token(word, InputLayout::ThaiKedmanee, en, th);
            let keys = d.map(|d| d.corrected).unwrap_or_default();
            assert!(
                !crate::english::is_email(&keys) && !crate::english::is_web_address(&keys),
                "{word} -> {keys}"
            );
        }
        for word in include_str!("../assets/th_words.txt").lines() {
            assert!(thai_layout_address(word).is_none(), "{word}");
        }
        // Thai words stay Thai.
        for word in ["สวัสดี", "ใจ", "เกม", "ใน"] {
            let d = detect_token(word, InputLayout::ThaiKedmanee, en, th);
            assert!(d.is_none(), "{word}");
        }
    }

    #[test]
    fn sara_am_and_tone_marks_are_put_in_canonical_order() {
        let th = crate::dict::thai();
        assert_eq!(thai_spelling("นำ้", th).as_deref(), Some("น้ำ"));
        assert_eq!(thai_spelling("นํา้", th).as_deref(), Some("น้ำ"));
        assert_eq!(thai_spelling("นํ้า", th).as_deref(), Some("น้ำ"));
    }

    #[test]
    fn academic_measurements_keep_case_and_units_on_either_layout() {
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        for notation in [
            "pH",
            "mg/mL",
            "ug/mL",
            "mg/L",
            "ug/L",
            "mmHg",
            "0.050mg/mL",
            "5.00ug/L",
        ] {
            let raw = crate::layout::en_to_th(notation);
            assert_eq!(on_thai(&raw).as_deref(), Some(notation), "{raw}");
            assert_eq!(on_us(notation), None, "{notation}");
            for (end, _) in notation.char_indices().skip(1) {
                let prefix = &notation[..end];
                assert!(
                    matches!(live_reading(prefix, false, en, th), Reading::AsTyped),
                    "{prefix}"
                );
            }
        }
        for text in ["µg/mL", "MG/ML", "0.050", "5.00", "p < 0.05"] {
            assert_eq!(on_us(text), None, "{text}");
        }
        for thai in ["หก", "จุ", "เพนียด"] {
            assert_eq!(on_thai(thai), None, "{thai}");
        }
    }

    #[test]
    fn exact_technical_terms_can_touch_thai_without_a_space() {
        for (thai, term) in [
            ("ใช้", "LoRA"),
            ("ตรวจ", "qPCR"),
            ("วัด", "HbA1c"),
            ("เติม", "NaCl"),
        ] {
            let raw_term = crate::layout::en_to_th(term);
            for (raw, expected) in [
                (format!("{thai}{raw_term}"), format!("{thai}{term}")),
                (format!("{raw_term}{thai}"), format!("{term}{thai}")),
            ] {
                assert_eq!(on_thai(&raw).as_deref(), Some(expected.as_str()), "{raw}");
            }
        }
    }

    #[test]
    fn mixed_thai_and_english_tokens_without_space_are_resolved() {
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        // Typed on Thai layout (or after anchoring to Thai):
        assert_eq!(
            on_thai(&format!("ส่งไฟล์{}", crate::layout::en_to_th("report"))).as_deref(),
            Some("ส่งไฟล์report")
        );
        assert_eq!(
            on_thai(&format!("กิน{}", crate::layout::en_to_th("KFC"))).as_deref(),
            Some("กินKFC")
        );
        assert_eq!(
            revise_converted(
                &format!("ส่งไฟล์{}", crate::layout::en_to_th("report")),
                en,
                th
            )
            .map(|d| d.corrected)
            .as_deref(),
            Some("ส่งไฟล์report")
        );
        // Typed on US layout:
        assert_eq!(
            on_us(&format!("{}KFC", crate::layout::th_to_en("กิน"))).as_deref(),
            Some("กินKFC")
        );
        assert_eq!(
            on_us(&format!("{}report", crate::layout::th_to_en("ส่ง"))).as_deref(),
            Some("ส่งreport")
        );
        assert_eq!(
            on_us(&format!("KFC{}", crate::layout::th_to_en("อร่อยมาก"))).as_deref(),
            Some("KFCอร่อยมาก")
        );
        assert_eq!(
            on_us(&format!("report{}", crate::layout::th_to_en("สรุปผล"))).as_deref(),
            Some("reportสรุปผล")
        );
    }
    #[test]
    fn us_layout_tolerant_sentence_detects_proper_noun_sentences() {
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        let typed = crate::layout::th_to_en("ผมชื่อแอฟฟาน");
        let d = detect_token(&typed, InputLayout::UsQwerty, en, th)
            .expect("detect token should succeed");
        assert_eq!(d.corrected, "ผมชื่อแอฟฟาน");
    }
    #[test]
    fn flip_layout_follows_the_language_when_the_handle_is_unusual() {
        use crate::layout::LayoutId;
        assert_eq!(flip_layout_id(0x041E_041E), Some(LayoutId::Kedmanee));
        assert_eq!(flip_layout_id(0x0409_0409), Some(LayoutId::QwertyEn));
        // Same languages under handles the exact check does not know.
        assert_eq!(flip_layout_id(0xE001_041E), Some(LayoutId::Kedmanee));
        assert_eq!(flip_layout_id(0xE001_0409), Some(LayoutId::QwertyEn));
        assert_eq!(flip_layout_id(0x0809_0809), Some(LayoutId::QwertyEn));
        // Other languages stay out.
        assert_eq!(flip_layout_id(0x0407_0407), None);
    }

    fn lookback(previous: &str, current: &str) -> Option<(String, String)> {
        lookback_reading(previous, current, crate::dict::english(), crate::dict::thai())
            .map(|e| (e.before.to_string(), e.after.to_string()))
    }

    #[test]
    fn the_look_back_reads_a_short_thai_word_before_a_thai_word() {
        let current = "ปุ่มสีแดง";
        assert_eq!(
            lookback("df", current),
            Some(("df ปุ่มสีแดง".to_owned(), "กด ปุ่มสีแดง".to_owned()))
        );
        // Letters, capitals and the keys that are Thai letters.
        for (keys, thai) in [
            ("sv", "หอ"),
            ("cpd", "แยก"),
            ("Ffp", "โดย"),
            (".0", "ใจ"),
            ("8,", "คม"),
            ("5,", "ถม"),
        ] {
            // Only the keep-list can stop the ones it names; the rest convert.
            let got = lookback(keys, current).map(|(_, after)| after);
            if crate::english::is_short_keep(&keys.to_ascii_lowercase()) {
                assert_eq!(got, None, "{keys}");
            } else {
                assert_eq!(got, Some(format!("{thai} {current}")), "{keys}");
            }
        }
        // Everyday Thai word, English form beyond the 1,000 most frequent.
        assert_eq!(
            lookback("fu", current).map(|(_, after)| after),
            Some("ดี ปุ่มสีแดง".to_owned())
        );
    }

    #[test]
    fn the_look_back_leaves_english_alone() {
        let current = "ปุ่มสีแดง";
        // Frequent English words whose keys also spell Thai words.
        for word in ["ok", "so", "id", "me", "if", "it", "do"] {
            assert_eq!(lookback(word, current), None, "{word}");
        }
        // Abbreviations a Thai writer types before Thai text.
        for word in ["gdp", "gov", "govt", "cfo", "ceo", "ivf", "spf", "sd", "svp", "gop", "cpd"]
        {
            assert_eq!(lookback(word, current), None, "{word}");
            assert_eq!(lookback(&word.to_ascii_uppercase(), current), None, "{word}");
        }
        // The whole keep-list and every technical term, in any short form.
        for (idx, word) in crate::dict::en_short_keep()
            .chain(crate::dict::tech_terms())
            .enumerate()
        {
            if word.len() <= LOOKBACK_MAX_KEYS {
                assert_eq!(lookback(word, current), None, "keep/tech entry #{idx}");
            }
        }
        // A word the user taught RightType.
        let learned = Dictionary::from_words(["hello"]);
        assert!(learned.learn("df"));
        assert!(lookback_reading("df", current, &learned, crate::dict::thai()).is_none());
    }

    #[test]
    fn the_look_back_needs_a_thai_word_and_enough_of_it() {
        let current = "ปุ่มสีแดง";
        // Too long, nothing to read, digits alone, symbols, not a Thai word.
        assert_eq!(lookback("dfgfd", current), None);
        assert_eq!(lookback("", current), None);
        assert_eq!(lookback("58", current), None);
        assert_eq!(lookback("d-f", current), None);
        assert_eq!(lookback("df?", current), None);
        assert_eq!(lookback("zzzz", current), None);
        assert_eq!(lookback("d", current), None);
        // The current word must be Thai, three letters or more.
        assert_eq!(lookback("df", "กด"), None);
        assert_eq!(lookback("df", "word"), None);
        assert_eq!(lookback("df", ""), None);
    }

    fn after_number(word: &str) -> Option<String> {
        after_number_reading(word, crate::dict::english(), crate::dict::thai())
    }

    #[test]
    fn a_short_thai_word_after_a_number_is_read_as_thai() {
        // ปี and the abbreviation น. (Kedmanee's period is the `"` key).
        assert_eq!(after_number("xu").as_deref(), Some("ปี"));
        assert_eq!(after_number("o\"").as_deref(), Some("น."));
        // A longer word is the ordinary path's business, not this rule's.
        assert_eq!(after_number("ouh/o"), None);
    }

    #[test]
    fn a_word_after_a_number_that_may_be_english_is_left_alone() {
        // Frequent English words whose keys spell Thai words.
        for word in ["ok", "so", "id", "it", "me", "vs", "if", "do", "is", "am", "pm", "as"] {
            assert_eq!(after_number(word), None, "{word}");
            assert_eq!(after_number(&word.to_ascii_uppercase()), None, "{word}");
        }
        // Units, abbreviations and names in the keep-list, technical terms.
        for (idx, word) in crate::dict::en_short_keep()
            .chain(crate::dict::tech_terms())
            .enumerate()
        {
            if word.len() <= AFTER_NUMBER_MAX_KEYS {
                assert_eq!(after_number(word), None, "keep/tech entry #{idx}");
            }
        }
        // Units typed after a number, whatever the lists say.
        for word in [
            "km", "cm", "mm", "kg", "mg", "ml", "lb", "oz", "ft", "in", "hr", "hrs", "min", "sec",
            "ms", "pcs", "pc", "gb", "mb", "kb", "tb", "hz", "fps", "rpm", "mph", "kw", "usd",
            "thb", "off", "pts", "px", "dpi", "wh", "mah", "cc", "hp", "sqm", "yr", "yrs", "mo",
            "wk", "st", "nd", "rd", "th", "x", "xl", "pm", "am",
        ] {
            assert_eq!(after_number(word), None, "{word}");
        }
        // A word the user taught RightType.
        let learned = Dictionary::from_words(["hello"]);
        assert!(learned.learn("xu"));
        assert!(after_number_reading("xu", &learned, crate::dict::thai()).is_none());
    }

    #[test]
    fn the_word_after_a_number_needs_letter_keys_and_a_thai_word() {
        // Digits (units, `4k`), symbols, a lone key, too long, not a Thai word.
        for word in ["4k", "5g", "x1", "x-", "x?", "x", "", "xuxuu", "zzzz", "xu\"", "x;\"", "o\"o", "\"o"] {
            assert_eq!(after_number(word), None, "{word}");
        }
        // Keys that are only Thai-letter symbols are not enough.
        assert_eq!(after_number(",,"), None);
    }

    #[test]
    fn numbers_are_recognised_as_the_hook_writes_them() {
        for yes in ["30", "08:30", "1,500", "62.5", "9:00-18:00", "081-234-5678", "20%", "99/12"] {
            assert!(is_number_text(yes), "{yes}");
        }
        for no in ["", "-", "30-", "-3", ":30", "3x", "a30", "30 ", "ๅ", "%"] {
            assert!(!is_number_text(no), "{no}");
        }
    }

    /// The Thai as typed for English `keys` on Kedmanee.
    fn on_thai_keys(keys: &str) -> String {
        en_to_th(keys)
    }

    fn name(keys: &str) -> NameVerdict {
        name_reading(&on_thai_keys(keys), crate::dict::english(), crate::dict::thai())
    }

    #[test]
    fn name_reading_fixes_snake_camel_kebab_screaming_and_dotted() {
        for keys in [
            "user_profile_id",
            "getUserName",
            "max-width",
            "MAX_RETRIES",
            "os.path.join",
            "a.b.c",
            "isValidEmail",
            "btn-primary",
            "tmp_dir",
            "request.body",
        ] {
            assert_eq!(name(keys), NameVerdict::Fix(keys.to_string()), "{keys}");
        }
    }

    #[test]
    fn name_reading_offers_when_a_part_is_unknown() {
        assert_eq!(name("usr_cfg2"), NameVerdict::Offer("usr_cfg2".into()));
        assert_eq!(name("getUsrNme"), NameVerdict::Offer("getUsrNme".into()));
        // A shape of parts nobody knows is not offered.
        assert_eq!(name("xqz_vkw"), NameVerdict::No);
    }

    #[test]
    fn name_reading_is_no_for_thai_prose() {
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        // Thai words, and Thai words run together, whatever their keys spell.
        for prose in ["ไปใน", "เขาไป", "ขอบคุณ", "ปณิธาน", "ไปทำงาน", "สวัสดี", "ทำข้าวไปใน"] {
            assert_eq!(name_reading(prose, en, th), NameVerdict::No, "{prose}");
        }
        // No shape, one part, a symbol the keys of a name never spell.
        for keys in ["getusername", "user", "Hello", "a_", "_a", "user__", "a--b", "a.", "x.1", "2fa-ab"] {
            assert_eq!(name(keys), NameVerdict::No, "{keys}");
        }
        // Not Thai at all.
        assert_eq!(name_reading("user_name", en, th), NameVerdict::No);
        assert_eq!(name_reading("", en, th), NameVerdict::No);
    }

    #[test]
    fn capitals_and_separators_are_kept_exactly() {
        for keys in ["Get_USER-id", "HTTP_Server", "fooBar_baz", "ID_user", "user.Name_id"] {
            match name(keys) {
                NameVerdict::Fix(got) | NameVerdict::Offer(got) => assert_eq!(got, keys),
                NameVerdict::No => panic!("{keys} is a name"),
            }
        }
    }

    #[test]
    fn name_reading_stays_on_the_stack_for_long_words() {
        let long = on_thai_keys(&"abc_".repeat(30));
        assert_eq!(
            name_reading(&long, crate::dict::english(), crate::dict::thai()),
            NameVerdict::No
        );
    }

    // Each guard of `name_reading` on its own: the pairs differ in that guard only.

    #[test]
    fn the_thai_word_rule_stops_a_name_whose_thai_is_mostly_a_word() {
        // `she` is ห้ำ (a Thai word of three letters, 3 of 7 characters).
        assert_eq!(name("she_tmp"), NameVerdict::No);
        assert_eq!(name("the_tmp"), NameVerdict::Fix("the_tmp".into()));
    }

    #[test]
    fn parts_of_two_letters_need_a_separator_a_long_name_or_the_first_place() {
        // First place, and a separator.
        assert_eq!(name("is_ok"), NameVerdict::Fix("is_ok".into()));
        assert_eq!(name("isValidEmail"), NameVerdict::Fix("isValidEmail".into()));
        // A long camel name has room (9 keys or more).
        assert_eq!(name("setIsLoading"), NameVerdict::Fix("setIsLoading".into()));
        // Seven keys, no separator, `Id` is not first: unknown, so an offer.
        assert_eq!(name("getIdOk"), NameVerdict::Offer("getIdOk".into()));
        // The same with a three-letter short form is sure.
        assert_eq!(name("getIdx"), NameVerdict::Fix("getIdx".into()));
    }

    #[test]
    fn a_single_letter_part_is_never_known() {
        assert_eq!(name("get_x_id"), NameVerdict::No);
        assert_eq!(name("cfg_x"), NameVerdict::No);
        // Except letters joined by dots, three or more.
        assert_eq!(name("a.b.c"), NameVerdict::Fix("a.b.c".into()));
        assert_eq!(name("a.b"), NameVerdict::No);
    }

    #[test]
    fn a_name_marked_only_by_a_capital_needs_six_keys() {
        assert_eq!(name("getId"), NameVerdict::No);
        assert_eq!(name("isOk"), NameVerdict::No);
        assert_eq!(name("getIdx"), NameVerdict::Fix("getIdx".into()));
    }

    #[test]
    fn an_offer_needs_a_known_part_and_no_lone_unknown_letter() {
        assert_eq!(name("usr_cfg2"), NameVerdict::Offer("usr_cfg2".into()));
        assert_eq!(name("xqz_vkw"), NameVerdict::No);
        assert_eq!(name("usr_x"), NameVerdict::No);
    }

    #[test]
    fn names_left_alone_on_purpose() {
        for keys in ["__init__", "HTMLElement", "v1.2.3", "getId", "isOk"] {
            assert_eq!(name(keys), NameVerdict::No, "{keys}");
        }
    }

    fn alt(
        previous: Option<&str>,
        current: &str,
        context: OfferContext,
    ) -> Option<(String, String)> {
        alternative_reading(previous, current, context, crate::dict::english(), crate::dict::thai())
            .map(|e| (e.before.to_string(), e.after.to_string()))
    }

    #[test]
    fn the_first_word_is_offered_when_it_is_a_real_word_that_no_rule_may_choose() {
        let first = |previous: &str| alt(Some(previous), "ล้มเมื่อเช้านี้", OfferContext::FirstWord);
        // Keep-list words that are Thai words on the Thai keys.
        assert_eq!(first("sd"), Some(("sd".into(), "หก".into())));
        assert_eq!(first("ivf"), Some(("ivf".into(), "รอด".into())));
        assert_eq!(first("dk"), Some(("dk".into(), "กา".into())));
        // One of the most frequent English words stays English, unoffered.
        assert_eq!(first("so"), None);
        assert_eq!(first("it"), None);
        // No Thai word: nothing to offer.
        assert_eq!(first("the"), None);
        assert_eq!(first("xyzw"), None);
        // The Thai word after it is too short to say anything.
        assert_eq!(alt(Some("sd"), "ก", OfferContext::FirstWord), None);
        assert_eq!(alt(None, "ล้มเมื่อเช้านี้", OfferContext::FirstWord), None);
    }

    #[test]
    fn a_word_the_look_back_reads_is_not_offered() {
        // `df` is กด: the look-back decides, there is nothing left to offer.
        assert!(lookback_reading("df", "ปุ่มสีแดง", crate::dict::english(), crate::dict::thai()).is_some());
        assert_eq!(alt(Some("df"), "ปุ่มสีแดง", OfferContext::FirstWord), None);
    }

    #[test]
    fn a_short_thai_word_whose_keys_are_a_frequent_english_word_is_offered_back() {
        let back = |previous: &str, word: &str| alt(Some(previous), word, OfferContext::AfterThaiWord);
        assert_eq!(back("โอเค", "นา"), Some(("นา".into(), "ok".into())));
        assert_eq!(back("ทีม", "ระ"), Some(("ระ".into(), "it".into())));
        // An everyday Thai word (ทำ is `me`) is Thai.
        assert_eq!(back("ผม", "ทำ"), None);
        // Not a Thai word, not after Thai.
        assert_eq!(back("ผม", "กกก"), None);
        assert_eq!(back("hello", "นา"), None);
        assert_eq!(alt(None, "นา", OfferContext::AfterThaiWord), None);
    }

    #[test]
    fn a_lone_number_row_key_between_words_is_offered_as_the_digit() {
        let lone = |token: &str| alt(Some("ชั้น"), token, OfferContext::LoneDigit);
        assert_eq!(lone("-"), Some(("-".into(), "3".into())));
        assert_eq!(lone("ถ"), Some(("ถ".into(), "5".into())));
        assert_eq!(lone("ๅ"), Some(("ๅ".into(), "1".into())));
        assert_eq!(lone("ค"), Some(("ค".into(), "8".into())));
        assert_eq!(lone("/"), Some(("/".into(), "2".into())));
        // A letter that is no digit key; a real digit already typed.
        assert_eq!(lone("ก"), None);
        assert_eq!(lone("3"), None);
        // Nothing before it.
        assert_eq!(alt(None, "-", OfferContext::LoneDigit), None);
    }

    #[test]
    fn parentheses_typed_around_thai_on_the_thai_layout_are_offered() {
        assert_eq!(
            alt(Some("ใช้ยา"), "๖วันละสองครั้ง๗", OfferContext::LoneDigit),
            Some(("๖วันละสองครั้ง๗".into(), "(วันละสองครั้ง)".into()))
        );
        assert_eq!(alt(Some("ใช้ยา"), "๖๗", OfferContext::LoneDigit), None);
    }

    #[test]
    fn a_word_after_a_number_that_the_rule_would_not_read_is_offered() {
        let after = |number: &str, word: &str| alt(Some(number), word, OfferContext::AfterNumber);
        // `ok` is นา: a frequent English word, so the rule stops; offered.
        assert_eq!(after("95", "ok"), Some(("ok".into(), "นา".into())));
        assert_eq!(after("4521", "id"), Some(("id".into(), "รก".into())));
        // The rule reads it: nothing is left to offer.
        assert!(after_number_reading("xu", crate::dict::english(), crate::dict::thai()).is_some());
        assert_eq!(after("30", "xu"), None);
        // Not a number before it; no Thai word.
        assert_eq!(after("hello", "ok"), None);
        assert_eq!(after("95", "min"), None);
    }

    #[test]
    fn only_the_look_back_and_after_number_offers_may_be_taken_with_tab() {
        assert!(OfferContext::FirstWord.tab_may_take());
        assert!(OfferContext::AfterNumber.tab_may_take());
        assert!(!OfferContext::LoneDigit.tab_may_take());
        assert!(!OfferContext::AfterThaiWord.tab_may_take());
    }

    #[test]
    fn thai_words_with_trailing_question_or_bang_stay_thai() {
        let (en, th) = (crate::dict::english(), crate::dict::thai());
        for w in [
            "จริง?",
            "มืด?",
            "อะไร?",
            "ได้ไหม?",
            "ใช่ไหม?",
            "ทำไม?",
            "แก้ยังไงดี?",
            "ดีไหม?",
            "เหรอ?",
            "นะ?",
            "ดี!",
        ] {
            assert_eq!(
                detect_token(w, InputLayout::ThaiKedmanee, en, th),
                None,
                "{w} should remain Thai"
            );
        }
        assert_eq!(
            detect_token("ฑฤ?", InputLayout::ThaiKedmanee, en, th)
                .map(|d| d.corrected),
            Some("RAM".into())
        );
        assert_eq!(
            detect_token("ฏฯ?", InputLayout::ThaiKedmanee, en, th)
                .map(|d| d.corrected),
            Some("DOM".into())
        );
        // `ศศ` itself is in `assets/th_words.txt`, so `ศศ?` stays Thai.
        assert_eq!(
            detect_token("ศศ?", InputLayout::ThaiKedmanee, en, th),
            None
        );
        // On Kedmanee `Shift+/` produces `ฦ` (`th_to_en("ฦ") == "?"`).
        assert_eq!(
            detect_token("แก้ิีเฦ", InputLayout::ThaiKedmanee, en, th)
                .map(|d| d.corrected),
            Some("แก้bug?".into())
        );
        assert_eq!(
            live_reading("l;ylfuM", true, en, th),
            Reading::Thai("สวัสดี?".into())
        );
        assert_eq!(
            live_reading("l;ylfu?", true, en, th),
            Reading::Thai("สวัสดี?".into())
        );
        assert_eq!(revise_converted("อะไร?", en, th), None);
        assert_eq!(revise_converted("ได้ไหม?", en, th), None);
    }
}
