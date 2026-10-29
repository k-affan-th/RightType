# RightType Vision (private)

Updated 2026-10-29. Target: an autopilot for the keyboard that fixes wrong-layout text as you type, on-device, with no setup friction, on Windows and macOS. Unfumble (Mac) is the closest reference; the aim is the same feel with better accuracy and more trust.

## What Unfumble shows (Product Hunt page; unverified beyond that page)

- Auto, word by word, live (even mid-word), mixed-language sentences fixed per word.
- Menu bar app; hash maps instead of AI; claims latency under 10 ms.
- On-device only; "keystrokes never leave your Mac".
- Languages listed: English, Hebrew, Russian, Arabic, Ukrainian, Greek, Thai.
- Free tier: first 100 fixes. Paid tiers not described.
- A separate search did not confirm Thai; check its site before quoting this.

## What RightType already has that it does not advertise

- Measured quality gate (`false_positive_audit`, `typing_benchmark --check`): "never convert a correctly typed word" with numbers.
- Undo for every correction (`Shift+Backspace`), Suggest/Manual modes, per-app behavior.
- No network code; THREAT_MODEL.

## Gaps to close (ordered)

1. Menu-bar/tray-first UX on both OSes: one icon, state at a glance, per-app pause, first-run in under a minute.
2. Live feedback that does not feel hostile: `live_typing` switch (done), editors default off (in progress).
3. Shared engine for both OSes: E0 (actions API) then `righttype-ffi` (in progress), per docs/ROADMAP_MACOS.md.
4. Mac delivery: event tap first (M3), Input Method spike (S0) as the possible differentiator.
5. Public numbers: publish accuracy and latency tables per release.

## Positioning

"Same autopilot feel, with a measurable no-false-fix guarantee and a log-free design." The moat is quality, trust and speed of iteration, not secrecy of code (see ROADMAP principles).
