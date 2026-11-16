r"""Real-app check of alternative-reading offers (2.7.0): where no rule may
choose between two readings of the keys, the text stays as typed and the other
reading is held for the Accept hotkey (Alt+CapsLock).

    RIGHTTYPE_EXE=path\to\debug\righttype.exe python alt_offers_repro.py

Two cases, typed on the Thai layout into a text box in a web page (as
ci_sweep.py does) and in Windows 11 Notepad when it is installed:

* `ok` typed after Thai on the Thai keyboard is นา on screen; Accept writes
  the English back.
* A lone number key between words (`3` is `-` on the Thai keyboard), with the
  unit typed after it: Accept writes the digit, the later word stays.

Without Accept the field must hold exactly what the keys typed. Exits 0 when
all cases pass.
"""
import os
import subprocess

import ci_sweep as cs
import full_sweep as fs

TH = cs.HKL_TH

# (name, physical keys typed on the Thai layout, as typed, after Accept)
CASES = [
    # ทีม, then the keys o k (นา on the Thai keyboard)
    ("ok after Thai", "mu, ok ", "ทีม นา", "ทีม ok"),
    # ลูกอายุ, the key 3 (a dash on the Thai keyboard), then ขวบ
    ("lone digit before a unit", "]^dvkp6 3 -;[ ", "ลูกอายุ - ขวบ", "ลูกอายุ 3 ขวบ"),
]


def cases(t):
    for name, keys, as_typed, taken in CASES:
        fs.run(t, f"alt offer: {name} left as typed", keys, as_typed, layout=TH)
        fs.run(t, f"alt offer: {name} taken with Accept", keys, taken, layout=TH,
               then=[fs.accept])
    # Tab is Tab: it never takes the lone-digit or the Thai-word offer.
    fs.run(t, "alt offer: Tab does not take a lone digit", "]^dvkp6 3 ", "ลูกอายุ -",
           layout=TH, then=[lambda: cs.tap(0x09)])
    fs.run(t, "alt offer: Tab does not take ok after Thai", "mu, ok ", "ทีม นา",
           layout=TH, then=[lambda: cs.tap(0x09)])
    # Accept switches the keyboard to English (the digit's language). A Thai
    # word typed on the Thai keys right after is then read by the ordinary
    # rules (wrong layout, at its Space).
    fs.run(t, "alt offer: Thai typed right after accepting a digit", "]^dvkp6 3 -;[ ",
           "ลูกอายุ 3 ขวบ แล้วครับ", layout=TH, then=[fs.accept, lambda: fs.type_keys("c]h;8iy[ ")])


def main():
    cs.user32.LoadKeyboardLayoutW("0000041E", 0)
    cs.user32.LoadKeyboardLayoutW("00000409", 0)
    cs.write_sweep_config()
    try:
        proc = fs.start_rt()
        cs.CURRENT[0] = proc
        t = cs.Page()
        try:
            if cs.user32.GetKeyState(fs.CAPS) & 1:
                cs.tap(fs.CAPS)
            cases(t)
        finally:
            t.close()
        # Windows 11 Notepad, when it is there.
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
        try:
            n = cs.Notepad11()
        except cs.SkipTarget as why:
            print(f"notepad11 skipped: {why}", flush=True)
        else:
            proc = fs.start_rt()
            cs.CURRENT[0] = proc
            try:
                n.focus()
                cases(n)
            finally:
                n.close()
    finally:
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
    rows = [r for r in fs.RESULTS if "alt offer:" in str(r[1])]
    failed = [r for r in rows if not r[2]]
    print(f"alt offers: {len(rows)} cases, {len(failed)} failed", flush=True)
    print(f"CapsLock at the end: {cs.user32.GetKeyState(fs.CAPS) & 1}", flush=True)
    os._exit(1 if failed or not rows else 0)


if __name__ == "__main__":
    main()
