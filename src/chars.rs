//! Every character worth finding (2.4 B1–B3): Unicode's names, CLDR's
//! keywords in Thai and English, and the characters that look like a few
//! typed ASCII letters (`x` → ×, `-` → − –). Built by `tools/gen_chars.py`
//! from Unicode's own files (Unicode License V3, see THIRD_PARTY.md) and
//! decoded the first time a search needs them.
//!
//! No OS calls; nothing typed is kept.

use std::sync::OnceLock;

use crate::find::{Query, EXACT};

static NAMES: &[u8] = include_bytes!("../assets/chars/names.bin");
static CLDR: &str = include_str!("../assets/chars/cldr.txt");
static LOOK: &str = include_str!("../assets/chars/look.txt");
static SYMBOLS: &str = include_str!("../assets/chars/symbols.txt");

// Common names for symbols whose Unicode names are technical or unfamiliar.
const SYMBOL_ALIASES: &[(&str, &str, &str)] = &[
    (
        "□",
        "สี่เหลี่ยมโปร่ง|สี่เหลี่ยม|สี่เหลี่ยมจัตุรัส|กล่องสี่เหลี่ยม",
        "square|empty square|outline square|box",
    ),
    (
        "■",
        "สี่เหลี่ยมทึบ|สี่เหลี่ยม|สี่เหลี่ยมจัตุรัส",
        "square|filled square|solid square",
    ),
    (
        "▭",
        "สี่เหลี่ยมผืนผ้า|สี่เหลี่ยมผืนผ้าโปร่ง",
        "rectangle|empty rectangle",
    ),
    ("▮", "สี่เหลี่ยมผืนผ้าทึบ", "filled rectangle"),
    ("○", "วงกลม|วงกลมโปร่ง", "circle|empty circle"),
    ("●", "วงกลมทึบ", "filled circle"),
    ("△", "สามเหลี่ยม|สามเหลี่ยมโปร่ง", "triangle|outline triangle"),
    ("▲", "สามเหลี่ยมทึบ", "filled triangle"),
    ("◇", "ข้าวหลามตัด|ข้าวหลามตัดโปร่ง", "diamond|outline diamond"),
    ("◆", "ข้าวหลามตัดทึบ", "filled diamond"),
    (
        "☐",
        "ช่องติ๊ก|ช่องทำเครื่องหมาย|กล่องติ๊ก|เช็กบ็อกซ์|เช็คบ็อกซ์",
        "checkbox|empty checkbox|unchecked box|check box",
    ),
    (
        "☑",
        "ช่องติ๊กถูก|กล่องติ๊กถูก|ช่องที่เลือก",
        "checked checkbox|checkbox checked|checked box|check box",
    ),
    (
        "☒",
        "ช่องติ๊กกากบาท|กล่องกากบาท",
        "crossed checkbox|crossed box|check box",
    ),
    ("┌", "มุมกรอบซ้ายบน|เส้นกรอบ", "top left corner|box drawing"),
    ("┐", "มุมกรอบขวาบน|เส้นกรอบ", "top right corner|box drawing"),
    (
        "└",
        "มุมกรอบซ้ายล่าง|เส้นกรอบ",
        "bottom left corner|box drawing",
    ),
    (
        "┘",
        "มุมกรอบขวาล่าง|เส้นกรอบ",
        "bottom right corner|box drawing",
    ),
    ("─", "เส้นกรอบแนวนอน|เส้นกรอบ", "horizontal line|box drawing"),
    ("│", "เส้นกรอบแนวตั้ง|เส้นกรอบ", "vertical line|box drawing"),
    (
        "╔",
        "มุมกรอบเส้นคู่ซ้ายบน|กรอบเส้นคู่",
        "double line top left corner|box drawing",
    ),
    ("█", "บล็อกทึบ|แถบทึบ", "solid block|filled block"),
    ("♩", "โน้ตเพลง|ตัวดำ", "music note|quarter note"),
    ("♪", "โน้ตเพลง|เขบ็ตหนึ่งชั้น", "music note|eighth note"),
    ("♫", "โน้ตเพลง|โน้ตคู่", "music notes|beamed notes"),
    ("♯", "ชาร์ป|เครื่องหมายชาร์ป", "sharp sign"),
    ("♭", "แฟลต|เครื่องหมายแฟลต", "flat sign"),
    ("♔", "หมากรุก|คิงขาว", "chess|white king"),
    ("♠", "ไพ่|โพดำ", "cards|spades"),
    ("①", "เลขในวงกลม|หนึ่งในวงกลม", "circled number|circled one"),
    ("ⓐ", "อักษรในวงกลม|เอในวงกลม", "circled letter|circled a"),
    ("⚠", "คำเตือน|เครื่องหมายเตือน", "warning sign"),
    ("⏻", "ปุ่มเปิดปิด|เปิดปิดเครื่อง", "power button|power symbol"),
];

