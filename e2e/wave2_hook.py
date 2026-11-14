"""Run Wave 2 smoke and timing workloads against an isolated hook fixture build.

The diagnostic executable must accept the tagged synthetic fixture input and
honor RIGHTTYPE_E2E_ISOLATED_HOOK and RIGHTTYPE_E2E_DATA_DIR in its build.
"""

import argparse
import ctypes
from ctypes import wintypes
import os
from pathlib import Path
import queue
import statistics
import subprocess
import threading
import time

import win32api
import win32con
import win32gui
import win32process
from pywinauto import Desktop

from live_navigation import FIXTURE_FOCUS, USER32, make_window

MARKER = 0x52545732
LAYOUTS = {"en": 0x04090409, "th": 0x041E041E}
VIRTUAL_KEYS = {
    ";": 0xBA, "-": 0xBD, "'": 0xDE, ".": 0xBE, ",": 0xBC, "[": 0xDB, "]": 0xDD, " ": 0x20,
}
EM_SETSEL = 0x00B1


class KeyboardInput(ctypes.Structure):
    _fields_ = [
        ("vk", wintypes.WORD), ("scan", wintypes.WORD), ("flags", wintypes.DWORD),
        ("time", wintypes.DWORD), ("tag", ctypes.c_size_t),
    ]


class InputPayload(ctypes.Union):
    # The Windows INPUT union also holds the larger MOUSEINPUT member.
    _fields_ = [("keyboard", KeyboardInput), ("storage", ctypes.c_byte * 32)]


class Input(ctypes.Structure):
    _fields_ = [("kind", wintypes.DWORD), ("payload", InputPayload)]


def native_window(ready, stalled, workload):
    """Pause the native control during RightType's synchronous selection call."""
    class Setup:
        def put(self, handles):
            _, edit, other = handles
            if workload in {"deferred-overflow", "deferred-focus-change"}:
                old = None

                def edit_proc(hwnd, message, wparam, lparam):
                    if message == EM_SETSEL and not stalled.is_set():
                        stalled.set()
                        if workload == "deferred-focus-change":
                            win32gui.SetFocus(other)
                        else:
                            time.sleep(0.055)
                    return win32gui.CallWindowProc(old, hwnd, message, wparam, lparam)

                old = win32gui.SetWindowLong(edit, win32con.GWL_WNDPROC, edit_proc)
            ready.put(handles)

    make_window(Setup())


def wait_until(condition, message, timeout=3):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if condition():
            return
        time.sleep(0.01)
    raise RuntimeError(message)


def event(window, key, released=False):
    if not released and win32gui.GetForegroundWindow() != window:
        raise RuntimeError("The dedicated fixture lost foreground focus")
    flags = win32con.KEYEVENTF_KEYUP if released else 0
    if key in {win32con.VK_RMENU, win32con.VK_RCONTROL}:
        flags |= win32con.KEYEVENTF_EXTENDEDKEY
    win32api.keybd_event(key, USER32.MapVirtualKeyW(key, 0), flags, MARKER)


def tap(window, key):
    event(window, key)
    event(window, key, released=True)


def burst(window, text):
    if win32gui.GetForegroundWindow() != window:
        raise RuntimeError("The dedicated fixture lost foreground focus")
    inputs = (Input * (2 * len(text)))()
    for i, char in enumerate(text):
        key = ord(char.upper())
        for index, flags in enumerate((0, win32con.KEYEVENTF_KEYUP)):
            item = inputs[2 * i + index]
            item.kind = 1
            item.payload.keyboard = KeyboardInput(
                key, USER32.MapVirtualKeyW(key, 0), flags, 0, MARKER,
            )
    if USER32.SendInput(len(inputs), inputs, ctypes.sizeof(Input)) != len(inputs):
        raise RuntimeError("Could not send the complete test burst")


