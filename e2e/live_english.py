"""Drive the real Windows hook with physical VKs in an isolated browser profile.

Build with cargo build --features winos, then run with the e2e Python environment:
    python e2e/live_english.py chrome
    python e2e/live_english.py edge
    python e2e/live_english.py chrome --fallback
"""

import argparse
import ctypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

from pywinauto import Desktop
from pywinauto.keyboard import VirtualKeyAction, send_keys

import lib


FORM_TITLE = "rt-live-english-form"
LANDING_TITLE = "rt-live-english-arrival"


class Pages(BaseHTTPRequestHandler):
    def do_GET(self):
        title = LANDING_TITLE if self.path == "/landing" else FORM_TITLE
        form = f"http://127.0.0.1:{self.server.server_port}/form"
        html = (
            f'<title>{title}</title><textarea aria-label="Test text" spellcheck="false"></textarea>'
            '<input aria-label="Existing text" value="start  tail" spellcheck="false">'
            '<input type="password" aria-label="Test secret" autocomplete="off" '
            "oninput=\"document.getElementById('secret-status').textContent="
            "this.value === '้ำสสน' ? 'Test password unchanged' : 'Waiting'\">"
            '<span id="secret-status">Waiting</span>'
            f'<a href="{form}">Open test form</a>'
        )
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(html.encode())

    def log_message(self, *_args):
        pass


class LocalServer(ThreadingHTTPServer):
    def handle_error(self, request, address):
        if not isinstance(sys.exception(), ConnectionResetError):
            super().handle_error(request, address)


def wait_for(read, matches, description, timeout=8):
    until = time.monotonic() + timeout
    result = None
    while time.monotonic() < until:
        result = read()
        if matches(result):
            return result
        time.sleep(0.05)
    raise AssertionError(f"{description}; last observed {result!r}")


def browser_window(title):
    for win in Desktop(backend="uia").windows(top_level_only=True):
        if win.class_name() == "Chrome_WidgetWin_1" and title in win.window_text():
            return win
    return None


def tap(vk):
    VirtualKeyAction(vk).run()


def type_letters(text, pause=0.045):
    punctuation = {",": 0xBC, ".": 0xBE}
    for letter in text:
        tap(punctuation.get(letter, ord(letter.upper())))
        if pause:
            time.sleep(pause)


def verify_thai_layout(win):
    user32 = ctypes.windll.user32
    if user32.GetKeyState(0x14) & 1:
        raise RuntimeError("Run this harness with CapsLock off")
    lib.set_layout(win.handle, "th")
    tid = user32.GetWindowThreadProcessId(win.handle, None)
    wait_for(lambda: user32.GetKeyboardLayout(tid), lambda hkl: hkl == lib.HKL_TH_KEDMANEE,
             "switch to Thai Kedmanee")


def ctrl(letter):
    VirtualKeyAction(0x11, down=True, up=False).run()
    try:
        tap(ord(letter))
    finally:
        VirtualKeyAction(0x11, down=False, up=True).run()


def open_form(win):
    link = next(link for link in win.descendants(control_type="Hyperlink")
                if link.window_text() == "Open test form")
    link.click_input()
    return wait_for(lambda: browser_window(FORM_TITLE), bool, "open test form", 15)


def focus_empty_address():
    ctrl("L")
    tap(0x2E)


def edit_control(win, *, name=None, class_name=None):
    for edit in win.descendants(control_type="Edit"):
        if (name is None or edit.window_text() == name) and (
            class_name is None or edit.class_name() == class_name
        ):
            return edit
    return None


