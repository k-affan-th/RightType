//! Adversarial Thai/English code-switching audit. A nonzero exit means at
//! least one sentence differed after the final Space.
use righttype::dict;
use righttype::policy::InputLayout;
use righttype::sim::{key_for, Engine};

fn main() {
    if let Some(path) = std::env::args()
        .skip_while(|arg| arg != "--cross-corpus")
        .nth(1)
    {
        let corpus = std::fs::read_to_string(path).expect("read cross-discipline corpus");
        audit_cross_discipline(&corpus);
        return;
    }
    if std::env::args().any(|arg| arg == "--cross-discipline") {
        audit_cross_discipline(include_str!("data/academic_cross_discipline.tsv"));
        return;
    }
    if std::env::args().any(|arg| arg == "--terms") {
        audit_terms();
        return;
    }
    let mut passed = 0;
    let mut total = 0;
    for line in include_str!("data/mixed_typing_cases.tsv").lines() {
        let mut fields = line.splitn(3, '\t');
        let label = fields.next().unwrap();
        let start = match fields.next().unwrap() {
            "en" => InputLayout::UsQwerty,
            "th" => InputLayout::ThaiKedmanee,
            _ => panic!("unknown start layout in {label}"),
        };
        let expected = format!("{} ", fields.next().unwrap());
        let mut engine = Engine::new(dict::english(), dict::thai(), start);
        for c in expected.chars() {
            if c == ' ' {
                engine.boundary(c);
            } else {
                engine.key(key_for(c).expect("fixture has a physical key").0);
            }
        }
        total += 1;
        if engine.screen == expected {
            passed += 1;
            println!("PASS {label} ({:?})", engine.counters);
        } else {
            println!(
                "FAIL {label}\n  expected: {expected}\n  actual:   {}",
                engine.screen
            );
        }
    }
    println!("MIXED SIMULATION {passed}/{total} passed");
    if passed != total {
        std::process::exit(1);
    }
}

fn audit_cross_discipline(corpus: &str) {
    use InputLayout::{ThaiKedmanee, UsQwerty};
    let mut scores = [(0_u32, 0_u32); 4];
    println!("id\tdiscipline\tsplit\tkind\tarm\tresult\tbefore_space\tactual\texpected");
    for line in corpus.lines() {
        let [id, discipline, split, kind, text] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("five fixture columns");
        for (index, (arm, start, manual, enabled)) in [
            ("auto-th", ThaiKedmanee, false, true),
            ("auto-en", UsQwerty, false, true),
            ("manual-auto", ThaiKedmanee, true, true),
            ("manual-off", ThaiKedmanee, true, false),
        ]
        .into_iter()
        .enumerate()
        {
            let mut engine = Engine::new(dict::english(), dict::thai(), start);
            engine.enabled = enabled;
            for c in text.chars() {
                if c == ' ' {
                    engine.boundary(c);
                } else {
                    let (key, layout) = key_for(c).expect("fixture has a physical key");
                    if manual && engine.layout() != layout {
                        engine.switch_layout(layout);
                    }
                    engine.key(key);
                }
            }
            let before = engine.screen.clone();
            engine.boundary(' ');
            let expected = format!("{text} ");
            let actual = engine.screen;
            let result = if actual == expected { "PASS" } else { "DIFF" };
            scores[index].0 += u32::from(result == "PASS");
            scores[index].1 += 1;
            println!("{id}\t{discipline}\t{split}\t{kind}\t{arm}\t{result}\t{before}\t{actual}\t{expected}");
        }
    }
    if std::env::args().any(|arg| arg == "--check") {
        check_cross_quality(scores);
    }
}

fn check_cross_quality(scores: [(u32, u32); 4]) {
    let mut pass = true;
    for (arm, (passed, total)) in ["auto-th", "auto-en"].into_iter().zip(scores) {
        let n = f64::from(total);
        let p = f64::from(passed) / n;
        let z = 1.959_963_984_54_f64;
        let lower = (p + z * z / (2.0 * n)
            - z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt())
            / (1.0 + z * z / n);
        eprintln!(
            "{arm}: {passed}/{total}, Wilson 95% lower {:.2}%",
            lower * 100.0
        );
        pass &= lower >= 0.80;
    }
    let (preserved, correct_inputs) = scores[2];
    // This gate requires zero observed errors. The exact one-sided upper
    // bound with zero errors still has to be at or below 5%.
    let upper = 1.0 - 0.05_f64.powf(1.0 / f64::from(correct_inputs));
    eprintln!(
        "manual-auto: {preserved}/{correct_inputs} preserved, zero-error upper {:.2}%",
        upper * 100.0
    );
    pass &= preserved == correct_inputs && upper <= 0.05;
    pass &= scores[3].0 == scores[3].1;
    if !pass {
        std::process::exit(1);
    }
}

fn audit_terms() {
    use righttype::{english, layout, segment};
    let en = dict::english();
    let th = dict::thai();
    for intended in [
        "LLM",
        "sd",
        "PyThaiNLP",
        "LoRA",
        "BioBERT",
        "(Vaswani",
        "ใช้LoRA",
        "(p-value)",
    ] {
        let mut engine = Engine::new(en, th, InputLayout::ThaiKedmanee);
        for c in intended.chars() {
            engine.key(key_for(c).expect("fixture has a physical key").0);
        }
        let before = engine.screen.clone();
        let thai_core = before.trim_matches(|c: char| c.is_ascii_punctuation());
        let keys = layout::th_to_en(&before);
        let known_thai = th.contains(thai_core) || segment::is_fully_known(thai_core, th);
        let known_english = en.contains(intended);
        let technical = english::is_tech_term(intended);
        engine.boundary(' ');
        println!(
            "{intended}: before={before:?} after={:?}; reading={keys:?} known_thai={known_thai} known_en={known_english} exact_tech={technical}",
            engine.screen
        );
    }
}
