# Language-Switch Settings and CapsLock Key Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** CapsLock tap-to-switch-language becomes reliable (no rollover/stuck-state/password-field bugs), its mode and hold time are set from Settings, and Settings shows (and can fix, with consent) Windows' own switch key.

**Architecture:** A new OS-free `capskey` module in the library holds a tested state machine (Idle / Down / Chorded / HoldFired) and the `CapsMode` enum. `hook.rs` drives it: key events in, an `Action` out, performed with the existing `activate_layout` / `inject`. A one-shot timer fires the hold. Config replaces the old bool with `caps_mode` + `caps_hold_ms` (old files migrate). Settings gets a "Switching language" card built from the existing three-choice row.

**Tech Stack:** Rust (lib + `winos` Windows binary), `windows` crate 0.58, serde/toml in the binary only, Python e2e harness (`e2e/lib.py`, pywinauto).

**Spec:** `docs/superpowers/specs/2026-10-31-language-switch-settings-design.md`

## Global Constraints

- `capskey` stays OS-free (no `windows` crate, no serde): config converts `CapsMode` through `name()` / `from_name()`.
- `caps_mode` values on disk: `"off"` (default, not written), `"tap"`, `"disabled"`. `caps_hold_ms`: clamp to `300..=1000`, default `500`, not written when default.
- Old `capslock_switches_language`: `true` → `tap`, `false` → `off`; the new key wins when both exist; the old key is read but never written.
- Existing Caps hotkeys (Ctrl, Ctrl+Shift, Ctrl+Alt, Alt + CapsLock; Panic = Ctrl+Alt+CapsLock) keep running before the Caps machine.
- Caps is plain CapsLock (machine bypassed) when RightType is disabled, in a blocklisted/sensitive app, in full-screen/game contexts, and in apps whose per-app mode is off. Password fields are NOT bypassed.
- Modifier keys never count as "another key" for rollover.
- Every new user-visible string has English and Thai text in `src/i18n.rs`.
- The Windows switch-key registry write is per machine, needs explicit confirmation, and is never synced (`Shared` in `src/config.rs` must not carry it).
- No version bump; notes go under `## [Unreleased]` in `CHANGELOG.md` (`tests/release_metadata.rs` ties versions together).
- Must pass: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo clippy --features winos --all-targets -- -D warnings`, `cargo test --all-targets`, `cargo test --features winos --all-targets`.
- Spec deviation, decided here: the hold-time control is a three-choice row (0.3 s / 0.5 s / 0.8 s) reusing the existing `guard_row` pattern instead of a slider; the stored value still accepts any 300–1000. The `CapsDisabled` mode label is "CapsLock off".

## Review Focus

- Tap Caps in a password field → language switches, no capital letters typed.
- Caps down in a window that never delivers the release (UAC/RDP), then a later tap → still switches (stale state reset), never toggles real CapsLock.
- Hold completes (timer fired and toggled CapsLock), then release → no second toggle.
- Fast `Caps` + letter → exactly one letter, in the new layout, and no stray letter in the old one.
- Old config `capslock_switches_language = true` loads as tap mode; `caps_hold_ms = 5` / `99999` loads clamped, not as an error.
- `Ctrl+CapsLock` (cycle mode) and `Ctrl+Alt+CapsLock` (RightType off/on) still work while tap mode is on.

---

### Task 1: `capskey` state machine and `CapsMode`

**Files:**
- Create: `src/capskey.rs`
- Modify: `src/lib.rs` (add `pub mod capskey;` in alphabetical position and a one-line entry in the module doc list)
- Test: inline `#[cfg(test)] mod tests` in `src/capskey.rs` (pattern: `src/summon.rs:123`)

**Interfaces:**
- Produces:
  - `pub enum CapsMode { Off, TapSwitches, CapsDisabled }` (`Clone, Copy, PartialEq, Eq, Debug, Default` = `Off`); `pub fn name(self) -> &'static str` (`"off" | "tap" | "disabled"`); `pub fn from_name(s: &str) -> Option<CapsMode>`.
  - `pub const HOLD_MIN_MS: u32 = 300; HOLD_MAX_MS: u32 = 1000; HOLD_DEFAULT_MS: u32 = 500;` and `pub fn clamp_hold_ms(ms: u32) -> u32`.
  - `pub enum Action { None, Switch, ToggleCapsLock, SwitchThenReplay }` (`Clone, Copy, PartialEq, Eq, Debug`).
  - `pub struct CapsKey` with `new(hold_ms: u32) -> CapsKey`, `set_hold_ms(&mut self, ms: u32)`, `caps_down(&mut self, now: Instant, repeat: bool) -> Action`, `caps_up(&mut self, now: Instant) -> Action`, `other_key_down(&mut self, now: Instant) -> Action`, `hold_elapsed(&mut self, now: Instant) -> Action`, `focus_changed(&mut self)`, `is_pressed(&self) -> bool`, `hold(&self) -> Duration`.

