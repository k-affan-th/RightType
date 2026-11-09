//! Comprehensive unit and property tests for Subsystem A:
//! Asymmetric Leaky Momentum & Technical Fast-Track Engine (`src/momentum.rs`).

use righttype::momentum::{LanguageBias, MomentumEngine};

struct SimpleRng(u64);

impl SimpleRng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as u32
    }

    fn next_bool(&mut self) -> bool {
        (self.next_u32() & 1) == 1
    }

    fn next_range(&mut self, max: u32) -> u32 {
        if max == 0 {
            0
        } else {
            self.next_u32() % max
        }
    }
}

#[test]
fn test_default_neutral_bias() {
    let engine = MomentumEngine::new();
    let bias = engine.current_bias();
    assert_eq!(bias, LanguageBias { th_weight: 50, en_weight: 50 });
    assert_eq!(bias.th_weight + bias.en_weight, 100);

    let default_bias = LanguageBias::default();
    assert_eq!(default_bias, LanguageBias { th_weight: 50, en_weight: 50 });
}

#[test]
fn test_momentum_accumulation_thai() {
    let mut engine = MomentumEngine::new();

    // After 1 Thai word, Thai bias increases above neutral 50
    engine.observe_token("สวัสดี", true);
    let bias1 = engine.current_bias();
    assert!(bias1.th_weight > 50, "Expected th_weight > 50, got {}", bias1.th_weight);
    assert_eq!(bias1.th_weight + bias1.en_weight, 100);

    // After several Thai words, Thai bias reaches maximum (100)
    for _ in 0..10 {
        engine.observe_token("ทดสอบ", true);
    }
    let bias_accum = engine.current_bias();
    assert_eq!(bias_accum.th_weight, 100);
    assert_eq!(bias_accum.en_weight, 0);

    // Typing 50 Thai words stays clamped at maximum without overflowing
    for _ in 0..50 {
        engine.observe_token("คำไทย", true);
    }
    let bias_50 = engine.current_bias();
    assert_eq!(bias_50.th_weight, 100);
    assert_eq!(bias_50.en_weight, 0);
}

#[test]
fn test_momentum_accumulation_english() {
    let mut engine = MomentumEngine::new();

    engine.observe_token("hello", false);
    let bias1 = engine.current_bias();
    assert!(bias1.en_weight > 50, "Expected en_weight > 50, got {}", bias1.en_weight);
    assert_eq!(bias1.th_weight + bias1.en_weight, 100);

    for _ in 0..10 {
        engine.observe_token("world", false);
    }
    let bias_accum = engine.current_bias();
    assert_eq!(bias_accum.en_weight, 100);
    assert_eq!(bias_accum.th_weight, 0);

    for _ in 0..50 {
        engine.observe_token("testing", false);
    }
    let bias_50 = engine.current_bias();
    assert_eq!(bias_50.en_weight, 100);
    assert_eq!(bias_50.th_weight, 0);
}

#[test]
fn test_asymmetric_leaky_decay_on_space() {
    let mut engine = MomentumEngine::new();

    // Accumulate maximum Thai bias (th: 100, en: 0, delta = +50)
    for _ in 0..50 {
        engine.observe_token("ภาษาไทย", true);
    }
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 100, en_weight: 0 });

    // Boundary 1: Space decays momentum by 50% (delta 50 -> 25)
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 75, en_weight: 25 });

    // Boundary 2: Space decays by 50% again (delta 25 -> 12)
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 62, en_weight: 38 });

    // Boundary 3: Space decays by 50% again (delta 12 -> 6)
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 56, en_weight: 44 });

    // Boundary 4: Space decays by 50% again (delta 6 -> 3)
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 53, en_weight: 47 });

    // Boundary 5: Space decays by 50% again (delta 3 -> 1)
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 51, en_weight: 49 });

    // Boundary 6: Space decays to 0 (delta 1 -> 0)
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 50, en_weight: 50 });
}

#[test]
fn test_asymmetric_leaky_decay_on_english_space() {
    let mut engine = MomentumEngine::new();

    // Accumulate maximum English bias (th: 0, en: 100, delta = -50)
    for _ in 0..50 {
        engine.observe_token("english", false);
    }
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 0, en_weight: 100 });

    // Boundary 1: Space decays momentum by 50% (delta -50 -> -25)
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 25, en_weight: 75 });

    // Boundary 2: delta -25 -> -12
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 38, en_weight: 62 });

    // Boundary 3: delta -12 -> -6
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 44, en_weight: 56 });

    // Boundary 4: delta -6 -> -3
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 47, en_weight: 53 });

    // Boundary 5: delta -3 -> -1
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 49, en_weight: 51 });

    // Boundary 6: delta -1 -> 0
    engine.observe_boundary(' ');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 50, en_weight: 50 });
}

