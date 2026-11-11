# Smart Auto-Bracket & Paired Delimiters — Technical Specification & Design

Date: 2026-11-11 · Status: Approved Technical Specification · RPI Score: 4.29 / 5.00 (Grade A+)

## 1. Executive Summary & Purpose

Modern text editors and Integrated Development Environments (IDEs) such as Visual Studio Code, JetBrains IDEs, and Sublime Text offer "Auto-Closing Pairs" (automatically inserting matching closing brackets `()`, `[]`, `{}`, `""`, `''`, `` `...` `` when the opening character is typed). However, in general Windows applications—including Slack, Microsoft Teams, Discord, Notion, Obsidian, web browsers, Microsoft Office, and terminal prompts—native auto-closing delimiters do not exist.

The **Smart Auto-Bracket System** extends this ergonomic capability to the entire Windows operating system via RightType's low-level keyboard hook (`WH_KEYBOARD_LL`). Designed as a strictly **Opt-In (Optional)** feature, it operates with zero dynamic heap allocations, maintains a sub-microsecond hook latency ($\le 6.5\,\mu\text{s}$ ceiling), intelligently suppresses itself inside IDEs to prevent double-closing (`(())`), and uniquely bridges bilingual typing errors (e.g. overtyping closing brackets on Kedmanee/Pattachote Thai layouts).

---

## 2. Quantitative RPI Evaluation of Architectural Approaches

Applying the standardized **RightType Priority Index (RPI)** formula:
$$\text{RPI} = 0.30 \times \text{Impact} + 0.30 \times \text{Alignment} + 0.25 \times \text{Precision} + 0.15 \times \text{Feasibility}$$

