"""Windows desktop regression for live English and editing/navigation keys.

Run against a debug Windows build with a disposable config:
    python e2e/live_navigation.py path/to/righttype.exe [--fallback]
    python e2e/live_navigation.py path/to/righttype.exe --joined [--fallback]
The test build may opt into a separate instance with RIGHTTYPE_E2E_ISOLATED_HOOK.
"""
import argparse
import ctypes
from pathlib import Path
import queue
import os
import subprocess
import sys
import tempfile
import threading
import time

import win32api
import win32con
import win32gui
from pywinauto import Desktop

import lib

USER32 = ctypes.windll.user32
ENTER, SPACE, BACK, TAB = 0x0D, 0x20, 0x08, 0x09
HOME, END, LEFT, UP, RIGHT, DOWN = 0x24, 0x23, 0x25, 0x26, 0x27, 0x28
EXTENDED = {HOME, END, LEFT, UP, RIGHT, DOWN}
FIXTURE_FOCUS = win32con.WM_APP + 17
CROSS_ARMS = ("auto-th", "auto-en", "manual-auto", "manual-off")


def make_window(ready):
    instance = win32gui.GetModuleHandle(None)
    wc = win32gui.WNDCLASS()
    wc.hInstance = instance
    wc.lpszClassName = "RtLiveNavigationFixture"

    def destroy(*_args):
        win32gui.PostQuitMessage(0)
        return 0

    edits = []

    def focus_fixture(_hwnd, _msg, index, _param):
        win32gui.SetFocus(edits[index])
        return 0

    wc.lpfnWndProc = {win32con.WM_DESTROY: destroy, FIXTURE_FOCUS: focus_fixture}
    atom = win32gui.RegisterClass(wc)
    win = win32gui.CreateWindowEx(
        win32con.WS_EX_TOPMOST, atom, "RightType keyboard regression",
        win32con.WS_OVERLAPPEDWINDOW, 180, 180, 570, 320, 0, 0, instance, None,
    )
    edit = win32gui.CreateWindowEx(
        0, "Edit", "", win32con.WS_CHILD | win32con.WS_VISIBLE | win32con.WS_BORDER
        | win32con.WS_VSCROLL | win32con.ES_MULTILINE | win32con.ES_AUTOVSCROLL
        | win32con.ES_WANTRETURN, 12, 12, 500, 180, win, 0, instance, None,
    )
    other = win32gui.CreateWindowEx(
        0, "Edit", "", win32con.WS_CHILD | win32con.WS_VISIBLE | win32con.WS_BORDER,
        12, 205, 500, 26, win, 0, instance, None,
    )
    edits.extend((edit, other))
    win32gui.ShowWindow(win, win32con.SW_SHOWNORMAL)
    win32gui.SetFocus(edit)
    ready.put((win, edit, other))
    win32gui.PumpMessages()