#[test]
fn test_asymmetric_leaky_decay_on_enter_and_punctuation() {
    let mut engine = MomentumEngine::new();

    for _ in 0..10 {
        engine.observe_token("ข้อความ", true);
    }
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 100, en_weight: 0 });

    // Enter (\n) decays momentum by 50%
    engine.observe_boundary('\n');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 75, en_weight: 25 });

    // Carriage return (\r) decays
    engine.observe_boundary('\r');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 62, en_weight: 38 });

    // Tab (\t) decays
    engine.observe_boundary('\t');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 56, en_weight: 44 });

    // Punctuation '.' decays
    engine.observe_boundary('.');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 53, en_weight: 47 });

    // Punctuation '?' decays
    engine.observe_boundary('?');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 51, en_weight: 49 });

    // Non-boundary character does NOT decay
    engine.observe_boundary('a');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 51, en_weight: 49 });

    engine.observe_boundary('ก');
    assert_eq!(engine.current_bias(), LanguageBias { th_weight: 51, en_weight: 49 });
}

#[test]
fn test_technical_fast_track_terms_recognition() {
    let engine = MomentumEngine::new();

    // Required by specification:
    // API, PR, id, Docker, Git, NULL, SQL, JSON, HTTP, URL, ID, UUID
    let required_terms = [
        "API", "PR", "id", "Docker", "Git", "NULL", "SQL", "JSON", "HTTP", "URL", "ID", "UUID",
    ];

    for term in &required_terms {
        assert!(
            engine.is_fast_track_technical(term),
            "Expected '{}' to be recognized as fast-track technical",
            term
        );
    }

    // Case insensitivity checks
    assert!(engine.is_fast_track_technical("api"));
    assert!(engine.is_fast_track_technical("Api"));
    assert!(engine.is_fast_track_technical("docker"));
    assert!(engine.is_fast_track_technical("DOCKER"));
    assert!(engine.is_fast_track_technical("git"));
    assert!(engine.is_fast_track_technical("GIT"));
    assert!(engine.is_fast_track_technical("null"));
    assert!(engine.is_fast_track_technical("Null"));
    assert!(engine.is_fast_track_technical("sql"));
    assert!(engine.is_fast_track_technical("json"));
    assert!(engine.is_fast_track_technical("http"));
    assert!(engine.is_fast_track_technical("https"));
    assert!(engine.is_fast_track_technical("HTTPS"));
    assert!(engine.is_fast_track_technical("url"));
    assert!(engine.is_fast_track_technical("uuid"));

    // Common punctuation-trimmed cases
    assert!(engine.is_fast_track_technical("API,"));
    assert!(engine.is_fast_track_technical("id;"));
    assert!(engine.is_fast_track_technical("(PR)"));

    // Non-technical words must return false
    assert!(!engine.is_fast_track_technical(""));
    assert!(!engine.is_fast_track_technical("banana"));
    assert!(!engine.is_fast_track_technical("apple"));
    assert!(!engine.is_fast_track_technical("สวัสดี"));
    assert!(!engine.is_fast_track_technical("ไทย"));
    assert!(!engine.is_fast_track_technical("xyzabcdef12345"));
}

#[test]
fn test_code_switching_resilience_momentum_trap_bypass() {
    // Specification Test Gate:
    // Code-Switching Resilience: สลับพิมพ์ไทย 50 คำ ตามด้วย API, PR, id
    // ผลลัพธ์ต้องตรวจจับภาษาอังกฤษได้ 100% ปราศจาก Momentum Trap
    let mut engine = MomentumEngine::new();

    // 1. Typing 50 Thai words
    for _ in 0..50 {
        engine.observe_token("คำไทยทดสอบระบบ", true);
    }

    // Thai bias is at maximum
    let pre_bias = engine.current_bias();
    assert_eq!(pre_bias.th_weight, 100);
    assert_eq!(pre_bias.en_weight, 0);

    // 2. Space boundary occurs
    engine.observe_boundary(' ');
    let post_space_bias = engine.current_bias();
    assert_eq!(post_space_bias.th_weight, 75);
    assert_eq!(post_space_bias.en_weight, 25);

    // 3. User types "API"
    assert!(engine.is_fast_track_technical("API"));
    engine.observe_token("API", false);

    // Fast-track technical token immediately shifts bias to English!
    let api_bias = engine.current_bias();
    assert!(
        api_bias.en_weight > api_bias.th_weight,
        "After fast-track API, en_weight ({}) should exceed th_weight ({})",
        api_bias.en_weight,
        api_bias.th_weight
    );

    // 4. Space and "PR"
    engine.observe_boundary(' ');
    assert!(engine.is_fast_track_technical("PR"));
    engine.observe_token("PR", false);

    // 5. Space and "id"
    engine.observe_boundary(' ');
    assert!(engine.is_fast_track_technical("id"));
    engine.observe_token("id", false);

    // 6. English is now dominant and completely free from any Thai momentum trap
    let final_bias = engine.current_bias();
    assert!(
        final_bias.en_weight >= 80,
        "Final en_weight should be >= 80, got {}",
        final_bias.en_weight
    );
    assert!(final_bias.th_weight <= 20);
}

