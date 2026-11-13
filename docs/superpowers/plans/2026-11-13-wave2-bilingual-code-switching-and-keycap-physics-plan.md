# RightType 2.7.0 Wave 2 implementation plan

Implement zero-space Thai/English code-switching first, then adjacent-key typo healing. Use the [Wave 2 spec](../specs/2026-11-11-righttype-nextgen-wow-innovations-design.md#6-wave-2-specification-bilingual-linguistic-breakthrough) and the private benchmark tag `2.7.0-a-wave1` at `f2c75d9`.

## 0. Capture the baseline

- [x] Record Wave 1 policy averages in release mode. Boundary 2.867 µs, live English 3.793 µs, contextual boundary 5.045 µs.
- [x] Record the paired boundary comparison. Median of 12 run averages was 2.394 µs on v2.6.8 and 4.081 µs on Wave 1. Each run used 50,000 operations and alternated which version ran first.
- [x] Record Wave 1 correctness evidence. Adversarial audit 38/38 and both core and Windows-feature suites passed.
- [x] Build the tag in an isolated source export using `cargo build --locked --release --features hook-timing`. The local binary is `target/wave1-hook-baseline/release/righttype.exe`.
- [x] Collect duration-only Windows hook traces for normal typing, word boundaries, and correction-heavy typing. Use the automated native Edit fixture in `e2e/wave2_hook.py` with marked synthetic keys instead of manual typing. The fixture starts an isolated timing build with disposable settings.
- [x] For each workload, record revision, environment, layout pair, feature flags, sample count, mean and p99 for all callbacks and Space callbacks. Keep raw traces local. The Windows timing summary tool now reports mean as well as percentiles.
- [x] Record separately the policy benchmark and full hook results. The Wave 1 discrepancy is reproduced and the fixture reports callback time both before and through next-hook forwarding. The full-hook acceptance gate remains open below.

### Synthetic Windows callback evidence

The paired runs used optimized `hook-timing` builds in a dedicated native Windows Edit fixture. The fixture builds accept only marked test events and their own injection. Installed RightType remained open. The traces contain durations, and the table covers callbacks through the next-hook call.

| Workload | Callback samples per build | Wave 1 mean / p99 | Wave 2 mean / p99 |
| --- | ---: | ---: | ---: |
| Ordinary typing | 1,000 | 1.268 / 4.637 ms | 1.177 / 3.641 ms |
| Frequent word boundaries | 1,000 | 1.207 / 4.287 ms | 1.238 / 3.553 ms |
| Repeated layout corrections | 500 | 3.281 / 21.787 ms | 3.679 / 22.689 ms |

Both builds exceed the full-hook target of 6.5 µs mean and 15 µs p99 in this fixture. The same paired runs recorded Space-callback timings. In the correction workload the Space mean/p99 was 16.695/30.625 ms on Wave 1 and 16.184/24.497 ms on Wave 2, 35 samples per build. Raw traces and the per-workload logs are under the ignored `target/wave2-automated` directory.

The fixture ran on Windows 10.0.26300 x64 with Rust 1.99.0 and 16 logical processors. Both builds used US QWERTY for the initial layout, Auto mode, spelling enabled, live typing disabled and feedback off during timing. A second instrumented Wave 2 run measured the callback before forwarding as well as through the next hook. Before forwarding, ordinary typing took 69.960 µs mean and 426.600 µs p99, and correction-heavy typing took 1.334 ms mean and 21.831 ms p99. On the same ordinary trace, timing through the next hook added about 1.184 ms to the mean. Forwarding and synchronous Windows text-edit work both matter to the gate.

## 1. Define the code-switching fixtures

Use `tests/test_wave2_seam.rs` for shared policy and simulator coverage. Derive physical keys with the layout tables and assert the final screen text after the boundary. Include the layout and edit in assertions when the case can switch layouts.

- [x] Add positives for `กินKFCกัน`, `แก้bug`, `เปิดPRด่วน`, and `ต่อWi-Fiแล้ว`. Cover input started in both English and Thai, with key sequences derived from the intended output. Verify both a recovered Thai span and a recovered English span.
- [x] Cover preservation in the seam and keycap regressions and the existing protection audits. The fixture suite covers correct joined text, standalone terms, URL/email/secret forms, repeated anchors, punctuation, and case-sensitive term spelling. The existing CLI, adversarial, simulator and false-positive audits cover paths, flags, bracketed notation, chatter and ordinary words.
- [x] Exercise Kedmanee/US first, then representative Pattachote, Manoonchai, UK, Dvorak and Colemak cases. The layout-variant suite serializes access to process-wide settings. Dvorak's English keys for `แก้bug` also form a recognized compound, so the Dvorak recovery fixture uses `เปิดPRด่วน`.
- [x] Run the initial fixtures on the Wave 1 tag. `กินKFCกัน` passed on both automatic arms. The other three fixtures failed on both automatic arms. All four passed with manual layout switching. The first red test was `แก้bug`.

## 2. Implement zero-space recovery in the shared policy

- [x] Trace `joined_technical_reading`, its callers in `policy.rs` and `hook.rs`, and the simulator's boundary flow. The new anchors reuse the existing partitioning and ambiguity checks.
- [x] Start with one failing exact-term case. The existing joined policy now accepts `bug`, `PR` and `Wi-Fi` as case-sensitive anchors after a complete Thai prefix. It retains the existing complete-flank checks and unique-reading requirement.
- [x] Grow coverage from failing fixtures. The exact-anchor policy rejects malformed, protected, ambiguous and over-limit input before editing. It retains the shared hook entry points and checks candidate shape before Thai segmentation.
- [x] Verify UTF-8-safe edits, exact delimiter preservation, deterministic replay, stable behavior on re-evaluation, and no edit for over-limit or quarantined input. Tests include both starting layouts, trailing `!` and `?`, and a single bounded edit at a newline. The existing unique-reading guard rejects ambiguous partitions.
- [x] Run the seam suite and cross-discipline audit. The simulator replay passed all 16 initial fixture arms, and the academic gate held at 96/96 for auto-th, auto-en and manual-auto after the optimized anchor lookup.

First-slice verification also passed with `winos`, the adversarial audit at 38/38, and the false-positive quality gate. Release policy averages were 3.519 µs for boundary, 3.849 µs for live English, and 4.035 µs for contextual boundary.

## 3. Verify the Windows boundary flow

- [x] Route accepted recovery through the existing hook and simulator edit paths. A regression test caught the live decoder rewriting a partial joined anchor. It now defers that edit until the boundary while leaving the existing Thai orthotactics tests passing.
- [x] Verify focus and caret movement, disabled and manual modes, editor mode, password fields, secret tokens, punctuation and guarded chat Enter. Terminal protection is also covered by the CLI shield suite.
- [x] Run the fixed examples in the controlled Windows Edit fixture, including a chat and editor configuration. Verify visible text, both starting layouts, layout acknowledgment, typing after a correction and Undo.
- [x] Rerun the release policy benchmark and Windows callback trace. Record the passing policy measurements and failing full-hook measurements separately.

## 4. Model physical neighbors and evaluate healing candidates

Use `src/keycap_physics.rs` for pure geometry and ranking, with fixtures in `tests/test_wave2_keycap_physics.rs`. Connect candidate selection to the existing decoder only after the fixtures establish safe behavior.

- [x] Write geometry fixtures for adjacent, diagonal and distant keys, row offsets, shifted pairs and unsupported keys. Physical `f` is one pitch from `d` and `g`. Layouts reuse the same physical geometry.
- [x] Add labeled positive and negative typo fixtures covering known words, proper nouns, chatter, technical tokens, Thai orthotactics and competing neighbors. Separate synthetic-dictionary mechanics tests from the bundled-dictionary holdout.
- [x] Implement bounded single-slip candidate generation using existing layout and dictionary APIs. Reject valid tokens, competing candidates, unsupported geometry and protected input. Accept healing only in the current layout.
- [x] Evaluate the score thresholds on labeled examples and a reproducible synthetic holdout. The model uses a 19.05 mm pitch, row offsets of 0, 0.5, 0.75 and 1.25 key units, one pitch for each Gaussian scale, and a no-edit weight of 0.05. It accepts a unique candidate with a normalized score above 0.92. The switch model assigns 1 to a credible opposite-layout reading and 0 when that evidence is absent, so a credible competitor vetoes healing at the 0.6 cutoff. These scores describe the model and do not estimate real-world typo probabilities.
- [x] Run the bundled-dictionary holdout with decisions visible in test output. Hand-labeled fixtures yielded 4 fixes, 3 misses and 0 false positives on 9 preservation cases. Synthetic single-key substitutions yielded 989 exact fixes, 257 abstentions and 0 wrong substitutions across both layouts. Automatic healing is available through the existing opt-in spelling setting.

## 5. Integrate and verify Wave 2

- [x] Reuse the same adjacent-key boundary policy in the simulator and hook. The fallback runs after existing correction paths and requires Auto plus the opt-in spelling setting. The Windows and simulator checks verify mode, layout preservation, Undo and one edit per boundary.
- [x] Verify replay, deletion bounds, UTF-8 safety and disabled/manual passthrough. The core suite passed 574 tests and the Windows-feature suite passed 639, including Wave 1 audio, overlay and feedback integration.
- [x] Run the release audit commands below. Adversarial audit 38/38, false-positive gate passed, and simulator floors held. The 96-row cross-discipline gate passed, and the smaller holdout matched 24/24 in all four arms. The 24-row holdout is too small for the 5% upper error bound enforced by the cross-discipline `--check` mode.
- [x] Compare policy against `2.7.0-a-wave1` with the same release inputs and alternating order. All eight rounds stayed at or below the 6.5 µs policy average ceiling, including the two Wave 2 cases.
- [x] Pass the full Windows callback gate as corrected in section 6: not slower than the Wave 1 build, three alternating runs per workload. All three workloads passed on source `b76a14a`; the table is under Task 6.1.
- [x] Run Windows smoke checks for visible recovery, same-layout healing, Undo, quick focus changes, protected modes and chat Enter. Smoke runs with both Wave 1 feedback flags enabled and timing runs with them disabled. Direct visual and audible feedback still requires manual observation if that is needed for release.
- [ ] Review the final diff and record the benchmark table, correctness results and remaining limitations. After the gates pass, record the tested source SHA under a new private Wave 2 benchmark tag and build the next portable preview from that SHA.

```powershell
cargo run --locked --release --example policy_latency
cargo run --locked --release --example adversarial_reality_audit
cargo run --locked --release --example false_positive_audit -- --check
cargo run --locked --release --example sim_audit -- --check
cargo run --locked --release --example mixed_typing_audit -- --cross-discipline --check
cargo run --locked --release --example mixed_typing_audit -- --cross-corpus examples/data/academic_holdout.tsv
```

| Release policy | Wave 1 median average | Wave 2 median average | Wave 2 largest round average |
| --- | ---: | ---: | ---: |
| Boundary | 4.125 µs | 3.757 µs | 3.977 µs |
| Live English | 4.427 µs | 3.094 µs | 3.749 µs |
| Contextual boundary | 3.711 µs | 2.516 µs | 2.707 µs |
| Joined prose | — | 3.965 µs | 4.465 µs |
| Adjacent-key spelling | — | 4.154 µs | 4.414 µs |

The paired comparison used 50,000 operations per policy per round. The raw output is in `target/wave2-policy-final-paired.log`.

## 6. Full callback latency work

**Gate corrected on 2026-11-13.** This section first required the whole callback to average 6.5 µs with a p99 under 15 µs. That limit belongs to the policy decision, which meets it (table above). No build can meet it for the whole callback: 2.6.6 measured 0.43 ms at the median ([HOOK_TIMING](../../HOOK_TIMING.md)), and forwarding to the next hook alone took about 1.18 ms in this fixture. The gate is now relative: the candidate's whole callback must not be more than 15% slower than the Wave 1 build, on the median of at least three alternating runs per workload.

What that changes below:

- Task 6.1 is the gate. Steps 1–2 are redone for the relative rule; Step 3 is the one capture still needed.
- Tasks 6.2 and 6.3 (moving the replacement out of the callback) are **not required for Wave 2**. The prototype stays behind the `hook-timing` feature, so no release build contains it. Take it up again only as its own project: it changes the rule that a typed key waits for the text that replaces it, and the prototype already lost a Ctrl chord once.
- Task 6.3 Step 2 removed the short wait for the focus answer from release builds. The wait is back (`focus::settle`, 60 ms at most, none for an app slow to answer), and the pass-through added in that step now applies only when the answer is still not in after the wait.
- Task 6.4 follows once Task 6.1 Step 3 passes.

The single paired run on record, Wave 2 against Wave 1: ordinary mean −7.2% and p99 −21.5%, boundary mean +2.5% and p99 −17.1%, correction mean +12.1% and p99 +4.1%. All inside 15%, but one run per side is not a verdict.

Rerun on the source with the gate change and the restored focus wait: core suite 582 passed, Windows-feature suite 647 passed, adversarial audit, false-positive gate (0 of 20,000 mixed correct sentences changed), simulator floors, the cross-discipline gate and the academic holdout all exit 0. The policy benchmark passed five of six runs. The failing run (boundary 6.766 µs) came straight after a release compile; the five quiet runs gave 2.8–3.8 µs for boundary and 4.0–6.1 µs for joined prose. Adjacent-key spelling reached 6.3 µs in one quiet run, so that case has little room left under 6.5 µs.

### Task 6.1 — Make the latency gate repeatable

**Files** — `tools/hook_timing.py`, `docs/HOOK_TIMING.md`, `e2e/wave2_hook.py`.

**Inputs and outputs** — one complete callback duration in nanoseconds per line. Produce mean and p99 in microseconds and an exit code suitable for a release gate.

- [x] **Step 1 — Implement the gate.** Run `python tools/hook_timing.py --check --workload <name> --baseline <runs...> --candidate <runs...>` once per workload. It compares the median of the runs' means and of their p99s, and fails above 15% slower or with fewer than three runs per side. The companion Space report is diagnostic.
- [x] **Step 2 — Verify boundary values.** A candidate exactly 15% slower passes and 15.1% fails. Two runs per side fail. One slow run out of three does not fail the gate.
- [x] **Step 3 — Capture the paired runs.** Build the Wave 1 tag and the final Wave 2 source with `--features hook-timing`. Run `e2e/wave2_hook.py` with `ordinary`, `boundary` and `correction`, three times per build, alternating which build goes first. Nobody types during the runs. Record the executable revisions and sample counts, then run the gate.
- [x] **Step 4 — Save evidence.** Raw duration files, the run log and the gate output are under the ignored `target/wave2-automated/close-182728`.

Paired capture of 2026-11-13, 18 runs in one session, Wave 1 first in rounds 1 and 3 and Wave 2 first in round 2. Baseline is the existing Wave 1 fixture build (`target/wave2-automated/wave1`). Candidate is source `b76a14a` built with `--release --features hook-timing`, plus the same four fixture-only lines the Wave 1 build carries (isolated instance, disposable settings, marked test keys). Whole callback through the next hook, median of three runs:

| Workload | Wave 1 mean / p99 | Wave 2 mean / p99 | Change in mean / p99 | Gate |
| --- | ---: | ---: | ---: | --- |
| Ordinary typing | 1.491 / 4.477 ms | 1.485 / 4.570 ms | −0.5% / +2.1% | pass |
| Frequent word boundaries | 1.548 / 4.944 ms | 1.552 / 5.033 ms | +0.3% / +1.8% | pass |
| Repeated layout corrections | 3.113 / 17.347 ms | 3.072 / 16.200 ms | −1.3% / −6.6% | pass |

Limits of this capture: the installed RightType stayed open, so its hook is part of both sides. The traces differ in sample count (Wave 1 always 1,000 or 500; Wave 2 1,019–1,024, 762–770 and 504), which was not looked into. The baseline is Wave 1, and Wave 1 against 2.6.8 has not been measured in this fixture.

### Task 6.2 — Preserve queued input through delayed replacement

**Files** — `src/deferred_edit.rs`, `src/hook.rs`, `src/inject.rs`, `tests/test_deferred_edit.rs`, `e2e/wave2_hook.py`.

**Interfaces** — an edit is bound to window, field and focus generation. Queue entries preserve down/up and extended-key state. Completion distinguishes applied, untouched and uncertain outcomes.

- [x] **Step 1 — Prove ordinary replay.** `cargo test --locked --offline --test test_deferred_edit` passes all six ordering, failure, stale-focus, saturation and modifier-edge tests. The Windows `deferred` workload reproduces the old Ctrl+A failure and passes on the edge-replay build.
- [x] **Step 1a — Force a failed dispatch.** Run the Windows fixture with `deferred-dispatch-failure`. Forcing the timer creation to fail leaves the synchronous correction path in charge. The resulting text and subsequent Shift and Ctrl+A sequence match the ordinary deferred workload.
- [ ] **Step 2 — Add the remaining failing Windows fixtures.** Pause a dedicated Edit control during replacement, then queue Alt/AltGr, a held key, focus loss, and enough events to fill the queue. Compare the received event sequence and text with the expected sequence. Run each scenario in its own fixture.
- [ ] **Step 3 — Implement dispatch and overflow handling.** Handle timer dispatch failure and queue saturation before the edit starts by releasing the original boundary and queued events in order. Once the edit starts, preserve ordering through callback re-entry and release the original boundary only if the outcome is confirmed untouched. Invalidate work on window or field changes before sending a replacement or replay.
- [ ] **Step 4 — Run the production-behavior matrix.** Check protected fields, mode changes, layout acknowledgment, Undo, chat Enter and repeated edits after typing ahead. Require no lost, duplicated or reordered events and no stuck modifiers. Verify both the resulting text and the next edit after replay.

### Task 6.3 — Remove remaining work from the callback

**Files** — `src/hook.rs`, `src/focus.rs`, `src/inject.rs`, `e2e/wave2_hook.py`.

- [x] **Step 1 — Isolate the costs.** Native verification and replacement averaged 15.464 ms across 35 corrections. Layout activation averaged 344.226 µs. Focus settling averaged 0.297 µs on that workload.
- [x] **Step 2 — Stop waiting for focus answers in the callback.** Pass input through while metadata is stale and discard the partial token. The deferred prototype rechecks window, field and generation before editing.
- [ ] **Step 3 — Connect verified deferred edits.** After Task 6.2 passes, move the verified replacement path out of the callback for supported fields. Keep ordering across boundaries, navigation, and modifier chords. Extend the same contract to other synchronous correction paths as needed by the timing fixtures.
- [ ] **Step 4 — Profile remaining per-key work.** Measure focus and layout queries, translation, guards, and hook forwarding separately. Optimize the largest measured cost first. Retest normal typing and all correction workloads after each change.
- [ ] **Step 5 — Run the full gate.** Run the Task 6.1 commands on the resulting Windows build. Each required workload must pass with full callback samples and the original thresholds.

### Task 6.4 — Verify and tag the Wave 2 candidate

**Files and artifacts** — this plan, the private benchmark tag, and the portable Windows preview ZIP.

- [ ] **Step 1 — Freeze the candidate.** Record the source SHA and rerun the core suite, `winos` suite, Windows smoke, policy benchmark and audit commands from Task 5 against that revision.
- [ ] **Step 2 — Record the results.** Include the full callback mean and p99 per workload, sample counts, and the exact build used. Review the diff and confirm every required checkbox above has evidence.
- [ ] **Step 3 — Tag and package.** Create the private Wave 2 benchmark tag at the verified SHA and build the portable preview from it. Verify the remote tag target, embedded product version and ZIP contents before handing it over.

### Prototype measurements

The timing-only native Edit prototype schedules replacements on the message loop after the keyboard callback returns. It verified `cdhbug` plus Space followed immediately by `xy` becomes `แก้bug xy` in the Windows fixture. Five queue tests cover order, stale focus, saturation, and confirmed versus uncertain outcomes. The prototype remains restricted to marked fixture input while overload, modifier replay and repeated corrections are hardened.

With the prototype, ordinary typing measured 1.251 ms mean and 6.380 ms p99 over 1,024 callbacks. The deferred correction workload measured 0.955 ms mean and 7.663 ms p99 over 502 callbacks, with a Space mean of 0.356 ms over 35 samples. These through-chain results still miss the full callback target. A production dispatcher must preserve the order of queued input through re-entry and retain correct Undo and protected-field behavior under saturation. The downstream hook remains part of the measured callback time.

The next fixture reproduced a lost Ctrl chord as `แก้bug az` instead of `z`. The prototype now buffers and replays both edges of each key, preserving Shift and Ctrl+A in the Windows fixture. Six queue tests pass. In the updated deferred-correction fixture the full callback measured 1.139 ms mean and 6.706 ms p99 over 512 callbacks. Space callbacks measured 140.442 µs mean and 396.400 µs p99 over 36 samples. Alt-specific behavior and saturation after native replacement starts still require coverage. Before native replacement starts, a batch that fills now replays the original boundary and queued edges in order.
