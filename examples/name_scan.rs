//! Scan behind the constants of `policy::name_reading` (30% Thai-word cap,
//! 30,000 frequent words, top-1,000 for two letters, 5-letter long words).
//!
//! Every Thai dictionary word of 2 to 12 characters is mutated by one key:
//! one of 48 Thai letters and marks is inserted at each position, or put in
//! place of the character there (alternating by the word's index and the
//! position, one letter in three of the list). A mutated word is a Thai typo,
//! the input most likely to be read as a name by chance. Each is run through
//! `name_reading`; the counts and the first 20 Fixes are printed.
//!
//! `cargo run --release --example name_scan`            the whole scan
//! `cargo run --release --example name_scan -- --quick` every 20th word
//!
//! Numbers of the round that set the constants (Fixes are typos that read as
//! two common English words, such as `ditCud`):
//!   whole scan: 5,877,998 mutations -> 21 Fix, 2,344 Offer, rest No
//!   (before the guards, with `english::is_word` parts and no Thai-word cap:
//!   4,000+ Fix). Time: about 20 s in release.
//!   --quick: 295,092 mutations -> 2 Fix, 99 Offer, under 1 s.
use righttype::{
    dict,
    policy::{name_reading, NameVerdict},
};

fn main() {
    let quick = std::env::args().any(|a| a == "--quick");
    let (en, th) = (dict::english(), dict::thai());
    let step = if quick { 20 } else { 1 };
    let letters: Vec<char> = "กขคงจชซดตทนบปพฟมยรลวสหอะาิีึืุูเแโใไำ่้ั็์".chars().collect();
    let (mut tested, mut fixes, mut offers) = (0u64, 0u64, 0u64);
    let mut first = Vec::new();
    for (i, w) in dict::thai_words().enumerate().step_by(step) {
        let cs: Vec<char> = w.chars().collect();
        if !(2..=12).contains(&cs.len()) {
            continue;
        }
        for pos in 0..=cs.len() {
            for &l in letters.iter().step_by(3) {
                let mut v = cs.clone();
                if (i + pos) % 2 == 0 {
                    v.insert(pos, l);
                } else if pos < v.len() {
                    v[pos] = l;
                } else {
                    continue;
                }
                let t: String = v.into_iter().collect();
                tested += 1;
                match name_reading(&t, en, th) {
                    NameVerdict::Fix(e) => {
                        fixes += 1;
                        if first.len() < 20 {
                            first.push((t, e));
                        }
                    }
                    NameVerdict::Offer(_) => offers += 1,
                    NameVerdict::No => {}
                }
            }
        }
    }
    println!(
        "tested {tested}: Fix {fixes}, Offer {offers}, No {}",
        tested - fixes - offers
    );
    for (t, e) in first {
        println!("FIX {t} {e}");
    }
}