| Dimension | Approach 1: In-Hook Predictive FSM (Selected) | Approach 2: Passive Post-Typing Healing | Approach 3: Per-Delimiter UI Profiles |
| :--- | :--- | :--- | :--- |
| **Impact (0.30)** | **4.2** (Immediate IDE feel across all Windows apps) | **2.2** (No live pair closing; only repairs afterwards) | **4.3** (High utility with granular control) |
| **Alignment (0.30)** | **4.6** (Zero-annoyance, opt-in, suppresses in IDEs) | **3.5** (Fails to satisfy user's auto-bracket prompt) | **4.1** (Config bloat violates minimalist philosophy) |
| **Precision (0.25)** | **4.2** (Zero-allocation FSM, $\le 6.5\,\mu\text{s}$, bilingual overtype) | **4.5** (Virtually zero risk of caret desync) | **4.3** (Accurate but large testing matrix) |
| **Feasibility (0.15)** | **4.0** (Deterministic `SendInput`, clean mouse reset) | **4.8** (Already partially present in `decoder.rs`) | **3.4** (Requires multi-toggle UI & schema migration) |
| **Composite RPI** | **4.29 / 5.00 (Grade A+)** | **3.56 / 5.00 (Grade B)** | **4.11 / 5.00 (Grade A)** |

**Decision**: Approach 1 is selected as the architectural standard. An in-memory **Apostrophe Guard** heuristic is built directly into the FSM without requiring Approach 3's UI bloat.

---

## 3. Goals, Non-Goals, and Anti-Goals

### 3.1. Goals
1. **Zero-Latency In-Hook Interception**: Intercept opening delimiters `(`, `[`, `{`, `"`, `'`, `` ` `` and inject closing counterparts with Caret back-stepping (`VK_LEFT`) in under $3\,\mu\text{s}$.
2. **Smart Overtyping (Skip-Over)**: When the caret is situated immediately before an expected closing delimiter, typing that closing delimiter swallows the keypress and advances the caret (`VK_RIGHT`) instead of inserting a duplicate.
3. **Bilingual Cross-Layout Physical Overtyping**: Typing a closing key while accidentally on Kedmanee/Pattachote layout overtypes and advances the caret (`VK_RIGHT`). To protect legitimate Thai words (e.g. `(จริง)`, `[ลอง]`), Thai overtyping is tied strictly to the physical keycode with Shift state (`Shift + VK_0` $\to$ `๗`, preventing unshifted `จ` from colliding with words like `จริง`), and empty-pair guards for unshifted keys.
4. **Symmetric Backspace Deletion**: Pressing `Backspace` when situated between an empty pair (e.g. `(|)`) deletes both characters atomically.
5. **Smart IDE Auto-Suppression**: Automatically bypasses the engine when the active window is identified as an editor (`CODE_EDITORS` / `DOMAIN_PROGRAMMING`), completely preventing duplicate pair collisions (`(())`).
6. **Strict Opt-In Configuration**: Disabled by default (`auto_bracket: false`) to guarantee zero interference for users who prefer manual bracket typing.

### 3.2. Non-Goals
1. **Surround Selection**: Wrapping highlighted text when typing a bracket is out of scope for low-level hooks, as querying selection ranges via COM UIA introduces 10–80ms thread stalls.
2. **Multi-Caret Synchronization**: Handling multiple simultaneous cursors is delegated strictly to native IDEs.
3. **Arbitrary Custom Macro Pairs**: Non-standard delimiter pairs (e.g. `<< >>` or `/* */`) are left to snippets.

### 3.3. Anti-Goals (What Must Never Happen)
1. **Double-Closing in Code Editors**: Never insert an additional closing character when typing inside VS Code, Visual Studio, JetBrains, Sublime Text, or Cursor.
2. **Apostrophe Hijacking**: Never insert a closing single quote when typing contractions in English prose (e.g. `don't`, `it's`, `can't`, `user's`).
3. **Swallowing Thai Consonants**: Never swallow Thai letters like `จ` or `ล` when a user types Thai text inside brackets (e.g. `(จริง)`, `[ลอง]`).
4. **Stuck FSM State**: Never leave the tracker in an active expecting state across mouse clicks, arrow key movements, or focus changes.

---

## 4. Architectural & State Machine Design

### 4.1. Data Structure (`BracketTracker`)
The tracker is embedded directly in `HookState` with zero heap allocations:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BracketFrame {
    pub open: char,
    pub close: char,
    pub is_empty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BracketTracker {
    /// Active open delimiter stack (maximum depth 4)
    frames: [BracketFrame; 4],
    /// Current nesting depth (0..=4)
    depth: usize,
    /// Timestamp of the last synthetic pair injection
    last_injected_at: Option<std::time::Instant>,
    /// Last character observed by the hook (used by Apostrophe Guard)
    last_char: Option<char>,
}
```

### 4.2. Delimiter Mapping Table

| Open Char | Injected Close Char | Physical Close Key & Modifiers | Guard Condition |
| :---: | :---: | :---: | :--- |
| `(` | `)` | `)` or `Shift + VK_0` (Kedmanee `๗`) | None (always pair) |
| `[` | `]` | `]` or `VK_OEM_6` (Kedmanee `ล`, only if `is_empty`) | None (always pair) |
| `{` | `}` | `}` or `Shift + VK_OEM_6` (Kedmanee `+` / `ฅ`) | None (always pair) |
| `"` | `"` | `"` or `Shift + VK_OEM_7` (Kedmanee `.`) | `last_char` is None, whitespace, delimiter, or line start |
| `'` | `'` | `'` or `VK_OEM_7` (only if `is_empty`) | **Apostrophe Guard**: `last_char` is NOT alphanumeric (`char::is_alphanumeric == false`) |
| `` ` `` | `` ` `` | `` ` `` | None (always pair) |

### 4.3. Finite State Machine Transitions

```mermaid
stateDiagram-v2
    [*] --> Idle

    Idle --> PairOpen: User types Open Delimiter (Passed Apostrophe Guard & Not in IDE)
    PairOpen --> InBetween: Inject [CloseChar, VK_LEFT], Push Frame (is_empty=true)

    InBetween --> Idle: User presses Backspace -> Swallow Backspace, Send [VK_RIGHT, 2x VK_BACK], Pop Frame
    InBetween --> Displaced: User types text -> Frame.is_empty = false
    InBetween --> Nested: User types another Open Delimiter -> Push nested Frame (depth <= 4)
    InBetween --> SteppedOver: User types Expected Close Char (or Shift+VK_0) -> Swallow Key, Send VK_RIGHT, Pop Frame

    Displaced --> SteppedOver: User types Expected Close Char (or Shift+VK_0) -> Swallow Key, Send VK_RIGHT, Pop Frame
    Displaced --> Idle: Mouse Click / Navigation Key / Window Blur -> Reset to Idle

    Nested --> InBetween: Inner frame popped -> Restore parent frame status
    SteppedOver --> Idle: All frames popped (depth == 0)
    SteppedOver --> InBetween: Parent frame still open and empty
    SteppedOver --> Displaced: Parent frame still open with content
```

---

## 5. Detailed Component Specifications

### 5.1. Configuration (`src/config.rs`)
Add configuration toggle with full backward compatibility:
```rust
/// Auto-close paired delimiters ((), [], {}, "", '') across general Windows apps.
/// Disabled by default (Opt-In). Suppressed automatically in code editors.
#[serde(default, skip_serializing_if = "std::ops::Not::not")]
pub auto_bracket: bool,
```

### 5.2. IDE & Editor Shield Suppression (`src/code.rs` & `src/domain.rs`)
In `src/code.rs`:
```rust
#[inline]
pub fn should_suppress_auto_bracket(domain: u32, exe_name: &str) -> bool {
    (domain & crate::domain::DOMAIN_PROGRAMMING != 0) || is_code_editor(exe_name)
}
```
If `should_suppress_auto_bracket` returns `true`, the `BracketTracker` is bypassed entirely, delegating delimiter handling 100% to the host editor.

### 5.3. Synthetic Input Emission (`src/hook.rs` & `src/inject.rs`)
- **Injection Event**:
  Using `SendInput` with `INPUT_KEYBOARD` marked with `KEYEVENTF_UNICODE` / synthetic flag:
  1. `KEYEVENTF_UNICODE` with closing character code.
  2. `VK_LEFT` key-down + key-up.
- **Overtype Event**:
  1. Swallow incoming key event (`return 1`).
  2. Emit `VK_RIGHT` key-down + key-up.
  3. Pop active frame from `BracketTracker`.
- **Symmetric Backspace Event**:
  1. Swallow incoming `VK_BACK` event (`return 1`).
  2. Emit `VK_RIGHT`, followed by 2 $\times$ `VK_BACK`.
  3. Pop active frame from `BracketTracker`.
- **WordBuffer Boundary Commit**:
  Opening or stepping over a delimiter triggers a word-buffer flush/token boundary in `st.buf`, ensuring subsequent word corrections do not mistakenly backspace over the delimiter.

### 5.4. Invalidation & State Guards
To prevent desynchronization between RightType's internal state and the actual OS caret:
- **Mouse Clicks**: Any `WM_LBUTTONDOWN`, `WM_RBUTTONDOWN`, `WM_MBUTTONDOWN` resets `tracker.reset()`.
- **Navigation Keys**: `VK_LEFT`, `VK_RIGHT`, `VK_UP`, `VK_DOWN`, `VK_HOME`, `VK_END`, `VK_PRIOR`, `VK_NEXT` reset `tracker.reset()`.
- **Focus Change**: Foreground window transition or thread change resets `tracker.reset()`.
- **Timeout**: If more than $15.0$ seconds elapse without an interaction, the stack is automatically cleared.

---

## 6. Verification & Quality Gates

1. **Unit & Edge Case Suite (`tests/test_auto_bracket.rs`)**:
   - `test_bracket_pairing_open_close`: Verify `(` pushes `)` and enters `InBetween`.
   - `test_apostrophe_guard_contractions`: Verify `don't` and `it's` do NOT trigger auto-closing single quotes.
   - `test_smart_overtype_skip`: Verify typing `)` while expecting `)` emits `VK_RIGHT` and consumes key.
   - `test_thai_text_inside_brackets_not_swallowed`: Verify typing `(จริง)` does NOT swallow `จ`.
   - `test_cross_layout_kedmanee_shift_zero_overtype`: Verify typing `Shift+0` (`๗`) when expecting `)` consumes `๗` and emits `VK_RIGHT`.
   - `test_nested_symmetric_backspace`: Verify nested `([|])` backspacing deletes `[]` and preserves `(|)`.
   - `test_ide_suppression`: Verify `code.exe`, `cursor.exe`, `devenv.exe` bypass tracker.
   - `test_mouse_invalidation`: Verify cursor reset on navigation/click.

2. **Performance Budget**:
   - `cargo bench --bench policy_latency` must remain strictly $\le 6.5\,\mu\text{s}$.
   - Memory allocation: Exactly 0 bytes on the heap during typing.

3. **Compatibility & Non-Regression**:
   - `cargo test --tests` $\to$ 100% pass.
   - `cargo test --features winos --tests` $\to$ 100% pass.
   - `cargo run --bin false_positive_audit -- --check` $\to$ 0 false positives.
   - `cargo run --bin sim_audit -- --check` $\to$ All benchmarks held.