/// One character (or emoji sequence) and how to find it.
#[derive(Debug)]
pub struct Entry {
    /// What is typed when it is picked.
    pub text: Box<str>,
    /// Unicode's name, lower case (empty for a sequence Unicode does not
    /// name, such as a flag).
    pub name: Box<str>,
    /// CLDR keywords, `|`-separated, the first being its short name.
    pub th: &'static str,
    pub en: &'static str,
    aliases: Option<(&'static str, &'static str)>,
}

impl Entry {
    /// The Thai short name, else the English one, else Unicode's name.
    pub fn label(&self, thai: bool) -> &str {
        let first = |s: &'static str| s.split('|').next().filter(|f| !f.is_empty());
        let preferred = if thai { first(self.th) } else { first(self.en) };
        preferred
            .or_else(|| {
                self.aliases
                    .and_then(|(th, en)| first(if thai { th } else { en }))
            })
            .or_else(|| first(self.en))
            .unwrap_or(&self.name)
    }

    /// `U+2192`, or several for a sequence.
    pub fn code(&self) -> String {
        self.text
            .chars()
            .map(|c| format!("U+{:04X}", c as u32))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn decode_names() -> Vec<(char, String)> {
    let at = std::cell::Cell::new(0usize);
    let take = |n: usize| {
        let s = &NAMES[at.get()..at.get() + n];
        at.set(at.get() + n);
        s
    };
    let u16le = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]) as usize;
    let count = u16le(take(2));
    let mut words = Vec::with_capacity(count);
    for _ in 0..count {
        let len = take(1)[0] as usize;
        words.push(std::str::from_utf8(take(len)).unwrap_or(""));
    }
    let mut out = Vec::new();
    while at.get() < NAMES.len() {
        let b = take(3);
        let cp = u32::from_le_bytes([b[0], b[1], b[2], 0]);
        let n = take(1)[0] as usize;
        let name = (0..n)
            .map(|_| words.get(u16le(take(2))).copied().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(c) = char::from_u32(cp) {
            out.push((c, name));
        }
    }
    out
}

/// Unicode names, CLDR sequences, and legacy palette symbols (built once).
pub fn all() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut cldr: std::collections::HashMap<&'static str, (&'static str, &'static str)> = CLDR
            .lines()
            .filter_map(|l| {
                let mut p = l.split('\t');
                Some((p.next()?, (p.next().unwrap_or(""), p.next().unwrap_or(""))))
            })
            .collect();
        let mut all: Vec<Entry> = decode_names()
            .into_iter()
            .map(|(c, name)| {
                let mut buf = [0u8; 4];
                let key: &str = c.encode_utf8(&mut buf);
                let (th, en) = cldr.remove(key).unwrap_or(("", ""));
                Entry {
                    text: key.into(),
                    name: name.into_boxed_str(),
                    th,
                    en,
                    aliases: None,
                }
            })
            .collect();
        // Sequences (flags, families, skin tones) Unicode does not name.
        let mut rest: Vec<_> = cldr.into_iter().collect();
        rest.sort_unstable_by_key(|(k, _)| *k);
        all.extend(rest.into_iter().map(|(text, (th, en))| Entry {
            text: text.into(),
            name: "".into(),
            th,
            en,
            aliases: None,
        }));
        for &(text, th, en) in crate::thai_text::SYMBOLS.iter().chain(SYMBOL_ALIASES) {
            if let Some(entry) = all.iter_mut().find(|e| &*e.text == text) {
                entry.aliases = Some((th, en));
            } else {
                all.push(Entry {
                    text: text.into(),
                    name: "".into(),
                    th: "",
                    en: "",
                    aliases: Some((th, en)),
                });
            }
        }
        all
    })
}

/// Symbols are grouped by use, with common choices first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Favorites,
    Common,
    Math,
    Numbers,
    Arrows,
    Currency,
    Shapes,
    Boxes,
    Writing,
    Thai,
    Emoji,
    Enclosed,
    Music,
    Games,
    Technical,
    AllSymbols,
}

