# Hardened Autonomous Zero-Friction Input Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:dispatching-parallel-agents to execute Subsystems A, B, and C in parallel, followed by Subsystem D and Integration. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement a fully autonomous, zero-friction typing intelligence engine where manual language switching becomes completely obsolete, eliminating keyboard jitter, race conditions, and momentum traps while guaranteeing sub-6.5 µs latency.

**Architecture:** A decoupled 4-subsystem architecture with strict interface contracts:
- Subsystem A (`src/momentum.rs`): Asymmetric Leaky Momentum & Fast-track Technical Trie (Pure Rust Math).
- Subsystem B (`src/domain.rs`): Hierarchical Domain Context Extractor with Atomic Bitmask (L1 Process $\to$ L2 Title $\to$ L3 Idle UIA).
- Subsystem C (`src/decoder.rs`): Speculative Dual-Hypothesis Decoder with Deferred Boundary Invariants (Pure Logic).
- Subsystem D (`src/syncer.rs`): Zero-Syscall Key Quenching Buffer & Asynchronous OS Layout Synchronizer.

**Tech Stack:** Rust (Zero-allocation bitwise logic, Atomic primitives, Lock-free RingBuffers), Windows Low-level Hooks (`winos`), Win32 UIA.

**Spec:** `docs/superpowers/plans/2026-11-10-autonomous-typing-engine-design.md`

## Global Constraints

- Synchronous hot-path latency inside the low-level hook callback must remain $\le 6.5$ µs (hard cap 10 µs).
- Zero memory allocation (`Vec`, `String`, `Box`) inside the hot evaluation loop; use fixed-capacity arrays or byte slices.
- `false_positive_audit --check` must maintain $\le 117/50,800$ unknown Thai words changed and 0/20,000 correct mixed sentences changed.
- No mid-word visual jitter/flickering: ambiguous tokens MUST defer decision to word boundaries (Space, Enter, Tab, Punctuation).
- Subsystems A, B, and C must have ZERO Win32 GUI dependencies in their core evaluation logic so they can be compiled, tested, and fuzz-tested in parallel.

## Review Focus

- Momentum Trap Resilience: Typing 50 Thai words followed by `API`, `PR`, `id`, `Docker` must immediately detect English without suppression.
- Anti-Overfitting Sentence: In a statistics context containing `ANOVA`, the phrase `"นั่งทำจนหกโมงเย็น"` must keep `"หก"` as Thai and NEVER convert to `"sd"`.
- Zero Jitter Fuzzing: Fuzzing 500,000 keystrokes of ambiguous mixed prefixes must trigger 0 mid-word premature rewrites.
- In-Flight Key Quenching: A typist typing at 120 WPM (keys every 50 ms) during a 100 ms lagging OS layout transition must suffer 0 mangled or dropped keys.
- Clean Zeroize: All intermediate hypothesis buffers containing keystroke data must be securely zeroized on drop.

---

### Task 1 (Subsystem A): Asymmetric Leaky Momentum & Technical Fast-Track Engine

**Files:**
- Create: `D:\GitHub\RightType\RightType-private\src\momentum.rs`
- Test: `D:\GitHub\RightType\RightType-private\tests\test_momentum.rs`

