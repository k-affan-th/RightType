# Deterministic Grammar and Orthographic Invariant Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement a hardened, deterministic grammar and Thai orthographic barrier in `src/policy.rs` to achieve 100% resolution on academic/scientific holdout cases (`N = 0007`, `q < 0.05,`, `p = 2`) while strictly keeping false positives below the 120/50,800 limit.

**Architecture:** Replace ad-hoc variable checks in `statistical_expression` with a typed zero-allocation AST parser and two-tier orthographic barrier. Group 1 identifiers (impossible Thai marks like `q`, `N`, `n`) convert with high confidence; Group 2 identifiers (ambiguous consonants like `p`, `r`, `d`) are guarded by requiring operator and numeric tokens to be typed on the Thai keymap. Expand curated multi-word academic compounds and preserve exact fallback and undo mechanisms.

**Tech Stack:** Rust (core zero-allocation engine), Windows hook infrastructure (`winos` feature), custom test runners (`mixed_typing_audit`, `false_positive_audit`, `policy_latency`).

**Spec:** `docs/superpowers/plans/2026-11-09-deterministic-grammar-and-orthography-design.md`

## Global Constraints

- Must compile cleanly with `cargo test --locked --all-targets --features winos` with 0 failures.
- `false_positive_audit --check` on release build must remain $\le 120/50,800$ unknown Thai words changed and 0/20,000 mixed correct sentences changed.
- `policy_latency` contextual boundary policy must maintain an average execution time $\le 6.5$ µs (hard budget $\le 10$ µs).
- Preserve exact casing, leading zeros (`0007`), trailing punctuation (`,`, `.`, `;`), and enclosing parentheses (`(p < 0.05)`).
- Preserve all existing fallback, Undo, and SendInput behaviors in `src/hook.rs`, `src/inject.rs`, and `src/recent.rs`.

## Review Focus

- Input `บันทึกรหัส N = 0007 ตามฉลากเดิม` (`ctx-14`): must convert to `N = 0007` preserving uppercase `N` and all leading zeros.
- Input `ตัวแปร q < 0.05, ส่วนค่า p = 2 ตามฉลาก` (`ctx-15`): must convert `q < 0.05,` (preserving trailing comma) and `p = 2` (integer value).
- Input `(p < 0.05)`: must convert inside parentheses without dropping or corrupting delimiters.
- Input `ร = 5` or `ก = 1` (Thai textbook variables with standard English `=` and digits): must NOT convert to `i = 5` or `d = 1`.
- Input Thai dictionary word `กด = 1` (where `กด` keys match `"df"`): must NOT convert to `df = 1`.

---

### Task 1: Grammar Parser & Delimiter Extraction for Scientific Expressions

**Files:**
- Modify: `D:\GitHub\RightType\RightType-private\src\policy.rs:835-871`
- Test: `D:\GitHub\RightType\RightType-private\src\policy.rs:873-900`

**Interfaces:**
- Consumes: `en_to_th`, `th_to_en` from `crate::layout`, `Dictionary` from `crate::dict`
- Produces: `statistical_expression(older: &str, previous: &str, current: &str, th: &Dictionary) -> Option<Zeroizing<String>>`

- [ ] **Step 1: Write failing unit tests for extended notations**

In `src/policy.rs`, add tests for `q < 0.05`, `N = 0007`, `p = 2`, `q < 0.05,`, and `(p < 0.05)`:

```rust
#[test]
fn contextual_reading_recognizes_extended_scientific_expressions() {
    let th = crate::dict::thai();
    // Test q < 0.05 from Thai keys "ๆ", "ฒ", "จใจถ"
    let edit = contextual_reading([Some("ฒ"), Some("ๆ")], "จใจถ", th);
    assert!(edit.is_some(), "Should recognize q < 0.05");
    assert_eq!(*edit.unwrap().after, "q < 0.05");

    // Test N = 0007 from Thai keys "์", "ช", "จจจง"
    let edit = contextual_reading([Some("ช"), Some("์")], "จจจง", th);
    assert!(edit.is_some(), "Should recognize N = 0007");
    assert_eq!(*edit.unwrap().after, "N = 0007");

    // Test p = 2 from Thai keys "ย", "ช", "/"
    let edit = contextual_reading([Some("ช"), Some("ย")], "/", th);
    assert!(edit.is_some(), "Should recognize p = 2");
    assert_eq!(*edit.unwrap().after, "p = 2");

    // Test with trailing comma: "จใจถม" -> "0.05,"
    let edit = contextual_reading([Some("ฒ"), Some("ๆ")], "จใจถม", th);
    assert!(edit.is_some(), "Should recognize q < 0.05, with comma");
    assert_eq!(*edit.unwrap().after, "q < 0.05,");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo test contextual_reading_recognizes_extended_scientific_expressions"`
