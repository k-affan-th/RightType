"""Real-app check of names typed on the Thai keyboard (2.7.0): outside a code
editor a name with a clear shape comes back as English with its capitals and
separators exactly as the keys typed them. Sure (every part a word): fixed,
like any correction, with the same way back. Not sure (`usr_cfg2`): a held
offer that the Accept hotkey takes. Thai prose with a hyphen or an underscore
is never read as a name.

    RIGHTTYPE_EXE=path\to\debug\righttype.exe python names_repro.py

Types on the Thai layout into a text box in a web page (as ci_sweep.py does)
and in Windows 11 Notepad when it is installed. Exits 0 when all cases pass.
"""
import os
import subprocess
import time

import ci_sweep as cs
import full_sweep as fs

TH = cs.HKL_TH

# (name, physical keys typed on the Thai layout, what the field must hold)
CHANGES = [
    ("snake_case", "user_profile_id ", "user_profile_id"),
    ("camelCase", "getUserName ", "getUserName"),
    ("kebab-case", "max-width ", "max-width"),
    ("SCREAMING_CASE", "MAX_RETRIES ", "MAX_RETRIES"),
]
BEFORE = [
    ("user_id", "user_id ", "user_id"),
    ("button_id", "button_id ", "button_id"),
    ("name_id", "name_id ", "name_id"),
    ("json_str", "json_str ", "json_str"),
    ("height_px", "height_px ", "height_px"),
]
# Thai prose: a hyphen (the key 3) or an underscore (the key left of 1) between
# Thai words stays exactly as the Thai keys typed it.
STAYS = [
    ("hyphen between Thai words", "glkiN3vkmb9pN ", "เสาร์-อาทิตย์"),
    ("underscore between Thai words", "=njv`wa]N ", "ชื่อ_ไฟล์"),
]
# `usr`: not a word and not a developer short form, so RightType offers.
# (Not `usr_cfg2`: Windows 11 Notepad drops a vowel mark that follows no letter,
# which its Thai has twice.)
OFFER = ("cfg_xyz2 ", "แดเ๘ปัผ/", "cfg_xyz2")


# The Thai marks on the Thai keyboard of the keys a name can start with.
MARK_KEYS = {"u": "ี", "b": "ิ", "n": "ื", "y": "ั", "h": "้", "j": "่"}


def lenient(t, name, keys, allowed):
    """A case that may end in any of `allowed`, and in nothing else."""
    t.clear()
    t.layout(TH)
    fs.type_keys(keys)
    time.sleep(1.2)
    got = t.read().strip()
    ok = got in allowed
    fs.RESULTS.append((t.name, name, ok, got, " | ".join(allowed)))
    print(f"[{'PASS' if ok else 'FAIL'}] {t.name:9} {name}: {got!r}", flush=True)


def cases(t):
    for name, typed, want in CHANGES:
        fs.run(t, f"names: {name}", typed, want, layout=TH)
    # Text before the word: a name that starts with a vowel or tone mark on the
    # Thai keyboard (`user` is ีหำพ) must not eat the character before it
    # (Windows 11 Notepad drops a mark that follows no base letter).
    for name, typed, want in BEFORE:
        keys, expect = "=njv " + typed, "ชื่อ " + want
        if t.name == "notepad11" and typed[0] in MARK_KEYS:
            # Windows 11 Notepad itself loses the keys that follow a vowel mark
            # at the start of a word (typed by hand, with RightType off, the
            # field holds only the mark). The name is then not on screen to be
            # replaced: it must be left as the box shows it, and nothing before
            # the word may be eaten.
            lenient(t, f"names: after Thai text, {name}", keys,
                    [expect, "ชื่อ " + MARK_KEYS[typed[0]]])
        else:
            fs.run(t, f"names: after Thai text, {name}", keys, expect, layout=TH)
    # Shift+Backspace takes the name back as the Thai keys typed it.
    fs.run(t, "names: undone with Shift+Backspace", "max-width ", "ทฟปขไรกะ้",
           layout=TH, then=[cs.flip])
    # Taken back once (`getUserName` is read by `policy::name_reading` alone):
    # the same keys are left as typed from then on, and nothing is learned as a
    # word; the Thai is only remembered as "not a name".
    fs.run(t, "names: undone, name read by name_reading", "getUserName ", "เำะ๊หำพ์ฟทำ",
           layout=TH, then=[cs.flip])
    if t.name == "notepad11":
        # (Notepad drops two of these marks by itself, with RightType off too.)
        lenient(t, "names: not read again after an undo", "getUserName ",
                ["เำะ๊หำพ์ฟทำ", "เะหำพ์ฟทำ"])
    else:
        fs.run(t, "names: not read again after an undo", "getUserName ", "เำะ๊หำพ์ฟทำ", layout=TH)
    for name, typed, want in STAYS:
        fs.run(t, f"names: {name} unchanged", typed, want, layout=TH)
    # Not sure: nothing is written; the Accept hotkey takes the offer.
    typed, as_typed, offered = OFFER
    fs.run(t, "names: unsure name left as typed", typed, as_typed, layout=TH)
    fs.run(t, "names: unsure name taken with Accept", typed, offered, layout=TH, then=[fs.accept])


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
    rows = [r for r in fs.RESULTS if "names:" in str(r[1])]
    failed = [r for r in rows if not r[2]]
    print(f"names: {len(rows)} cases, {len(failed)} failed", flush=True)
    print(f"CapsLock at the end: {cs.user32.GetKeyState(fs.CAPS) & 1}", flush=True)
    os._exit(1 if failed or not rows else 0)


if __name__ == "__main__":
    main()