def type_keys(window, text):
    for char in text:
        shifted = char.isascii() and char.isupper()
        key = VIRTUAL_KEYS.get(char, ord(char.upper()))
        if shifted:
            event(window, win32con.VK_SHIFT)
        try:
            tap(window, key)
        finally:
            if shifted:
                event(window, win32con.VK_SHIFT, released=True)
        time.sleep(0.012)


def set_layout(window, name):
    win32gui.PostMessage(window, win32con.WM_INPUTLANGCHANGEREQUEST, 0, LAYOUTS[name])
    await_layout(window, name)


def await_layout(window, name):
    expected = LAYOUTS[name]
    thread, _ = win32process.GetWindowThreadProcessId(window)
    wait_until(
        lambda: USER32.GetKeyboardLayout(thread) & 0xFFFFFFFF == expected,
        f"Fixture did not switch to {name}",
    )


def expect_text(edit, text):
    def read_text():
        length = win32gui.SendMessage(edit, win32con.WM_GETTEXTLENGTH, 0, 0)
        buffer = ctypes.create_unicode_buffer(length + 1)
        USER32.SendMessageW(edit, win32con.WM_GETTEXT, len(buffer), ctypes.byref(buffer))
        return buffer.value

    try:
        wait_until(lambda: read_text() == text, f"Expected {len(text)} fixture characters")
    except RuntimeError as error:
        actual = read_text()
        mismatch = next(
            (i for i, (got, want) in enumerate(zip(actual, text)) if got != want),
            min(len(actual), len(text)),
        )
        raise RuntimeError(
            f"Fixture mismatch at {mismatch}: expected {text[mismatch:mismatch + 30]!r}, "
            f"got {actual[mismatch:mismatch + 30]!r} (total {len(actual)} chars)"
        ) from error


def smoke(window, edit, other):
    for keys, expected in [
        ("dboKFCdyo ", "กินKFCกัน "),
        ("cdhbug ", "แก้bug "),
        ("gxbfPRfj;o ", "เปิดPRด่วน "),
        ("hrllo ", "hello "),
    ]:
        win32gui.SetWindowText(edit, "")
        set_layout(window, "en")
        type_keys(window, keys)
        expect_text(edit, expected)
        if expected in {"กินKFCกัน ", "เปิดPRด่วน "}:
            await_layout(window, "th")
            type_keys(window, "d")
            expect_text(edit, expected + "ก")
            tap(window, win32con.VK_LEFT)
    event(window, win32con.VK_SHIFT)
    try:
        tap(window, win32con.VK_BACK)
    finally:
        event(window, win32con.VK_SHIFT, released=True)
    expect_text(edit, "hrllo ")
    win32gui.SetWindowText(edit, "")
    set_layout(window, "th")
    type_keys(window, "cdhbug ")
    expect_text(edit, "แก้bug ")
    await_layout(window, "en")
    win32gui.SetWindowText(edit, "")
    set_layout(window, "en")
    type_keys(window, "cdhbug")
    win32gui.SendMessage(window, FIXTURE_FOCUS, 1, 0)
    time.sleep(0.15)
    type_keys(window, " ")
    expect_text(edit, "cdhbug")
    expect_text(other, " ")
    style = win32gui.GetWindowLong(other, win32con.GWL_STYLE)
    win32gui.SetWindowLong(other, win32con.GWL_STYLE, style | win32con.ES_PASSWORD)
    win32gui.SendMessage(other, 0x00CC, ord("*"), 0)  # EM_SETPASSWORDCHAR
    win32gui.SetWindowText(other, "")
    set_layout(window, "en")
    type_keys(window, "cdhbug ")
    expect_text(other, "cdhbug ")
    print("PASS Windows smoke: joined recovery, adjacent-key healing, Undo, focus, password")


