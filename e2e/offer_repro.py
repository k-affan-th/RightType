"""Real-app check of held offers (2.7.0): in Suggest mode a hint outlives its
four-second Tab window, and the Accept hotkey (Alt+CapsLock) takes it later,
after the typist kept typing.

    RIGHTTYPE_EXE=path\\to\\debug\\righttype.exe python offer_repro.py

Runs in a text box in a web page (as ci_sweep.py does) and in Windows 11
Notepad when it is installed. Exits 0 when all cases pass. The field must hold
the corrected word and the later text exactly as typed; a case where the offer
cannot be taken (60 more characters is past what the hook keeps before the
caret) may also end with the text untouched, never anything else. An offer ends
when the caret moves or the word is edited: Accept then does nothing.
"""
import os
import subprocess
import time

import ci_sweep as cs
import full_sweep as fs

WORD, FIXED = "l;ylfu", "สวัสดี"  # the keys of สวัสดี on the English layout
LEFT = 0x25
accept = fs.accept


def suggest_config():
    cs.write_sweep_config()
    path = fs.DATA / "config.toml"
    text = path.read_text(encoding="utf-8")
    assert 'mode = "auto"' in text
    path.write_text(text.replace('mode = "auto"', 'mode = "suggest"', 1), encoding="utf-8")


def lenient(t, name, keys, allowed, then):
    """A case that may end in either of `allowed` (the offer taken, or the
    text untouched), and in nothing else."""
    t.clear()
    t.layout(fs.HKL_EN)
    fs.type_keys(keys)
    for step in then:
        time.sleep(0.5)
        step()
    time.sleep(1.2)
    got = t.read().strip()
    ok = got in allowed
    fs.RESULTS.append((t.name, name, ok, got, " | ".join(allowed)))
    which = f"outcome {allowed.index(got)} of {len(allowed)}" if ok else ""
    print(f"[{'PASS' if ok else 'FAIL'}] {t.name:9} {name}: {which if ok else repr(got)}", flush=True)
    # The caret must be where it was: a key typed now goes after the last
    # character, whichever way the case ended.
    fs.type_keys("z")
    time.sleep(0.8)
    end = t.read().strip()
    # (Taking the offer switched to Thai: that key is ผ now.)
    ok_end = len(end) == len(got) + 1 and end.startswith(got) and end[-1] in "zผ"
    fs.RESULTS.append((t.name, name + ": caret still at the end", ok_end, end, got + "z"))
    print(f"[{'PASS' if ok_end else 'FAIL'}] {t.name:9} {name}: caret still at the end", flush=True)


def tab_stays_tab(t, name, keys, expect, layout=fs.HKL_TH):
    """Type `keys` then press Tab, asserting no completion happened AND that
    Tab actually arrived (focus moved to the password field in the web page; a
    literal `\\t` landed in Notepad)."""
    def attempt(retry):
        t.clear()
        t.layout(layout)
        fs.type_keys(keys)
        time.sleep(0.5)
        fs.tap(0x09)
        time.sleep(0.8)
        raw = t.read().rstrip("\r\n")
        if hasattr(t, "pw"):
            moved = bool(t.pw.has_keyboard_focus())
            got = f"{raw} [tab->pw={moved}]"
            want = f"{expect} [tab->pw=True]"
            t.focus()
            return fs.check(t.name, name, got, want, retry)
        return fs.check(t.name, name, repr(raw), repr(expect + "\t"), retry)

    return attempt(True) or attempt(False)


