# Language-switch settings and CapsLock key behaviour — design

Date: 2026-10-31 · Status: draft for review · Round 1 of 2 (round 2 is the animation pass, separate spec)

## Purpose

CapsLock is a rarely-used toggle on Windows. RightType already lets it switch
Thai/English by tapping (hold = real CapsLock), but the feature is hard to find
(palette only), has two behavioural bugs, and cannot be tuned. This round makes
the key reliable and lets the user choose how language switching works from
inside Settings.

Success means: tapping CapsLock switches language predictably in every typing
context, a fast `Caps` + letter never types the letter in the wrong layout, the
user can pick the behaviour and hold time in Settings, and RightType shows (and
can fix, with consent) a clash with Windows' own switch hotkey.

## Out of scope

Animations (round 2); a CapsLock layer/leader key; cycling all installed
layouts; per-app switch settings; triggers other than CapsLock (Right Alt,
Right Ctrl, Shift taps and Shift double-tap are already used by other
features); chord triggers; remapping CapsLock in the registry scancode map.

## Current behaviour (verified in the worktree)

- `CAPS_SWITCHES` (AtomicBool), `CAPS_HOLD` fixed at 500 ms, `CAPS_DOWN_AT`
  thread-local, `caps_released` — `src/hook.rs:166-205`.
- Key-down is swallowed and the word buffer cleared at `src/hook.rs:2902-2914`;
  key-up handled at `src/hook.rs:2438-2442`. The release alone decides tap vs hold.
- A tap toggles between "any English" and "any Thai" via `policy::supported_layout_id`
  and `activate_layout`, then shows a caret badge when the caret badge is enabled.
- Config field `capslock_switches_language: bool` (`src/config.rs:71`); the only
  UI is a palette entry (`src/palette.rs`). Settings has no CapsLock row.
- Settings has `kb_grave` and `kb_guard` toggles (`src/settings.rs:764, 781`).
- `health::switch_hotkey()` reads Windows' switch key; `Fix::AltShift`
  (`src/health.rs`, `apply`) already writes `Keyboard Layout\Toggle` and
  `SPI_SETLANGTOGGLE`.

## Problems to fix

1. **Rollover.** `Caps` down, letter, `Caps` up within the hold time: the letter
   is typed in the old layout and the switch happens afterwards. Nothing records
   that another key was pressed during the Caps press.
2. **Stuck state.** If the Caps release is never seen (focus moves to an
   elevated/UAC window, secure desktop, RDP), `CAPS_DOWN_AT` stays set; the next
   press can be seen as an auto-repeat, its timestamp is not reset, and the next
   release reads as a long hold and toggles real CapsLock.
3. **Guard order.** The password-field, full-screen, blocklist and per-app-off
   returns (`src/hook.rs` ~2704-2734) come before the Caps branch, so in those
   contexts Caps toggles real CapsLock. A user who taps Caps to change language
   before typing a password gets capitals in the password.
4. **Hold gives no signal and is not tunable.** The user cannot tell when 500 ms
   has passed, and cannot change it.

## Design

### 1. Pure key state machine (new `src/capskey.rs` in the library crate)

No Win32 calls, so it is unit-tested like `summon::DoubleTap`.

States: `Idle`, `Down { since }`, `Chorded`, `HoldFired`.

Inputs: `caps_down(now)`, `caps_up(now)`, `other_key_down(now)`, `hold_timer(now)`,
`focus_changed()`, `reset()`. Outputs (an `Action`):

| Event | From | Action | To |
| --- | --- | --- | --- |
| `caps_down` (not repeat) | Idle | none (swallow) | Down |
| `caps_down` (repeat) | Down/HoldFired | none (swallow) | unchanged |
| `caps_down` (non-repeat) | any non-Idle | reset timestamp, swallow | Down |
| `caps_up` before hold | Down | **Switch** | Idle |
| `hold_timer` | Down | **ToggleCapsLock** + badge "CAPS" | HoldFired |
| `caps_up` | HoldFired | none | Idle |
| `other_key_down` | Down | **SwitchThenReplay(key)** | Chorded |
| `caps_up` | Chorded | none | Idle |
| `focus_changed` | any | none | Idle |

A one-shot timer (`SetTimer`, `caps_hold_ms`) fires `hold_timer`; it is cancelled
on any other transition out of `Down`. The timer replaces the release-time
elapsed check, so CAPS is applied (and the badge shown) the moment the hold
completes, regardless of the typematic delay. A guard of `caps_hold_ms + 1 s`
resets a state that never saw its release.

### 2. Rollover: the letter comes out in the new language