**Interfaces:**
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct LanguageBias { pub th_weight: u8, pub en_weight: u8 }
  pub struct MomentumEngine { ... }
  impl MomentumEngine {
      pub fn new() -> Self;
      pub fn observe_boundary(&mut self, delimiter: char);
      pub fn observe_token(&mut self, token: &str, is_thai: bool);
      pub fn current_bias(&self) -> LanguageBias;
      pub fn is_fast_track_technical(&self, token: &str) -> bool;
  }
  ```

- [ ] **Step 1: Write failing unit & property tests in `tests/test_momentum.rs`**
  - Test momentum accumulation on continuous Thai prose.
  - Test asymmetric leaky decay (50% reduction upon Space).
  - Test technical fast-track bypass for `API`, `PR`, `id`, `Docker`, `Git`, `NULL`.
- [ ] **Step 2: Run test to verify it fails**
  `cargo test --test test_momentum`
- [ ] **Step 3: Implement `src/momentum.rs`**
  - Implement fixed-depth sliding window (last 5 tokens).
  - Implement integer arithmetic (no float math in hot path).
  - Implement static Aho-Corasick / perfect hash for fast-track technical terms.
- [ ] **Step 4: Run test to verify it passes**
  `cargo test --test test_momentum`
- [ ] **Step 5: Commit Subsystem A**
  `git commit -m "feat(momentum): implement asymmetric leaky momentum and fast-track technical trie"`

---

### Task 2 (Subsystem B): Hierarchical Domain Context Extractor

**Files:**
- Create: `D:\GitHub\RightType\RightType-private\src\domain.rs`
- Test: `D:\GitHub\RightType\RightType-private\tests\test_domain.rs`

**Interfaces:**
- Produces:
  ```rust
  pub const DOMAIN_GENERAL: u32     = 1 << 0;
  pub const DOMAIN_PROGRAMMING: u32 = 1 << 1;
  pub const DOMAIN_STATISTICS: u32  = 1 << 2;
  pub const DOMAIN_CHAT: u32        = 1 << 3;

  pub struct DomainManager { ... }
  impl DomainManager {
      pub fn new() -> Self;
      pub fn current_domain(&self) -> u32; // lock-free atomic load <= 5 ns
      pub fn update_focus_l1_l2(&self, process_name: &str, window_title: &str);
      pub fn update_idle_context_l3(&self, surrounding_text: &str);
  }
  ```

- [ ] **Step 1: Write failing unit tests in `tests/test_domain.rs`**
  - Test L1 Process classification (`code.exe` $\to$ `DOMAIN_PROGRAMMING`, `line.exe` $\to$ `DOMAIN_CHAT`).
  - Test L2 Window Title keyword classification.
  - Test L3 Phrase co-occurrence: ensure distant keywords do NOT cause single-word overrides.
  - Test atomic latency ($\le 10$ ns for `current_domain()`).
- [ ] **Step 2: Run test to verify it fails**
  `cargo test --test test_domain`
- [ ] **Step 3: Implement `src/domain.rs`**
  - Use `AtomicU32` for lock-free read access from the hook thread.
  - Implement process name table and title matching rules.
  - Implement phrase co-occurrence validator.
- [ ] **Step 4: Run test to verify it passes**
  `cargo test --test test_domain`
- [ ] **Step 5: Commit Subsystem B**
  `git commit -m "feat(domain): implement hierarchical domain context extractor with atomic bitmask"`

---

### Task 3 (Subsystem C): Speculative Dual-Hypothesis Decoder & Boundary Invariant Engine

**Files:**
- Create: `D:\GitHub\RightType\RightType-private\src\decoder.rs`
- Test: `D:\GitHub\RightType\RightType-private\tests\test_decoder.rs`

**Interfaces:**
- Consumes: `LanguageBias` from `momentum.rs`, `DomainManager` constants from `domain.rs`
- Produces:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum DecodeAction {
      KeepAsIs,
      ConvertBoundary { before: String, after: String, target_layout_is_thai: bool },
      ImmediateHardCorrection { replace_len: usize, insert: String, target_layout_is_thai: bool },
  }

  pub struct DualHypothesisDecoder { ... }
  impl DualHypothesisDecoder {
      pub fn new() -> Self;
      pub fn evaluate(&self, token: &str, at_boundary: bool, bias: LanguageBias, domain: u32) -> DecodeAction;
  }
  ```

- [ ] **Step 1: Write failing unit & fuzz tests in `tests/test_decoder.rs`**
  - Test Deferred Boundary Invariant: ambiguous prefixes must return `DecodeAction::KeepAsIs` when `at_boundary == false`.
  - Test Hard Orthotactic Violation: impossible Thai clusters trigger `ImmediateHardCorrection`.
  - Test Boundary Conversion: full word resolution upon delimiter.
  - Test Thai textbook protection: `"ร = 5"` and `"ก = 1"` stay as-is.
