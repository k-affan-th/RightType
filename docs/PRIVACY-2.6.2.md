# RightType 2.6.2 Privacy Policy

This policy applies to RightType 2.6.2 for Windows, including the installer submitted to WinGet.
Published 19 December 2026.

## How RightType processes text

RightType uses a global keyboard hook to detect and correct Thai and English keyboard layout
mistakes. It processes recent keystrokes in memory for corrections, suggestions and undo.
It checks the active app and field to apply your settings and skip recognized password fields
and blocked apps. You can pause processing from the tray menu.

RightType can read text near the caret to verify corrections. When you ask it to convert a
selection or check a field, it can read the field through Windows accessibility or text controls.
Some controls require reading the whole field to extract a selection. RightType does not keep
a keystroke log.

Clipboard commands and macros that use clipboard text can read or insert it into the active app.
If you enable the optional clipboard fallback for selections, clipboard history, sync services
or other apps may capture the selection before RightType restores the clipboard.

## What stays on your PC

RightType stores plain files under `%APPDATA%\RightType`.

- `config.toml` stores preferences such as hotkeys, app names and modes, snippets and macros.
- `learned.txt` stores words you teach or import. With learning enabled, RightType can also
  save repeated words and words you restore by undoing a correction.
- Optional features save daily correction counts in `stats.toml`, language counts by program
  and field type in `contexts.toml`, and typing practice scores in `practice.txt`.

You can clear learned words in Settings. To remove these local files, quit RightType and
delete the folder. Separately delete any exports, saved reports and copies in sync folders.

## Sharing and contact

RightType makes no network connections and sends no telemetry to the developer.
If you choose a synced folder for settings or learned words, your sync provider may upload
those files. Update checks open GitHub in your browser. If you save a diagnostic report,
it can include app names, field classes, timings and word lengths. Review it before sharing.

For privacy questions, open a public issue at <https://github.com/k-affan-th/RightType/issues>.
Please omit private text and personal information.