impl Category {
    pub const ALL: [Self; 16] = [
        Self::Favorites,
        Self::Common,
        Self::Math,
        Self::Numbers,
        Self::Arrows,
        Self::Currency,
        Self::Shapes,
        Self::Boxes,
        Self::Writing,
        Self::Thai,
        Self::Emoji,
        Self::Enclosed,
        Self::Music,
        Self::Games,
        Self::Technical,
        Self::AllSymbols,
    ];

    pub fn browse(self) -> (&'static str, &'static str, &'static [&'static str]) {
        match self {
            Self::Favorites => ("Recent and pinned", "ล่าสุดและที่ปักหมุด", &["★"]),
            Self::Common => (
                "Common symbols",
                "สัญลักษณ์ใช้บ่อย",
                &[
                    "✓", "✗", "☐", "☑", "□", "■", "→", "★", "•", "…", "—", "©", "®", "™", "°", "±",
                ],
            ),
            Self::Math => ("Math", "คณิตศาสตร์", &["×", "÷", "±", "≈", "≠", "≤", "≥"]),
            Self::Numbers => (
                "Powers and fractions",
                "ตัวยก ตัวห้อย และเศษส่วน",
                &["²", "³", "₁", "₂", "½", "¼", "¾"],
            ),
            Self::Arrows => ("Arrows", "ลูกศร", &["→", "←", "↑", "↓", "↔", "⇒", "↵"]),
            Self::Currency => ("Currency", "สกุลเงิน", &["฿", "$", "€", "£", "¥", "₩", "₹"]),
            Self::Shapes => ("Shapes", "รูปทรง", &["□", "■", "▭", "○", "●", "△", "◇"]),
            Self::Boxes => (
                "Checkboxes and borders",
                "ช่องติ๊กและเส้นกรอบ",
                &["☐", "☑", "☒", "┌", "─", "│", "█"],
            ),
            Self::Writing => (
                "Punctuation and marks",
                "เครื่องหมายและวรรคตอน",
                &["•", "…", "—", "“”", "‘’", "©", "✓"],
            ),
            Self::Thai => (
                "Thai marks",
                "เครื่องหมายภาษาไทย",
                &["ๆ", "ฯ", "ฯลฯ", "๏", "๚", "๚ะ", "๛"],
            ),
            Self::Emoji => ("Emoji", "อีโมจิ", &["😀", "👍", "❤", "🎉", "🙏", "😊", "✨"]),
            Self::Enclosed => (
                "Circled and boxed text",
                "ตัวเลขและอักษรในกรอบ",
                &["①", "②", "❶", "ⓐ", "Ⓐ", "🅰", "🅐"],
            ),
            Self::Music => ("Music", "ดนตรี", &["♪", "♫", "♩", "♬", "♯", "♭", "♮"]),
            Self::Games => (
                "Cards and games",
                "ไพ่และเกม",
                &["♠", "♥", "♦", "♣", "♔", "♟", "⚅"],
            ),
            Self::Technical => (
                "Technical and status",
                "สัญลักษณ์เทคนิคและสถานะ",
                &["⚠", "⏻", "⌘", "⌥", "⏎", "⏳", "ℹ"],
            ),
            Self::AllSymbols => (
                "All symbols and punctuation",
                "สัญลักษณ์และวรรคตอนทั้งหมด",
                &["※", "§", "✦", "☀", "⚙", "☯", "⚓"],
            ),
        }
    }

    pub fn contains(self, entry: &Entry) -> bool {
        let mut chars = entry.text.chars();
        let Some(c) = chars.next() else { return false };
        if self == Self::Emoji {
            return c >= '\u{1f000}' && !entry.en.is_empty();
        }
        if chars.next().is_some() {
            return false;
        }
        if self == Self::AllSymbols {
            let ranges = symbol_ranges();
            let cp = c as u32;
            let index = ranges.partition_point(|&(_, last)| last < cp);
            return ranges.get(index).is_some_and(|&(first, _)| first <= cp);
        }
        let ranges: &[(u32, u32)] = match self {
            Self::Math => &[
                (0x2200, 0x22ff),
                (0x27c0, 0x27ef),
                (0x2980, 0x2aff),
                (0x1d400, 0x1d7ff),
            ],
            Self::Numbers => &[(0x2070, 0x209f), (0x2150, 0x218f)],
            Self::Arrows => &[
                (0x2190, 0x21ff),
                (0x27f0, 0x27ff),
                (0x2900, 0x297f),
                (0x1f800, 0x1f8ff),
            ],
            Self::Currency => &[(0x20a0, 0x20cf)],
            Self::Shapes => &[(0x25a0, 0x25ff), (0x1f780, 0x1f7ff)],
            Self::Boxes => &[(0x2500, 0x259f), (0x1fb00, 0x1fbff)],
            Self::Writing => &[(0x2000, 0x206f), (0x2e00, 0x2e7f)],
            Self::Enclosed => &[
                (0x2460, 0x24ff),
                (0x2776, 0x2793),
                (0x3200, 0x32ff),
                (0x1f100, 0x1f2ff),
            ],
            Self::Music => &[(0x2669, 0x266f), (0x1d000, 0x1d24f)],
            Self::Games => &[
                (0x2654, 0x2667),
                (0x2680, 0x2685),
                (0x1f000, 0x1f0ff),
                (0x1fa00, 0x1fa6f),
            ],
            Self::Technical => &[
                (0x2300, 0x23ff),
                (0x2400, 0x245f),
                (0x2600, 0x26ff),
                (0x2700, 0x2775),
                (0x2b00, 0x2bff),
            ],
            Self::Favorites | Self::Common | Self::Thai | Self::Emoji | Self::AllSymbols => &[],
        };
        ranges
            .iter()
            .any(|&(first, last)| (first..=last).contains(&(c as u32)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Writing,
    Shapes,
    Math,
    EmojiAndMore,
}

impl Group {
    pub const ALL: [Self; 4] = [Self::Writing, Self::Shapes, Self::Math, Self::EmojiAndMore];

    pub fn browse(
        self,
    ) -> (
        &'static str,
        &'static str,
        &'static str,
        &'static [Category],
    ) {
        use Category::*;
        match self {
            Self::Writing => (
                "Writing & currency",
                "งานเขียนและสกุลเงิน",
                "• ฿",
                &[Writing, Thai, Currency],
            ),
            Self::Shapes => (
                "Shapes, boxes & arrows",
                "รูปทรง ช่องติ๊ก และลูกศร",
                "□ ☑ →",
                &[Shapes, Boxes, Arrows],
            ),
            Self::Math => (
                "Math & numbers",
                "คณิตศาสตร์และตัวเลข",
                "± ² ①",
                &[Math, Numbers, Enclosed],
            ),
            Self::EmojiAndMore => (
                "Emoji, music & more",
                "อีโมจิ ดนตรี และอื่น ๆ",
                "☺ ♪ ♠",
                &[Emoji, Music, Games, Technical],
            ),
        }
    }
}

fn symbol_ranges() -> &'static [(u32, u32)] {
    static RANGES: OnceLock<Vec<(u32, u32)>> = OnceLock::new();
    RANGES.get_or_init(|| {
        SYMBOLS
            .lines()
            .filter_map(|line| {
                let (first, last) = line.split_once('\t')?;
                Some((
                    u32::from_str_radix(first, 16).ok()?,
                    u32::from_str_radix(last, 16).ok()?,
                ))
            })
            .collect()
    })
}

/// Interpret the same U+ notation shown beside a result, including sequences.
fn code_text(typed: &str) -> Option<String> {
    let mut text = String::new();
    for token in typed.split_whitespace() {
        let hex = token
            .strip_prefix("U+")
            .or_else(|| token.strip_prefix("u+"))?;
        let cp = u32::from_str_radix(hex, 16).ok()?;
        text.push(char::from_u32(cp)?);
    }
    (!text.is_empty()).then_some(text)
}

/// The characters that look like `typed` (short ASCII: `x`, `-`, `<<`).
pub fn look_alikes(typed: &str) -> Vec<char> {
    LOOK.lines()
        .find_map(|l| {
            let (k, v) = l.split_once('\t')?;
            (k == typed).then(|| v.chars().collect())
        })
        .unwrap_or_default()
}

/// The best `limit` entries for `query`, with ties in catalog order.
pub fn search(query: &Query, typed: &str, limit: usize) -> Vec<(u32, &'static Entry)> {
    let mut hits = matches(query, typed, limit);
    hits.truncate(limit);
    hits
}

/// All ranked matches for the picker, allowing users to browse past page one.
pub fn matches(query: &Query, typed: &str, fuzzy_below: usize) -> Vec<(u32, &'static Entry)> {
    if query.is_empty() {
        return Vec::new();
    }
    let typed = typed.trim();
    let code = code_text(typed);
    let looks = look_alikes(typed);
    let score = |e: &'static Entry, typos: bool| -> Option<u32> {
        if &*e.text == typed || code.as_deref() == Some(&*e.text) {
            return Some(EXACT + 500);
        }
        let looks_like = (!looks.is_empty())
            .then(|| {
                let mut c = e.text.chars();
                let first = c.next()?;
                (c.next().is_none() && looks.contains(&first)).then_some(EXACT)
            })
            .flatten();
        let keywords = |s: &'static str| {
            s.split('|')
                .filter(|k| !k.is_empty())
                .filter_map(move |k| query.score_with(k, typos))
        };
        let mut best = query.score_with(&e.name, typos);
        if !e.th.is_empty() || !e.en.is_empty() {
            best = best.max(keywords(e.th).chain(keywords(e.en)).max());
        }
        if let Some((th, en)) = e.aliases {
            best = best.max(keywords(th).chain(keywords(en)).max());
        }
        best.max(looks_like)
    };
    let mut hits: Vec<(u32, &'static Entry)> = all()
        .iter()
        .filter_map(|e| Some((score(e, false)?, e)))
        .collect();
    // One letter off, only when the exact search found too little.
    if hits.len() < fuzzy_below {
        hits = all()
            .iter()
            .filter_map(|e| Some((score(e, true)?, e)))
            .collect();
    }
    hits.sort_by_key(|a| std::cmp::Reverse(a.0));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(typed: &str, n: usize) -> Vec<String> {
        search(&Query::new(typed), typed, n)
            .into_iter()
            .map(|(_, e)| e.text.to_string())
            .collect()
    }

    #[test]
    fn the_data_is_whole() {
        let all = all();
        assert!(all.len() > 28_000, "{}", all.len());
        let arrow = all.iter().find(|e| &*e.text == "→").expect("→");
        assert_eq!(&*arrow.name, "rightwards arrow");
        assert!(arrow.th.contains("ลูกศร"));
        assert_eq!(arrow.code(), "U+2192");
        assert_eq!(arrow.label(true), "ลูกศรชี้ขวา");
    }

    #[test]
    fn all_symbols_covers_every_punctuation_and_symbol_code_point() {
        let ranges = symbol_ranges();
        assert!(ranges.windows(2).all(|pair| pair[0].1 < pair[1].0));
        let expected: u32 = ranges.iter().map(|&(first, last)| last - first + 1).sum();
        assert_eq!(expected, 9369);
        let actual = all()
            .iter()
            .filter(|entry| Category::AllSymbols.contains(entry))
            .count();
        assert_eq!(actual, expected as usize);
    }

    #[test]
    fn finds_by_english_name_thai_keyword_and_look() {
        assert!(top("rightwards arrow", 3).contains(&"→".to_string()));
        assert!(top("ยูโร", 5).contains(&"€".to_string()));
        assert!(top("ลูกศร", 40).contains(&"→".to_string()));
        assert!(top("x", 10).contains(&"×".to_string()));
        assert!(top("degree", 5).contains(&"°".to_string()));
        // ลูกศร typed with the English keyboard on (Kedmanee keys).
        let keys = crate::layout::convert(
            "ลูกศร",
            crate::layout::thai_table(crate::layout::ThaiVariant::Kedmanee),
            crate::layout::us_table(),
        );
        assert!(top(&keys, 40).contains(&"→".to_string()), "{keys}");
    }

    #[test]
    fn a_search_is_quick() {
        all();
        let t = std::time::Instant::now();
        let q = Query::new("arrow");
        let _ = search(&q, "arrow", 8);
        // Generous for a debug build on a slow machine; the release target
        // (5 ms) is checked by examples/startup_cost.
        assert!(t.elapsed().as_millis() < 500, "{:?}", t.elapsed());
    }

    #[test]
    fn finds_glyphs_codes_and_legacy_names() {
        for (query, expected) in [
            ("→", "→"),
            ("u+2192", "→"),
            ("U+201C U+201D", "“”"),
            ("ไปยาลใหญ่", "ฯลฯ"),
            ("ยกกำลังสอง", "²"),
            ("°C", "°C"),
        ] {
            assert_eq!(top(query, 1), [expected], "{query}");
        }
    }
}