def exercise(workload, window, edit, other, stalled=None):
    set_layout(window, "en")
    if workload == "smoke":
        smoke(window, edit, other)
    elif workload in {"deferred", "deferred-dispatch-failure"}:
        type_keys(window, "cdhbug")
        tap(window, win32con.VK_SPACE)
        event(window, win32con.VK_SHIFT)
        tap(window, ord("X"))
        event(window, win32con.VK_SHIFT, released=True)
        tap(window, ord("Y"))
        expect_text(edit, "แก้bug Xy")
        win32gui.SetWindowText(edit, "")
        tap(window, win32con.VK_LEFT)
        type_keys(window, "cdhbug")
        tap(window, win32con.VK_SPACE)
        event(window, win32con.VK_CONTROL)
        tap(window, ord("A"))
        event(window, win32con.VK_CONTROL, released=True)
        tap(window, ord("Z"))
        expect_text(edit, "z")
        print("PASS deferred native edit preserves typing-ahead order, Shift and Ctrl+A")
    elif workload == "deferred-followup":
        type_keys(window, "cdhbug")
        tap(window, win32con.VK_SPACE)
        for char in "cdhbug":
            tap(window, ord(char.upper()))
        tap(window, win32con.VK_SPACE)
        expect_text(edit, "แก้bug แก้bug ")
        print("PASS deferred replay feeds the next word back into RightType")
    elif workload == "deferred-alt":
        type_keys(window, "cdhbug")
        tap(window, win32con.VK_SPACE)
        for modifier in (win32con.VK_LMENU, win32con.VK_RMENU):
            event(window, modifier)
            tap(window, win32con.VK_F12)
            event(window, modifier, released=True)
        tap(window, ord("Z"))
        expect_text(edit, "แก้bug z")
        assert not USER32.GetAsyncKeyState(win32con.VK_MENU) & 0x8000
        print("PASS deferred replay preserves left and extended right Alt release")
    elif workload in {"deferred-overflow", "deferred-focus-change"}:
        type_keys(window, "cdhbug")
        tap(window, win32con.VK_SPACE)
        wait_until(stalled.is_set, "Deferred selection did not reach the Edit control")
        if workload == "deferred-overflow":
            # Distinct letters catch reordering across the inline/overflow seam.
            suffix = "abcdefghjkmnpqrstuvwxyz" * 4
            burst(window, suffix)
            expect_text(edit, "แก้bug " + suffix)
        else:
            time.sleep(0.15)
            type_keys(window, "xy")
            expect_text(edit, "cdhbug")
            expect_text(other, "xy")
        print(f"PASS {workload}")
    elif workload == "deferred-timing":
        for i in range(42):
            type_keys(window, "cdhbug ")
            expect_text(edit, "แก้bug " * (i + 1))
    elif workload in {"manual", "disabled", "code"}:
        type_keys(window, "hrllo ")
        expect_text(edit, "hrllo ")
        print(f"PASS {workload} leaves an adjacent-key typo untouched")
    elif workload == "chat":
        text = "cdhbug l;ylfu"
        type_keys(window, text)
        tap(window, win32con.VK_RETURN)
        time.sleep(0.15)
        expect_text(edit, text)
        tap(window, win32con.VK_RETURN)
        expect_text(edit, text + "\r\n")
        print("PASS chat guard holds the first Enter and preserves the second")
    elif workload in {"ordinary", "boundary"}:
        text = (
            "the quick brown fox jumps over the lazy dog " * 12
            if workload == "ordinary"
            else "the and for " * 42
        )
        type_keys(window, text)
        expect_text(edit, text)
    else:
        for i in range(42):
            set_layout(window, "en")
            type_keys(window, "l;ylfu ")
            expect_text(edit, "สวัสดี " * (i + 1))
            await_layout(window, "th")
            # The benchmark tag's quenching waits for its original grace period
            # if the fixture manually switches back before it polls Windows.
            time.sleep(0.55)


def summarize(path):
    values = sorted(int(value) for value in path.read_text().split())
    if not values:
        raise RuntimeError(f"No callback samples in {path}")
    p99 = values[min(len(values) - 1, int(len(values) * 0.99))]
    print(f"{path.name}: n={len(values)}, mean={statistics.mean(values) / 1000:.3f} us, "
          f"p99={p99 / 1000:.3f} us", flush=True)


