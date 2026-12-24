use std::sync::Mutex;

use righttype::dict::{
    self, completion_for, PACKS_ALL, PACK_CHEMISTRY, PACK_MEDICAL, PACK_TECH,
};
use righttype::english;
use righttype::layout;
use righttype::policy::{detect_token, InputLayout};

static PACK_LOCK: Mutex<()> = Mutex::new(());

struct PackGuard(u32);

impl PackGuard {
    fn set(mask: u32) -> Self {
        let prev = dict::active_packs();
        dict::set_active_packs(mask);
        Self(prev)
    }
}

impl Drop for PackGuard {
    fn drop(&mut self) {
        dict::set_active_packs(self.0);
    }
}

#[test]
fn packs_round_trip_disabled_names_and_default_all_enabled() {
    let _lock = PACK_LOCK.lock().unwrap();
    assert_eq!(dict::active_packs(), PACKS_ALL);
    assert!(dict::disabled_pack_names(PACKS_ALL).is_empty());

    let only_tech = dict::packs_from_disabled(["medical", "CHEMISTRY", "unknown_pack"]);
    assert_eq!(only_tech, PACK_TECH);
    assert_eq!(
        dict::disabled_pack_names(only_tech),
        vec!["medical".to_string(), "chemistry".to_string()]
    );

    let none = dict::packs_from_disabled(["tech", "medical", "chemistry"]);
    assert_eq!(none, 0);
    assert_eq!(
        dict::disabled_pack_names(none),
        vec![
            "tech".to_string(),
            "medical".to_string(),
            "chemistry".to_string()
        ]
    );
}

#[test]
fn toggling_medical_pack_isolates_drugs_and_clinical_notation() {
    let _lock = PACK_LOCK.lock().unwrap();
    let _guard = PackGuard::set(PACKS_ALL);
    let en = dict::english();
    let th = dict::thai();

    assert!(en.contains("metformin"));
    assert!(th.contains("เมตฟอร์มิน"));
    assert!(english::is_tech_term("HbA1c"));
    assert!(english::is_tech_term("CrCl"));

    // Turn off medical only.
    dict::set_pack_enabled(PACK_MEDICAL, false);
    assert!(!en.contains("metformin"));
    assert!(!en.contains("atorvastatin"));
    assert!(!th.contains("เมตฟอร์มิน"));
    assert!(!english::is_tech_term("HbA1c"));
    assert!(!english::is_tech_term("CrCl"));
    assert_eq!(
        detect_token(
            &layout::en_to_th("atorvastatin"),
            InputLayout::ThaiKedmanee,
            en,
            th
        ),
        None
    );

    // Other packs remain active.
    assert!(english::is_tech_term("NaOH"));
    assert!(en.contains("acetonitrile"));
    assert!(th.contains("โซเดียมคลอไรด์"));
    assert!(english::is_tech_term("TypeScript"));

    // Re-enabling takes effect immediately.
    dict::set_pack_enabled(PACK_MEDICAL, true);
    assert!(en.contains("metformin"));
    assert!(en.contains("atorvastatin"));
    assert!(th.contains("เมตฟอร์มิน"));
    assert!(english::is_tech_term("HbA1c"));
    assert_eq!(
        detect_token(
            &layout::en_to_th("atorvastatin"),
            InputLayout::ThaiKedmanee,
            en,
            th
        )
        .map(|d| d.corrected)
        .as_deref(),
        Some("atorvastatin")
    );
}

#[test]
fn toggling_chemistry_and_tech_packs_isolates_each_domain() {
    let _lock = PACK_LOCK.lock().unwrap();
    let _guard = PackGuard::set(PACKS_ALL);
    let en = dict::english();
    let th = dict::thai();

    // Disable chemistry only.
    dict::set_pack_enabled(PACK_CHEMISTRY, false);
    assert!(!english::is_tech_term("NaOH"));
    assert!(!en.contains("acetonitrile"));
    assert!(!th.contains("โซเดียมคลอไรด์"));
    assert!(en.contains("metformin"));
    assert!(th.contains("เมตฟอร์มิน"));
    assert!(english::is_tech_term("HbA1c"));
    assert!(english::is_tech_term("TypeScript"));
    dict::set_pack_enabled(PACK_CHEMISTRY, true);

    // Disable tech only.
    dict::set_pack_enabled(PACK_TECH, false);
    assert!(!english::is_tech_term("TypeScript"));
    assert!(!english::is_tech_term("PyThaiNLP"));
    assert!(!english::is_tech_term("DeepSeek"));
    assert!(en.contains("metformin"));
    assert!(english::is_tech_term("NaOH"));
}

#[test]
fn has_extension_and_completion_respect_active_packs() {
    let _lock = PACK_LOCK.lock().unwrap();
    let _guard = PackGuard::set(PACKS_ALL);
    let en = dict::english();
    let th = dict::thai();

    // With tech enabled, `wangchan` extends & completes to `wangchanberta`.
    assert!(en.has_extension("wangchan"));
    assert_eq!(completion_for("wangchan", en, th).as_deref(), Some("berta"));

    // With tech disabled, `wangchan` no longer extends or completes.
    dict::set_pack_enabled(PACK_TECH, false);
    assert!(!en.has_extension("wangchan"));
    assert_eq!(completion_for("wangchan", en, th), None);
}
