"""Real-app check of remembered lines (2.7.0, Task 7):

    RIGHTTYPE_EXE=path\\to\\debug\\righttype.exe python phrases_repro.py

Runs in Windows 11 Notepad:
1. With `remember_lines = true`: type one line three times (Enter after each),
   then type its first 8 characters and press Tab -> completes the full line
   and writes `%APPDATA%\\RightType\\phrases.txt`.
2. With `remember_lines = false` (default): type the same line three times ->
   `phrases.txt` is NOT created/written and Tab does NOT complete it.
"""
import os
import subprocess
import time

import ci_sweep as cs
import full_sweep as fs

ENTER = 0x0D
TAB = 0x09
LINE = "Thanks for reaching out today"
PREFIX = LINE[:8]  # "Thanks f"


def write_phrases_config(remember_lines: bool):
    cs.write_sweep_config(keys=f"remember_lines = {'true' if remember_lines else 'false'}\n")
    phrases_file = fs.DATA / "phrases.txt"
    if phrases_file.exists():
        phrases_file.unlink()


def main():
    cs.user32.LoadKeyboardLayoutW("0000041E", 0)
    cs.user32.LoadKeyboardLayoutW("00000409", 0)
    phrases_file = fs.DATA / "phrases.txt"
    try:
        try:
            n = cs.Notepad11()
        except cs.SkipTarget as why:
            print(f"notepad11 skipped: {why}", flush=True)
            os._exit(0)

        try:
            # 1. Setting OFF (default): nothing written to phrases.txt, Tab stays Tab.
            write_phrases_config(False)
            proc = fs.start_rt()
            cs.CURRENT[0] = proc
            n.focus()
            n.clear()
            n.layout(fs.HKL_EN)
            for _ in range(3):
                fs.type_keys(LINE)
                fs.tap(ENTER)
                time.sleep(0.2)
            time.sleep(0.6)
            fs.check(
                n.name,
                "phrases: off writes nothing",
                str(phrases_file.exists()),
                "False",
            )
            n.clear()
            n.layout(fs.HKL_EN)
            fs.type_keys(PREFIX)
            time.sleep(0.4)
            fs.tap(TAB)
            time.sleep(0.6)
            raw_off = n.read().rstrip("\r\n")
            fs.check(
                n.name,
                "phrases: off leaves Tab as Tab",
                repr(raw_off),
                repr(PREFIX + "\t"),
            )

            # 2. Setting ON: 3 sightings remember the line; 8 chars + Tab completes it.
            subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
            write_phrases_config(True)
            proc = fs.start_rt()
            cs.CURRENT[0] = proc
            n.focus()
            n.clear()
            n.layout(fs.HKL_EN)
            for _ in range(3):
                fs.type_keys(LINE)
                fs.tap(ENTER)
                time.sleep(0.25)
            time.sleep(0.8)
            saved = phrases_file.read_text(encoding="utf-8").strip() if phrases_file.exists() else ""
            fs.check(n.name, "phrases: saved after 3 sightings", saved, LINE)

            n.clear()
            n.layout(fs.HKL_EN)
            fs.type_keys(PREFIX)
            time.sleep(0.4)
            fs.tap(TAB)
            time.sleep(0.8)
            got = n.read().strip()
            fs.check(n.name, "phrases: 8 chars + Tab completes line", got, LINE)
        finally:
            n.close()
    finally:
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)

    rows = [r for r in fs.RESULTS if "phrases" in str(r[1])]
    failed = [r for r in rows if not r[2]]
    print(f"phrases: {len(rows)} cases, {len(failed)} failed", flush=True)
    os._exit(1 if failed or not rows else 0)


if __name__ == "__main__":
    main()
