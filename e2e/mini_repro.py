"""A two-minute check of the cases that broke between 2.6.8 and 2.7.0-a-wave1.

    RIGHTTYPE_EXE=path\\to\\debug\\righttype.exe python mini_repro.py

Types the "keyboard states" cases of ci_sweep.py (an email, a web address, a
number and a time typed with the Thai keyboard on) into a text box in a web
page. Exits 0 when all pass, 1 when any fails: usable with `git bisect run`.
"""
import os
import subprocess

import ci_sweep as cs
import full_sweep as fs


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
        cs.keyboard_states(t)
    finally:
        t.close()
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
    wanted = ("email typed", "web address typed", "number typed", "time typed")
    rows = [r for r in fs.RESULTS if any(w in str(r) for w in wanted)]
    failed = [r for r in rows if not r[2]]
    print(f"mini: {len(rows)} cases, {len(failed)} failed", flush=True)
    # Not sys.exit: the sweep's helper threads would keep the process alive.
    os._exit(1 if failed or not rows else 0)


if __name__ == "__main__":
    main()
