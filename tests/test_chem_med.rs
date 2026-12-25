use std::collections::HashSet;

use righttype::dict;
use righttype::english;
use righttype::layout;
use righttype::policy::{detect_token, InputLayout};
use righttype::spelling;

#[test]
fn chem_med_lists_are_clean_unique_and_disjoint_from_base_lists() {
    let en_base: HashSet<String> = dict::english_words()
        .map(|l| l.split_whitespace().next().unwrap_or("").to_ascii_lowercase())
        .chain(dict::tech_terms().map(|t| t.to_ascii_lowercase()))
        .chain(dict::drug_names_en().map(|d| d.to_ascii_lowercase()))
        .collect();
    let mut en_seen = HashSet::new();
    for (idx, w) in dict::medical_en().chain(dict::chem_en()).enumerate() {
        assert!(
            w.len() >= 5 && w.bytes().all(|b| b.is_ascii_lowercase()),
            "invalid English chem/med entry at index {idx}"
        );
        assert!(
            en_seen.insert(w),
            "duplicate English chem/med entry at index {idx}"
        );
        assert!(
            !en_base.contains(w),
            "English chem/med entry duplicates base list at index {idx}"
        );
    }
    assert!(
        en_seen.len() >= 300,
        "expected >= 300 English chem/med entries, got {}",
        en_seen.len()
    );

    let th_base: HashSet<&str> = dict::thai_words().chain(dict::drug_names_th()).collect();
    let mut th_seen = HashSet::new();
    for (idx, w) in dict::medical_th().chain(dict::chem_th()).enumerate() {
        assert!(
            !w.is_empty() && w.chars().all(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)),
            "invalid Thai chem/med entry at index {idx}"
        );
        assert!(
            !w.contains("\u{0E4D}\u{0E32}"),
            "non-canonical sara am in Thai chem/med entry at index {idx}"
        );
        assert!(
            th_seen.insert(w),
            "duplicate Thai chem/med entry at index {idx}"
        );
        assert!(
            !th_base.contains(w),
            "Thai chem/med entry duplicates base list at index {idx}"
        );
    }
    assert!(
        th_seen.len() >= 100,
        "expected >= 100 Thai chem/med entries, got {}",
        th_seen.len()
    );
}

#[test]
fn chemical_formulas_and_clinical_notation_keep_exact_case_and_recover() {
    let en = dict::english();
    let th = dict::thai();
    let samples = [
        "NaOH", "HCl", "CaCO3", "NaHCO3", "CH3COOH", "KMnO4", "CuSO4", "C6H12O6", "CrCl", "PaO2",
        "mRNA", "RT-PCR", "HPLC", "ELISA", "DeepSeek", "PromptPay",
    ];
    for term in samples {
        assert!(
            english::is_tech_term(term),
            "missing exact-case tech term: {term}"
        );
        assert_eq!(
            detect_token(term, InputLayout::UsQwerty, en, th).map(|d| d.corrected),
            None,
            "term altered on US layout: {term}"
        );
        let on_thai = layout::en_to_th(term);
        assert_eq!(
            detect_token(&on_thai, InputLayout::ThaiKedmanee, en, th)
                .map(|d| d.corrected)
                .as_deref(),
            Some(term),
            "term not recovered in exact casing from Thai layout: {term} ({on_thai})"
        );
    }
}

#[test]
fn english_chem_med_terms_stay_english_and_recover_from_thai_layout() {
    let en = dict::english();
    let th = dict::thai();
    let samples = [
        "acetonitrile",
        "isopropanol",
        "dichloromethane",
        "hyperlipidemia",
        "dyslipidemia",
        "cholecystitis",
        "pyelonephritis",
        "echocardiography",
    ];
    for term in samples {
        assert!(en.contains(term), "missing English chem/med term: {term}");
        assert_eq!(
            detect_token(term, InputLayout::UsQwerty, en, th).map(|d| d.corrected),
            None,
            "English chem/med term altered on US layout: {term}"
        );
        let on_thai = layout::en_to_th(term);
        assert_eq!(
            detect_token(&on_thai, InputLayout::ThaiKedmanee, en, th)
                .map(|d| d.corrected)
                .as_deref(),
            Some(term),
            "English chem/med term not recovered from Thai layout: {term} ({on_thai})"
        );
    }
}

#[test]
fn thai_chem_med_terms_stay_thai_recover_from_us_layout_and_avoid_spelling_rewrites() {
    let en = dict::english();
    let th = dict::thai();
    let samples = [
        "โซเดียมคลอไรด์",
        "ไฮโดรเจนเปอร์ออกไซด์",
        "กรดซัลฟิวริก",
        "กรดไฮโดรคลอริก",
        "เบนซีน",
        "อะซิโตไนไตรล์",
        "กรดไหลย้อน",
        "ออฟฟิศซินโดรม",
        "ไฮเปอร์ไทรอยด์",
        "อัลตราซาวด์",
    ];
    for term in samples {
        assert!(th.contains(term), "missing Thai chem/med term: {term}");
        assert_eq!(
            detect_token(term, InputLayout::ThaiKedmanee, en, th).map(|d| d.corrected),
            None,
            "Thai chem/med term altered on Thai layout: {term}"
        );
        let on_us = layout::th_to_en(term);
        assert_eq!(
            detect_token(&on_us, InputLayout::UsQwerty, en, th)
                .map(|d| d.corrected)
                .as_deref(),
            Some(term),
            "Thai chem/med term not recovered from US layout: {term} ({on_us})"
        );
        assert_eq!(
            spelling::fix(term, th),
            None,
            "spelling::fix altered Thai chem/med term: {term}"
        );
    }
}
