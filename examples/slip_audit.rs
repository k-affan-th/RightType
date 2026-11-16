//! Slip audit: replays a corpus of text typed on the wrong layout through the
//! OS-free simulator and reports a pass rate per category. A slip is anything
//! RightType leaves uncorrected, or corrects wrongly.
//!
//! `cargo run --release --example slip_audit`                  summary and failures
//! `cargo run --release --example slip_audit -- --tsv`         category/id/PASS|FAIL/got lines, for diffing
//! `cargo run --release --example slip_audit -- --write-baseline`  write examples/data/slip_baseline.tsv
//! `cargo run --release --example slip_audit -- --check`       exit 1 on a regression against the baseline
//!
//! Cases live in `examples/data/slip_cases.tsv` (columns explained there).
//!
//! A `needs-offer` case is ambiguous by key: no rule may change the text. It
//! passes when the text is left exactly as with offers switched off, an offer
//! is held, and taking the held offers (newest first, as the Accept key does)
//! makes the screen equal `expected`.
use righttype::dict;
use righttype::policy::InputLayout;
use righttype::sim::{key_for, Engine};

/// Categories whose text must come out exactly as written: any failure is a
/// regression whatever the baseline says.
const MUST_BE_PERFECT: &[&str] = &[
    "english-guard",
    "english-then-thai",
    "abbrev-then-thai",
    "after-number",
    "names-anywhere",
    "names-guard",
    "needs-offer",
];

const BASELINE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/data/slip_baseline.tsv");

struct Outcome {
    category: String,
    id: String,
    pass: bool,
    got: String,
    want: String,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let outcomes = replay(include_str!("data/slip_cases.tsv"));

    // Per category tally, in order of first appearance.
    let mut tally: Vec<(String, u32, u32)> = Vec::new();
    for o in &outcomes {
        if !tally.iter().any(|t| t.0 == o.category) {
            tally.push((o.category.clone(), 0, 0));
        }
        let t = tally.iter_mut().find(|t| t.0 == o.category).unwrap();
        t.1 += u32::from(o.pass);
        t.2 += 1;
    }

    if flag("--tsv") {
        for o in &outcomes {
            let verdict = if o.pass { "PASS" } else { "FAIL" };
            println!("{}\t{}\t{verdict}\t{}", o.category, o.id, o.got);
        }
        return;
    }
    if flag("--write-baseline") {
        let mut text = String::new();
        for (category, passed, total) in &tally {
            text.push_str(&format!("{category}\t{passed}\t{total}\n"));
        }
        std::fs::write(BASELINE, text).expect("write baseline");
        println!("wrote {BASELINE}");
        return;
    }
    if flag("--check") {
        check(&tally);
        return;
    }

    for (category, passed, total) in &tally {
        println!("{category}: {passed}/{total}");
    }
    let passed: u32 = tally.iter().map(|t| t.1).sum();
    let total: u32 = tally.iter().map(|t| t.2).sum();
    println!("total: {passed}/{total}");
    for o in outcomes.iter().filter(|o| !o.pass) {
        println!("FAIL {} {}: got {} want {}", o.category, o.id, o.got, o.want);
    }
}

fn replay(corpus: &str) -> Vec<Outcome> {
    let mut seen = std::collections::HashSet::new();
    let mut outcomes = Vec::new();
    for line in corpus.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.splitn(5, '\t');
        let category = fields.next().unwrap();
        let id = fields.next().expect("case id");
        let start = match fields.next() {
            Some("en") => InputLayout::UsQwerty,
            Some("th") => InputLayout::ThaiKedmanee,
            _ => panic!("unknown start layout in {id}"),
        };
        let typed = fields.next().unwrap_or_else(|| panic!("no typed text in {id}"));
        let expected = fields.next().filter(|s| !s.is_empty()).unwrap_or(typed);
        assert!(seen.insert(id.to_owned()), "duplicate case id {id}");

        let mut engine = Engine::new(dict::english(), dict::thai(), start);
        type_into(&mut engine, typed, id);
        let want = format!("{expected} ");
        if category == "needs-offer" {
            // The same keys with offers switched off: the text must not differ.
            let mut plain = Engine::new(dict::english(), dict::thai(), start);
            plain.holds_offers = false;
            type_into(&mut plain, typed, id);
            let left_as_typed = engine.screen == plain.screen && engine.screen != want;
            let held = engine.offer().is_some();
            let mut taken = 0;
            while engine.offer().is_some() && taken < 8 {
                engine.accept_offer();
                taken += 1;
            }
            outcomes.push(Outcome {
                category: category.to_owned(),
                id: id.to_owned(),
                pass: left_as_typed && held && engine.screen == want,
                got: format!(
                    "{} (as typed {}, offers held {})",
                    engine.screen,
                    plain.screen,
                    u8::from(held)
                ),
                want,
            });
            continue;
        }
        outcomes.push(Outcome {
            category: category.to_owned(),
            id: id.to_owned(),
            pass: engine.screen == want,
            got: engine.screen,
            want,
        });
    }
    outcomes
}

/// Type `typed` and a closing Space, each character on its own physical key.
fn type_into(engine: &mut Engine, typed: &str, id: &str) {
    for c in typed.chars().chain([' ']) {
        if c == ' ' {
            engine.boundary(c);
        } else {
            let (key, _) = key_for(c).unwrap_or_else(|| panic!("case {id}: {c:?} has no physical key"));
            engine.key(key);
        }
    }
}

fn check(tally: &[(String, u32, u32)]) {
    let baseline = std::fs::read_to_string(BASELINE)
        .unwrap_or_else(|e| panic!("read {BASELINE}: {e} (run --write-baseline first)"));
    let mut ok = true;
    for line in baseline.lines().filter(|l| !l.trim().is_empty()) {
        let mut f = line.split('\t');
        let category = f.next().unwrap();
        let before: u32 = f.next().and_then(|s| s.parse().ok()).expect("baseline passed");
        match tally.iter().find(|t| t.0 == category) {
            Some((_, now, total)) if *now < before => {
                eprintln!("REGRESSION {category}: {now}/{total}, baseline {before}");
                ok = false;
            }
            Some(_) => {}
            None => {
                eprintln!("REGRESSION {category}: category missing from corpus");
                ok = false;
            }
        }
    }
    for (category, passed, total) in tally {
        if MUST_BE_PERFECT.contains(&category.as_str()) && passed != total {
            eprintln!("REGRESSION {category}: {passed}/{total}, must be 100%");
            ok = false;
        }
    }
    if !ok {
        std::process::exit(1);
    }
    println!("slip check ok");
}
