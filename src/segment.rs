//! Thai word segmentation by greedy longest-match ("maximal matching").
//!
//! Thai writes words with no spaces between them, so to auto-correct wrong-layout
//! Thai we have to find word boundaries ourselves. At each position we greedily
//! take the longest dictionary word; runs that match nothing become a single
//! "unknown" segment. This is the classic, cheap approach — not perfect on
//! ambiguous text, but enough to recognise that a converted run *is* real Thai and
//! where its words end, which is what Auto mode needs to decide when to convert.

use crate::dict::Dictionary;

/// Longest dictionary word we attempt to match — bounds the lookahead per position.
const MAX_WORD_CHARS: usize = 20;
/// Shortest run we treat as a real word; single characters are too ambiguous to be
/// a confident boundary, so they fall through to "unknown".
const MIN_WORD_CHARS: usize = 2;

/// One piece of a segmentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    /// Did this run match a dictionary word? (`false` = leftover/unknown text.)
    pub known: bool,
}

/// How many characters Ctrl+Backspace should delete after `before` (the
/// text before the caret): the last Thai word, and the spaces after it.
/// `None` when Windows' own Ctrl+Backspace already does the right thing:
/// the text does not end in Thai, or the run of Thai is one word.
pub fn last_word_to_delete(before: &str, dict: &Dictionary) -> Option<usize> {
    let chars: Vec<char> = before.chars().collect();
    let spaces = chars.iter().rev().take_while(|&&c| c == ' ').count();
    let rest = &chars[..chars.len() - spaces];
    let thai = |c: char| ('\u{0E01}'..='\u{0E4E}').contains(&c);
    let run_len = rest.iter().rev().take_while(|&&c| thai(c)).count();
    if run_len == 0 {
        return None;
    }
    let run: String = rest[rest.len() - run_len..].iter().collect();
    let last = segment(&run, dict).pop()?;
    let len = last.text.chars().count();
    (len < run_len).then_some(len + spaces)
}

/// Split `text` into segments by greedy longest dictionary match. Consecutive
/// unmatched characters are merged into one `known: false` segment.
pub fn segment(text: &str, dict: &Dictionary) -> Vec<Segment> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Segment> = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let max_j = (i + MAX_WORD_CHARS).min(chars.len());
        // Longest match first, down to MIN_WORD_CHARS.
        let mut hit = None;
        let mut j = max_j;
        while j >= i + MIN_WORD_CHARS {
            let candidate: String = chars[i..j].iter().collect();
            if dict.contains(&candidate) {
                hit = Some((candidate, j));
                break;
            }
            j -= 1;
        }

        match hit {
            Some((word, end)) => {
                out.push(Segment {
                    text: word,
                    known: true,
                });
                i = end;
            }
            None => {
                // Unknown character: extend the previous unknown run, or start one.
                match out.last_mut() {
                    Some(seg) if !seg.known => seg.text.push(chars[i]),
                    _ => out.push(Segment {
                        text: chars[i].to_string(),
                        known: false,
                    }),
                }
                i += 1;
            }
        }
    }

    out
}

/// Does `text` partition entirely into known dictionary words? A strong signal the
/// run is genuine Thai (and thus that a wrong-layout conversion was correct).
///
/// This deliberately uses dynamic programming rather than [`segment`]'s greedy
/// display-oriented split.  Greedy longest-match can take a valid longer prefix
/// that leaves an unknown suffix even though a shorter prefix would partition the
/// complete text.
pub fn is_fully_known(text: &str, dict: &Dictionary) -> bool {
    has_known_split(text, dict, false)
}

/// Could `text` still become a complete run of Thai words if more characters
/// arrive?
///
/// [`is_fully_known`] answers "is this run finished and valid", which is the
/// right question at a word boundary and the wrong one mid-word: Thai is written
/// without spaces, so a run that is genuinely Thai is *invalid* at almost every
/// intermediate keystroke. Asking only `is_fully_known` while a Thai run grows
/// would make the reading flicker in and out on every character.
///
/// This asks the weaker question the live path actually needs: is some split of
/// `text` into known words still alive, either because it already partitions
/// completely, or because the leftover tail is itself the beginning of a real
/// word. `สวัสดีก` is not a Thai phrase, but `ก` starts thousands of Thai
/// words, so the Thai reading is still viable and must be held.
pub fn is_viable_prefix(text: &str, dict: &Dictionary) -> bool {
    has_known_split(text, dict, true)
}

