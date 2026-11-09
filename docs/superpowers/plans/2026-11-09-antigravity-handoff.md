# RightType handoff for Antigravity

## Start here

- Work in the private repository at `D:\GitHub\RightType\RightType-private` on branch `beta`. Its origin is `k-affan-th/RightType-private`. Keep development, commits, and any review on the private side. The parent directory is a separate checkout. The user authorized a local commit for this handoff.
- The committed worktree has `Cargo.toml` version `2.6.3`. The Windows measurements below came from the isolated diagnostic snapshot at `target/beta7-context-candidate`, which follows the Store 2.6.8-based beta lineage and reports `2.6.9-beta.7`. The historical 2.6.8 source reference is `8bd26bb` in the parent checkout. Preserve the differences between the two source bases when applying changes. Use a distinct Cargo target directory per snapshot, especially for snapshots that have the same package version.
- Local reference binary is `target/cross-discipline-baseline/beta7-context-protected-debug.exe`, SHA-256 `88915A515D14351ACC12EDFD6FD94D32F7D8A56A41E394E29B01F911DF7D98F4`. The snapshot, binary, and raw results live under ignored `target/` and are available in this workspace. If working in another checkout, build a diagnostic from the committed source for development and reconstruct the release-line snapshot separately before claiming a versioned comparison. The installed Store app was outside the test run.

## Changes to preserve

- Shared layout policy handles clear live Thai-to-English recovery, exact technical spans embedded between Thai chunks, and bounded expressions across spaces. `src/policy.rs` contains `contextual_reading`, `src/recent.rs` tracks contiguous eligible words, and `src/sim.rs` exercises the policy without Windows. Contextual correction still runs at the final token boundary.
- `src/hook.rs` checks the visible suffix and current focus before a contextual edit through `src/inject.rs`. The physical separator goes through once. An uncertain write invalidates the history and stops another rewrite for that key. Undo after Space verifies the corrected suffix and restores the text actually visible before the edit. Enter and Tab end the contextual run. Explicit user flips protect their words from contextual Auto.
- Shift+Backspace preserves repeated spaces and recognizes repeated Backspace taps while the user physically holds Shift, including the SendInput fallback. Plain Backspace after Shift release deletes normally. Auto gives a complete mixed-language reading precedence over scanner timing, and numeric scanner input retains its existing behavior.
- Double Shift and Command Palette share the categorized symbol catalog. Right Alt preserves the held-modifier behavior. Agentic workspaces follow the normal global mode unless the user assigns an app mode. Keep future correction rules shared across apps.

## Verified baseline

| Windows Edit Auto across both starting layouts | Beta 6 | Beta 7 |
| --- | ---: | ---: |
| Original 12-discipline corpus | 170/192 | 173/192 |
| Broad 24-sentence challenge | 21/48 | 25/48 |
| New 16-sentence contextual challenge | 13/32 | 28/32 |

The paired results showed zero pass-to-fail cases. The protected diagnostic build passed 438 Rust tests and 12/12 focused Windows checks per route for native Edit and forced SendInput. The Windows checks cover Space, Enter, Tab, caret movement, exact Undo, line isolation, and a manual flip that must survive later contextual Auto. The earlier contextual build failed that last case on both routes. The expanded policy audit passed with 0/20,000 proposed contextual edits to correctly typed synthetic mixed sentences. That is a policy-level result.

The 14/16 per starting layout on the new challenge has a Wilson 95% lower bound of about 64%. The release gate requires a lower bound of at least 80% per starting layout and a one-sided 95% false-positive upper bound of at most 5% on representative data. The user wants to aim for 100% on difficult cases where the intended reading can be established. The broad challenge and small sample keep the release gate open. Treat previously inspected corpora as development evidence for the next rule change.

## Reproduce and continue

Run from the private repository root. Use a debug build with `winos` and isolated-hook support for Windows tests. The runner creates a temporary configuration and requires the fixture to remain in the foreground.

```powershell
cargo test --locked --all-targets --features winos
cargo run --locked --release --example false_positive_audit -- --check
cargo run --locked --release --example policy_latency
cargo run --locked --example mixed_typing_audit -- --cross-discipline --check
cargo run --locked --example mixed_typing_audit -- --cross-corpus examples/data/academic_context_holdout.tsv --check
python e2e/live_navigation.py path/to/debug/righttype.exe --context
python e2e/live_navigation.py path/to/debug/righttype.exe --context --keys-only
python e2e/live_navigation.py path/to/debug/righttype.exe --cross-arm auto-th --cross-corpus examples/data/academic_context_holdout.tsv
```

Repeat the corpus run for `auto-en`, `manual-auto`, and `manual-off`. The small challenge returns a failed statistical gate even when the test run itself completes. The benchmark snapshots before the final explicit-flip guard and the final protected smoke-test logs are both under `target/cross-discipline-baseline`.

1. Add a failing case for generalized but unambiguous notation such as `q < 0.05` and preserve literal labels such as `N = 0007`. Use positive and negative pairs before extending the grammar. An actual statistical p-value and a label such as `p = 2` carry different evidence.
2. Add per-key checkpoints around the first point a phrase is disambiguated, the first visible edit, the next key, and the separator. Measure end-to-end latency and verify layout acknowledgment, caret, focus change, and fallback behavior. Expand to Word and a browser after the Windows Edit fixture passes.
3. Use explicit confirmation for readings that are indistinguishable from the available keystrokes and context, such as some uses of `sd` and `หก`. Track Auto accuracy, abstentions, and success after confirmation separately.
4. Freeze a new, challenging holdout before evaluating the next candidate. Keep both starting layouts, correct-input controls, and independent samples for confidence bounds. A broad shape trial reached 30/48 on the previous challenge but changed 159/50,800 protected unknown-Thai examples. The narrower formula-only trial changed 128/50,800. Both exceeded the existing limit of 120 and were removed.

See [quality gates and Windows results](2026-11-09-beta6-quality-gates.md), [the cross-discipline plan](2026-11-08-adversarial-mixed-typing.md), and [the Beta 4 benchmark](2026-11-08-beta4-benchmark-and-review.md).
