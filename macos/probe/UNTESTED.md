# UNTESTED: nothing in this folder has ever run on a Mac

Written on Windows from memory of public APIs. Expect compile errors and wrong guesses; the first Mac run is also the first compile. Fix and re-run before trusting any result. Contract: [docs/MAC_TEST_PLAN.md](../../docs/MAC_TEST_PLAN.md).

## Assumed, not checked

**Toolchain**
- `swift file.swift` (immediate mode) works with these scripts, runs them in Swift 5 language mode, and top-level code and globals compile without concurrency errors. If Swift 6 mode complains, compile with `swiftc -swift-version 5`.
- Swift signatures as remembered: `CGEvent.tapCreate`, `CGEvent.tapEnable/tapIsEnabled`, `CGPreflightListenEventAccess/PostEventAccess`, `TISCreateInputSourceList` (nil filter, `.takeRetainedValue() as? [TISInputSource]`), `TISGetInputSourceProperty` + `Unmanaged<CFString>`, `IsSecureEventInputEnabled` via `import Carbon`, `keyboardSetUnicodeString`.
- Each script duplicates the PRELUDE block; the five copies must stay identical.

**Permissions**
- The permission is attributed to the terminal app that launched `swift`, not to the script. The tester must grant it to that terminal.
- Toggling Input Monitoring may show "Quit & Reopen" and kill `run.sh`; resume is via `~/.rt-probe-work/done.txt`.
- `CGPreflightListenEventAccess()` and `AXIsProcessTrusted()` reflect a revoke while the process runs. If they do not, P5 reports `skip` ("revoke not observed").
- Creating a tap without permission returns nil (does not hang), and the OS prompt may or may not appear (P1 asks the tester what they saw).

**Permission gate (`preflight.swift`, `need_state` in `run.sh`)**
- Reads `AXIsProcessTrusted()` / `CGPreflightListenEventAccess()` in a fresh `swift` process each time, assuming a grant made while `run.sh` waits is visible to the next process. If a grant needs a terminal restart, the tester can answer `f` to go on anyway.
- The `x-apple.systempreferences:...Privacy_Accessibility` / `Privacy_ListenEvent` URLs open the right panes (remembered, unchecked on macOS 27).
- A step that dies leaves `CRASH <step> rc=<n>` in the lines file; `assemble.py` copies the exit code into the provisional row.
- `.github/workflows/macos.yml` compiles every script, builds the spike and runs `run.sh` with all steps skipped on a hosted Mac. It cannot grant permissions or press keys.

**Taps and timing**
- Timeouts are delivered as `.tapDisabledByTimeout` to our own callback; whether 200 ms triggers one is unknown (T1 escalates to 1.5 s). Re-enable happens only on timeout, never on user-input disable.
- `readLine()` is always preceded by pumping the run loop so a live tap is never starved; the pump uses `poll` on fd 0.
- Terminal echo is switched off with `termios` while the tester types so nothing typed is displayed or buffered into later prompts.
- T4 times an empty callback, so it is a floor for callback cost, not the engine's cost.

**Secure Input / keyboards**
- A local `file://` page opened in Safari with `open -a Safari` is enough for a password field.
- `TISSelectInputSource` is called from the main thread; the target is the first other selectable source whose id contains `keylayout`.
- The input-source-changed notification is `kTISNotifySelectedKeyboardInputSourceChanged` on `DistributedNotificationCenter`, delivered to a command-line process.

**Thai injection**
- Events posted to `.cghidEventTap` with a Unicode string reach the frontmost app; one scalar per key press. Posting needs Accessibility (checked and recorded, not enforced).
- W6 assumes one synthetic backspace deletes one scalar. The question to the tester measures that (scalar vs cluster); a cluster result is recorded as `fail` with the unit in `observed`.
- The tool refuses to inject if Terminal, iTerm, Ghostty or Warp is frontmost after the countdown.

**Input method spike (`imk-spike/`)**
- Info.plist keys (`InputMethodConnectionName`, `InputMethodServerControllerClass`, `ComponentInputModeDict`, `tsInputModeListKey`, `tsVisibleInputModeOrderedArrayKey`, `TISIntendedLanguage`) follow common samples from memory. No icon is declared; macOS may refuse or hide the source without one.
- Ad-hoc signing (`codesign --sign -`) is enough for `~/Library/Input Methods`; a log out/in may be needed before it shows in Settings. It appears under Thai because of `TISIntendedLanguage`.
- Marked text uses a plain underline attribute instead of `mark(forStyle:)`. `handle(_:client:)` is used rather than `inputText(_:client:)`, with `recognizedEvents` returning keyDown.
- The spike keeps no keystrokes: any letter or digit shows the canned `ก้าวไกล`, space commits it.

**Report**
- `assemble.py` uses the last RESULT per `(id, app)`, then folds per-app rows into one result per id (worst status wins, `observed` joined as `app: text | ...`, truncated to 200 chars, metrics of the first row; the validator rejects duplicate ids). It writes `tool.name = "rt-probe"` and `version = "0.1.0"` as in the contract example, omits empty `app`/`notes`, always writes `metrics` (numbers only). A fake-input report passes `cargo run --example rt_probe -- validate`; real output untested.
- Steps that never printed a RESULT become `skip` with `observed: "not run"`.

## Riskiest guesses
1. Swift compile issues in the tap callbacks and TIS bridging.
2. Whether the Input Method bundle is accepted by macOS as written (plist, signing, no icon).
3. Revoke-while-running (P5) may hang or kill the terminal; the provisional `unknown` result is written first so a crash still leaves a trace.