- [ ] **Step 2: Run test to verify it fails**
  `cargo test --test test_decoder`
- [ ] **Step 3: Implement `src/decoder.rs`**
  - Implement dual hypothesis evaluation against Thai Kedmanee/Pattachote and US/UK Qwerty.
  - Implement Thai phonotactic cluster validator (detecting floating tones/vowels and illegal vowel-consonant sequences).
  - Implement boundary scoring incorporating bias and domain mask.
- [ ] **Step 4: Run test to verify it passes**
  `cargo test --test test_decoder`
- [ ] **Step 5: Commit Subsystem C**
  `git commit -m "feat(decoder): implement speculative dual-hypothesis decoder with deferred boundary invariants"`

---

### Task 4 (Subsystem D): Zero-Syscall Syncer & In-Flight Key Quenching Engine

**Files:**
- Create: `D:\GitHub\RightType\RightType-private\src\syncer.rs`
- Modify: `D:\GitHub\RightType\RightType-private\src\hook.rs`
- Test: `D:\GitHub\RightType\RightType-private\tests\test_syncer.rs`

**Interfaces:**
- Consumes: `DecodeAction` from `decoder.rs`
- Produces:
  ```rust
  pub struct KeyQuenchingBuffer { ... }
  impl KeyQuenchingBuffer {
      pub fn new() -> Self;
      pub fn begin_sync(&mut self, target_is_thai: bool);
      pub fn is_quenching(&self) -> bool;
      pub fn push_in_flight(&mut self, key: char);
      pub fn acknowledge_os_layout(&mut self) -> Vec<char>;
  }
  ```

- [ ] **Step 1: Write failing simulated race tests in `tests/test_syncer.rs`**
  - Simulate 120 WPM key arrival while layout switch lags by 100 ms.
  - Verify zero dropped keys and correct layout translation of in-flight keys.
- [ ] **Step 2: Run test to verify it fails**
  `cargo test --test test_syncer`
- [ ] **Step 3: Implement `src/syncer.rs` and integrate with `src/hook.rs`**
  - Implement lock-free circular buffer for in-flight keys.
  - Wire `DecodeAction` to `inject::apply` (Unicode direct rewrite) decoupled from asynchronous layout post.
- [ ] **Step 4: Run test to verify it passes**
  `cargo test --test test_syncer`
- [ ] **Step 5: Commit Subsystem D**
  `git commit -m "feat(syncer): implement in-flight key quenching and asynchronous layout synchronization"`

---

### Task 5: End-to-End Autonomous Pipeline Integration & Benchmark

**Files:**
- Modify: `src/lib.rs`
- Verify: `examples/false_positive_audit.rs`
- Verify: `examples/policy_latency.rs`
- Verify: `examples/mixed_typing_audit.rs`

- [ ] **Step 1: Wire all 4 subsystems in `src/hook.rs` / `src/lib.rs`**
- [ ] **Step 2: Run full unit test suite**
  `cargo test --locked --all-targets --features winos`
  Expected: 100% PASS, 0 failures.
- [ ] **Step 3: Run False Positive Audit**
  `cargo run --locked --release --example false_positive_audit -- --check`
  Expected: $\le 117/50,800$ unknown Thai words changed, 0/20,000 mixed correct sentences changed.
- [ ] **Step 4: Run Policy Latency Benchmark**
  `cargo run --locked --release --example policy_latency`
  Expected: Synchronous hot-path latency $\le 6.5$ µs.
- [ ] **Step 5: Run Academic Context & Cross-Discipline Holdout Audits**
  `cargo run --locked --example mixed_typing_audit -- --cross-corpus examples/data/academic_context_holdout.tsv --check`
  `cargo run --locked --example mixed_typing_audit -- --cross-discipline --check`
  Expected: 100% on holdout (32/32), $\ge 173/192$ on cross-discipline.
- [ ] **Step 6: Commit final integration**
  `git commit -m "feat: complete end-to-end integration of autonomous typing engine"`