- [ ] **Step 1: Write the failing tests** in `src/capskey.rs` (with an empty `CapsKey` stub so it compiles). Names and assertions, `t0` an `Instant`, `ms(n)` = `Duration::from_millis(n)`, machine built with `CapsKey::new(500)`:
  - `tap_before_hold_switches`: `caps_down(t0,false)==None`; `caps_up(t0+ms(100))==Switch`; `is_pressed()` false afterwards.
  - `hold_timer_toggles_once_then_release_is_silent`: down; `hold_elapsed(t0+ms(500))==ToggleCapsLock`; `caps_up(t0+ms(700))==None`.
  - `release_after_hold_without_timer_toggles_once`: down; `caps_up(t0+ms(600))==ToggleCapsLock`.
  - `late_timer_after_release_is_ignored`: down; `caps_up(t0+ms(100))==Switch`; `hold_elapsed(t0+ms(500))==None`.
  - `other_key_while_down_switches_and_replays`: down; `other_key_down(t0+ms(50))==SwitchThenReplay`; a second `other_key_down` → `None`; `caps_up` → `None`; `hold_elapsed` while chorded → `None`.
  - `other_key_when_idle_is_none`.
  - `repeat_down_is_swallowed_without_resetting`: down; `caps_down(t0+ms(40), true)==None`; `caps_up(t0+ms(100))==Switch` (timestamp unchanged).
  - `fresh_down_after_stale_state_resets`: down at `t0`, never released; `caps_down(t0+ms(5000), false)==None`; `caps_up(t0+ms(5100))==Switch` (not a hold).
  - `repeat_down_while_idle_is_none_and_stays_idle`: `caps_down(t0, true)==None`; `is_pressed()` false.
  - `focus_changed_returns_to_idle`: down; `focus_changed()`; `caps_up(t0+ms(10))==None`.
  - `hold_is_clamped`: `new(5).hold()==ms(300)`, `new(99999).hold()==ms(1000)`; `clamp_hold_ms(500)==500`.
  - `mode_names_round_trip`: every `CapsMode` survives `from_name(name())`; `from_name("x")==None`.
- [ ] **Step 2: Run to verify failure:** `cargo test --lib capskey` → FAIL (stub returns wrong values / not defined).
- [ ] **Step 3: Implement** the signatures above in `src/capskey.rs`. State is `Idle | Down | Chorded | HoldFired`, each non-idle state remembering `since: Instant`. A non-repeat `caps_down` in any non-Idle state restarts from `Down` at `now` (stale reset); a repeat `caps_down` never changes state; a state older than `hold + 1 s` counts as stale for repeats too (treated like a fresh press). `caps_up` in `Down` returns `ToggleCapsLock` when `now - since >= hold`, else `Switch` (fallback for a missed timer). Document the transition table from the spec in the module header.
- [ ] **Step 4: Run to verify pass:** `cargo test --lib capskey` → all PASS. Also `cargo clippy --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit**

```bash
git add src/capskey.rs src/lib.rs
git commit -m "feat(capskey): tested state machine for CapsLock tap, hold and rollover"
```

---

### Task 2: Config, hook state and palette plumbing

**Files:**
- Modify: `src/config.rs` (fields near `:69`, default `:209`, apply `:278`, `Shared` `:378-415`, capture `:557`, tests module `:647`)
- Modify: `src/hook.rs` (replace `CAPS_SWITCHES` bool API at `:166-181`)
- Modify: `src/palette.rs` (`:1086`, `:1642`)
- Test: `src/config.rs` `#[cfg(test)]`

