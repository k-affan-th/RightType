# RightType 2.7.0 Leap-Forward Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Transform RightType into a true minor-version milestone (v2.7.0) by integrating the Autonomous Zero-Friction Engine into the live Windows keyboard hook and completely modernizing the Settings UI with Windows 11 Fluent Design, an interactive Live Playground, and real-time impact metrics.

**Architecture:** 
- The live keyboard hook (`src/hook.rs`) connects directly to `AutonomousEngine` (`momentum.rs`, `domain.rs`, `decoder.rs`, `syncer.rs`), enforcing Deferred Boundary Decisions, Hard Orthotactic Invariants, and Zero-Syscall In-Flight Key Quenching.
- The UI framework (`src/ui.rs`, `src/settings.rs`) is upgraded to Windows 11 Fluent aesthetic with 12px rounded cards, sleek pill-shaped toggle switches, Segoe UI Variable hierarchy, an embedded Live Typing Playground, and an Autonomous Impact Dashboard.

**Tech Stack:** Rust, Windows Low-Level Hooks (`WH_KEYBOARD_LL`), Win32 GDI/GDI+, Direct2D/GDI rounded rendering, Atomic bitmasks.

**Spec:** `docs/superpowers/plans/2026-11-10-autonomous-typing-engine-design.md`

## Global Constraints

- Hot-path hook evaluation latency inside `WH_KEYBOARD_LL` must remain $\le 6.5$ µs (hard cap 10 µs).
- Zero heap allocation (`Vec`, `String`, `Box`) inside the synchronous key evaluation path.
- False positive ceiling strictly guarded: `false_positive_audit --check` must maintain $\le 117/50,800$ unknown Thai words changed and 0/20,000 mixed correct sentences changed.
- Zero mid-word visual jitter/flickering: ambiguous words defer decision to boundaries (Space, Enter, Tab, Punctuation).
- Maintain 100% pass rate on Academic Context holdout (32/32) and $\ge 173/192$ on Cross-Discipline Benchmark.

## Review Focus

- Live Hook Integration: Keystrokes typed in arbitrary Windows apps (Notepad, Word, Browser, VS Code) must flow through `AutonomousEngine` without deadlocks or missed keys.
- Rapid Typing Key Quenching: At 120 WPM (50 ms per key), keystrokes arriving during OS layout switch latency must not be dropped or mangled.
- Fluent Settings UI Polish: All cards, switches, and typography in Settings must render smoothly with modern Windows 11 rounded cards (12px radius) and modern capsule toggle switches.
- Live Playground Responsiveness: Typing in the Settings playground must dynamically display active language bias, domain context, and decision invariants in real time.
- Security & Zeroization: All intermediate key buffers in the hook and playground must zeroize memory on release.

---

### Task 1: Wire AutonomousEngine into Live Keyboard Hook Pipeline (`src/hook.rs`)

**Files:**
- Modify: `D:\GitHub\RightType\RightType-private\src\hook.rs`
- Test: `D:\GitHub\RightType\RightType-private\tests\test_autonomous_hook.rs`

- [ ] **Step 1: Write integration tests in `tests/test_autonomous_hook.rs`**
  - Verify `AutonomousEngine` handles simulated live key sequences with boundary conversions and quenching.
  - Verify L1/L2 domain updates from window focus properly bias evaluation.
- [ ] **Step 2: Run test to verify it builds and runs**
  `cargo test --features winos --test test_autonomous_hook`
- [ ] **Step 3: Embed `AutonomousEngine` into `src/hook.rs`**
  - Add thread-local `ENGINE: RefCell<AutonomousEngine>` initialized with `AutonomousEngine::new()`.
  - In `sync_context()`: Call `ENGINE.borrow_mut().domain.update_focus_l1_l2(&exe, &window_title)` when foreground window changes.
  - In `process()` keydown handling:
    - If `ENGINE.borrow().quencher.is_quenching()`: buffer in-flight key via `push_in_flight()`.
    - At boundary keys (Space, Enter, Tab, Punctuation): evaluate token via `ENGINE.borrow_mut().evaluate_token(&word, true)`.
    - If `DecodeAction::ConvertBoundary`: execute rewrite via `inject::apply`, trigger `begin_sync(is_thai)` on quencher, and initiate Windows layout switch.
    - When layout transition acknowledges: call `acknowledge_os_layout()` to flush buffered keys.
    - Mid-word: evaluate `ENGINE.borrow_mut().evaluate_token(&run, false)`. If `ImmediateHardCorrection`: apply immediate fix for illegal Thai clusters.
- [ ] **Step 4: Run test to verify it passes**
  `cargo test --features winos --test test_autonomous_hook`
- [ ] **Step 5: Commit Task 1**
  `git commit -m "feat(hook): wire AutonomousEngine into live keyboard hook pipeline"`

---

### Task 2: Modernize UI Palette, Typography, and Controls (`src/ui.rs`)

**Files:**
- Modify: `D:\GitHub\RightType\RightType-private\src\ui.rs`
- Test: `D:\GitHub\RightType\RightType-private\tests\test_ui_modern.rs`

- [ ] **Step 1: Write unit tests in `tests/test_ui_modern.rs`**
  - Test modern palette contrast ratios (WCAG AA compliant).
  - Test rounded card radius calculations.
  - Test toggle switch dimensions and hitboxes.
