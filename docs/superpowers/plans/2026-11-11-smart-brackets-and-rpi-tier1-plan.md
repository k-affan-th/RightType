# Smart Auto-Bracket & RPI Tier-1 Core Innovations Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement the approved Smart Auto-Bracket system alongside top-ranking RPI Tier-1 innovations (Instant Buffer Reversal `Ctrl+Alt+Backspace`, Markdown & Prose Syntax Shield, and Real-Time Entropy Shield) into RightType's zero-latency hook engine.

**Architecture:** Pure zero-allocation Rust state machines embedded directly within `HookState` and `AutonomousEngine`. All delimiter pairing, sentence reversal, and syntax protection run in sub-microsecond time ($\le 6.5\,\mu\text{s}$ hook ceiling), utilizing Win32 `SendInput` for atomic synthetic events while completely bypassing code editors (`CODE_EDITORS` / `DOMAIN_PROGRAMMING`) and automatically zeroizing high-entropy secrets.

**Tech Stack:** Rust 2021, Windows Win32 API (`windows` crate / `SetWindowsHookExW`, `SendInput`), Criterion benchmarks, custom zero-allocation circular ring buffers.

**Spec:** `docs/superpowers/specs/2026-11-11-smart-auto-bracket-design.md`

---

## Global Constraints

- **Hook Latency Ceiling:** `cargo bench --bench policy_latency` must strictly maintain $\le 6.5\,\mu\text{s}$ per keystroke.
- **Memory Allocations:** Exactly 0 heap allocations during keyboard hook processing (`WH_KEYBOARD_LL`).
- **False Positive Guarantee:** `cargo run --example false_positive_audit -- --check` must yield 0 false positives.
- **Simulation Floors:** `cargo run --example sim_audit -- --check` must pass all test floors across default and `--features winos`.
- **Backward Compatibility:** All new features must be configurable, with `auto_bracket` defaulting to `false` (Opt-In).
- **Public Repo Protection:** Never create git tags or push releases to the public upstream repository.

---

## Review Focus

1. **Thai Word Protection inside Delimiters:** Typing `(จริง)` must never swallow `จ` or advance the caret prematurely; overtyping is strictly tied to `Shift + VK_0` (physical `๗`).
2. **English Contraction Safety:** Typing `don't`, `it's`, or `user's` must never insert auto-closing paired quotes.
3. **IDE Collision Immunity:** Opening brackets inside VS Code, Visual Studio, JetBrains, Sublime, or Cursor must never produce double brackets `(())`.
4. **Buffer Reversal State Cleanliness:** Pressing `Ctrl+Alt+Backspace` on an empty or partial buffer must never crash, send excess backspaces, or desynchronize `WordBuffer`.
5. **Entropy Spike Zeroization:** Typing an API key (e.g. `sk-proj-123456...`) must immediately scrub internal memory and never be stored in learning history.

---

## Task Decomposition

### Task 1: Zero-Allocation `BracketTracker` Core FSM (`src/bracket.rs`)

**Files:**
- Create: `src/bracket.rs`
- Modify: `src/lib.rs`
- Test: `tests/test_auto_bracket.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct BracketFrame { pub open: char, pub close: char, pub is_empty: bool }
  pub struct BracketTracker { ... }
  impl BracketTracker {
      pub const fn new() -> Self;
      pub fn on_char(&mut self, c: char) -> BracketAction;
      pub fn on_backspace(&mut self) -> bool; // returns true if symmetric delete needed
      pub fn on_physical_overtype(&mut self, vk: u16, shift: bool) -> bool;
      pub fn reset(&mut self);
      pub fn depth(&self) -> usize;
      pub fn is_empty_pair(&self) -> bool;
  }
  pub enum BracketAction {
      None,
      InjectPair { close: char },
      SkipOver,
  }
  ```

- [ ] **Step 1: Write failing unit test for `BracketTracker`**