def exercise(browser, port, root, fallback):
    landing = f"http://youtube.example.com:{port}/landing"
    form = f"http://127.0.0.1:{port}/form"
    data = root / "rtdata"
    data.mkdir()
    (data / "config.toml").write_text(
        'enabled = true\nmode = "auto"\nonboarded = true\n', encoding="utf-8"
    )
    env = {**os.environ, "RIGHTTYPE_E2E_ACCEPT_INJECTED": "1",
           "RIGHTTYPE_E2E_DATA_DIR": str(data)}
    if fallback:
        env["RIGHTTYPE_E2E_DEFER_LIVE_ENGLISH"] = "1"
    with (root / "righttype.log").open("w", encoding="utf-8") as trace:
        rt = subprocess.Popen(
            [str(lib.EXE)], stderr=trace,
            env=env,
        )
        try:
            time.sleep(1.5)
            if rt.poll() is not None:
                raise RuntimeError("isolated RightType exited before the test")
            proc = subprocess.Popen([
                str(browser), f"--user-data-dir={root / 'browser'}",
                "--new-window", "--no-first-run", "--no-default-browser-check",
                "--disable-sync", "--force-renderer-accessibility",
                "--host-resolver-rules=MAP youtube.example.com 127.0.0.1, EXCLUDE 127.0.0.1, MAP * ~NOTFOUND",
                form,
            ])
            try:
                win = wait_for(lambda: browser_window(FORM_TITLE), bool, "start browser", 25)
                win.set_focus()
                lib.set_layout(win.handle, "en")
                edit = wait_for(lambda: edit_control(win, name="Test text"), bool, "find test input")
                edit.click_input()
                verify_thai_layout(win)
                if fallback:
                    type_letters("hello")
                    wait_for(edit.get_value, lambda s: s == "้ำสสน", "untouched live attempt")
                    tap(0x20)
                    wait_for(edit.get_value, lambda s: s == "hello ", "one physical Space")
                    type_letters("then type a complete paragraph without stopping.", pause=0.008)
                    tap(0x0D)
                    type_letters("the next line should still arrive in full.", pause=0.008)
                    expected = ("hello then type a complete paragraph without stopping.\n"
                                "the next line should still arrive in full.")
                    wait_for(edit.get_value, lambda s: s.replace("\r\n", "\n") == expected,
                             "continue after the boundary fallback")
                    print("PASS  fallback: one Space, then two intact lines", flush=True)

                    ctrl("A")
                    tap(0x2E)
                    verify_thai_layout(win)
                    type_letters("hello")
                    tap(0x09)
                    next_edit = edit_control(win, name="Existing text")
                    wait_for(edit.get_value, lambda s: s == "hello", "Tab fallback corrects the word")
                    wait_for(next_edit.has_keyboard_focus, bool, "Tab moves focus exactly once")
                    print("PASS  fallback: Tab corrects the word and advances one field", flush=True)
                    return
                type_letters("hello")
                wait_for(edit.get_value, lambda s: s == "hello", "hello before any boundary")
                print("PASS  textarea: hello before any boundary", flush=True)

                send_keys("^+{CAPSLOCK}")
                wait_for(edit.get_value, lambda s: s == "้ำสสน", "undo restores Thai keys")
                print("PASS  textarea: undo restores the current token", flush=True)

                ctrl("A")
                tap(0x2E)
                verify_thai_layout(win)
                type_letters("automati")
                wait_for(edit.get_value, lambda s: s == "automati", "automation before the last keys")
                type_letters("on", pause=0)
                wait_for(edit.get_value, lambda s: s == "automation", "finish typing automation")
                print("PASS  textarea: automation corrected before the final keys", flush=True)

                paragraph = (Path(__file__).resolve().parents[1] / "examples" / "data"
                             / "continuous_typing.txt").read_text(encoding="utf-8").splitlines()[0].lower()
                type_letters(paragraph[len("automation"):], pause=0.008)
                wait_for(edit.get_value, lambda s: s == paragraph, "continuous paragraph")
                print(f"PASS  textarea: {len(paragraph)} consecutive characters", flush=True)

                ctrl("A")
                tap(0x2E)
                verify_thai_layout(win)
                type_letters("youtubers", pause=0)
                wait_for(edit.get_value, lambda s: s == "youtubers", "rapid keys after switch")
                print("PASS  textarea: rapid continuation after layout switch", flush=True)

                existing = wait_for(lambda: edit_control(win, name="Existing text"), bool,
                                    "find input with text before and after the caret")
                existing.click_input()
                tap(0x24)  # Home
                for _ in "start ":
                    tap(0x27)  # Right
                verify_thai_layout(win)
                type_letters("hello")
                wait_for(existing.get_value, lambda s: s == "start hello tail",
                         "edit only the mistyped prefix")
                print("PASS  textarea: text on both sides of the rewrite survives", flush=True)

                secret = wait_for(lambda: edit_control(win, name="Test secret"), bool,
                                  "find isolated password field")
                secret.click_input()
                verify_thai_layout(win)
                type_letters("hello")
                wait_for(lambda: [control.window_text() for control in win.descendants(control_type="Text")],
                         lambda labels: "Test password unchanged" in labels,
                         "leave the synthetic password in Thai")
                print("PASS  password field: synthetic Thai input unchanged", flush=True)

                lib.set_layout(win.handle, "en")
                for _ in range(3):
                    ctrl("L")
                    send_keys(landing)
                    tap(0x0D)
                    win = wait_for(lambda: browser_window(LANDING_TITLE), bool, "seed typed history URL")
                    win = open_form(win)
                focus_empty_address()
                type_letters("youtube")
                time.sleep(0.4)
                tap(0x0D)
                win = wait_for(lambda: browser_window(LANDING_TITLE), bool,
                               "native English opens seeded URL")
                print("PASS  address bar: native English baseline opens seeded URL", flush=True)
                win = open_form(win)

                focus_empty_address()
                verify_thai_layout(win)
                type_letters("youtube")
                address = wait_for(
                    lambda: edit_control(win, class_name="OmniboxViewViews"), bool, "find address bar"
                )
                wait_for(address.get_value, lambda s: s.startswith("youtube"),
                         "corrected address before Enter")
                tap(0x0D)
                wait_for(lambda: browser_window(LANDING_TITLE), bool, "one Enter reaches seeded URL")
                print("PASS  address bar: one Enter opens the URL from history", flush=True)

                win = open_form(win)
                focus_empty_address()
                verify_thai_layout(win)
                type_letters("youtube", pause=0)
                tap(0x0D)
                wait_for(lambda: browser_window(LANDING_TITLE), bool, "immediate Enter reaches seeded URL")
                print("PASS  address bar: rapid typing followed by immediate Enter", flush=True)
            finally:
                # This PID owns only the disposable profile started above.
                subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True)
        finally:
            rt.terminate()
            rt.wait(timeout=10)


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("browser", choices=["chrome", "edge"])
    parser.add_argument("--fallback", action="store_true")
    args = parser.parse_args()
    exe = {"chrome": lib.CHROME_EXE, "edge": lib.EDGE_EXE}[args.browser]
    with tempfile.TemporaryDirectory(prefix="rt-live-english-") as temp:
        root = Path(temp)
        with LocalServer(("127.0.0.1", 0), Pages) as server:
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            try:
                exercise(exe, server.server_port, root, args.fallback)
            except Exception:
                trace = root / "righttype.log"
                if trace.exists():
                    print("\n".join(trace.read_text(encoding="utf-8", errors="replace").splitlines()[-40:]))
                raise
            finally:
                server.shutdown()
                worker.join()


if __name__ == "__main__":
    main()