def cases(t):
    # Typed after the hint, as the typist goes on: the later text stays.
    for n in (1, 10, 40):
        more = "x" * n
        fs.run(t, f"offer: taken after {n} more characters", f"{WORD} {more}",
               f"{FIXED} {more}", then=[accept])
    more = "x" * 60
    lenient(t, "offer: after 60 more characters (past the tail)", f"{WORD} {more}",
            [f"{FIXED} {more}", f"{WORD} {more}"], [accept])
    # Keys typed while the offer is being taken are held and typed after it:
    # none lost, none inside the retyped word.
    # (A key typed after the take is done meets the Thai keyboard it switched
    # to: a, b, c are ฟ, ิ, แ there. Any of those, in this order.)
    for n in (10, 60):
        more = "x" * n
        lenient(t, f"offer: 3 keys typed while it is taken ({n} more)", f"{WORD} {more}",
                [f"{FIXED} {more}{tail}" for tail in ("abc", "abแ", "aิแ", "ฟิแ")],
                [lambda: (accept(), fs.type_keys("abc"))])
    # A capital typed while it is taken keeps its case (Shift itself is not
    # held; the character is resolved when the key goes down). If the key
    # comes after the take is done it meets the Thai keyboard: Shift+a is ฤ.
    more = "x" * 10
    lenient(t, "offer: a capital typed while it is taken", f"{WORD} {more}",
            [f"{FIXED} {more}A", f"{FIXED} {more}ฤ"],
            [lambda: (accept(), fs.tap(ord("A"), fs.SHIFT))])
    # A chord typed while it is taken: held in its place (Ctrl down, A, Ctrl up),
    # the take stops, and the chord then acts on the whole field: x replaces all.
    lenient(t, "offer: Ctrl+A typed while it is taken", f"{WORD} " + "x" * 10, ["x", "ป"],
            [lambda: (accept(), fs.tap(ord("A"), fs.CTRL), fs.type_keys("x"))])
    # More than one held: the newest first, then the one before it.
    fs.run(t, "offer: the newest is taken first", f"{WORD} {WORD} ", f"{WORD} {FIXED}",
           then=[accept])
    fs.run(t, "offer: then the one before it", f"{WORD} {WORD} ", f"{FIXED} {FIXED}",
           then=[accept, accept])
    # Straight away, as before.
    fs.run(t, "offer: taken right away", f"{WORD} ", FIXED, then=[accept])
    # An offer ends when the word is edited (Backspace into it) ...
    fs.run(t, "offer: ended by Backspace into the word", f"{WORD} xx", "l;ylf",
           then=[lambda: [fs.tap(fs.BACK) for _ in range(4)], accept])
    # ... or the caret is moved.
    fs.run(t, "offer: ended by a caret move", f"{WORD} xxx", f"{WORD} xxx",
           then=[lambda: fs.tap(LEFT), accept])
    # Shift+Backspace flips the word: the offer for it ends.
    fs.run(t, "offer: ended by flipping the word", f"xx {WORD} ", f"xx {FIXED}",
           then=[cs.flip, accept])
    # Home (and the mouse, PgUp/PgDn/End/Delete: hook.rs `ends_offers`,
    # `mouse_proc` -> `caret_may_have_moved`) end it too.
    fs.run(t, "offer: ended by Home", f"{WORD} xxx", f"{WORD} xxx",
           then=[lambda: fs.tap(fs.HOME), accept])
    # Nothing offered: Accept does nothing.
    fs.run(t, "offer: nothing held, nothing changes", "the dog ", "the dog", then=[accept])
    # Long-word completions (spec 6.4):
    # - `ประชาสัม` (`xit=kly,`) uniquely matches `ประชาสัมพันธ์` with 5 chars
    #   left (`พันธ์`): Tab completes it.
    # - typing on to `ประชาสัมพ` (`xit=kly,r`, 4 chars left < 5) drops the
    #   completion so Tab arrives as a real Tab.
    # - a finished word (`ประชา`, `xit=k`) leaves Tab as a real Tab.
    fs.run(t, "offer: long Thai prefix completed with Tab", "xit=kly,", "ประชาสัมพันธ์",
           layout=fs.HKL_TH, then=[lambda: fs.tap(0x09)])
    tab_stays_tab(t, "offer: typing past 5-char threshold leaves Tab as Tab",
                  "xit=kly,r", "ประชาสัมพ")
    tab_stays_tab(t, "offer: finished word leaves Tab as Tab", "xit=k", "ประชา")
    t.focus()
    t.layout(fs.HKL_EN)


def watch_caps():
    """Say when a case leaves CapsLock on: the next cases would type capitals."""
    plain = fs.run

    def run(t, name, *a, **k):
        ok = plain(t, name, *a, **k)
        if cs.user32.GetKeyState(fs.CAPS) & 1:
            print(f"  CapsLock is ON after: {name}", flush=True)
        return ok

    fs.run = run


def main():
    watch_caps()
    cs.user32.LoadKeyboardLayoutW("0000041E", 0)
    cs.user32.LoadKeyboardLayoutW("00000409", 0)
    suggest_config()
    try:
        # Web page text box.
        proc = fs.start_rt()
        cs.CURRENT[0] = proc
        t = cs.Page()
        try:
            if cs.user32.GetKeyState(fs.CAPS) & 1:
                cs.tap(fs.CAPS)
            fs.check(t.name, "mode is suggest", str(fs.config_value("mode")), "suggest")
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
    rows = [r for r in fs.RESULTS if "offer" in str(r[1])]
    failed = [r for r in rows if not r[2]]
    print(f"offer: {len(rows)} cases, {len(failed)} failed", flush=True)
    print(f"CapsLock at the end: {cs.user32.GetKeyState(fs.CAPS) & 1}", flush=True)
    os._exit(1 if failed or not rows else 0)


if __name__ == "__main__":
    main()
