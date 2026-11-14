"""Real-app check of the look-back: a short Thai word at the start of a sentence
typed on the English layout is put right together with the word after it.

    RIGHTTYPE_EXE=path\\to\\debug\\righttype.exe python lookback_repro.py

Types into a text box in a web page (as ci_sweep.py does). Exits 0 when all
cases pass. The "stays" cases must come out exactly as typed: an English word
before Thai, and an abbreviation before Thai.
"""
import os
import subprocess

import ci_sweep as cs
import full_sweep as fs

# (name, keys typed on the English layout, what the field must hold)
CHANGES = [
    ("df + Thai", "df x6j,lucf'grnjvgibj,.s,j ", "กด ปุ่มสีแดงเพื่อเริ่มใหม่"),
    ("two keys + Thai", "xu ouh/o9dsoyd,kd ", "ปี นี้ฝนตกหนักมาก"),
    ("digits-keys + Thai", ".0 gpHo q djvoot ", "ใจ เย็น ๆ ก่อนนะ"),
]
STAYS = [
    ("ok + Thai", "ok ,uf9hv']y[m6d;yo ", None),
    ("English words", "the dog did it ", "the dog did it"),
    ("shell command", "mkdir tmp ", "mkdir tmp"),
]


def main():
    cs.user32.LoadKeyboardLayoutW("0000041E", 0)
    cs.user32.LoadKeyboardLayoutW("00000409", 0)
    cs.write_sweep_config()
    proc = fs.start_rt()
    cs.CURRENT[0] = proc
    t = cs.Page()
    try:
        if cs.user32.GetKeyState(fs.CAPS) & 1:
            cs.tap(fs.CAPS)
        for name, typed, want in CHANGES:
            fs.run(t, f"look-back: {name}", typed, want)
        # Shift+Backspace takes both words back as typed, and RightType learns
        # that the earlier word is English: the same words again leave it be.
        fs.run(t, "look-back: undone with Shift+Backspace", "df x6j,lucf'grnjvgibj,.s,j ",
               "df x6j,lucf'grnjvgibj,.s,j", then=[cs.flip])
        fs.run(t, "look-back: not repeated after an undo", "df x6j,lucf'grnjvgibj,.s,j ",
               "df ปุ่มสีแดงเพื่อเริ่มใหม่")
        # `ok` before Thai: the Thai part is converted, `ok` stays English.
        fs.run(t, "look-back: ok + Thai stays ok", STAYS[0][1], "ok มีดต้องลับทุกวัน")
        for name, typed, want in STAYS[1:]:
            fs.run(t, f"look-back: {name} unchanged", typed, want)
    finally:
        t.close()
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
    rows = [r for r in fs.RESULTS if "look-back" in str(r)]
    failed = [r for r in rows if not r[2]]
    print(f"lookback: {len(rows)} cases, {len(failed)} failed", flush=True)
    os._exit(1 if failed or not rows else 0)


if __name__ == "__main__":
    main()
