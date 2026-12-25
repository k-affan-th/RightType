//! Integration tests for remembered lines (`righttype::phrases`, Task 7).

use righttype::phrases::{
    is_guarded_app, FieldGuard, LineTracker, Phrases, MAX_LINE_CHARS, MAX_REMEMBERED,
    MIN_LINE_CHARS,
};

fn type_line(tracker: &mut LineTracker, line: &str) -> Option<String> {
    for c in line.chars() {
        tracker.typed(c);
    }
    tracker.finish()
}

#[test]
fn a_line_is_remembered_after_three_sightings() {
    let mut tracker = LineTracker::new();
    let mut phrases = Phrases::new();
    let line = "Thank you very much for your note";

    // Lines shorter than 10 characters or longer than 120 are never emitted.
    assert_eq!(type_line(&mut tracker, &"a".repeat(MIN_LINE_CHARS - 1)), None);
    assert_eq!(type_line(&mut tracker, &"a".repeat(MAX_LINE_CHARS + 1)), None);

    // Backspace edits the line in place.
    for c in "Thank you very much for your notx".chars() {
        tracker.typed(c);
    }
    tracker.backspace();
    tracker.typed('e');
    let finished = tracker.finish().expect("10..=120 char line finishes");
    assert_eq!(finished, line);

    // Sighting 1 and 2 stay in memory as candidates only; sighting 3 promotes.
    assert!(!phrases.observe(&finished));
    assert!(phrases.list().is_empty());

    let second = type_line(&mut tracker, line).unwrap();
    assert!(!phrases.observe(&second));
    assert!(phrases.list().is_empty());

    let third = type_line(&mut tracker, line).unwrap();
    assert!(phrases.observe(&third));
    assert_eq!(phrases.list(), vec![line.to_string()]);

    // Fourth sighting is idempotent and does not duplicate the entry.
    assert!(!phrases.observe(line));
    assert_eq!(phrases.list(), vec![line.to_string()]);

    // Thai lines work the same way.
    let thai = "สวัสดีครับ ยินดีที่ได้รู้จักครับ";
    assert!(!phrases.observe(thai));
    assert!(!phrases.observe(thai));
    assert!(phrases.observe(thai));
    assert_eq!(phrases.list(), vec![line.to_string(), thai.to_string()]);
}

#[test]
fn a_line_with_a_secret_token_is_never_kept() {
    let mut phrases = Phrases::new();
    let secret_lines = [
        "send funds to bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
        "key e9873d79c6d87dc0fb6a5778633389f4453213303da61f20bd67fc233aa33262",
        "my password is Xq9$mZ2! today",
        "wif 5HueCGU8rMjxEXxiPuD5BDku4MkFqeZyd4dZ1jvhTVqvbTLvyTJ",
        "api token sk-proj-abc123XYZ4567890",
        "token=Xq9$mZ2! for staging",
        "รหัส:Xq9$mZ2! เก็บไว้ด้วย",
    ];
    for (idx, line) in secret_lines.iter().enumerate() {
        for _ in 0..5 {
            assert!(
                !phrases.observe(line),
                "secret line at index {idx} must never be remembered"
            );
        }
    }
    assert!(phrases.list().is_empty());
}

#[test]
fn a_line_with_four_digits_in_a_row_is_never_kept() {
    let mut phrases = Phrases::new();
    let denied = [
        "my pin code is 1234 today",
        "call me at 0812-345 soon",
        "order number 987654 ready",
        "รหัสผ่านคือ ๑๒๓๔ นะครับ",
    ];
    for line in denied {
        for _ in 0..5 {
            assert!(
                !phrases.observe(line),
                "line with 4+ consecutive digits must never be kept: {line}"
            );
        }
    }
    assert!(phrases.list().is_empty());

    // Runs of at most 3 digits are still allowed.
    let ok = "room 101 floor 205 building ok";
    assert!(!phrases.observe(ok));
    assert!(!phrases.observe(ok));
    assert!(phrases.observe(ok));
    assert_eq!(phrases.list(), vec![ok.to_string()]);
}

#[test]
fn a_guarded_field_never_feeds_the_tracker() {
    let guarded_cases = [
        FieldGuard {
            password_field: true,
            ..FieldGuard::default()
        },
        FieldGuard {
            sensitive_app: true,
            ..FieldGuard::default()
        },
        FieldGuard {
            terminal_or_code: true,
            ..FieldGuard::default()
        },
        FieldGuard {
            code_editor: true,
            ..FieldGuard::default()
        },
        FieldGuard {
            completes_inline: true,
            ..FieldGuard::default()
        },
        FieldGuard {
            seed_guarding: true,
            ..FieldGuard::default()
        },
        FieldGuard {
            full_screen: true,
            ..FieldGuard::default()
        },
    ];

    for guard in guarded_cases {
        assert!(guard.is_blocked());
        let mut tracker = LineTracker::new();
        for c in "Thank you very much for your help".chars() {
            tracker.typed_guarded(c, guard);
        }
        assert_eq!(tracker.current(), "");
        assert_eq!(tracker.finish(), None);
    }

    // Moving into a guarded field wipes any partial line already typed.
    let mut tracker = LineTracker::new();
    let safe = FieldGuard::default();
    assert!(!safe.is_blocked());
    for c in "Thank you ".chars() {
        tracker.typed_guarded(c, safe);
    }
    assert_eq!(tracker.current(), "Thank you ");
    tracker.typed_guarded(
        'x',
        FieldGuard {
            password_field: true,
            ..FieldGuard::default()
        },
    );
    assert_eq!(tracker.current(), "");
    assert_eq!(tracker.finish(), None);

    // Built-in terminals, wallets, password managers, and code editors are guarded.
    for exe in [
        "cmd.exe",
        "powershell.exe",
        "wt.exe",
        "keepassxc.exe",
        "electrum.exe",
        "code.exe",
    ] {
        assert!(is_guarded_app(exe), "{exe} must be guarded");
    }
    assert!(!is_guarded_app("notepad.exe"));
}

