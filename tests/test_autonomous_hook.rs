use righttype::decoder::DecodeAction;
use righttype::domain::DOMAIN_PROGRAMMING;
use righttype::syncer::AutonomousEngine;

#[test]
fn test_autonomous_hook_boundary_conversion_and_quenching() {
    let mut engine = AutonomousEngine::new();

    // In general prose domain, typing Thai word with English keys: ",yo" -> "มัน"
    let action = engine.evaluate_token(",yo", true);
    match action {
        DecodeAction::ConvertBoundary {
            before,
            after,
            target_layout_is_thai,
        } => {
            assert_eq!(before, ",yo");
            assert_eq!(after, "มัน");
            assert!(target_layout_is_thai);

            // Hook activates quenching during OS layout transition
            engine.quenching.begin_sync(target_layout_is_thai);
            assert!(engine.quenching.is_quenching());

            // User types in-flight keys during transition: "d" and "k"
            // On Kedmanee: 'd' -> 'ก', 'k' -> 'า'
            engine.quenching.push_in_flight('d');
            engine.quenching.push_in_flight('k');

            // OS layout switch finishes
            let translated = engine.quenching.acknowledge_os_layout();
            assert_eq!(translated, vec!['ก', 'า']);
            assert!(!engine.quenching.is_quenching());
        }
        _ => panic!("Expected ConvertBoundary, got {:?}", action),
    }
}

#[test]
fn test_autonomous_hook_deferred_boundary_mid_word() {
    let mut engine = AutonomousEngine::new();

    // Mid-word ambiguous prefix must return KeepAsIs to prevent visual flickering
    let action = engine.evaluate_token(",y", false);
    assert_eq!(action, DecodeAction::KeepAsIs);
}

#[test]
fn changing_fields_discards_keys_waiting_for_a_layout_switch() {
    let mut engine = AutonomousEngine::new();
    engine.quenching.begin_sync(true);
    engine.quenching.push_in_flight('d');
    engine.quenching.cancel();

    assert!(!engine.quenching.is_quenching());
    assert!(engine.quenching.acknowledge_os_layout().is_empty());

    engine.quenching.begin_sync(true);
    engine.quenching.push_in_flight('k');
    assert_eq!(engine.quenching.acknowledge_os_layout(), ['า']);
}

#[test]
fn test_autonomous_hook_immediate_hard_correction_on_illegal_cluster() {
    let mut engine = AutonomousEngine::new();

    // Illegal Thai cluster: floating tone without consonant base ("่ก")
    let action = engine.evaluate_token("่ก", false);
    match action {
        DecodeAction::ImmediateHardCorrection {
            replace_len,
            target_layout_is_thai,
            ..
        } => {
            assert!(replace_len > 0);
            assert!(!target_layout_is_thai);
        }
        _ => panic!("Expected ImmediateHardCorrection, got {:?}", action),
    }
}

#[test]
fn test_autonomous_hook_domain_awareness_programming() {
    let mut engine = AutonomousEngine::new();

    // When focus is in VS Code / Cursor: DOMAIN_PROGRAMMING
    engine.domain.update_focus_l1_l2("code.exe", "main.rs - Visual Studio Code");
    assert_eq!(engine.domain.current_domain() & DOMAIN_PROGRAMMING, DOMAIN_PROGRAMMING);

    // In programming domain, technical keywords stay as-is at boundary
    let action = engine.evaluate_token("struct", true);
    assert_eq!(action, DecodeAction::KeepAsIs);

    let action = engine.evaluate_token("fn", true);
    assert_eq!(action, DecodeAction::KeepAsIs);
}