def run(exe, output, workload):
    data = output / f"{workload}-settings"
    data.mkdir(parents=True)
    (data / "config.toml").write_text(
        f'enabled = {str(workload != "disabled").lower()}\n'
        f'mode = "{"manual" if workload in {"manual", "chat"} else "auto"}"\n'
        'onboarded = true\nrestart_after_crash = false\n'
        'live_typing = false\ncaret_hints = false\nfix_spelling = true\n'
        f'enable_liquid_ink = {str(workload == "smoke").lower()}\n'
        f'enable_audio_click = {str(workload == "smoke").lower()}\n'
        # RT_INK_STYLE picks the Liquid-Ink style for a run (default: the app's).
        + (f'liquid_ink_style = "{os.environ["RT_INK_STYLE"]}"\n'
           if os.environ.get("RT_INK_STYLE") else "")
        + ('guard_enter = true\nchat_apps = ["python.exe"]\n' if workload == "chat" else "")
        + ('\n[app_modes]\n"python.exe" = "code"\n' if workload == "code" else ""),
        encoding="utf-8",
    )
    trace = output / f"{workload}.ns"
    env = {
        **os.environ,
        "RIGHTTYPE_E2E_ACCEPT_INJECTED": "1",
        "RIGHTTYPE_E2E_ISOLATED_HOOK": "1",
        "RIGHTTYPE_E2E_DATA_DIR": str(data),
        "RIGHTTYPE_PERF_FILE": str(trace),
    }
    if workload.startswith("deferred"):
        env["RIGHTTYPE_E2E_DEFER_NATIVE"] = "1"
    if workload == "deferred-dispatch-failure":
        env["RIGHTTYPE_E2E_DEFER_NATIVE_TIMER_FAIL"] = "1"
    previous = win32gui.GetForegroundWindow()
    with (output / f"{workload}-app.log").open("wb") as log:
        rt = subprocess.Popen([str(exe)], env=env, stdout=log, stderr=log)
        window = None
        try:
            time.sleep(1.5)
            if rt.poll() is not None:
                raise RuntimeError(f"Diagnostic RightType exited with {rt.returncode}")
            ready = queue.Queue()
            stalled = threading.Event()
            fixture = threading.Thread(
                target=native_window, args=(ready, stalled, workload), daemon=True,
            )
            fixture.start()
            window, edit, other = ready.get(timeout=5)
            Desktop(backend="win32").window(handle=edit).click_input()
            wait_until(
                lambda: win32gui.GetForegroundWindow() == window,
                "Could not focus the dedicated fixture",
            )
            exercise(workload, window, edit, other, stalled)
            if workload in {"ordinary", "boundary", "correction", "deferred-timing"}:
                spaces = trace.with_suffix(".ns.space")
                wait_until(lambda: trace.exists() and spaces.exists(), "No hook timing files")
                summarize(trace)
                summarize(spaces)
        finally:
            if window is not None:
                win32gui.PostMessage(window, win32con.WM_CLOSE, 0, 0)
                fixture.join(timeout=4)
            rt.terminate()
            rt.wait(timeout=10)
            if previous and win32gui.IsWindow(previous):
                try:
                    win32gui.SetForegroundWindow(previous)
                except Exception:
                    pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument(
        "workload",
        choices=(
            "ordinary", "boundary", "correction", "smoke", "manual", "disabled", "code",
            "chat", "deferred", "deferred-timing", "deferred-dispatch-failure",
            "deferred-followup", "deferred-overflow", "deferred-focus-change", "deferred-alt",
        ),
    )
    args = parser.parse_args()
    exe = args.exe.resolve()
    if b"RIGHTTYPE_E2E_ISOLATED_HOOK" not in exe.read_bytes():
        raise RuntimeError("The executable lacks isolated fixture support")
    if USER32.GetKeyState(win32con.VK_CAPITAL) & 1:
        raise RuntimeError("CapsLock must be off for the controlled workload")
    run(exe, args.output.resolve(), args.workload)