#[test]
fn test_sliding_window_depth_5() {
    let mut engine = MomentumEngine::new();

    // Observe 5 Thai tokens
    for i in 0..5 {
        let token = format!("th_{}", i);
        engine.observe_token(&token, true);
    }
    assert_eq!(engine.window_count(), 5);

    // Now observe 5 English tokens
    for i in 0..5 {
        let token = format!("en_{}", i);
        engine.observe_token(&token, false);
    }
    // Window capacity remains fixed at 5
    assert_eq!(engine.window_count(), 5);

    // Bias should reflect recent English tokens
    let bias = engine.current_bias();
    assert_eq!(bias.en_weight, 100);
    assert_eq!(bias.th_weight, 0);
}

#[test]
fn property_test_bias_invariants_under_random_sequence() {
    let mut rng = SimpleRng::new(0x123456789ABCDEF0);
    let mut engine = MomentumEngine::new();

    let sample_thai = ["สวัสดี", "ครับ", "ทดสอบ", "ระบบ", "การพิมพ์", "ภาษาไทย", "สมบูรณ์"];
    let sample_en = ["hello", "world", "function", "variable", "code", "input", "system"];
    let sample_tech = ["API", "PR", "id", "Docker", "Git", "NULL", "SQL", "JSON", "HTTP"];
    let sample_bounds = [' ', '\n', '\t', '.', ',', '!', '?'];

    for _ in 0..10_000 {
        match rng.next_range(4) {
            0 => {
                // Thai token
                let idx = rng.next_range(sample_thai.len() as u32) as usize;
                engine.observe_token(sample_thai[idx], true);
            }
            1 => {
                // English token
                let idx = rng.next_range(sample_en.len() as u32) as usize;
                engine.observe_token(sample_en[idx], false);
            }
            2 => {
                // Technical token
                let idx = rng.next_range(sample_tech.len() as u32) as usize;
                let is_thai = rng.next_bool();
                engine.observe_token(sample_tech[idx], is_thai);
            }
            3 => {
                // Boundary
                let idx = rng.next_range(sample_bounds.len() as u32) as usize;
                engine.observe_boundary(sample_bounds[idx]);
            }
            _ => unreachable!(),
        }

        let bias = engine.current_bias();

        // Invariant 1: Sum must ALWAYS equal 100
        assert_eq!(
            bias.th_weight as u16 + bias.en_weight as u16,
            100,
            "Weights must sum to 100: th={}, en={}",
            bias.th_weight,
            bias.en_weight
        );

        // Invariant 2: Weights must be in 0..=100
        assert!(bias.th_weight <= 100);
        assert!(bias.en_weight <= 100);

        // Invariant 3: Window count never exceeds 5
        assert!(engine.window_count() <= 5);
    }
}

#[test]
fn property_test_monotonic_decay_towards_neutral() {
    let mut rng = SimpleRng::new(0xCAFEBABEDEADBEEF);

    for _ in 0..100 {
        let mut engine = MomentumEngine::new();

        // Accumulate random bias
        let num_tokens = rng.next_range(30) + 1;
        let is_thai = rng.next_bool();
        for _ in 0..num_tokens {
            engine.observe_token("token", is_thai);
        }

        let initial_bias = engine.current_bias();

        // Repeatedly decay
        let mut prev_distance = if initial_bias.th_weight >= 50 {
            initial_bias.th_weight - 50
        } else {
            50 - initial_bias.th_weight
        };

        for _ in 0..10 {
            engine.observe_boundary(' ');
            let b = engine.current_bias();
            let curr_distance = if b.th_weight >= 50 {
                b.th_weight - 50
            } else {
                50 - b.th_weight
            };

            assert!(
                curr_distance <= prev_distance,
                "Distance from neutral must monotonically decrease: prev={}, curr={}",
                prev_distance,
                curr_distance
            );
            prev_distance = curr_distance;
        }

        // After 10 decay steps, must be at neutral (50/50)
        assert_eq!(engine.current_bias(), LanguageBias { th_weight: 50, en_weight: 50 });
    }
}
