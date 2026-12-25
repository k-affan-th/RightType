use righttype::buffer::{Key, WordBuffer};
use righttype::safety::{is_high_entropy_secret, token_entropy};

#[test]
fn test_shannon_entropy_calculation() {
    // Empty token has zero entropy
    assert_eq!(token_entropy(""), 0.0);

    // Uniform single-character strings have zero entropy
    assert_eq!(token_entropy("a"), 0.0);
    assert_eq!(token_entropy("aaaaaaa"), 0.0);

    // "hello": 1 'h', 1 'e', 2 'l', 1 'o'
    // Expected: -( 3 * (1/5 * log2(1/5)) + 1 * (2/5 * log2(2/5)) ) ≈ 1.9219
    let ent_hello = token_entropy("hello");
    assert!((ent_hello - 1.9219).abs() < 0.001, "Expected ~1.9219, got {ent_hello}");

    // "RightType": 1 'R', 1 'i', 1 'g', 1 'h', 2 't', 1 'T', 1 'y', 1 'p', 1 'e' (9 chars)
    let ent_rt = token_entropy("RightType");
    assert!((ent_rt - 3.1699).abs() < 0.001, "Expected ~3.1699, got {ent_rt}");

    // Thai string entropy calculation
    let thai_long = "การเปลี่ยนแปลงสภาพภูมิอากาศ";
    let ent_thai = token_entropy(thai_long);
    assert!((ent_thai - 4.1623).abs() < 0.01, "Expected ~4.1623, got {ent_thai}");
}

#[test]
fn test_known_secret_tokens_detected() {
    let secret_tokens = [
        "sk-proj-abc123XYZ4567890123456789",
        "ghp_1234567890abcdefghijklmnopqrstuvwxyz",
        "AKIAIOSFODNN7EXAMPLE",
        "w9#Xk$7mP!2zLq@8vB",
    ];

    for (idx, secret) in secret_tokens.iter().enumerate() {
        assert!(
            is_high_entropy_secret(secret),
            "Secret token at index {idx} must trigger is_high_entropy_secret == true"
        );
    }
}

#[test]
fn test_natural_english_text_not_flagged() {
    let natural_english = [
        "supercalifragilisticexpialidocious",
        "internationalization",
        "incomprehensibility",
        "hello",
        "RightType",
        "unpredictably",
        "thermodynamics",
        "cinematography",
    ];

    for word in natural_english {
        assert!(
            !is_high_entropy_secret(word),
            "Natural English word '{word}' must NOT trigger is_high_entropy_secret"
        );
    }
}

#[test]
fn test_natural_thai_text_not_flagged() {
    let natural_thai = [
        "การเปลี่ยนแปลงสภาพภูมิอากาศ",
        "สวัสดีชาวโลก",
        "มหาวิทยาลัย",
        "กรุงเทพมหานคร",
        "โรงเรียนอนุบาล",
    ];

    for text in natural_thai {
        assert!(
            !is_high_entropy_secret(text),
            "Natural Thai text '{text}' must NOT trigger is_high_entropy_secret"
        );
    }
}

#[test]
fn test_hook_zeroization_and_quarantine() {
    // Simulated input buffer mimicking HookState.buf behavior
    let mut buf = WordBuffer::new();

    let secret = "w9#Xk$7mP!2zLq@8vB";
    let mut quarantined = false;

    // Type the secret character-by-character into buffer
    for c in secret.chars() {
        buf.observe(Key::Char(c));
        let current = buf.current();
        if !current.is_empty() && is_high_entropy_secret(current) {
            // Hook zeroization: immediate discard & quarantine
            buf.discard_token();
            quarantined = true;
            break;
        }
    }

    assert!(quarantined, "High-entropy secret must be quarantined while typing");
    // Buffer was discarded and poisoned: internal state is empty
    assert_eq!(buf.current(), "", "Buffer must be zeroized/empty after quarantine");
    assert!(buf.is_poisoned(), "Buffer must be marked poisoned");

    // Completing with a boundary must emit None (never emit secret for auto-learning)
    let completed = buf.observe(Key::Boundary);
    assert_eq!(completed, None, "Quarantined secret must never be emitted on boundary");

    // Normal text typed afterwards behaves normally
    for c in "hello".chars() {
        buf.observe(Key::Char(c));
    }
    assert_eq!(buf.observe(Key::Boundary), Some("hello".to_string()));
}

#[test]
fn test_latency_ceiling_under_six_point_five_microseconds() {
    use std::time::Instant;

    let test_tokens = [
        "sk-proj-abc123XYZ4567890123456789",
        "w9#Xk$7mP!2zLq@8vB",
        "supercalifragilisticexpialidocious",
        "การเปลี่ยนแปลงสภาพภูมิอากาศ",
        "hello",
    ];

    // Warm-up
    for token in &test_tokens {
        let _ = token_entropy(token);
        let _ = is_high_entropy_secret(token);
    }

    // Measure 10,000 iterations
    let iterations = 10_000;
    let start = Instant::now();
    for _ in 0..iterations {
        for token in &test_tokens {
            let _ = token_entropy(token);
            let _ = is_high_entropy_secret(token);
        }
    }
    let total_elapsed = start.elapsed();
    let per_op_micros = total_elapsed.as_secs_f64() * 1_000_000.0 / (iterations as f64 * test_tokens.len() as f64);

    assert!(
        per_op_micros <= 6.5,
        "Entropy shield latency per check must strictly be <= 6.5 µs, measured {per_op_micros:.3} µs"
    );
}
