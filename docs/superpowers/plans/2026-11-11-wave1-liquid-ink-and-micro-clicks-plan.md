# Wave 1 (Fluid Liquid-Ink & Psychoacoustic Micro-Click) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement Wave 1 of the RightType NextGen WOW Innovations: Fluid Liquid-Ink Glyph Morphing (DirectComposition/Direct2D hardware-accelerated overlay masking backspace flicker) and Psychoacoustic Micro-Click (WASAPI sub-millisecond tactile haptic audio feedback) with zero hook hot-path overhead.

**Architecture:** A lock-free event channel dispatches correction events from the low-level keyboard hook (`WH_KEYBOARD_LL`) to two dedicated background worker subsystems: `LiquidInk` (DirectComposition click-through overlay window rendering DirectWrite cross-faded glyph morphs over the active caret) and `AudioEngine` (WASAPI low-latency PCM mixer triggering sub-millisecond tactile acoustic micro-clicks). Both subsystems operate with zero dynamic heap allocations in hot paths and are strictly opt-in via Fluent Settings.

**Tech Stack:** Rust 2021, Windows Win32 API (`windows-rs`), DirectComposition, Direct2D, DirectWrite, WASAPI (`IAudioClient3`), Native Windows GUI (`nwg`).

**Spec:** `docs/superpowers/specs/2026-11-11-righttype-nextgen-wow-innovations-design.md`

---

## Global Constraints

1. **Hook Latency Ceiling**: Hook hot path callback must never exceed $6.5\,\mu\text{s}$ average ($99\text{th}$ percentile $< 15\,\mu\text{s}$). Hook-to-worker dispatch must be non-blocking and allocate zero heap memory.
2. **Zero-Trace Privacy & Entropy Quarantine**: Never render or vocalize secrets, passwords, or entropy-quarantined tokens ($\ge 3.8$ bits/char).
3. **Strict Opt-In UI Guard**: Both features default to disabled (`liquid_ink: false`, `audio_click: false`).
4. **Hardware Acceleration Fallback**: If DirectComposition is unavailable (e.g. Remote Desktop RDP, VM, or battery saver), fail gracefully to no-op without crashing or artifacting.
5. **No Public Upstream Pushing**: Operate strictly within `RightType-private` on branch `main`.

---

## Review Focus

1. **Target App Caret Moves or Vanishes Mid-Morph**: If the user clicks elsewhere or moves the caret while a 65ms morph animation is in flight, the overlay must immediately hide and cancel rendering without leaving ghost artifacts on the screen.
2. **Audio Device Disconnected / Unplugged**: If the default audio endpoint changes or headphones are unplugged, the WASAPI mixer must silently drop triggers without blocking or error-panicking.
3. **Password / Secret Typing**: If the active input field is classified as a password box or the word exceeds the Shannon entropy threshold ($\ge 3.8$ bits/char), Liquid-Ink must NOT display the plaintext glyphs and Audio must play the muted quarantine click.
4. **Rapid Consecutive Burst Corrections**: If the user types fast and triggers 2-3 corrections within 30ms, the morph queue must atomically collapse to the latest target state instead of building up a visual backlog.
5. **DPI Scaling & Multi-Monitor Caret Offsets**: Caret coordinates obtained from `atcaret.rs` across high-DPI monitors (125%, 150%, 200%) must properly transform into physical screen pixels for DirectComposition visual placement.

---

## Tasks

### Task 1: Psychoacoustic Micro-Click Engine (`src/audio.rs`)

**Files:**
- Create: `src/audio.rs`
- Modify: `src/lib.rs`
- Test: `tests/test_audio.rs`

