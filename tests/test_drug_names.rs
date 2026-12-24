use std::collections::HashSet;

use righttype::dict;
use righttype::layout;
use righttype::policy::{detect_token, InputLayout};
use righttype::spelling;

#[test]
fn drug_name_lists_are_clean_unique_and_substantial() {
    let mut en_seen = HashSet::new();
    for w in dict::drug_names_en() {
        assert!(
            w.len() >= 4 && w.bytes().all(|b| b.is_ascii_lowercase()),
            "invalid English drug entry: {w:?}"
        );
        assert!(en_seen.insert(w), "duplicate English drug entry: {w:?}");
    }
    assert!(
        en_seen.len() >= 450,
        "expected >= 450 English drug names, got {}",
        en_seen.len()
    );

    let mut th_seen = HashSet::new();
    for w in dict::drug_names_th() {
        assert!(
            !w.is_empty() && w.chars().all(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)),
            "invalid Thai drug entry: {w:?}"
        );
        assert!(
            !w.contains("\u{0E4D}\u{0E32}"),
            "non-canonical sara am in Thai drug entry: {w:?}"
        );
        assert!(th_seen.insert(w), "duplicate Thai drug entry: {w:?}");
    }
    assert!(
        th_seen.len() >= 250,
        "expected >= 250 Thai drug names, got {}",
        th_seen.len()
    );
}

#[test]
fn english_drug_names_stay_english_and_recover_from_thai_layout() {
    let en = dict::english();
    let th = dict::thai();
    let samples = [
        "metformin",
        "atorvastatin",
        "omeprazole",
        "amlodipine",
        "losartan",
        "cetirizine",
        "azithromycin",
        "ciprofloxacin",
        "diclofenac",
        "prednisolone",
        "clopidogrel",
        "augmentin",
        "ozempic",
        "semaglutide",
        "sertraline",
        "gabapentin",
        "pregabalin",
        "levothyroxine",
    ];
    for drug in samples {
        assert!(en.contains(drug), "missing English drug: {drug}");
        assert_eq!(
            detect_token(drug, InputLayout::UsQwerty, en, th).map(|d| d.corrected),
            None,
            "English drug altered on US layout: {drug}"
        );
        let on_thai = layout::en_to_th(drug);
        assert_eq!(
            detect_token(&on_thai, InputLayout::ThaiKedmanee, en, th)
                .map(|d| d.corrected)
                .as_deref(),
            Some(drug),
            "English drug not recovered from Thai layout: {drug} ({on_thai})"
        );
    }
}

#[test]
fn thai_drug_names_stay_thai_recover_from_us_layout_and_avoid_spelling_rewrites() {
    let en = dict::english();
    let th = dict::thai();
    let samples = [
        "เมตฟอร์มิน",
        "โอเมพราโซล",
        "แอมโลดิพีน",
        "โลซาร์แทน",
        "เซทิริซีน",
        "ทิฟฟี่",
        "ดีคอลเจน",
        "ไทลินอล",
        "ซาร่า",
        "อะซิโทรมัยซิน",
        "ซิโพรฟลอกซาซิน",
        "อะทอร์วาสแตติน",
        "เพรดนิโซโลน",
        "โอเซมปิก",
    ];
    for drug in samples {
        assert!(th.contains(drug), "missing Thai drug: {drug}");
        assert_eq!(
            detect_token(drug, InputLayout::ThaiKedmanee, en, th).map(|d| d.corrected),
            None,
            "Thai drug altered on Thai layout: {drug}"
        );
        let on_us = layout::th_to_en(drug);
        assert_eq!(
            detect_token(&on_us, InputLayout::UsQwerty, en, th)
                .map(|d| d.corrected)
                .as_deref(),
            Some(drug),
            "Thai drug not recovered from US layout: {drug} ({on_us})"
        );
        assert_eq!(
            spelling::fix(drug, th),
            None,
            "spelling::fix altered Thai drug: {drug}"
        );
    }
}
