# RightType NextGen "WOW" Innovations — Master Technical Specification (Wave 1, 2, and 3)

Date: 2026-11-11  
Status: Approved Architectural Blueprint & Specification  
Authors: Core Engineering Architecture Guild  
Repository: `RightType-private` (Branch: `main`)

---

## 1. Executive Summary & The RightType North Star

RightType was engineered around an uncompromising manifesto:
1. **Completely Invisible / Zero Distraction**: Runs silently in the background, consuming almost zero CPU when idle, zero intrusive popups, and never hijacks focus.
2. **Deterministic Latency**: Low-level keyboard hook hot path (`WH_KEYBOARD_LL`) strictly constrained to $\le 6.5\,\mu\text{s}$.
3. **Zero False Positives (0 FP)**: Never corrupts code, secrets, URLs, shortcuts, or deliberate cross-language input.
4. **Zero-Trace Privacy**: Keystrokes are never logged to disk, telemetry is strictly zero, and memory buffers are actively scrubbed with `Zeroize`.

This Master Specification codifies the 3-Wave Roadmap for the **9 Breakthrough "WOW" Innovations**, transforming RightType from a background utility into a sensory and cognitive extension of the human mind.

---

## 2. Retroactive RPI Scorecard: Audit of Pre-existing Released Features (v0.1 – v2.6.8)

To ensure that our forward-looking innovations build on solid foundations, all pre-existing released features are quantitatively evaluated using the **RightType Priority Index (RPI)**:
$$\text{RPI} = 0.30 \times \text{Impact} + 0.30 \times \text{Alignment} + 0.25 \times \text{Precision} + 0.15 \times \text{Feasibility}$$

Scores are normalized on a 5.00 scale (and percentage equivalent):

| Feature & Subsystem | Impact (30%) | Alignment (30%) | Precision (25%) | Feasibility (15%) | Composite RPI | North Star Verdict |
| :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| **1. Real-Time Layout Auto-Correction** (`hook.rs`, `policy.rs`) | 5.0 | 4.8 | 4.7 | 5.0 | **4.865 (97.3%)** | **Grade S (Core Foundation)**: Sub-microsecond, 100% invisible. |
| **2. Orthotactic & Typo Healing** (`thai_text.rs`) | 4.7 | 4.9 | 4.8 | 4.9 | **4.815 (96.3%)** | **Grade S (Differentiator)**: Fixes illegal Thai vowel/tone orders deterministically. |
| **3. Developer & Terminal Shield** (`code.rs`, `domain.rs`) | 4.8 | 4.8 | 4.6 | 4.8 | **4.750 (95.0%)** | **Grade A+ (Essential)**: Protects IDEs, CLI commands, markdown, snake_case. |
| **4. Real-Time Entropy Shield** (`safety.rs`) | 4.6 | 4.8 | 4.3 | 4.8 | **4.615 (92.3%)** | **Grade A+ (Security)**: Real-time Shannon entropy ($\ge 3.8$ bits/char) quarantines secrets. |
| **5. CapsLock Smart Switch / Peek** (`capskey.rs`) | 4.5 | 4.7 | 4.5 | 4.6 | **4.575 (91.5%)** | **Grade A+ (Ergonomic)**: Tap switches, hold peeks. Zero accidental lockups. |
| **6. Smart Auto-Bracket & Sentence Reversal** (`bracket.rs`, `reversal.rs`) | 4.3 | 4.5 | 4.3 | 4.6 | **4.405 (88.1%)** | **Grade A (Ergonomic Leap)**: 4-level FSM, skip-over, zero-alloc reversal buffer. |
| **7. Whole-Field & Selection Repair** (`repair.rs`, `manual.rs`, `fixer.rs`) | 4.4 | 4.0 | 4.2 | 4.5 | **4.245 (84.9%)** | **Grade A (High Value, UX Debt)**: Powerful text engine, but clipboard fallback causes flicker. |
| **8. Caret Tracking & Smart Visual Anchor** (`atcaret.rs`, `focus.rs`, `caretlist.rs`) | 4.0 | 3.8 | 3.9 | 4.2 | **3.945 (78.9%)** | **Grade B+ (Infrastructure)**: UIA / Win32 positioning can stall on sluggish apps. |
| **9. Action & Transformation Palette** (`palette.rs`) | 3.9 | 3.4 | 4.2 | 4.5 | **3.915 (78.3%)** | **Grade B+ (Utility)**: Highly useful, but visible modal HUD deviates from invisible ethos. |
| **10. Local Auto-Learning Engine** (`learn.rs`) | 3.8 | 3.5 | 3.4 | 4.4 | **3.700 (74.0%)** | **Grade B (Conditional)**: Prevents repeated FPs, but requires strict entropy quarantine. |
| **11. Preemptive Layout Prediction on Focus** (`predict.rs`) | 3.2 | 2.8 | 3.0 | 4.6 | **3.240 (64.8%)** | **Grade C (Technical Debt)**: Premature switching creates cognitive friction; keep opt-in. |