**Interfaces:**
- Consumes: None (pure low-level audio engine)
- Produces:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum FeedbackSound {
      Correction,
      LanguageSwitch,
      SecretQuarantine,
  }
  pub fn init();
  pub fn play(sound: FeedbackSound);
  pub fn shutdown();
  ```

- [x] **Step 1: Write the failing test**
Create `tests/test_audio.rs` verifying waveform bounds (16-bit 48kHz mono PCM), sound bank generation, and non-blocking playback dispatch without panic.

- [x] **Step 2: Run test to verify it fails**
Run: `cargo test --test test_audio`
Expected: FAIL with "unresolved import `righttype::audio`"

- [x] **Step 3: Implement `src/audio.rs`**
Implement static synthesis for 3 tactile micro-transients:
- `Correction`: 4.2ms exponential decay pulse at 2.8kHz with subtle white noise onset.
- `LanguageSwitch`: 3.5ms low-frequency resonant thud at 850Hz.
- `SecretQuarantine`: Muted 2.0ms high-pitch tick at 4.2kHz.
Implement WASAPI / waveOut worker loop with an atomic ring buffer.

- [x] **Step 4: Run test to verify it passes**
Run: `cargo test --test test_audio`
Expected: PASS

- [x] **Step 5: Commit**
```bash
git add src/audio.rs src/lib.rs tests/test_audio.rs
git commit -m "feat(audio): implement psychoacoustic micro-click WASAPI engine"
```

---

### Task 2: DirectComposition & Caret Overlay Window Scaffold (`src/liquid_ink.rs`)

**Files:**
- Create: `src/liquid_ink.rs`
- Modify: `src/lib.rs`
- Test: `tests/test_liquid_ink.rs`

**Interfaces:**
- Consumes: `src/atcaret.rs` (Caret coordinate resolution)
- Produces:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq)]
  pub struct MorphMetrics {
      pub caret_x: i32,
      pub caret_y: i32,
      pub line_height: f32,
  }
  pub struct LiquidInkController;
  impl LiquidInkController {
      pub fn new() -> Option<Self>;
      pub fn trigger_morph(&self, old_text: &str, new_text: &str, metrics: MorphMetrics);
      pub fn cancel(&self);
  }
  ```

- [x] **Step 1: Write the failing test**
Create `tests/test_liquid_ink.rs` testing window creation flags (`WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT`), screen bounds clamping, and morph cancellation on caret jump.

- [x] **Step 2: Run test to verify it fails**
Run: `cargo test --test test_liquid_ink`
Expected: FAIL with "unresolved import `righttype::liquid_ink`"

- [x] **Step 3: Implement DirectComposition scaffold in `src/liquid_ink.rs`**
Implement hidden top-level layered window with DirectComposition device and visual root. Implement `trigger_morph` and `cancel` state management.

- [x] **Step 4: Run test to verify it passes**
Run: `cargo test --test test_liquid_ink`
Expected: PASS

- [x] **Step 5: Commit**
```bash
git add src/liquid_ink.rs src/lib.rs tests/test_liquid_ink.rs
git commit -m "feat(render): scaffold DirectComposition Caret overlay for Liquid-Ink"
```

---

### Task 3: DirectWrite Morphing & Bezier Cross-Fade Pipeline (`src/liquid_ink.rs`)

**Files:**
- Modify: `src/liquid_ink.rs`
- Test: `tests/test_liquid_ink.rs`

**Interfaces:**
- Consumes: Direct2D / DirectWrite factory interfaces
- Produces:
  ```rust
  pub fn render_morph_frame(
      d2d_context: &ID2D1DeviceContext,
      progress: f32, // 0.0 to 1.0
      old_text: &str,
      new_text: &str,
      metrics: MorphMetrics,
  ) -> windows::core::Result<()>;
  ```

- [ ] **Step 1: Write the failing test**
Add unit tests verifying cubic Bezier ease-out interpolation curve values:
$t=0.0 \to \text{opacity}=0.0$, $t=0.5 \to \text{opacity}=0.8$, $t=1.0 \to \text{opacity}=1.0$; and verifying that glyph bounds correctly clip within monitor geometry.

- [ ] **Step 2: Run test to verify it fails**
Run: `cargo test --test test_liquid_ink`
Expected: FAIL with missing `render_morph_frame` or curve assertion failure.

- [ ] **Step 3: Implement DirectWrite text layout & 65ms cross-fade animation**
Implement dual-visual rendering:
- Old glyphs fade out with slight 2px vertical drift.
- New glyphs slide in with smooth cubic ease.
- Auto-completes in 65ms, flushing with `DwmFlush`.

- [ ] **Step 4: Run test to verify it passes**
Run: `cargo test --test test_liquid_ink`
Expected: PASS

- [ ] **Step 5: Commit**
```bash
git add src/liquid_ink.rs tests/test_liquid_ink.rs
git commit -m "feat(render): implement DirectWrite 65ms cross-fade glyph morphing"
```

---