Create `tests/test_auto_bracket.rs` testing opening `(`, `[`, `{`, `"`, `'`, apostrophe guard on `don't`, overtype skip, and empty pair backspace.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test test_auto_bracket`
Expected: FAIL (module `bracket` not found)

- [ ] **Step 3: Implement `BracketTracker` in `src/bracket.rs` and export in `src/lib.rs`**

Implement 4-level fixed array `[BracketFrame; 4]` with `last_char` cache, `BracketAction::InjectPair`, `Apostrophe Guard`, and physical overtype matching (`Shift + 0x30`).

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --test test_auto_bracket`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/bracket.rs src/lib.rs tests/test_auto_bracket.rs
git commit -m "feat(bracket): implement zero-allocation BracketTracker FSM with apostrophe guard"
```

---

### Task 2: Hook Integration, Win32 Synthetic Caret Sync & IDE Suppression

**Files:**
- Modify: `src/config.rs:23-90`
- Modify: `src/code.rs:196-220`
- Modify: `src/hook.rs`
- Test: `tests/test_auto_bracket_hook.rs`

**Interfaces:**
- Consumes: `BracketTracker` from `src/bracket.rs`, `is_code_editor` and `DOMAIN_PROGRAMMING`.
- Produces: `config.auto_bracket: bool`, hook interception for opening pairs and `VK_RIGHT` skip over.

- [ ] **Step 1: Write failing integration test for Auto-Bracket hook behavior**

Create `tests/test_auto_bracket_hook.rs` asserting:
1. When `auto_bracket: false`, typing `(` does not emit synthetic input.
2. When `auto_bracket: true` and app is `notepad.exe`, typing `(` triggers closing pair + `VK_LEFT`.
3. When app is `code.exe`, auto-bracket is completely suppressed.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test test_auto_bracket_hook`
Expected: FAIL (`auto_bracket` field missing)

- [ ] **Step 3: Update `Config`, `code.rs`, and wire `BracketTracker` into `HookState`**

1. In `src/config.rs`: Add `pub auto_bracket: bool` (default `false`).
2. In `src/code.rs`: Add `should_suppress_auto_bracket(domain: u32, exe: &str) -> bool`.
3. In `src/hook.rs`: Add `st.bracket_tracker: BracketTracker`. Intercept opening delimiters, overtype keys, and backspaces; emit synthetic `VK_PACKET` + `VK_LEFT` / `VK_RIGHT`. Reset on mouse clicks and navigation keys.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --test test_auto_bracket_hook`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/config.rs src/code.rs src/hook.rs tests/test_auto_bracket_hook.rs
git commit -m "feat(hook): wire smart auto-bracket with caret sync and IDE suppression"
```

---

### Task 3: Zero-Latency Instant Buffer Reversal (`Ctrl+Alt+Backspace`) [RPI: 92.0]

**Files:**
- Create: `src/reversal.rs`
- Modify: `src/lib.rs`
- Modify: `src/hook.rs`
- Test: `tests/test_reversal.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct ReversalBuffer { ... }
  impl ReversalBuffer {
      pub const fn new() -> Self;
      pub fn push(&mut self, ch: char, layout: Layout);
      pub fn plan_reversal(&self) -> Option<ReversalAction>;
      pub fn clear(&mut self);
  }
  pub struct ReversalAction {
      pub backspaces_to_send: usize,
      pub text_to_inject: String,
  }
  ```

- [ ] **Step 1: Write failing test for sentence reversal**

Create `tests/test_reversal.rs` testing that typing a sentence in English layout (e.g. `g-hk,o5ujd8iy[;o8iy[` $\to$ `เดินทางด้วยรถโดยสาร`) is recorded, and `plan_reversal()` produces the correct number of backspaces and converted Unicode string.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test test_reversal`
Expected: FAIL

- [ ] **Step 3: Implement `ReversalBuffer` in `src/reversal.rs` and hook trigger**

1. Implement 256-entry circular ring buffer tracking committed characters and layout.
2. In `src/hook.rs`: Intercept `Ctrl+Alt+Backspace`. When triggered, execute `reversal.plan_reversal()`, send batch backspaces, and re-inject converted text without touching the clipboard.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --test test_reversal`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/reversal.rs src/lib.rs src/hook.rs tests/test_reversal.rs
git commit -m "feat(reversal): implement zero-clipboard instant sentence reversal via Ctrl+Alt+Backspace"
```

---

### Task 4: Markdown & Knowledge Base Prose Syntax Shield [RPI: 93.3]

**Files:**
- Modify: `src/code.rs`
- Modify: `src/hook.rs`
- Test: `tests/test_markdown_shield.rs`

**Interfaces:**
- Consumes: `LexicalTracker` from `src/code.rs`.
- Produces: Markdown syntax detection (`# Header`, `- [ ] Task`, `> Quote`, `[text](url)`).

- [ ] **Step 1: Write failing test for Markdown structures**

Create `tests/test_markdown_shield.rs` asserting Markdown syntax elements are identified as protected tokens and not mutated into invalid characters while preserving Thai prose inside.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test test_markdown_shield`
Expected: FAIL

- [ ] **Step 3: Extend `LexicalTracker` and token guards in `src/code.rs`**

Support Markdown headers, bullet lists, blockquotes, and link syntax in `LexicalTracker`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --test test_markdown_shield`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/code.rs src/hook.rs tests/test_markdown_shield.rs
git commit -m "feat(shield): extend lexical tracker to shield markdown and knowledge-base prose"
```

---

### Task 5: Real-Time Entropy Shield & Zero-Trace Privacy [RPI: 87.8]

**Files:**
- Modify: `src/safety.rs`
- Modify: `src/hook.rs`
- Test: `tests/test_entropy_shield.rs`

**Interfaces:**
- Produces:
  ```rust
  pub fn token_entropy(token: &str) -> f64;
  pub fn is_high_entropy_secret(token: &str) -> bool;
  ```

- [ ] **Step 1: Write failing test for entropy detection**

Create `tests/test_entropy_shield.rs` asserting high-entropy tokens (API keys, Base64 secrets, passwords) trigger `is_high_entropy_secret`, whereas normal English and Thai words do not.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test test_entropy_shield`
Expected: FAIL

- [ ] **Step 3: Implement fast Shannon entropy calculation in `src/safety.rs`**

1. Calculate Shannon entropy over character frequencies in rolling word token.
2. If token entropy $\ge 3.8$ (or matching secret prefixes like `sk-`, `ghp_`, `AKIA`), immediately zeroize buffer and disable auto-learning for that token.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --test test_entropy_shield`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/safety.rs src/hook.rs tests/test_entropy_shield.rs
git commit -m "feat(safety): add zero-trace entropy shield to quarantine secrets and API tokens"
```

---

### Task 6: Fluent Settings UI Controls & Bilingual Localization

**Files:**
- Modify: `src/i18n.rs`
- Modify: `src/settings.rs`
- Test: `cargo test --test test_settings`

- [ ] **Step 1: Add localization strings in `src/i18n.rs`**

Add English and Thai strings for:
- `opt_auto_bracket`: "Auto-close brackets and quotes / ปิดคู่วงเล็บและเครื่องหมายคำพูดอัตโนมัติ"
- `opt_auto_bracket_desc`: "Automatically pairs (), [], {}, \"\", '' in general apps and skips over closing characters. Suppressed in code editors."
- `opt_buffer_reversal`: "Instant Sentence Reversal / ย้อนกลับประโยคทันที (Ctrl+Alt+Backspace)"

- [ ] **Step 2: Add UI Toggle controls in `src/settings.rs`**

Add toggle switches in the Ergonomics section under Fluent Settings.

- [ ] **Step 3: Verify build and test suite**

Run: `cargo test --bin righttype`
Expected: PASS

- [ ] **Step 4: Commit**

```bash
git add src/i18n.rs src/settings.rs
git commit -m "feat(ui): add auto-bracket and sentence reversal controls to Fluent settings"
```

---

### Task 7: Full System Verification, Latency Benchmark & Quality Audit

**Files:**
- Audit & Verification commands

- [ ] **Step 1: Run low-level hook latency benchmark**

Run: `cargo bench --bench policy_latency`
Expected: Mean latency strictly $\le 6.5\,\mu\text{s}$.

- [ ] **Step 2: Run zero-false-positive audit**

Run: `cargo run --example false_positive_audit -- --check`
Expected: 0 false positives.

- [ ] **Step 3: Run simulation audit across default and WinOS features**

Run: `cargo run --example sim_audit -- --check`
Expected: All simulation score floors held 100%.

- [ ] **Step 4: Run full workspace test suite**

Run: `cargo test --tests`
Run: `cargo test --features winos --tests`
Expected: All tests pass (0 failures).

- [ ] **Step 5: Commit and summarize milestone**

```bash
git commit --allow-empty -m "chore(milestone): verify Smart Auto-Bracket and RPI Tier-1 core quality gates"
```