On `other_key_down` while in `Down`: swallow that key, perform the switch
(`activate_layout` as today), then re-send the same physical key once the layout
change has been processed, so it is typed in the target layout. Modifier state
at the time of the press is preserved. If the key is a modifier-only key or a
key that is part of an existing RightType hotkey chord (Ctrl/Alt/Shift +
CapsLock), the hotkey path runs first (see §3) and the machine is not involved.
Re-send uses `inject` and is marked as injected so the hook ignores it.

### 3. Ordering in `src/hook.rs`

- All existing hotkey actions that include CapsLock (Ctrl, Ctrl+Shift, Ctrl+Alt,
  Alt + CapsLock; Panic = Ctrl+Alt+CapsLock) keep running before the Caps
  machine, unchanged.
- The Caps machine branch moves ahead of the password-field guard, so in
  password fields Caps still switches language (switching is harmless; the badge
  is suppressed there as the overlay already does for sensitive fields).
- Full-screen/game, blocklisted and per-app-off contexts, and a disabled
  RightType (`is_enabled()` false), still pass Caps through as plain CapsLock.
- `focus::generation()` change calls `focus_changed()` on the machine.

### 4. Config (`src/config.rs`)

```
caps_mode: CapsMode        // Off | TapSwitches | CapsDisabled
caps_hold_ms: u32          // clamped 300..=1000, default 500
```

- `CapsMode::Off` = today's default (Caps is plain CapsLock).
- `CapsMode::TapSwitches` = tap switches, hold = CapsLock.
- `CapsMode::CapsDisabled` = Caps never toggles real CapsLock; tap switches,
  hold does nothing (for users who never want capitals from this key).
- Migration: if the file has the old `capslock_switches_language`, `true` →
  `TapSwitches`, `false` → `Off`; the new key wins when present. The old key is
  no longer written. Older builds reading a new file see the old key missing and
  treat Caps as plain; this is accepted and noted in the changelog.
- `hook::set_caps_mode`/`set_caps_hold_ms` replace `set_caps_switches_language`.
  The palette entry keeps working and toggles between `Off` and `TapSwitches`.

### 5. Settings UI (`src/settings.rs`, `src/i18n.rs`)

New group **Switching language** in the Keyboard section, containing:

1. CapsLock mode — three choices matching `CapsMode`.
2. Hold time — slider/stepper 300–1000 ms (disabled when mode is `Off`).
3. The existing `kb_grave` and `kb_guard` rows, moved into this group.
4. A read-only line "Windows' own switch key: <X>" from `health::switch_hotkey()`.
   If X is the grave key and `grave_types` is on, or X equals a key RightType
   uses, show a warning line. A button runs the existing `health::apply`
   (`Fix::AltShift` or a new `Fix::NoSwitchKey`) after an explicit confirmation
   dialog stating it changes Windows' setting for this PC.

Every new string has an English and a Thai entry. The Windows-hotkey change is
a per-machine registry write and is excluded from `sync_settings`.

### 6. Errors and safety

- Panic hotkey and the master off switch always restore plain Caps behaviour.
- Elevated windows, secure desktop and RDP are not seen by the hook; Caps acts
  as native CapsLock there. This is documented in the guide, not worked around.
- If `activate_layout` fails or the target layout is unsupported, no replay
  happens and the key is dropped (never typed twice).
- "Undo a language switch made by a shortcut" (`kb_guard`) is not triggered by
  Caps switches (they are not shortcut-initiated).

## Testing

- Unit tests for `capskey` covering every table row: tap, hold, hold then
  release, rollover, repeat, missed release, focus change, timer cancellation,
  clamped hold time.
- Config tests: migration from the old bool both ways, clamping, round trip.
- e2e (Python harness, debug build): tap; hold 500 ms; `Caps`+`k` fast (letter in
  the new layout, exactly once); `Ctrl+CapsLock` still cycles mode;
  `Ctrl+Alt+CapsLock` still toggles RightType; password field (switches, no
  capitals); full-screen/blocklisted app (plain CapsLock); focus change mid-press.
- Manual: Windows switch hotkey set to grave and to Ctrl+Shift (warning shown,
  fix works after confirmation); elevated Notepad (documented as unsupported).

## Risks

- Replaying the rollover key depends on the layout change being processed first;
  mitigated by sending after `activate_layout` returns and verified by e2e.
- Moving the Caps branch before the password guard changes behaviour there; it is
  intentional and covered by an e2e case.
- Touches the keyboard hook (budget `HOOK_BUDGET` 200 ms): the machine does no
  I/O and the timer callback only posts work.
