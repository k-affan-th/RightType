use righttype::dict::{self, Dictionary};
use righttype::keycap_physics::{heal, key_distance_mm};
use righttype::layout::{en_to_th, Kedmanee, Layout, QwertyEn};
use righttype::policy::adjacent_key_spelling;
use righttype::policy::InputLayout::UsQwerty;
use righttype::sim::Engine;

#[test]
fn geometry_tracks_physical_rows_and_shift() {
    let horizontal = key_distance_mm('f', 'd').unwrap();
    assert!((horizontal - 19.05).abs() < 0.01);
    assert_eq!(key_distance_mm('f', 'g'), Some(horizontal));
    assert_eq!(key_distance_mm('F', 'D'), Some(horizontal));
    assert!(key_distance_mm('f', 't').unwrap() > horizontal);
    assert!(key_distance_mm('f', 'p').unwrap() > 2.0 * horizontal);
    assert_eq!(key_distance_mm('f', ' '), None);
}

#[test]
fn heals_only_a_unique_single_slip_in_the_active_layout() {
    let english = Dictionary::from_static(["hello", "world"]);
    let thai = Dictionary::from_static(["กางเกง"]);
    assert_eq!(heal("hrllo", &QwertyEn, &english).as_deref(), Some("hello"));
    assert_eq!(heal("กางเดง", &Kedmanee, &thai).as_deref(), Some("กางเกง"));
    assert_eq!(heal("hello", &QwertyEn, &english), None);
    assert_eq!(heal("hzllo", &QwertyEn, &english), None);
    assert_eq!(heal("hrllp", &QwertyEn, &english), None);
    assert_eq!(heal("hrllo17", &QwertyEn, &english), None);
    assert_eq!(heal("sk-hrllo", &QwertyEn, &english), None);
}

#[test]
fn preserves_ambiguous_candidates_and_capitalized_tokens() {
    let english = Dictionary::from_static(["dall", "gall"]);
    assert_eq!(heal("fall", &QwertyEn, &english), None);
    assert_eq!(heal("Fall", &QwertyEn, &english), None);
}

#[test]
fn opt_in_boundary_healing_preserves_the_active_layout_and_delimiter() {
    let english = Dictionary::from_static(["hello"]);
    let thai = Dictionary::from_static([]);
    for enabled in [false, true] {
        let mut engine = Engine::new(&english, &thai, UsQwerty);
        engine.spelling_healing = enabled;
        for key in "hrllo".chars() {
            engine.key(key);
        }
        assert_eq!(engine.screen, "hrllo");
        engine.boundary(' ');
        assert_eq!(engine.screen, if enabled { "hello " } else { "hrllo " });
        assert_eq!(engine.layout(), UsQwerty);
        assert_eq!(engine.counters.layout_switches, 0);
    }
}

#[test]
fn a_plausible_wrong_layout_reading_vetoes_healing() {
    let english = Dictionary::from_static(["hello"]);
    let thai = Dictionary::from_words([en_to_th("hrllo")]);
    assert_eq!(
        adjacent_key_spelling("hrllo", UsQwerty, &english, &thai),
        None
    );
}

#[test]
fn production_dictionary_holdout() {
    use righttype::policy::InputLayout::ThaiKedmanee;

    let mut accepted = 0;
    let mut missed = 0;
    for (typed, layout, expected) in [
        ("worls", UsQwerty, Some("world")),
        ("thabk", UsQwerty, Some("thank")),
        ("hrllo", UsQwerty, Some("hello")),
        ("yoday", UsQwerty, Some("today")),
        ("becaude", UsQwerty, Some("because")),
        ("morming", UsQwerty, Some("morning")),
        ("กางเดง", ThaiKedmanee, Some("กางเกง")),
        ("world", UsQwerty, None),
        ("GitHub", UsQwerty, None),
        ("55555", UsQwerty, None),
        ("--version", UsQwerty, None),
        ("www.example.com", UsQwerty, None),
        ("xyzxyz", UsQwerty, None),
        ("มากกกก", ThaiKedmanee, None),
        ("น้ำ", ThaiKedmanee, None),
        ("แก้bug", ThaiKedmanee, None),
    ] {
        let actual = adjacent_key_spelling(typed, layout, dict::english(), dict::thai());
        eprintln!("{layout:?}: {typed} -> {actual:?}");
        match (expected, actual.as_deref()) {
            (Some(want), Some(got)) => {
                assert_eq!(got, want, "{layout:?}: {typed}");
                accepted += 1;
            }
            (Some(_), None) => missed += 1,
            (None, result) => assert_eq!(result, None, "{layout:?}: {typed}"),
        }
    }
    eprintln!("holdout: {accepted} accepted, {missed} missed, 0 false positives");
    assert!(accepted > 0);
}

#[test]
fn synthetic_single_slip_holdout_never_substitutes_a_different_word() {
    use righttype::policy::InputLayout::ThaiKedmanee;

    let words = [
        (
            UsQwerty,
            &QwertyEn as &dyn Layout,
            dict::english_words()
                .filter(|word| {
                    (5..=10).contains(&word.len()) && righttype::english::is_common(word)
                })
                .step_by(17)
                .take(120)
                .collect::<Vec<_>>(),
        ),
        (
            ThaiKedmanee,
            &Kedmanee as &dyn Layout,
            dict::thai_words()
                .filter(|word| (5..=10).contains(&word.chars().count()))
                .step_by(137)
                .take(120)
                .collect::<Vec<_>>(),
        ),
    ];
    let rows = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
    for (input, layout, words) in words {
        let dictionary = if layout.id().is_thai() {
            dict::thai()
        } else {
            dict::english()
        };
        let mut accepted = 0;
        let mut missed = 0;
        for word in words {
            for (start, ch) in word.char_indices() {
                let Some(key) = layout.key_of(ch) else {
                    continue;
                };
                let Some(next) = rows
                    .iter()
                    .find_map(|row| row.split_once(key)?.1.chars().next())
                    .and_then(|key| layout.char_of(key))
                else {
                    continue;
                };
                let typed = format!("{}{next}{}", &word[..start], &word[start + ch.len_utf8()..]);
                if dictionary.contains(&typed) {
                    assert_eq!(
                        adjacent_key_spelling(&typed, input, dict::english(), dict::thai()),
                        None
                    );
                    continue;
                }
                match adjacent_key_spelling(&typed, input, dict::english(), dict::thai()) {
                    Some(actual) => {
                        assert_eq!(actual, word, "{input:?}: {typed}");
                        accepted += 1;
                    }
                    None => missed += 1,
                }
            }
        }
        eprintln!("{input:?} synthetic holdout: {accepted} accepted, {missed} missed");
        assert!(accepted > 0);
    }
}
