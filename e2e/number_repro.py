"""Real-app check of the reading after a number: the first short word after a
number typed on the Thai layout (RightType writes it as digits, and the layout
becomes English) is read as Thai when it is one Thai word or abbreviation.

    RIGHTTYPE_EXE=path\\to\\debug\\righttype.exe python number_repro.py

Types into a text box in a web page (as ci_sweep.py does), on the Thai layout.
Exits 0 when all cases pass. The "stays" cases must come out exactly as typed:
an English word after a number, also when its keys read as a Thai word.
"""
import os
import subprocess

import ci_sweep as cs
import full_sweep as fs

TH = cs.HKL_TH

# (name, physical keys typed on the Thai layout, what the field must hold)
# `o"` is น. (Kedmanee's period is Shift+the ง key).
CHANGES = [
    ("30 ปี", "ruj=kpvkp6 30 xu ", "พี่ชายอายุ 30 ปี"),
    ("08:30 น. then Thai", "g;]k 08:30 o\" 57'mujs,kp ", "เวลา 08:30 น. ถึงที่หมาย"),
    ("9:00-18:00 น.", "gxbf 9:00-18:00 o\" ", "เปิด 9:00-18:00 น."),
    ("14.30 น. นะ", "oyf 14.30 o\" ot ", "นัด 14.30 น. นะ"),
]
# English after a number: unchanged.
STAYS = [
    ("30 min", ".=hg;]k 30 min ", "ใช้เวลา 30 min"),
    ("50 usd", "ik8k 50 usd ", "ราคา 50 usd"),
    ("100 points", "wfh 100 points ", "ได้ 100 points"),
    ("10:30 am", "g;]k 10:30 am ", "เวลา 10:30 am"),
    ("20 off", "]f 20 off ", "ลด 20 off"),
    ("50 pcs", "lj' 50 pcs ", "ส่ง 50 pcs"),
    ("95 ok (keys read นา)", "8tcoo 95 ok ", "คะแนน 95 ok"),
    ("4521 id (keys read รก)", "s,kpg]- 4521 id ", "หมายเลข 4521 id"),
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
            fs.run(t, f"after-number: {name}", typed, want, layout=TH)
        # Shift+Backspace takes the word back as typed and RightType keeps it
        # English: the same words again leave it be.
        fs.run(t, "after-number: undone with Shift+Backspace", "ruj=kpvkp6 30 xu ",
               "พี่ชายอายุ 30 xu", layout=TH, then=[cs.flip])
        fs.run(t, "after-number: not repeated after an undo", "ruj=kpvkp6 30 xu ",
               "พี่ชายอายุ 30 xu", layout=TH)
        for name, typed, want in STAYS:
            fs.run(t, f"after-number: {name} unchanged", typed, want, layout=TH)
    finally:
        t.close()
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
    rows = [r for r in fs.RESULTS if "after-number" in str(r)]
    failed = [r for r in rows if not r[2]]
    print(f"number: {len(rows)} cases, {len(failed)} failed", flush=True)
    os._exit(1 if failed or not rows else 0)


if __name__ == "__main__":
    main()