Expected: FAIL (assertion failed: `edit.is_some()`)

- [ ] **Step 3: Implement delimiter stripping and hardened `statistical_expression` parser**

In `src/policy.rs`:
1. Parse `older` for open delimiter `(`, `[` and extract raw identifier.
2. Check identifier against Group 1 (Impossible Thai marks: `q`, `n`, `N`, `F`, `t`, `w`, `y`, `u`, `b`, `c`, `k`, `h`, `j`, `R^2`, `chi^2`, `P-04`), Group 2 (Guarded consonants: `p`, `d`, `r`, `i`, `l`, `m`, `x`, `v`, `s`), or Standard Abbreviations (`df`, `CI`, `SE`, `SD`, `OR`, `RR`, `AUC`, `AIC`, `BIC`, `pH`).
3. Check operator against valid relational operators (`=`, `<`, `>`, `<=`, `>=`, `==`, `!=`).
4. Parse value for optional trailing punctuation (`,`, `.`, `;`, `)`, `]`).
5. Validate numeric format: integer (preserving leading zeros), float, or scientific notation.

- [ ] **Step 4: Run test to verify it passes**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo test contextual_reading_recognizes_extended_scientific_expressions"`
Expected: PASS

- [ ] **Step 5: Commit**

```powershell
git -C D:\GitHub\RightType\RightType-private add src/policy.rs
git -C D:\GitHub\RightType\RightType-private commit -m "feat(policy): implement hardened scientific expression parser with delimiter support"
```

---

### Task 2: Orthographic Barrier & Thai Consonant Guardrail

**Files:**
- Modify: `D:\GitHub\RightType\RightType-private\src\policy.rs:835-871`
- Test: `D:\GitHub\RightType\RightType-private\src\policy.rs:873-900`

**Interfaces:**
- Consumes: `Dictionary` from `crate::dict`, `th_to_en`, `en_to_th` from `crate::layout`
- Produces: Guard condition in `statistical_expression` preventing Thai variable and dictionary word corruption.

- [ ] **Step 1: Write failing negative tests for Thai variables and dictionary collisions**

In `src/policy.rs`, add tests ensuring Thai variables (`ร = 5`, `ก = 1`, `กด = 1`) are protected:

```rust
#[test]
fn contextual_reading_protects_thai_consonant_variables_and_dictionary_words() {
    let th = crate::dict::thai();
    // Thai "ร = 5" where "=" and "5" are typed on English layout: must NOT turn into "i = 5"
    assert!(contextual_reading([Some("="), Some("ร")], "5", th).is_none());

    // Thai "ก = 1" where "=" and "1" are English: must NOT turn into "d = 1"
    assert!(contextual_reading([Some("="), Some("ก")], "1", th).is_none());

    // Thai word "กด = 1" where "กด" is a Thai word in dictionary: must NOT turn into "df = 1"
    assert!(contextual_reading([Some("="), Some("กด")], "1", th).is_none());

    // Thai phrase with "หก"
    assert!(contextual_reading([Some("หก"), None], "กลุ่ม", th).is_none());
}
```

- [ ] **Step 2: Run test to verify behavior**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo test contextual_reading_protects_thai_consonant_variables"`
Expected: Verify whether any guardrail fails or passes.

- [ ] **Step 3: Implement Guard logic in `statistical_expression`**

1. If identifier falls into Group 2 (Ambiguous Consonants: `p`, `d`, `r`, `i`, `l`, `m`, `x`, `v`, `s`), enforce that the operator token and value token MUST be typed on the Thai keyboard layout (e.g. `raw_operator == en_to_th(op)` or `raw_value != en_value`).
2. If identifier matches a standalone word in `th` dictionary (e.g. `กด`), reject conversion immediately.

- [ ] **Step 4: Run all policy unit tests to verify they pass**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo test policy::tests"`
Expected: PASS