---

## 3. Prior Art & Architectural Evolution: Whole-Field & Selection Repair

### 3.1. Codebase Verification of Existing Systems
RightType **already possesses** a production-grade whole-field and selection repair engine:
1. `src/repair.rs`: Implements `repair()`, `looks_mistyped()`, `starts_in()`, and `with_only()`. Uses bilingual dictionary voting to analyze full sentences or paragraphs.
2. `src/manual.rs`: Implements `convert_selection()` and `undo_selection()`, bound to `Action::Selection` and `Action::SelectionUndo`.
3. `src/focus.rs`: Leverages UI Automation COM Text Pattern (`IUIAutomationTextPattern::GetSelection`) and Win32 Edit control (`EM_GETSEL`, `EM_SETSEL`) to extract selected text directly from the host application without touching the clipboard whenever possible.
4. `src/clipboard.rs`: Provides safe fallback selection replacement when UIA is unsupported, guarding privacy with Windows `PRIVATE_FORMATS` (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory`, `CanUploadToCloudClipboard`).
5. `src/fixer.rs`: Provides the dedicated standalone **Fix text** window (`open()`).

### 3.2. Why the "Universal Text Time-Machine" is an Evolution, Not a Re-invention
The user noted: *"ระบบแก้คำทั้งช่องนั้นไม่ใช่ว่าเคยทำมาก่อนแล้ว?"*
**This observation is 100% correct.** The proposed **Universal Text Time-Machine (Feature 8 in Wave 3)** does **not** re-invent `repair.rs`. Instead, it solves the fundamental UX limitations of the existing implementation:
- **Legacy Limitation 1 (Clipboard Flashing)**: In apps where UI Automation TextPattern fails, `clipboard.rs` simulates `Ctrl+C` and `Ctrl+V`. Even with `PRIVATE_FORMATS`, third-party clipboard monitors can hitch or flash.
- **Legacy Limitation 2 (Lack of Non-Destructive Preview)**: In existing `convert_selection`, text is converted blindly. If a sentence has mixed intent, the user must undo.
- **The Modern Evolution (Wave 3)**:
  - Hooks into our zero-allocation `ReversalBuffer` (`src/reversal.rs`).
  - DirectComposition transparent overlay renders a diff preview directly over the active text field.
  - Allows single-keystroke word-by-word selective commit without ever replacing the OS clipboard.

---

## 4. The 3-Wave Architecture & 9 Breakthrough Innovations

```mermaid
flowchart TD
    subgraph Wave 1: Visual & Sensory Sensation
        F1["1. Fluid Liquid-Ink Glyph Morphing<br/>(DirectComposition + Direct2D Overlay)"]
        F2["2. Psychoacoustic Micro-Click<br/>(WASAPI Sub-ms Tactile Audio)"]
    end

    subgraph Wave 2: Bilingual Linguistic Breakthrough
        F3["3. Zero-Space Bilingual Code-Switching<br/>(Morphosyntactic Seam Detector)"]
        F4["4. Spatial Keycap Physics Model<br/>(Bivariate Gaussian Finger Trajectory)"]
    end

    subgraph Wave 3: Cognitive AI & Universal Copilot
        F5["5. Universal Inline Ghost-Text Copilot<br/>(OS-wide Translucent Completion)"]
        F6["6. Sub-Millisecond Tiny-NPU Semantic Engine<br/>(Quantized INT8 Context Model)"]
        F7["7. Developer Smart Identifier God-Mode<br/>(AST & Case-Preserving Shield)"]
        F8["8. Universal Text Time-Machine<br/>(In-Place Reversible Field Diff)"]
        F9["9. Zero-Cloud Local Mesh P2P Sync<br/>(mDNS + ChaCha20-Poly1305 Air-Gapped)"]
    end

    F1 --> F5
    F3 --> F6
    F4 --> F6
    F8 -.->|Evolves| F1
```

---

## 5. Wave 1 Specification: Visual & Sensory Sensation

### 5.1. Feature 1: Fluid Liquid-Ink Glyph Morphing (`src/liquid_ink.rs`)

#### 5.1.1. Motivation & Technical Bottleneck
When RightType auto-corrects an erroneous word, it sends $N$ `VK_BACK` inputs and retypes $M$ characters via `SendInput`. In high-refresh rate displays (120Hz – 360Hz), this causes a visible "chatter" or visual jump: characters disappear one by one and reappear.

#### 5.1.2. Architecture & DirectComposition Canvas
- A top-level transparent, click-through overlay window created with:
  `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`.
- Attached to the system Caret position (using `src/atcaret.rs`).
- DirectComposition device created via `DCompositionCreateDevice`.
- Visual tree with 2 swap chains:
  - **Source Visual (Mistyped Text)**: Alpha-blended fade-out with subtle $2\,\text{px}$ upwards drift.
  - **Target Visual (Corrected Text)**: Alpha-blended slide-in with cubic Bezier easing ($t_{\text{duration}} = 65\,\text{ms}$).
- Underneath the visual overlay, the Win32 `SendInput` backspace and character injection takes place completely hidden from the user's perception.

#### 5.1.3. Performance & Memory Budget
- Overlay window creation is lazy (singleton spawned at process boot, kept hidden).
- Frame rendering: 60fps/120fps synchronized to `DwmFlush()`.
- Hot-path hook latency overhead: **0.0 µs** (hook posts an event to a background UI thread channel without blocking).

### 5.2. Feature 2: Psychoacoustic Micro-Click Engine (`src/audio.rs`)

#### 5.2.1. Motivation & Sensory Design
Visual-only feedback forces users to continuously look at the screen. Screen-reader beeps or standard Windows notification sounds are loud, intrusive, and induce listener fatigue.

#### 5.2.2. Audio Architecture (WASAPI Low-Latency Engine)
- Initialized using `IAudioClient3` in low-latency event-driven shared mode (latency $< 3\,\text{ms}$).
- Sound bank stored entirely in uncompressed 16-bit 48kHz PCM in static memory ($\sim 48\,\text{KB}$ total):
  - `ClickCorrection`: Sub-millisecond mechanical switch transient ($4.2\,\text{ms}$, dominant 2.8kHz).
  - `ClickLanguageSwitch`: Soft wooden thud ($3.5\,\text{ms}$, dominant 850Hz).
  - `ClickQuarantineSecret`: Subtle muted double-tick indicating an API key was protected.
- Playback trigger: Hook posts an event byte to a lock-free ring buffer. The WASAPI worker thread mixes the sample directly into the buffer.
- Zero dynamic allocations during playback.

---

## 6. Wave 2 Specification: Bilingual Linguistic Breakthrough

### 6.1. Feature 3: Zero-Space Bilingual Code-Switching (`src/seam.rs`)

#### 6.1.1. The Morphosyntactic Seam Problem
Real-world Thai users constantly write loanwords and English terms without spaces:
- `กินKFCกัน` (Thai `กิน` + English `KFC` + Thai `กัน`)
- `แก้bug` (Thai `แก้` + English `bug`)
- `เปิดPRด่วน` (Thai `เปิด` + English `PR` + Thai `ด่วน`)
- `ต่อWi-Fiแล้ว` (Thai `ต่อ` + English `Wi-Fi` + Thai `แล้ว`)

Standard boundary hooks only trigger on whitespace or punctuation. If a user types `กินKFCกัน` on Kedmanee while accidentally on US layout (`udysKFCdty`), the entire string becomes unparseable garbage.

#### 6.1.2. Seam Detection State Machine
1. **Phonotactic Transition Matrix**: Thai phonotactics strictly dictates consonant-vowel-tone structures. A transition from an impossible Thai consonant sequence directly to an ASCII alphanumeric rune indicates a **Seam Boundary**.
2. **Sub-Word Lexicon Partitioning**:
   - Trie lookup against English common loanwords and technical acronyms (`API`, `PR`, `KFC`, `Bug`, `WiFi`, `Docker`).
   - Boundary split isolates prefix and suffix Thai characters, converting only the misaligned token.

### 6.2. Feature 4: Spatial Keycap Physics Model (`src/keycap_physics.rs`)

#### 6.2.1. The Adjacent-Key Mechanical Slip Problem
Typists do not just type in the wrong language; they also physically slip on neighboring keycaps. For example, on Kedmanee:
- `ด` (f) is adjacent to `ก` (d) and `เ` (g).
- Standard dictionary lookup classifies a slip as an unknown token and refuses to correct it, or erroneously switches layout.

#### 6.2.2. Bivariate Gaussian Error Distribution
Each physical keycap on the 104-key ANSI layout has standard coordinates $(x_k, y_k)$ in millimeters:
$$P(\text{slip}(k_{\text{target}} \mid k_{\text{pressed}})) = \frac{1}{2\pi \sigma_x \sigma_y} \exp\left( -\left[ \frac{(x_t - x_p)^2}{2\sigma_x^2} + \frac{(y_t - y_p)^2}{2\sigma_y^2} \right] \right)$$
- If the typed sequence has a layout-switch probability $P_{\text{switch}} < 0.6$ but a spatial neighbor healing probability $P_{\text{slip}} > 0.92$, the engine heals the typo in the current layout without switching.

---

## 7. Wave 3 Specification: Cognitive AI & Universal Copilot

### 7.1. Feature 5: Universal Inline Ghost-Text Copilot (`src/ghost_copilot.rs`)
- Extends `liquid_ink.rs` DirectWrite overlay.
- Translucent phantom text rendered in italic dimmed accent color directly to the right of the system caret across any Windows application (Notepad, browser input, Slack, Terminal).
- **Control Chords**:
  - `Tab` or `Right Arrow`: Accept phantom text and inject into active application.
  - Any alphanumeric keystroke: Overrides and advances completion beam.
  - `Escape`: Suppresses copilot for the current active field.

### 7.2. Feature 6: Sub-Millisecond Tiny-NPU Semantic Engine (`src/npu_engine.rs`)
- Resolves Thai homophones and contextual homographs (e.g. `การ`, `กาล`, `กาน`, `กาญจน์`).
- Quantized INT8 Transformer / N-Gram model (< 2.8MB total footprint).
- Executes on Windows DirectML / NPU or AVX-512 SIMD with deterministic inference budget $\le 1.2\,\text{ms}$.

### 7.3. Feature 7: Developer Smart Identifier God-Mode (`src/identifier_shield.rs`)
- Extends `src/code.rs` to detect code casing idioms:
  - `camelCase`, `PascalCase`, `snake_case`, `SCREAMING_SNAKE_CASE`, `kebab-case`.
- If a developer types `user_profile_id` while on Thai layout (`ีหำพ_ยพนดรสำ_รก`), the engine detects the underscore syntax, recognizes standard developer vocabulary, and converts it while strictly maintaining casing conventions.

### 7.4. Feature 8: Universal Text Time-Machine (Modernized Selection & Field Repair)
- Directly modernizes `src/repair.rs` and `src/manual.rs`.
- In-place DirectComposition diff overlay:
  - Pressing `Ctrl+Win+R` highlights words that appear mistyped inside the active text field.
  - Hovering or arrowing through words lets the user selectively toggle or accept changes.
  - Completely eliminates OS clipboard history (`Win+V`) contamination.

### 7.5. Feature 9: Zero-Cloud Local Mesh P2P Sync (`src/mesh_sync.rs`)
- Local network peer discovery via mDNS (`_righttype-sync._udp.local`).
- Mutual authentication with ephemeral X25519 key exchange + ChaCha20-Poly1305.
- Synchronizes learned dictionary words, custom abbreviations, and user preferences across personal laptops and workstations without a single packet touching an external cloud server.

---

## 8. Quality Gates & Non-Negotiable Invariants

1. **Hook Latency**: The policy decision inside the hook must average at most $6.5\,\mu\text{s}$ (`policy_latency`). The whole callback, which also includes Windows forwarding the key to other hooks and the text box answering, must not be slower than the previous build in a paired measurement (see `docs/HOOK_TIMING.md`). Corrected 2026-11-13: the $6.5\,\mu\text{s}$ figure was first written for the whole callback, which 2.6.8 itself does not meet (0.43 ms median).
2. **Zero Dynamic Allocation in Hot Paths**: Audio triggering, visual notification dispatch, and bracket tracking must use pre-allocated buffers or stack arrays.
3. **Strict Opt-In UI Guard**: Every sensory or visual innovation (Liquid-Ink, Psychoacoustic Click, Copilot) must have an explicit toggle in Fluent Settings (`src/settings.rs`) with bilingual labels (`src/i18n.rs`).
4. **Safety & Zero-Trace**: All user-typed text processed for diffs or phonetic healing must pass through `src/safety.rs` Shannon entropy filter ($\ge 3.8$ bits/char) to quarantine passwords and keys.

---

## 9. RPI Remediation & Legacy Architecture Overhaul Plan

A quantitative RPI audit is only half the engineering equation; this section codifies concrete architectural remediations for pre-existing modules that carry UX debt or lag behind our North Star.

### 9.1. Module Remediation Blueprints

#### 1. `predict.rs` — Preemptive Window-Focus Prediction (RPI 3.240 $\to$ Target 4.350 / 87.0%)
- **Debt / Bottleneck**: Preemptively swapping OS input layout on window focus changes induces severe cognitive friction when the user intended to type in the opposite language.
- **Engineering Remediation**:
  1. *Deprecate Active Switching*: Eliminate forced `SetForegroundWindow` / `ActivateKeyboardLayout` calls upon focus change.
  2. *Passive Ambient Caret Cue*: Render a 1px subtle accent badge or micro-chip near the caret (`TH` / `EN`) via the DirectComposition overlay scaffold in Wave 1.
  3. *Bayesian Prior Weighting*: Feed application focus history solely as a prior probability weight ($P_{\text{prior}}$) into the first two keystrokes of a word rather than forcing an upfront layout change.

#### 2. `learn.rs` — Local Auto-Learning Engine (RPI 3.700 $\to$ Target 4.600 / 92.0%)
- **Debt / Bottleneck**: Learning words based strictly on frequency risks memorizing repetitive mistypes or sensitive strings (tokens, personal IDs).
- **Engineering Remediation**:
  1. *Entropy Quarantine Gate*: Directly wire `safety.rs` Shannon entropy filter ($\ge 3.8$ bits/char) into `learn::observe()`. High-entropy strings are immediately discarded.
  2. *Phonotactic Feasibility Filter*: Validate candidate Thai words against `thai_text.rs` orthographic grammar; ungrammatical consonant clusters are rejected.
  3. *Visual Inspection UI*: Expose a "Learned Words" ledger in Fluent Settings (`settings.rs`) allowing users to review and purge learned vocabulary with one click.

#### 3. `palette.rs` — Quick Action Palette (RPI 3.915 $\to$ Target 4.550 / 91.0%)
- **Debt / Bottleneck**: Heavy Win32 modal overlay window (64KB file) diverts user focus and contradicts the "invisible background ghost" ethos.
- **Engineering Remediation**:
  1. *Ambient Mini-HUD*: Refactor heavy modal window into a compact Direct2D capsule anchored directly below the active word.
  2. *Inline Contextual Suggestions*: For numerical inputs (e.g. `1500`), present a transient non-intrusive chip `[๑,๕๐๐] [หนึ่งพันห้าร้อยบาทถ้วน]` where `Tab` or `1`/`2` commits instantly.

#### 4. `atcaret.rs` / `focus.rs` — Caret Coordinate Resolution & UIA (RPI 3.945 $\to$ Target 4.650 / 93.0%)
- **Debt / Bottleneck**: Synchronous COM UI Automation calls stall on sluggish apps (50–300ms in Electron/Chromium) and sometimes return stale $(0, 0)$ coordinates.
- **Engineering Remediation (Wave 1 Prerequisite)**:
  1. *Lock-Free Asynchronous Caret Cache*: Background worker listens to `EVENT_OBJECT_LOCATIONCHANGE` and writes atomic bit-packed `(x: i32, y: i32)` into an `AtomicU64`, enabling render threads to query caret position in $0\,\mu\text{s}$.
  2. *Fast Win32 Hierarchy*: Query `GetGUIThreadInfo` and `EM_POSFROMCHAR` first; fall back to COM UIA with a strict $15\,\text{ms}$ timeout.

#### 5. `repair.rs` / `clipboard.rs` — Selection & Field Repair (RPI 4.245 $\to$ Target 4.850 / 97.0%)
- **Debt / Bottleneck**: Fallback selection conversion simulates `Ctrl+C` $\to$ rewrite $\to$ `Ctrl+V`, inducing visual flicker and risk of clipboard contention.
- **Engineering Remediation (Wave 3 Universal Text Time-Machine)**:
  1. *DirectComposition Diff Highlighting*: Project in-place red/green diff underlines directly on screen before replacement.
  2. *ReversalBuffer Synthetic Injection*: Discard clipboard round-trips; inject replacements token-by-token through zero-allocation input chords.

#### 6. `code.rs` / `domain.rs` — Developer & Terminal Shield (RPI 4.750 $\to$ Target 4.900 / 98.0%)
- **Debt / Bottleneck**: Process-level and markdown fence heuristics do not differentiate between code tokens and Thai comments within source files.
- **Engineering Remediation**:
  1. *Line-Level Lexical Comment Tracking*: Distinguish comments (`//`, `#`, `/*`, `--`) from code tokens, enabling full Thai typo healing inside comments while shielding identifiers.

### 9.2. Remediation Scorecard Summary

| Module / Subsystem | Current RPI | Target RPI | Delta | Delivery Wave |
| :--- | :---: | :---: | :---: | :---: |
| **`predict.rs`** (Layout Prediction) | 3.240 (64.8%) | **4.350 (87.0%)** | +22.2% | **Wave 1** (Ambient Cue) |
| **`learn.rs`** (Auto-Learning Engine) | 3.700 (74.0%) | **4.600 (92.0%)** | +18.0% | **Wave 2** (Phonotactic Gate) |
| **`palette.rs`** (Action Palette) | 3.915 (78.3%) | **4.550 (91.0%)** | +12.7% | **Wave 3** (Capsule Mini-HUD) |
| **`atcaret.rs` / `focus.rs`** (Caret Engine) | 3.945 (78.9%) | **4.650 (93.0%)** | +14.1% | **Wave 1** (Lock-Free Caret Cache) |
| **`repair.rs` / `clipboard.rs`** (Selection) | 4.245 (84.9%) | **4.850 (97.0%)** | +12.1% | **Wave 3** (Universal Time-Machine) |
| **`code.rs` / `domain.rs`** (Developer Shield) | 4.750 (95.0%) | **4.900 (98.0%)** | +3.0% | **Wave 2** (Comment AST Shield) |