### Task 4: Low-Latency Hook Event Dispatch & Hook Hot-Path Wiring (`src/hook.rs`, `src/config.rs`)

**Files:**
- Modify: `src/config.rs` (add `enable_liquid_ink`, `enable_audio_click`)
- Modify: `src/hook.rs` (post non-blocking events on correction and language flip)
- Test: `tests/test_wave1_hook_integration.rs`

**Interfaces:**
- Consumes: `src/audio::play`, `src/liquid_ink::trigger_morph`
- Produces: Zero-allocation hook dispatch channels

- [ ] **Step 1: Write the failing test**
Create `tests/test_wave1_hook_integration.rs` simulating correction dispatch and verifying that hook execution takes under $6.5\,\mu\text{s}$ with both features active.

- [ ] **Step 2: Run test to verify it fails**
Run: `cargo test --test test_wave1_hook_integration`
Expected: FAIL with unknown config fields or missing hook dispatches.

- [ ] **Step 3: Wire config and non-blocking channels in `src/config.rs` and `src/hook.rs`**
Add config flags:
```rust
pub enable_liquid_ink: bool, // default: false
pub enable_audio_click: bool, // default: false
```
In `src/hook.rs`, when a layout correction fires or CapsLock peeks, send an atomic event message to background workers. Ensure zero heap allocation in the hook hot path.

- [ ] **Step 4: Run test to verify it passes**
Run: `cargo test --test test_wave1_hook_integration`
Expected: PASS

- [ ] **Step 5: Commit**
```bash
git add src/config.rs src/hook.rs tests/test_wave1_hook_integration.rs
git commit -m "feat(hook): wire non-blocking Liquid-Ink and audio dispatch into hot path"
```

---

### Task 5: Fluent Settings UI Controls & Bilingual Localization (`src/settings.rs`, `src/i18n.rs`)

**Files:**
- Modify: `src/settings.rs`
- Modify: `src/i18n.rs`
- Test: `tests/test_settings_wave1.rs`

**Interfaces:**
- Consumes: `Config::enable_liquid_ink`, `Config::enable_audio_click`
- Produces: Fluent UI toggles with Thai/English localization

- [ ] **Step 1: Write the failing test**
Create `tests/test_settings_wave1.rs` verifying that settings serialization preserves `enable_liquid_ink` and `enable_audio_click` and that all `T::*` keys resolve in both Thai and English.

- [ ] **Step 2: Run test to verify it fails**
Run: `cargo test --test test_settings_wave1`
Expected: FAIL with missing localization keys.

- [ ] **Step 3: Implement Fluent toggles and translation strings**
In `src/i18n.rs`, add:
- `OptLiquidInk`: "Fluid Liquid-Ink glyph morphing", "ภาพเคลื่อนไหว Liquid-Ink ปรับตัวอักษรไหลลื่น"
- `OptAudioClick`: "Tactile psychoacoustic micro-click", "เสียงตอบสนองสัมผัส Micro-Click ความหน่วงต่ำ"
In `src/settings.rs`, add modern toggle switches under the sensory configuration card.

- [ ] **Step 4: Run test to verify it passes**
Run: `cargo test --test test_settings_wave1`
Expected: PASS

- [ ] **Step 5: Commit**
```bash
git add src/settings.rs src/i18n.rs tests/test_settings_wave1.rs
git commit -m "feat(ui): add Liquid-Ink and Micro-Click toggles to Fluent settings"
```

---

### Task 6: Comprehensive Quality Gates Audit & Invariant Enforcement

**Files:**
- Modify: `examples/adversarial_reality_audit.rs`
- Modify: `examples/policy_latency.rs`

- [ ] **Step 1: Run policy latency benchmark**
Run: `cargo run --example policy_latency --release`
Verify that hook hot-path average latency remains $\le 6.5\,\mu\text{s}$.

- [ ] **Step 2: Run adversarial reality audit**
Run: `cargo run --example adversarial_reality_audit`
Verify that all 38+ stress tests pass 100%.

- [ ] **Step 3: Run full integration and unit test suite**
Run: `cargo test --tests`
Verify 0 failures and 0 warnings.

- [ ] **Step 4: Commit quality gate verification evidence**
```bash
git commit --allow-empty -m "chore(milestone): verify Wave 1 quality gates, 0 FP, and hook latency <= 6.5us"
```
