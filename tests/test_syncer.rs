use std::thread;
use std::time::Duration;

use righttype::syncer::KeyQuenchingBuffer;

#[test]
fn test_initial_state_not_quenching() {
    let buf = KeyQuenchingBuffer::new();
    assert!(!buf.is_quenching());
}

#[test]
fn test_begin_sync_activates_quenching() {
    let mut buf = KeyQuenchingBuffer::new();
    buf.begin_sync(true);
    assert!(buf.is_quenching());
}

#[test]
fn test_quench_translates_english_to_thai_on_acknowledgment() {
    let mut buf = KeyQuenchingBuffer::new();
    // Switched to Thai -> incoming English keys during transition should be mapped to Thai
    buf.begin_sync(true);
    assert!(buf.is_quenching());

    // On Kedmanee: ',' is 'ม', 'y' is 'ั', 'o' is 'น'
    buf.push_in_flight(','); // 'ม'
    buf.push_in_flight('y'); // 'ั'
    buf.push_in_flight('o'); // 'น'

    // OS layout switch acknowledges
    let drained = buf.acknowledge_os_layout();
    assert!(!buf.is_quenching());
    assert_eq!(drained, vec!['ม', 'ั', 'น']);
}

#[test]
fn test_quench_translates_thai_to_english_on_acknowledgment() {
    let mut buf = KeyQuenchingBuffer::new();
    // Switched to English -> incoming Thai keys during transition should be mapped to English
    buf.begin_sync(false);
    assert!(buf.is_quenching());

    // User types 'ม', 'ั', 'น' during transition -> maps to ',', 'y', 'o'
    buf.push_in_flight('ม');
    buf.push_in_flight('ั');
    buf.push_in_flight('น');

    let drained = buf.acknowledge_os_layout();
    assert!(!buf.is_quenching());
    assert_eq!(drained, vec![',', 'y', 'o']);
}

#[test]
fn test_simulated_120wpm_race_condition() {
    let mut buf = KeyQuenchingBuffer::new();
    buf.begin_sync(true); // target Thai

    // At 120 WPM, keystrokes arrive every 50ms.
    // 3 keystrokes arrive while OS lags by 100ms.
    // 'd' -> 'ก', 'k' -> 'า', 'j' -> '่'
    buf.push_in_flight('d');
    buf.push_in_flight('k');
    buf.push_in_flight('j');

    let result = buf.acknowledge_os_layout();
    assert_eq!(result, vec!['ก', 'า', '่']);
    assert!(!buf.is_quenching());
}

#[test]
fn test_timeout_fallback_releases_raw_keys() {
    // 30ms short timeout for testing
    let mut buf = KeyQuenchingBuffer::with_timeout(Duration::from_millis(30));
    buf.begin_sync(true);
    buf.push_in_flight('x');

    // Sleep past timeout
    thread::sleep(Duration::from_millis(50));

    // check_timeout should detect timeout and release raw keys without translation
    let fallback = buf.check_timeout();
    assert!(fallback.is_some(), "Expected timeout to trigger fallback");
    assert_eq!(fallback.unwrap(), vec!['x']);
    assert!(!buf.is_quenching());
}

#[test]
fn test_empty_acknowledgment_resets_state() {
    let mut buf = KeyQuenchingBuffer::new();
    buf.begin_sync(true);
    let drained = buf.acknowledge_os_layout();
    assert!(drained.is_empty());
    assert!(!buf.is_quenching());
}

#[test]
fn test_rapid_consecutive_syncs() {
    let mut buf = KeyQuenchingBuffer::new();
    buf.begin_sync(true);
    buf.push_in_flight('d'); // 'ก'
    let r1 = buf.acknowledge_os_layout();
    assert_eq!(r1, vec!['ก']);

    buf.begin_sync(false);
    buf.push_in_flight('ก'); // 'd'
    let r2 = buf.acknowledge_os_layout();
    assert_eq!(r2, vec!['d']);
}

#[test]
fn test_autonomous_engine_coordination() {
    use righttype::decoder::DecodeAction;
    use righttype::domain::DOMAIN_PROGRAMMING;
    use righttype::syncer::AutonomousEngine;

    let mut engine = AutonomousEngine::new();

    // 1. Initial neutral bias
    assert_eq!(engine.momentum.current_bias().th_weight, 50);

    // 2. Continuous Thai prose accumulates Thai bias
    for _ in 0..5 {
        engine.evaluate_token("สวัสดี", true);
    }
    assert!(engine.momentum.current_bias().th_weight > 50);

    // 3. Technical term like "API" immediately recognized even with Thai bias
    assert!(engine.momentum.is_fast_track_technical("API"));

    // 4. In programming domain, "fn" evaluates cleanly
    engine.domain.update_focus_l1_l2("code.exe", "main.rs");
    assert_eq!(engine.domain.current_domain(), DOMAIN_PROGRAMMING);

    // 5. In programming domain at boundary, "แนกำ" converts to "code"
    let action = engine.evaluate_token("แนกำ", true);
    assert!(matches!(action, DecodeAction::ConvertBoundary { .. }));
}