- [ ] **Step 5: Commit**

```powershell
git -C D:\GitHub\RightType\RightType-private add src/policy.rs
git -C D:\GitHub\RightType\RightType-private commit -m "feat(policy): guard ambiguous consonants and Thai dictionary words against false auto-conversion"
```

---

### Task 3: Curated Academic Multi-Word Lexicon Expansion

**Files:**
- Modify: `D:\GitHub\RightType\RightType-private\src\policy.rs:787-809`
- Test: `D:\GitHub\RightType\RightType-private\src\policy.rs:873-900`

**Interfaces:**
- Consumes: Curated cross-discipline 2-word phrase list
- Produces: `contextual_reading` phrase flank matching for expanded academic terminology.

- [ ] **Step 1: Write failing unit test for academic multi-word phrases**

```rust
#[test]
fn contextual_reading_handles_curated_academic_phrases() {
    let th = crate::dict::thai();
    // Test "social class" from Thai keys "หรสรฟส" + "แสฟหห"
    let edit = contextual_reading([Some("หรสรฟส"), None], "แสฟหห", th);
    assert!(edit.is_some());
    assert_eq!(*edit.unwrap().after, "social class");

    // Test "sample size"
    let edit = contextual_reading([Some("หฟทยสำ"), None], "หรผำ", th);
    assert!(edit.is_some());
    assert_eq!(*edit.unwrap().after, "sample size");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo test contextual_reading_handles_curated_academic_phrases"`
Expected: FAIL

- [ ] **Step 3: Update curated academic phrases in `src/policy.rs`**

Add the curated set:
```rust
("focus", "group"),
("purposive", "sampling"),
("social", "capital"),
("social", "class"),
("sample", "size"),
("real", "wage"),
("cash", "flow"),
("supply", "chain"),
("human", "capital"),
("prima", "facie"),
("Western", "blot"),
("stare", "decisis"),
("obiter", "dictum"),
("ratio", "decidendi"),
("in", "vitro"),
("in", "vivo"),
```

- [ ] **Step 4: Run test to verify it passes**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo test contextual_reading_handles_curated_academic_phrases"`
Expected: PASS

- [ ] **Step 5: Commit**

```powershell
git -C D:\GitHub\RightType\RightType-private add src/policy.rs
git -C D:\GitHub\RightType\RightType-private commit -m "feat(policy): expand curated cross-discipline academic multi-word lexicon"
```

---

### Task 4: Comprehensive Audit Verification & Quality Gates

**Files:**
- Verify: `examples/data/academic_context_holdout.tsv`
- Verify: `examples/data/academic_cross_discipline.tsv`
- Verify: `examples/false_positive_audit.rs`
- Verify: `examples/policy_latency.rs`

- [ ] **Step 1: Run full unit & integration test suite**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo test --locked --all-targets --features winos"`
Expected: 438+ passed, 0 failed.

- [ ] **Step 2: Run academic context holdout audit**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo run --locked --example mixed_typing_audit -- --cross-corpus examples/data/academic_context_holdout.tsv --check"`
Expected: **32/32 (100%)** PASS (exit code 0). `ctx-14` and `ctx-15` must pass on both auto-th and auto-en.

- [ ] **Step 3: Run original cross-discipline audit**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo run --locked --example mixed_typing_audit -- --cross-discipline --check"`
Expected: $\ge 173/192$ PASS (0 regressions).

- [ ] **Step 4: Run release false-positive audit**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo run --locked --release --example false_positive_audit -- --check"`
Expected: PASS ($\le 120/50,800$ unknown Thai words changed, 0/20,000 correct mixed sentences changed).

- [ ] **Step 5: Run policy latency benchmark**

Run: `pwsh -Command "Set-Location D:\GitHub\RightType\RightType-private; cargo run --locked --release --example policy_latency"`
Expected: Average contextual boundary policy $\le 6.5$ µs.

- [ ] **Step 6: Update documentation and commit final verification**

Update `docs/superpowers/plans/2026-11-09-beta6-quality-gates.md` and `docs/superpowers/plans/2026-11-09-antigravity-handoff.md` with new 100% holdout benchmark results.
```powershell
git -C D:\GitHub\RightType\RightType-private add docs/
git -C D:\GitHub\RightType\RightType-private commit -m "docs: record 100% academic context holdout verification and release gate audit"
```