**Interfaces:**
- Consumes: `righttype::capskey::{CapsMode, clamp_hold_ms, HOLD_DEFAULT_MS}`.
- Produces in `hook.rs`: `pub fn caps_mode() -> CapsMode`, `pub fn set_caps_mode(m: CapsMode)`, `pub fn caps_hold_ms() -> u32`, `pub fn set_caps_hold_ms(ms: u32)` (clamps, also calls `set_hold_ms` on the machine in Task 3). `caps_switches_language()` / `set_caps_switches_language()` are removed; every caller is updated.
- Config fields: `caps_mode: Option<String>` (name form) and `caps_hold_ms: Option<u32>`; legacy `capslock_switches_language: Option<bool>` is `#[serde(skip_serializing)]`. A `Config::caps_mode_effective(&self) -> CapsMode` applies the migration rule.

- [ ] **Step 1: Write failing tests** in `src/config.rs`:
  - `legacy_capslock_true_loads_as_tap`, `legacy_capslock_false_loads_as_off`, `new_caps_mode_wins_over_legacy` (`capslock_switches_language = true` + `caps_mode = "off"` → `Off`), `unknown_caps_mode_name_falls_back_to_off`, `caps_hold_ms_is_clamped` (`5` → 300, `99999` → 1000, absent → 500), `defaults_do_not_write_caps_keys` (serialising a default config contains neither `caps_mode` nor `caps_hold_ms` nor `capslock_switches_language`), `caps_mode_round_trips_through_shared_sync` (Shared carries `caps_mode`, `caps_hold_ms`).
