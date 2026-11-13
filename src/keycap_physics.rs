//! Single-slip spelling candidates in ANSI physical-key space.

use crate::dict::Dictionary;
use crate::layout::Layout;
use zeroize::Zeroizing;

// ANSI alpha block, using a 19.05 mm key unit and the stagger of each row.
// Shift selects a glyph on the same key. Healing never changes that state.
const PITCH_MM: f64 = 19.05;
const ROWS: [(&str, i32); 4] = [
    ("`1234567890-=", 0),
    ("qwertyuiop[]\\", 2),
    ("asdfghjkl;'", 3),
    ("zxcvbnm,./", 5),
];
const SHIFTED: &str = "~!@#$%^&*()_+{}|:\"<>?";
const UNSHIFTED: &str = "`1234567890-=[]\\;',./";

fn physical_key(key: char) -> (char, bool) {
    if let Some(index) = SHIFTED.find(key) {
        return (UNSHIFTED.as_bytes()[index] as char, true);
    }
    (key.to_ascii_lowercase(), key.is_ascii_uppercase())
}

fn with_shift(key: char, shift: bool) -> char {
    if !shift {
        return key;
    }
    UNSHIFTED.find(key).map_or_else(
        || key.to_ascii_uppercase(),
        |index| SHIFTED.as_bytes()[index] as char,
    )
}

fn position(key: char) -> Option<(i32, usize)> {
    let (key, _) = physical_key(key);
    ROWS.iter().enumerate().find_map(|(row, (keys, offset))| {
        let column = keys.find(key)?;
        Some((column as i32 * 4 + offset, row))
    })
}

/// Center-to-center distance of two canonical physical keys in the ANSI block.
pub fn key_distance_mm(from: char, to: char) -> Option<f64> {
    let ((x, y), (other_x, other_y)) = (position(from)?, position(to)?);
    Some(f64::from(x - other_x).hypot((y as f64 - other_y as f64) * 4.0) * PITCH_MM / 4.0)
}

fn spelling_char(ch: char, thai: bool) -> bool {
    if thai {
        matches!(ch, '\u{0e01}'..='\u{0e3a}' | '\u{0e40}'..='\u{0e45}' | '\u{0e47}'..='\u{0e4e}')
    } else {
        ch.is_ascii_lowercase()
    }
}

/// Heal one adjacent-key substitution if the active dictionary supports a
/// unique reading. A no-edit weight is retained when scoring the Gaussian
/// likelihood. A separate boundary policy checks competing layout readings.
pub fn heal(token: &str, layout: &dyn Layout, dictionary: &Dictionary) -> Option<String> {
    let thai = layout.id().is_thai();
    if !(4..=16).contains(&token.chars().count())
        || !token.chars().all(|ch| spelling_char(ch, thai))
        || crate::secret::is_secret_token(token)
        || crate::safety::is_high_entropy_secret(token)
        || dictionary.contains_normalized(token)
    {
        return None;
    }

    let mut winner = None;
    let mut candidate = Zeroizing::new(String::with_capacity(token.len()));
    for (start, ch) in token.char_indices() {
        let pressed = layout.key_of(ch)?;
        let (base, shift) = physical_key(pressed);
        let (x, y) = position(base)?;
        let first_row = y.saturating_sub(1);
        let last_row = (y + 1).min(ROWS.len() - 1);
        for (row, &(keys, offset)) in ROWS.iter().enumerate().take(last_row + 1).skip(first_row) {
            let center = (x - offset).div_euclid(4);
            for column in center - 1..=center + 1 {
                let Some(&key) = keys.as_bytes().get(column as usize) else {
                    continue;
                };
                let key = key as char;
                let dx = x - (column * 4 + offset);
                let dy = (y as i32 - row as i32) * 4;
                let distance_squared = dx * dx + dy * dy;
                if key == base || distance_squared > 25 {
                    continue;
                }
                let Some(replacement) = layout.char_of(with_shift(key, shift)) else {
                    continue;
                };
                if replacement == ch || !spelling_char(replacement, thai) {
                    continue;
                }
                candidate.clear();
                candidate.push_str(&token[..start]);
                candidate.push(replacement);
                candidate.push_str(&token[start + ch.len_utf8()..]);
                if !dictionary.contains_normalized(&candidate) {
                    continue;
                }
                if winner.is_some() {
                    return None;
                }
                winner = Some((Zeroizing::new(candidate.to_string()), distance_squared));
            }
        }
    }
    let (mut word, distance_squared) = winner?;
    // Both Gaussian scales are one key pitch. The no-edit hypothesis has
    // fixed weight 0.05. This is a model score, not a measured error rate.
    let slip_weight = (-f64::from(distance_squared) / 32.0).exp();
    (slip_weight / (slip_weight + 0.05) > 0.92).then(|| std::mem::take(&mut *word))
}