fn has_known_split(text: &str, dict: &Dictionary, allow_extension: bool) -> bool {
    let count = text.chars().count();
    if count == 0 {
        return false;
    }
    const STACK_SIZE: usize = crate::buffer::MAX_BUFFER_CHARS + 1;
    let mut stack_offsets = [0; STACK_SIZE];
    let mut stack_reachable = [false; STACK_SIZE];
    let mut heap_offsets;
    let mut heap_reachable;
    let (offsets, reachable) = if count < STACK_SIZE {
        (&mut stack_offsets[..=count], &mut stack_reachable[..=count])
    } else {
        heap_offsets = vec![0; count + 1];
        heap_reachable = vec![false; count + 1];
        (heap_offsets.as_mut_slice(), heap_reachable.as_mut_slice())
    };
    for (offset, (byte, _)) in offsets.iter_mut().zip(text.char_indices()) {
        *offset = byte;
    }
    offsets[count] = text.len();
    reachable[0] = true;
    for start in 0..count {
        if !reachable[start] {
            continue;
        }
        let begin = offsets[start];
        if allow_extension && count - start <= MAX_WORD_CHARS && dict.has_extension(&text[begin..])
        {
            return true;
        }
        let end = (start + MAX_WORD_CHARS).min(count);
        for next in (start + MIN_WORD_CHARS)..=end {
            if dict.contains(&text[begin..offsets[next]]) {
                if next == count {
                    return true;
                }
                reachable[next] = true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict() -> Dictionary {
        Dictionary::from_words(["สวัสดี", "ครับ", "วัน", "นี้", "จันทร์"])
    }

    fn known(s: &str) -> Segment {
        Segment {
            text: s.to_string(),
            known: true,
        }
    }

    #[test]
    fn splits_space_less_thai_into_words() {
        let segs = segment("สวัสดีครับ", &dict());
        assert_eq!(segs, vec![known("สวัสดี"), known("ครับ")]);
    }

    #[test]
    fn greedy_prefers_the_longest_word() {
        // "วันนี้" should split วัน + นี้, not stop short.
        let segs = segment("วันนี้", &dict());
        assert_eq!(segs, vec![known("วัน"), known("นี้")]);
    }

    #[test]
    fn unknown_runs_are_grouped() {
        let segs = segment("วันxyz", &dict());
        assert_eq!(
            segs,
            vec![
                known("วัน"),
                Segment {
                    text: "xyz".into(),
                    known: false
                }
            ]
        );
    }

    #[test]
    fn fully_known_detects_real_thai() {
        let d = dict();
        assert!(is_fully_known("สวัสดีครับ", &d));
        assert!(is_fully_known("วันนี้วันจันทร์", &d));
        assert!(!is_fully_known("สวัสดีqq", &d));
        assert!(!is_fully_known("", &d));
    }

    #[test]
    fn fully_known_backtracks_when_greedy_split_dead_ends() {
        let d = Dictionary::from_words(["มี", "มีเทน", "เทนนิส"]);
        // `segment` greedily takes "มีเทน" and leaves "นิส" unknown, but
        // "มี" + "เทนนิส" is a complete valid split.
        assert!(!segment("มีเทนนิส", &d).iter().all(|s| s.known));
        assert!(is_fully_known("มีเทนนิส", &d));
    }

    #[test]
    fn viable_prefix_holds_a_thai_run_together_mid_word() {
        let d = crate::dict::thai();
        // Finished and valid.
        assert!(is_viable_prefix("สวัสดี", d));
        // Mid-word: not a complete phrase, but `ค` begins real words.
        assert!(is_viable_prefix("สวัสดีค", d));
        assert!(is_viable_prefix("สวัสดีคร", d));
        assert!(is_viable_prefix("สวัสดีครับ", d));
        // Even the first characters of a word are viable.
        assert!(is_viable_prefix("สวั", d));
        assert!(!is_viable_prefix("", d));
    }

    #[test]
    fn viable_prefix_dies_on_a_run_that_cannot_continue() {
        let d = Dictionary::from_words(["สวัสดี", "ครับ"]);
        // Nothing in this dictionary starts with `ข`, and no split reaches it.
        assert!(!is_viable_prefix("สวัสดีข", &d));
        assert!(!is_viable_prefix("ขขข", &d));
    }

    #[test]
    fn works_against_the_bundled_dictionary() {
        let d = crate::dict::thai();
        assert!(is_fully_known("สวัสดีครับ", d));
        // "วันนี้วันจันทร์" — the user's real test phrase — is all real words.
        assert!(is_fully_known("วันนี้วันจันทร์", d));
    }

    #[test]
    fn ctrl_backspace_takes_one_thai_word() {
        let th = crate::dict::thai();
        assert_eq!(
            last_word_to_delete("สวัสดีครับ", th),
            Some("ครับ".chars().count())
        );
        assert_eq!(
            last_word_to_delete("สวัสดีครับ  ", th),
            Some("ครับ".chars().count() + 2)
        );
        assert_eq!(last_word_to_delete("hello สวัสดีครับ", th), Some(4));
        // One word, or no Thai at the end: Windows does it already.
        assert_eq!(last_word_to_delete("สวัสดี", th), None);
        assert_eq!(last_word_to_delete("hello ครับ", th), None);
        assert_eq!(last_word_to_delete("สวัสดี hello", th), None);
        assert_eq!(last_word_to_delete("", th), None);
    }
}