#[test]
fn offer_needs_six_characters_and_one_match() {
    let mut phrases = Phrases::new();
    let line_a = "Best regards from the team";
    let line_b = "Best regards to everyone here";
    let line_c = "See you tomorrow morning";

    for line in [line_a, line_b, line_c] {
        for _ in 0..3 {
            phrases.observe(line);
        }
    }

    // Fewer than 6 characters never offers even when unique.
    assert_eq!(phrases.complete("See y"), None);

    // At 6 characters with a single match, offers the remaining suffix.
    assert_eq!(
        phrases.complete("See yo").as_deref(),
        Some("u tomorrow morning")
    );
    assert_eq!(
        phrases.complete("See you ").as_deref(),
        Some("tomorrow morning")
    );

    // Exact full match (nothing left) does not offer.
    assert_eq!(phrases.complete(line_c), None);

    // Two remembered lines sharing a long prefix offer nothing until disambiguated.
    assert_eq!(phrases.complete("Best regards "), None);
    assert_eq!(
        phrases.complete("Best regards f").as_deref(),
        Some("rom the team")
    );
    assert_eq!(
        phrases.complete("Best regards t").as_deref(),
        Some("o everyone here")
    );

    // Thai prefix counts characters (not bytes): 5 Thai chars -> None, 6 -> Some.
    let thai = "สวัสดีครับผมยินดีที่ได้พบกัน";
    for _ in 0..3 {
        phrases.observe(thai);
    }
    assert_eq!(phrases.complete("สวัสด"), None);
    assert_eq!(
        phrases.complete("สวัสดี").as_deref(),
        Some("ครับผมยินดีที่ได้พบกัน")
    );
}

#[test]
fn at_most_two_hundred_lines_are_kept() {
    let mut phrases = Phrases::new();
    let total = MAX_REMEMBERED + 35;
    for i in 0..total {
        // 3 digits max so the 4-digit guard does not reject these lines.
        let line = format!("Repeated greeting phrase {:03}", i);
        assert!(!phrases.observe(&line));
        assert!(!phrases.observe(&line));
        assert!(phrases.observe(&line));
    }

    let list = phrases.list();
    assert_eq!(list.len(), MAX_REMEMBERED);
    // Oldest entries were evicted; the newest entry is kept.
    assert!(!list.contains(&"Repeated greeting phrase 000".to_string()));
    assert!(list.contains(&format!("Repeated greeting phrase {:03}", total - 1)));
}

#[test]
fn phrases_round_trip_through_the_file() {
    let dir = std::env::temp_dir().join(format!(
        "rt-phrases-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let path = dir.join("phrases.txt");

    let mut phrases = Phrases::new();
    let line_en = "Thanks for reaching out today";
    let line_th = "ขอบคุณมากครับ แล้วเจอกันใหม่";
    let pending_only = "Only seen twice so never saved";

    for line in [line_en, line_th] {
        for _ in 0..3 {
            phrases.observe(line);
        }
    }
    // Candidates with < 3 sightings must never be written to disk.
    phrases.observe(pending_only);
    phrases.observe(pending_only);

    phrases.save(&path).expect("save phrases.txt");

    let mut loaded = Phrases::load(&path);
    assert_eq!(loaded.list(), vec![line_en.to_string(), line_th.to_string()]);
    assert_eq!(
        loaded.complete("Thanks for ").as_deref(),
        Some("reaching out today")
    );
    assert_eq!(
        loaded.complete("ขอบคุณ").as_deref(),
        Some("มากครับ แล้วเจอกันใหม่")
    );

    // Remove one and clear all round-trip cleanly.
    loaded.remove(0);
    assert_eq!(loaded.list(), vec![line_th.to_string()]);
    loaded.save(&path).expect("save after remove");
    assert_eq!(Phrases::load(&path).list(), vec![line_th.to_string()]);

    loaded.clear();
    assert!(loaded.list().is_empty());
    loaded.save(&path).expect("save after clear");
    assert!(Phrases::load(&path).list().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bip39_seed_phrases_are_never_eligible_or_saved() {
    use righttype::phrases::is_eligible_line;

    let plain = "abandon ability able about above absent absorb abstract absurd abuse access accident";
    let comma = "abandon, ability, able, about, above, absent";
    let numbered = "1. abandon 2. ability 3. able 4. about";
    let prefixed = "my wallet: abandon ability able about above absent";
    let thai_keys = righttype::layout::en_to_th("abandon ability able about");

    for line in [plain, comma, numbered, prefixed, &thai_keys] {
        assert!(!is_eligible_line(line), "seed phrase should be rejected: {line:?}");
        let mut phrases = Phrases::new();
        for _ in 0..4 {
            assert!(!phrases.observe(line), "should never promote seed line: {line:?}");
        }
        assert!(phrases.list().is_empty());
    }

    // Loading a pre-populated file strips any BIP39 lines too.
    let dir = std::env::temp_dir().join(format!(
        "rt-phrases-bip39-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let path = dir.join("phrases.txt");
    std::fs::create_dir_all(&dir).unwrap();
    let keep = "Thank you very much for your note";
    std::fs::write(&path, format!("{plain}\n{comma}\n{numbered}\n{keep}\n")).unwrap();
    assert_eq!(Phrases::load(&path).list(), vec![keep.to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}