def exercise(win, edit, other, fallback, mixed=False, terms=False, cross_arm=None, cross_ids=(),
             trace_on_diff=None, joined=False, flip_history=False, cross_corpus=None,
             context=False):
    desktop = Desktop(backend="win32")
    target = desktop.window(handle=edit).wrapper_object()
    alternate = desktop.window(handle=other).wrapper_object()
    checks = 0

    def require_focus():
        if win32gui.GetForegroundWindow() != win:
            raise RuntimeError("The test window lost desktop focus")

    def event(vk, up=False):
        if not up:
            require_focus()
        flags = int(vk in EXTENDED) | (2 if up else 0)
        win32api.keybd_event(vk, USER32.MapVirtualKeyW(vk, 0), flags, 0)

    def tap(vk, pause=0.025):
        event(vk)
        event(vk, True)
        time.sleep(pause)

    def type_run(text, pause=0.025):
        for char in text:
            tap({".": 0xBE, ",": 0xBC}.get(char, ord(char.upper())), pause)

    def selection():
        packed = win32gui.SendMessage(edit, 0x00B0, 0, 0)
        return packed & 0xFFFF, (packed >> 16) & 0xFFFF

    def check(label, text, caret=None):
        nonlocal checks
        expected = (len(text), len(text)) if caret is None else caret
        until = time.monotonic() + 2
        while time.monotonic() < until:
            require_focus()
            actual = (win32gui.GetWindowText(edit), selection())
            if actual == (text, expected):
                checks += 1
                print(f"PASS {label}: {actual[1]} / {len(text)} characters", flush=True)
                return
            time.sleep(0.025)
        raise AssertionError(f"{label}: actual={actual!r}; expected={(text, expected)!r}")

    def reset(layout="th", text="", at=None):
        alternate.click_input()
        target.click_input()
        lib.set_layout(win, layout)
        require_focus()
        win32gui.SetWindowText(edit, text)
        at = len(text) if at is None else at
        win32gui.SendMessage(edit, 0x00B1, at, at)
        time.sleep(0.12)
        tid = USER32.GetWindowThreadProcessId(win, None)
        if USER32.GetKeyboardLayout(tid) != lib.LAYOUTS[layout]:
            raise AssertionError("Fixture could not set the required keyboard layout")

    def hello_raw_or_live():
        type_run("hello")
        # Classic Edit drops the leading Thai marks with no consonant.
        check("before the first separator", "สสน" if fallback else "hello")

    if mixed or terms or cross_arm or joined or flip_history or context:
        path = Path(__file__).resolve().parents[1] / "examples/data/mixed_typing_cases.tsv"
        cases = [line.split("\t") for line in path.read_text(encoding="utf-8").splitlines()]
        USER32.VkKeyScanExW.argtypes = [ctypes.c_wchar, ctypes.c_void_p]
        USER32.VkKeyScanExW.restype = ctypes.c_short

        def type_mixed(text, pause, manual_layout=None, switch=lib.set_layout):
            current = manual_layout
            for char in text:
                layout = "th" if "\u0e00" <= char <= "\u0e7f" else "en"
                if current is not None and char != " " and current != layout:
                    require_focus()
                    switch(win, layout)
                    current = layout
                scan = USER32.VkKeyScanExW(char, lib.LAYOUTS[layout])
                if scan < 0 or scan >> 8 not in (0, 1):
                    raise ValueError(f"No physical key for {char!r} on {layout}")
                if scan >> 8:
                    event(0xA0)
                    try:
                        tap(scan & 0xFF, 0)
                    finally:
                        event(0xA0, True)
                    time.sleep(pause)
                else:
                    tap(scan & 0xFF, pause)

        if context:
            phrase = "ใช้focus groupแล้วบันทึกข้อสังเกต"

            def flip_context():
                event(0xA0)
                try:
                    time.sleep(0.030)
                    event(BACK)
                    try:
                        time.sleep(0.035)
                    finally:
                        event(BACK, True)
                    time.sleep(0.035)
                finally:
                    event(0xA0, True)

            reset("en")
            type_mixed("world", 0.025)
            tap(TAB, 0.15)
            neutral = win32gui.GetWindowText(edit)
            if neutral not in ("world", "world\t"):
                raise AssertionError(f"Unexpected native Tab behavior: {neutral!r}")
            tab_text = neutral[len("world"):]
            for layout in ("th", "en"):
                reset(layout)
                type_mixed(phrase, 0.025)
                before = win32gui.GetWindowText(edit)
                tap(SPACE, 0.15)
                check(f"{layout}: complete phrase at Space", phrase + " ")
                if before != phrase:
                    flip_context()
                    check(f"{layout}: Undo restores visible text exactly", before + " ")
                reset(layout, "prefix | suffix", 8)
                type_mixed(phrase, 0.025)
                tap(ENTER, 0.15)
                check(f"{layout}: one Enter preserves surrounding text",
                      "prefix |" + phrase + "\r\n suffix", (10 + len(phrase),) * 2)
                tap(LEFT)
                actual = win32gui.GetWindowText(edit)
                check(f"{layout}: Left crosses the line break once",
                      actual, (8 + len(phrase),) * 2)
                reset(layout)
                type_mixed(phrase, 0.025)
                tap(TAB, 0.15)
                check(f"{layout}: Tab follows the field's normal behavior", phrase + tab_text)
            reset("th")
            type_mixed("ใช้focus", 0.025)
            tap(ENTER, 0.15)
            prior_line = win32gui.GetWindowText(edit)
            type_mixed("groupแล้วบันทึกข้อสังเกต", 0.025)
            tap(SPACE, 0.15)
            after = win32gui.GetWindowText(edit)
            if not after.startswith(prior_line):
                raise AssertionError("Context crossed Enter into the previous line")
            check("the prior line stays intact", after)
            reset("th")
            type_mixed("ใช้focus", 0.025)
            initial = win32gui.GetWindowText(edit)
            flip_context()
            if win32gui.GetWindowText(edit) == initial:
                raise AssertionError("Could not set up the explicit user flip")
            flip_context()
            tap(SPACE, 0.15)
            manually_kept = win32gui.GetWindowText(edit)
            if manually_kept == "ใช้focus ":
                raise AssertionError("Fixture did not produce a wrong-layout phrase prefix")
            type_mixed("groupแล้วบันทึกข้อสังเกต", 0.025)
            tap(SPACE, 0.15)
            after = win32gui.GetWindowText(edit)
            if not after.startswith(manually_kept):
                raise AssertionError("Context overwrote a word the user flipped")
            check("Auto keeps the word explicitly flipped by the user", after)
            return True

        if flip_history:
            def tap_flip_backspace():
                event(BACK)
                try:
                    time.sleep(0.035)
                finally:
                    event(BACK, True)
                time.sleep(0.035)

            def flip():
                event(0xA0)
                try:
                    time.sleep(0.030)
                    tap_flip_backspace()
                finally:
                    event(0xA0, True)
                time.sleep(0.030)

            reset("th")
            original = "สวัสดี ครับ สวัสดี "
            type_mixed(original, 0.030)
            check("three completed words", original)
            time.sleep(0.150)
            for n, expected in enumerate([
                "สวัสดี ครับ l;ylfu ", "สวัสดี 8iy[ l;ylfu ", "l;ylfu 8iy[ l;ylfu ",
            ], start=1):
                flip()
                check(f"press {n} reaches one completed word", expected)
            flip()
            check("press after oldest restores the original", original)
            event(0xA0)
            try:
                time.sleep(0.030)
                for _ in range(3):
                    tap_flip_backspace()
            finally:
                event(0xA0, True)
            check("three separate Backspace taps while Shift stays down", "l;ylfu 8iy[ l;ylfu ")
            reset("th")
            spaced = "สวัสดี  ครับ   สวัสดี  "
            type_mixed(spaced, 0.030)
            check("multiple spaces between and after words", spaced)
            time.sleep(0.150)
            for n, expected in enumerate([
                "สวัสดี  ครับ   l;ylfu  ", "สวัสดี  8iy[   l;ylfu  ", "l;ylfu  8iy[   l;ylfu  ",
            ], start=1):
                flip()
                check(f"press {n} preserves multiple spaces", expected)
            flip()
            check("restore preserves all spaces", spaced)
            tap(BACK)
            check("plain Backspace after releasing Shift deletes only one space", spaced[:-1])
            return True

        if joined:
            rows = "\r\n".join(f"line {n:02d}" for n in range(35))
            interval = 0.008  # Also exercise the scanner-vs-typing decision.
            for layout in ("th", "en"):
                first = "ค่าHbA1cอยู่"
                second = "ตรวจqPCRแล้ว"
                reset(layout, rows, 0)
                win32gui.SendMessage(edit, 0x00B7, 0, 0)  # EM_SCROLLCARET
                top = win32gui.SendMessage(edit, 0x00CE, 0, 0)  # EM_GETFIRSTVISIBLELINE
                win32gui.SendMessage(edit, win32con.WM_VSCROLL, win32con.SB_PAGEDOWN, 0)
                if win32gui.SendMessage(edit, 0x00CE, 0, 0) <= top:
                    raise AssertionError("Scrollbar did not move")
                check(f"{layout}: scroll preserves caret", rows, (0, 0))
                type_mixed(first, interval)
                tap(ENTER, 0.10)
                prefix = first + "\r\n"
                check(f"{layout}: joined term followed by one Enter", prefix + rows,
                      (len(prefix),) * 2)
                type_mixed(second, interval)
                tap(SPACE, 0.10)
                prefix += second + " "
                expected = prefix + rows
                check(f"{layout}: next joined term followed by one Space", expected,
                      (len(prefix),) * 2)
                tap(LEFT)
                check(f"{layout}: Left moves within the corrected line", expected,
                      (len(prefix) - 1,) * 2)
                tap(RIGHT)
                check(f"{layout}: Right moves back without rewriting", expected,
                      (len(prefix),) * 2)
            if fallback:
                reset("th")
                barcode = "8851234567890"
                type_mixed(barcode, interval)
                tap(ENTER, 0.10)
                check("numeric scanner burst still keeps the original keys", barcode + "\r\n")
            print(f"TOTAL {checks} joined checks (fallback={fallback})", flush=True)
            return True

        if cross_arm:
            corpus = cross_corpus or (Path(__file__).resolve().parents[1] / "examples/data/academic_cross_discipline.tsv")
            cross_cases = [line.split("\t") for line in corpus.read_text(encoding="utf-8").splitlines()]
            if cross_ids:
                cross_cases = [case for case in cross_cases if case[0] in cross_ids]
                if len(cross_cases) != len(set(cross_ids)):
                    raise ValueError("Unknown cross-discipline fixture ID")
            thread_id = USER32.GetWindowThreadProcessId(win, None)

            def select_layout(hwnd, layout):
                expected = lib.LAYOUTS[layout]
                if USER32.GetKeyboardLayout(thread_id) != expected:
                    win32gui.PostMessage(hwnd, lib.WM_INPUTLANGCHANGEREQUEST, 0, expected)
                    until = time.monotonic() + 0.8
                    while USER32.GetKeyboardLayout(thread_id) != expected:
                        require_focus()
                        if time.monotonic() >= until:
                            raise RuntimeError(f"Windows did not confirm the {layout} layout")
                        time.sleep(0.005)

            target.click_input()
            require_focus()
            manual = cross_arm.startswith("manual")
            start = "en" if cross_arm == "auto-en" else "th"
            print("id\tdiscipline\tsplit\tkind\tarm\tresult\tbefore_space\tactual\texpected", flush=True)
            for case_id, discipline, split, kind, text in cross_cases:
                require_focus()
                win32gui.SendMessage(win, FIXTURE_FOCUS, 1, 0)
                time.sleep(0.035)
                win32gui.SendMessage(win, FIXTURE_FOCUS, 0, 0)
                select_layout(win, start)
                win32gui.SetWindowText(edit, "")
                time.sleep(0.045)
                type_mixed(text, 0.008, start if manual else None, select_layout)
                before = win32gui.GetWindowText(edit)
                tap(SPACE, 0.10)
                actual = win32gui.GetWindowText(edit)
                expected = text + " "
                result = "PASS" if actual == expected and selection() == (len(expected),) * 2 else "DIFF"
                print("\t".join((case_id, discipline, split, kind, cross_arm, result,
                                 before, actual, expected)), flush=True)
                if result == "DIFF" and trace_on_diff:
                    lines = trace_on_diff.read_text(encoding="utf-8", errors="replace").splitlines()
                    print("\n".join(lines[-55:]), file=sys.stderr, flush=True)
            return True

        if terms:
            for term in ("LLM", "sd", "PyThaiNLP", "LoRA", "BioBERT", "(Vaswani", "ใช้LoRA", "(p-value)"):
                reset("th")
                type_mixed(term, 0.045)
                time.sleep(0.08)
                before = win32gui.GetWindowText(edit)
                tap(SPACE, 0.18)
                after = win32gui.GetWindowText(edit)
                print(f"TERM {term}: before Space={before!r}, after Space={after!r}", flush=True)
            return True

        failed = 0
        for label, layout, text in cases:
            reset(layout)
            type_mixed(text + " ", 0.012)
            try:
                check(label, text + " ")
            except AssertionError as exc:
                failed += 1
                print(f"FAIL {exc}", flush=True)
        print(f"MIXED AUTO {checks}/{len(cases)} passed", flush=True)
        before_controls = checks
        for label, layout, text in cases:
            if label in {"mixed-case-direct", "decimal", "citation", "joined-technical"}:
                reset(layout)
                type_mixed(text + " ", 0.025, manual_layout=layout)
                try:
                    check(f"manual layout control: {label}", text + " ")
                except AssertionError as exc:
                    failed += 1
                    print(f"FAIL {exc}", flush=True)
        print(f"MIXED MANUAL {checks - before_controls}/4 passed", flush=True)
        return failed == 0

    reset()
    hello_raw_or_live()
    tap(SPACE)
    check("Space inserts one separator", "hello ")
    type_run("world")
    check("typing after Space", "hello world")

    reset()
    hello_raw_or_live()
    tap(ENTER)
    check("Enter inserts one line break", "hello\r\n")
    type_run("world")
    check("typing on the next line", "hello\r\nworld")
    tap(HOME)
    check("Home moves to the beginning of this line", "hello\r\nworld", (7, 7))
    tap(UP)
    check("Up moves to the prior line", "hello\r\nworld", (0, 0))
    tap(DOWN)
    check("Down moves back to the second line", "hello\r\nworld", (7, 7))
    tap(END)
    check("End moves to the end of this line", "hello\r\nworld")
    tap(LEFT)
    check("Left moves one position", "hello\r\nworld", (11, 11))
    type_run("x")
    check("typing in the middle preserves the suffix", "hello\r\nworlxd", (12, 12))
    tap(BACK)
    check("Backspace removes the inserted character only", "hello\r\nworld", (11, 11))
    tap(RIGHT)
    check("Right moves one position", "hello\r\nworld")
    event(0xA0)
    try:
        tap(LEFT)
    finally:
        event(0xA0, True)
    check("Shift+Left selects one character", "hello\r\nworld", (11, 12))
    type_run("z")
    check("typing replaces the selection only", "hello\r\nworlz")

    reset()
    type_run("hell")
    check("raw prefix before moving the caret", "สส")
    tap(LEFT)
    check("Left in an uncorrected token", "สส", (1, 1))
    type_run("o")
    tap(SPACE)
    check("Space after moving does not rewrite the old token", "สน ส", (3, 3))

    reset(text="start  tail", at=6)
    type_run("hello")
    tap(SPACE)
    check("correction in existing text preserves both sides", "start hello  tail", (12, 12))

    lines = "\r\n".join(f"line {n:02d}" for n in range(35))
    reset("en", lines, 0)
    win32gui.SendMessage(edit, 0x00B7, 0, 0)  # EM_SCROLLCARET
    first = win32gui.SendMessage(edit, 0x00CE, 0, 0)
    win32gui.SendMessage(edit, win32con.WM_VSCROLL, win32con.SB_PAGEDOWN, 0)
    after = win32gui.SendMessage(edit, 0x00CE, 0, 0)
    if after <= first:
        raise AssertionError(f"Scrollbar did not move: {first} -> {after}")
    check("scrollbar moves the viewport without moving the caret", lines, (0, 0))
    type_run("x")
    check("typing after scrolling writes at the caret", "x" + lines, (1, 1))

    reset()
    corpus = Path(__file__).resolve().parents[1] / "examples/data/continuous_typing.txt"
    paragraph = corpus.read_text(encoding="utf-8").splitlines()[0].lower()
    type_run(paragraph, 0.008)
    check("continuous paragraph typed at an 8 ms interval", paragraph)
    tap(ENTER)
    type_run("the next line still arrives.", 0.008)
    check("typing continues after the paragraph", paragraph + "\r\nthe next line still arrives.")

    print(f"TOTAL {checks} checks (fallback={fallback})", flush=True)
    return True


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--fallback", action="store_true")
    parser.add_argument("--mixed", action="store_true")
    parser.add_argument("--terms", action="store_true")
    parser.add_argument("--joined", action="store_true")
    parser.add_argument("--flip-history", choices=("auto", "manual"))
    parser.add_argument("--keys-only", action="store_true")
    parser.add_argument("--cross-arm", choices=CROSS_ARMS)
    parser.add_argument("--cross-corpus", type=Path)
    parser.add_argument("--context", action="store_true")
    parser.add_argument("--cross-case", action="append", default=[])
    parser.add_argument("--trace-on-diff", action="store_true")
    args = parser.parse_args()
    if (args.cross_case or args.cross_corpus) and not args.cross_arm:
        parser.error("--cross-case and --cross-corpus require --cross-arm")
    image = args.exe.read_bytes()
    if not all(flag in image for flag in (
        b"RIGHTTYPE_E2E_ACCEPT_INJECTED", b"RIGHTTYPE_E2E_ISOLATED_HOOK",
    )):
        raise RuntimeError("Use a debug build with isolated-hook support")
    if USER32.GetKeyState(0x14) & 1:
        raise RuntimeError("CapsLock must be off for this test")
    with tempfile.TemporaryDirectory(prefix="rt-live-navigation-") as name:
        root = Path(name)
        data = root / "settings"
        data.mkdir()
        (data / "config.toml").write_text(
            f'enabled = {str(args.cross_arm != "manual-off").lower()}\n'
            f'mode = "{args.flip_history or "auto"}"\nonboarded = true\nrestart_after_crash = false\n',
            encoding="utf-8",
        )
        env = {**os.environ, "RIGHTTYPE_E2E_ACCEPT_INJECTED": "1",
               "RIGHTTYPE_E2E_ISOLATED_HOOK": "1", "RIGHTTYPE_E2E_DATA_DIR": str(data)}
        if args.fallback:
            env["RIGHTTYPE_E2E_DEFER_LIVE_ENGLISH"] = "1"
        if args.keys_only:
            env["RIGHTTYPE_E2E_NO_TEXTBOX"] = "1"
            env["RIGHTTYPE_E2E_NO_GAP"] = "1"
        trace = root / "righttype.log"
        with trace.open("w", encoding="utf-8") as stderr:
            rt = subprocess.Popen([str(args.exe.resolve())], stderr=stderr, env=env)
            win = None
            try:
                time.sleep(1)
                if rt.poll() is not None:
                    raise RuntimeError("Diagnostic RightType did not start")
                ready = queue.Queue()
                thread = threading.Thread(target=make_window, args=(ready,), daemon=True)
                thread.start()
                win, edit, other = ready.get(timeout=5)
                if not exercise(win, edit, other, args.fallback, args.mixed, args.terms,
                                args.cross_arm, args.cross_case,
                                trace if args.trace_on_diff else None, args.joined,
                                args.flip_history, args.cross_corpus, args.context):
                    raise SystemExit(1)
            except Exception:
                print("\n".join(trace.read_text(encoding="utf-8", errors="replace").splitlines()[-35:]))
                raise
            finally:
                if win is not None:
                    win32gui.PostMessage(win, win32con.WM_CLOSE, 0, 0)
                    thread.join(timeout=4)
                rt.terminate()
                rt.wait(timeout=10)


if __name__ == "__main__":
    main()