- [ ] **Step 2: Run:** `cargo test --features winos config::` → FAIL.
- [ ] **Step 3: Implement** the config fields, migration, `Shared` fields (`#[serde(default)]`; keep reading the old `capslock_switches_language` there too), `apply()` calling `hook::set_caps_mode(cfg.caps_mode_effective())` and `hook::set_caps_hold_ms(...)`, and capture from `hook::caps_mode()`/`caps_hold_ms()`. In `hook.rs` replace the bool with `AtomicU8` (mode) and `AtomicU32` (hold). In `palette.rs` the `CapsSwitch` command toggles `Off ↔ TapSwitches`, its checked state is `caps_mode() != Off`; toast strings unchanged. Update the one `matches` in `src/notice.rs:264` only if a string key changes (it does not).
- [ ] **Step 4: Run:** `cargo test --features winos --all-targets` → PASS; `cargo clippy --features winos --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit**

```bash
git add src/config.rs src/hook.rs src/palette.rs
git commit -m "feat(config): caps_mode and caps_hold_ms, migrated from the old CapsLock switch"
```

---

### Task 3: Drive the machine from the hook (rollover, stale state, guard order, hold timer)

**Files:**
- Modify: `src/hook.rs` (`CAPS_DOWN_AT`/`caps_released` at `:166-205`; key-up at `:2438-2442`; Caps branch at `:2902-2914`; guard block `:2704-2734`; early key-down path near `:2447`; focus change via `crate::focus::generation()`)
- Modify: `src/inject.rs` (add `pub unsafe fn replay_key(vk: u16)`, next to `toggle_capslock` at `:319`)
- Create: `e2e/probes/capslock_switch.py`

**Interfaces:**
- Consumes: Task 1 `CapsKey`/`Action`; Task 2 `caps_mode()`, `caps_hold_ms()`.
- Produces: `inject::replay_key(vk: u16)` — down+up of `vk`, tagged as ours (same helpers as `press_chord`); `hook` thread-local `CAPS: RefCell<CapsKey>`.

- [ ] **Step 1: Write the e2e probe first** (`e2e/probes/capslock_switch.py`, style of `e2e/probes/welcome_hotkeys.py`: temp `APPDATA`, `config.toml` with `language = "en"`, `caps_mode = "tap"`, `caps_hold_ms = 500`, debug `winos` build, `RIGHTTYPE_E2E_ACCEPT_INJECTED` via `lib.E2E_ENV`). Send keys with `ctypes.windll.user32.keybd_event` so down/up timing is exact; read the active layout with `GetKeyboardLayout(GetWindowThreadProcessId(hwnd))`. `check(name, got, want)` cases, each printing PASS/FAIL:
  - `tap switches` (en→th, th→en), `hold toggles CapsLock` (hold 700 ms; `GetKeyState(0x14)&1` flips once; layout unchanged), `rollover letter is in new layout` (Caps down, `k` down/up at 60 ms, Caps up → Notepad text is `ก`-family character for `k` exactly once and layout is Thai), `Ctrl+CapsLock still cycles mode`, `Ctrl+Alt+CapsLock still turns RightType off`, `password field switches without capitals` (HTML page from `e2e/target.html` has a password input — if it lacks one, add one), `blocklisted or full-screen app keeps plain CapsLock` (use the existing Notepad-as-blocked setup from `e2e/probes/` helpers if available, else note as manual), `focus change mid-press` (Caps down, switch window with Alt+Tab, release; next tap still switches).
- [ ] **Step 2: Run the probe against the current build** (`cargo build --features winos`, then `python e2e/probes/capslock_switch.py` from `e2e/` via `uv run`) → record the expected FAILs for rollover, password field and focus-change cases.
- [ ] **Step 3: Implement in `src/hook.rs`:**
  - Replace `CAPS_DOWN_AT` with thread-local `CAPS: RefCell<CapsKey>` (built with `caps_hold_ms()`); `set_caps_hold_ms` updates it.
  - Add `unsafe fn caps_act(a: Action, vk: Option<u16>)`: `Switch` → current switch code (`activate_layout` + `badge_at_caret`, extract it from `caps_released`); `ToggleCapsLock` → only in `TapSwitches` mode: `inject::toggle_capslock()` and `badge_at_caret("CAPS")` when `caret::is_enabled()`; in `CapsDisabled` mode do nothing; `SwitchThenReplay` → `Switch`, then a one-shot `SetTimer` of 30 ms whose callback calls `inject::replay_key(vk)` (same timer pattern as `ctrl_hold_input` at `:2060-2090`).
  - On a non-repeat Caps down: `CAPS.caps_down` and start a one-shot hold timer of `caps_hold_ms` (id kept in a thread-local; `KillTimer` on release, rollover, focus change); its callback calls `hold_elapsed` and `caps_act`. Key-up path calls `caps_up` → `caps_act`; it returns `true` (swallow) whenever the machine was pressed.
  - In the early key-down path, for any non-Caps, non-modifier key while `CAPS.is_pressed()`: call `other_key_down`; on `SwitchThenReplay` swallow that key (only its first down; later repeats pass through) and `caps_act(..., Some(vk))`.
  - Move the Caps branch to just after `note_keyboard(effective_layout());` and before the sensitive/password guard, gated by: `is_enabled()`, `caps_mode() != Off`, `!STATE.sensitive_app`, `!safety::is_full_screen()`, `mode_here().is_some()`. Password fields are deliberately not in the gate. Keep the word-buffer clearing from the old branch.
  - Where the focus generation change is noticed (`sync_context`), call `CAPS.focus_changed()` and kill the timer.
  - `inject::replay_key(vk: u16)`: send key-down then key-up for `vk` in one `SendInput` batch using the module's existing tagged-input helper; Safety doc comment like its neighbours.
- [ ] **Step 4: Verify:** `cargo build --features winos`; `python e2e/probes/capslock_switch.py` → every case PASS (manual-only cases noted in the output); then `cargo test --features winos --all-targets` and both clippy runs clean. If the rollover letter arrives before the layout change, raise the replay delay (the 30 ms constant) until three consecutive runs pass, and record the final value in a code comment with the reason.
- [ ] **Step 5: Commit**

```bash
git add src/hook.rs src/inject.rs e2e/probes/capslock_switch.py
git commit -m "fix(hook): CapsLock tap/hold/rollover run through a tested state machine; works in password fields"
```

---

### Task 4: Settings "Switching language" card and Windows switch-key line

**Files:**
- Modify: `src/settings.rs` (constants `:217-225`, Keyboard page build `:690-1010`, ids struct `:296-310`, sync `:1885-1912`, click handling `:2110-2165`)
- Modify: `src/health.rs` (make the registry reader public)
- Modify: `src/i18n.rs` (new `T` entries beside `PaletteCapsSwitch` `:142` and the `Row*`/`Sub*` entries near `:274`)
- Test: inline test for `health::parse_switch_key`; the `texts!` macro in `src/i18n.rs` takes both languages per key, so a missing translation fails to compile

**Interfaces:**
- Consumes: Task 2 `hook::caps_mode/set_caps_mode/caps_hold_ms/set_caps_hold_ms`.
- Produces: `health::WindowsSwitchKey { AltShift, CtrlShift, None, Grave }` and `pub fn windows_switch_key() -> WindowsSwitchKey` (parses the value `switch_hotkey()` already reads: `"1"` Alt+Shift, `"2"` Ctrl+Shift, `"3"` none, `"4"` grave; anything else → Alt+Shift) plus a pure `fn parse_switch_key(v: &str) -> WindowsSwitchKey` for the test.

- [ ] **Step 1: Write failing test** `parse_switch_key_maps_registry_values` in `src/health.rs` (`"1"`→AltShift, `"2"`→CtrlShift, `"3"`→None, `" 4 "`→Grave, `"x"`→AltShift).
- [ ] **Step 2: Run:** `cargo test --features winos health::` → FAIL.
- [ ] **Step 3: Implement** `parse_switch_key` / `windows_switch_key` in `health.rs` and have `switch_keys()` use them. In `settings.rs`:
  - Add a new card `KB_SWITCH_Y` (heading "Switching language") placed after the typing card; move the `kb_grave` and `kb_guard` rows into it (rows 0–1), shifting the remaining typing-card rows up and every later `KB_*_Y` constant down so heights stay correct; add the card's rows: **CapsLock mode** (three segments: Off / Tap switches / CapsLock off — new `T::CapsModeOff`, `T::CapsModeTap`, `T::CapsModeDisabled`, row title `T::RowCapsMode`, description `T::SubCapsMode`) and **Hold time** (three segments 0.3 s / 0.5 s / 0.8 s, `T::RowCapsHold`, `T::SubCapsHold`; disabled while mode is Off), both built with the existing `guard_row` closure generalised to take the card's top y; then a read-only label row "Windows' own switch key: {key}" (`T::RowWindowsSwitch`, `trf`), and a warning label plus a button, shown only when the key is Grave and `hook::grave_types()` is on (`T::WarnSwitchGrave`, button `T::BtnUseAltShift`).
  - Ids and `sync()` set the checked segment from `hook::caps_mode()` / `caps_hold_ms()` (hold rounds to the nearest preset); click handlers call `hook::set_caps_mode` / `set_caps_hold_ms` then `config::persist()`.
  - The button asks for confirmation first (a Yes/No `MessageBoxW` or the project's existing confirm helper if `ui.rs` has one; text `T::ConfirmSwitchKey` states it changes Windows' language-switch key for this PC), then calls `health::apply(&Fix::AltShift)` and refreshes the line.
  - Add all new `T` entries with English and Thai text.
- [ ] **Step 4: Verify:** `cargo test --features winos --all-targets`, both clippy runs, `cargo fmt --all -- --check`. Then run the app (`cargo run --features winos`), open Settings → Keyboard and check: card order and heights (page scrolls to the end with nothing clipped), mode and hold segments persist across restart, the Windows line follows the registry value, the warning and button appear only for Grave + grave_types and the confirmation can be declined, Thai and English UI both read correctly. Take a screenshot of each language.
- [ ] **Step 5: Commit**

```bash
git add src/settings.rs src/health.rs src/i18n.rs
git commit -m "feat(settings): choose CapsLock mode and hold time; show Windows' language switch key"
```

---

### Task 5: Docs, changelog and full verification

**Files:**
- Modify: `CHANGELOG.md` (`## [Unreleased]`: Added / Changed / Fixed entries)
- Modify: `docs/GUIDE.md` (CapsLock section: modes, hold time, rollover behaviour, password fields, limits: elevated windows, secure desktop and RDP act as plain CapsLock; older builds ignore `caps_mode`)
- Modify: `README.md` only where it mentions the CapsLock switch

- [ ] **Step 1: Write the changelog and guide text** matching the surrounding style and language of each file. Include: the new Settings card; `caps_mode`/`caps_hold_ms` and the old key's migration; the three behaviour fixes (rollover letter in the new layout, works in password fields, no stuck state); the downgrade note.
- [ ] **Step 2: Full local verification**, in order: `cargo fmt --all -- --check`; `cargo clippy --all-targets -- -D warnings`; `cargo clippy --features winos --all-targets -- -D warnings`; `cargo test --all-targets`; `cargo test --features winos --all-targets`; `cargo build --features winos`; `python e2e/probes/capslock_switch.py` (all PASS); `python e2e/probes/welcome_hotkeys.py` (no regression). Manual pass with Windows' switch hotkey set to grave and to Ctrl+Shift, and with an elevated Notepad (expected: plain CapsLock, documented).
- [ ] **Step 3: Commit**

```bash
git add CHANGELOG.md docs/GUIDE.md README.md
git commit -m "docs: CapsLock language key settings and behaviour"
```