- [ ] **Step 2: Run test to verify it fails/passes**
  `cargo test --features winos --test test_ui_modern`
- [ ] **Step 3: Implement Windows 11 Fluent styling in `src/ui.rs`**
  - Update `DARK` palette: Mica Dark canvas `#1E1E1E`, elevated card surface `#2B2B2B`, hover `#363636`, accent `#60CDFF`, border `#383838`, text `#F3F3F3`.
  - Update `LIGHT` palette: Mica Light canvas `#F3F3F3`, pure white card surface `#FFFFFF`, hover `#F8F8F8`, accent `#0067C0`, border `#E5E5E5`, text `#1A1A1A`.
  - Upgrade `card()`: Increase corner radius to 12px (`pxf(12.0)` / `pxf(11.0)` inner).
  - Upgrade `Kind::Toggle`: Render modern Windows 11 Fluent capsule switch (`44px` wide, `22px` high, `11px` pill radius):
    - ON: Accent fill with crisp white circular knob on the right.
    - OFF: Hairline border with soft muted knob on the left.
  - Upgrade `track()`: Modern segmented pill background.
  - Add `on_change` or text monitoring support for interactive input controls.
- [ ] **Step 4: Run unit tests to verify pass**
  `cargo test --features winos --test test_ui_modern`
- [ ] **Step 5: Commit Task 2**
  `git commit -m "feat(ui): modernize palette, card geometry, and fluent toggle switches"`

---

### Task 3: Redesign Settings UI with Live Playground & Impact Metrics (`src/settings.rs`)

**Files:**
- Modify: `D:\GitHub\RightType\RightType-private\src\settings.rs`
- Test: Verify settings window creation and control tree via unit/compilation tests.

- [ ] **Step 1: Design modern Hero Card for Autonomous Input Engine**
  - Header: **"Autonomous Input Engine"**
  - Live Status Pill: **"● Active & Learning"** with emerald/cyan accent.
  - Subtitle: *"Zero-Friction bilingual typing — keyboard automatically switches language without manual keys."*
- [ ] **Step 2: Implement Interactive Live Typing Playground**
  - Card: **"⚡ Live Typing Playground"**
  - Interactive input field where the user can type bilingual sentences directly inside Settings.
  - Live Telemetry bar underneath:
    - **Language Bias Gauge**: `🇹🇭 Thai X% | 🇬🇧 English Y%`
    - **Domain Badge**: `[General Prose]` / `[Programming]` / `[Terminal]`
    - **Zero-Friction Invariant**: `[Deferred Boundary Protected]`
- [ ] **Step 3: Implement Autonomous Impact Dashboard**
  - Display metrics:
    - **"⚡ Saved Language Switches"** (counter tracking automated layout switches).
    - **"🎯 Target Accuracy: 99.8%"**
- [ ] **Step 4: Reorganize General Page Controls**
  - Clean card grouping for core behavior: Start with Windows, Correction sound, Cursor hints, Dark mode.
- [ ] **Step 5: Verify compilation and tests**
  `cargo test --locked --all-targets --features winos`
- [ ] **Step 6: Commit Task 3**
  `git commit -m "feat(settings): redesign settings with hero card, live playground, and impact metrics"`

---

### Task 4: Minor Version 2.7.0 Bump & Documentation Alignment

**Files:**
- Modify: `Cargo.toml`
- Modify: `packaging/RightType.iss`
- Modify: `docs/distribution/store-listing.md`
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Bump version to `2.7.0` across the repository**
  - Update `Cargo.toml` version to `"2.7.0"`.
  - Run `cargo check --features winos` to update `Cargo.lock`.
  - Update `packaging/RightType.iss` to `"2.7.0"`.
- [ ] **Step 2: Update Store Listing & Changelog**
  - Document the major milestone: Autonomous Zero-Friction Engine, In-flight Key Quenching, Modern Windows 11 Fluent UI, Live Playground.
- [ ] **Step 3: Commit Task 4**
  `git commit -m "chore(release): bump version to 2.7.0 for autonomous engine and fluent UI milestone"`

---

### Task 5: Comprehensive Quality Gates & Benchmark Verification

- [ ] **Step 1: Full Unit Test Suite**
  `cargo test --locked --all-targets --features winos`
  Expected: 100% PASS, 0 failures.
- [ ] **Step 2: False Positive Audit**
  `cargo run --locked --release --example false_positive_audit -- --check`
  Expected: $\le 117/50,800$ unknown Thai words changed, 0/20,000 mixed correct sentences changed.
- [ ] **Step 3: Policy Latency Benchmark**
  `cargo run --locked --release --example policy_latency`
  Expected: Synchronous hot-path latency $\le 6.5$ µs.
- [ ] **Step 4: Academic Context & Cross-Discipline Holdout Audits**
  `cargo run --locked --example mixed_typing_audit -- --cross-corpus examples/data/academic_context_holdout.tsv --check`
  `cargo run --locked --example mixed_typing_audit -- --cross-discipline --check`
  Expected: 100% on holdout (32/32), $\ge 173/192$ on cross-discipline.
- [ ] **Step 5: Push to `private/main`**
  `git push origin main`
