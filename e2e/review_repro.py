"""Real-app check of post-"Fix this field" single-word give-back (2.7.0, spec 6.3).

    RIGHTTYPE_EXE=path\\to\\debug\\righttype.exe python review_repro.py

Runs in a Chrome text box (as ci_sweep.py does) and in a native Win32 Edit box:

* Field of three wrong words -> Fix this field -> Left + Shift+Backspace gives
  back the middle word; the other two stay fixed.
* Without moving the marker, Shift+Backspace gives back the last fixed word.
* Esc ends the review so Left moves the caret again.
* After 7 s (past the 6 s window), Left moves the caret again.

Exits 0 when all cases pass.
"""
import ctypes
import ctypes.wintypes as wt
import os
import subprocess
import threading
import time

import ci_sweep as cs
import full_sweep as fs

LEFT = 0x25
ESC = 0x1B

# Three wrong-layout words (EN keys for สวัสดี ครับ เรียน). "เรียน" ends on a
# plain consonant so one Left moves before "น" identically in Chrome and Edit.
TYPED = "l;ylfu 8iy[ giupo"
FIXED_ALL = "สวัสดี ครับ เรียน"
MIDDLE_BACK = "สวัสดี 8iy[ เรียน"
LAST_BACK = "สวัสดี ครับ giupo"
LEFT_THEN_X = "สวัสดี ครับ เรียxน"


def manual_config():
    cs.write_sweep_config()
    path = fs.DATA / "config.toml"
    text = path.read_text(encoding="utf-8")
    assert 'mode = "auto"' in text
    path.write_text(text.replace('mode = "auto"', 'mode = "manual"', 1), encoding="utf-8")


class _GUITHREADINFO(ctypes.Structure):
    _fields_ = [
        ("cbSize", wt.DWORD),
        ("flags", wt.DWORD),
        ("hwndActive", wt.HWND),
        ("hwndFocus", wt.HWND),
        ("hwndCapture", wt.HWND),
        ("hwndMenuOwner", wt.HWND),
        ("hwndMoveSize", wt.HWND),
        ("hwndCaret", wt.HWND),
        ("rcCaret", wt.RECT),
    ]


class NativeEdit(fs.Target):
    """A native Win32 Edit control hosted in a top-level window (class "Edit"),
    with WM_SETFOCUS forwarded to the child Edit so focus returns to it when
    the command palette closes."""

    name = "edit"
    WM_APP_FOCUS = 0x8001

    def __init__(self):
        self._win32 = ctypes.WinDLL("user32", use_last_error=True)
        self._k32 = ctypes.WinDLL("kernel32", use_last_error=True)
        self._setup_signatures()
        self.hwnd = None
        self.edit = None
        ready = threading.Event()
        self._thread = threading.Thread(target=self._run, args=(ready,), daemon=True)
        self._thread.start()
        if not ready.wait(10) or not self.hwnd or not self.edit:
            raise SystemExit("native Edit window did not start")
        self.focus()

    def _setup_signatures(self):
        w = self._win32
        k = self._k32
        k.GetModuleHandleW.argtypes = [wt.LPCWSTR]
        k.GetModuleHandleW.restype = wt.HINSTANCE
        k.GetCurrentThreadId.argtypes = []
        k.GetCurrentThreadId.restype = wt.DWORD
        w.DefWindowProcW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
        w.DefWindowProcW.restype = ctypes.c_ssize_t
        w.CreateWindowExW.argtypes = [
            wt.DWORD, wt.LPCWSTR, wt.LPCWSTR, wt.DWORD,
            ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
            wt.HWND, wt.HMENU, wt.HINSTANCE, ctypes.c_void_p,
        ]
        w.CreateWindowExW.restype = wt.HWND
        w.SetFocus.argtypes = [wt.HWND]
        w.SetFocus.restype = wt.HWND
        w.GetForegroundWindow.argtypes = []
        w.GetForegroundWindow.restype = wt.HWND
        w.SetForegroundWindow.argtypes = [wt.HWND]
        w.SetForegroundWindow.restype = wt.BOOL
        w.BringWindowToTop.argtypes = [wt.HWND]
        w.BringWindowToTop.restype = wt.BOOL
        w.ShowWindow.argtypes = [wt.HWND, ctypes.c_int]
        w.ShowWindow.restype = wt.BOOL
        w.GetWindowThreadProcessId.argtypes = [wt.HWND, ctypes.POINTER(wt.DWORD)]
        w.GetWindowThreadProcessId.restype = wt.DWORD
        w.AttachThreadInput.argtypes = [wt.DWORD, wt.DWORD, wt.BOOL]
        w.AttachThreadInput.restype = wt.BOOL
        w.GetGUIThreadInfo.argtypes = [wt.DWORD, ctypes.POINTER(_GUITHREADINFO)]
        w.GetGUIThreadInfo.restype = wt.BOOL
        w.GetWindowRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
        w.GetWindowRect.restype = wt.BOOL
        w.SendMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, ctypes.c_void_p]
        w.SendMessageW.restype = ctypes.c_ssize_t
        w.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
        w.PostMessageW.restype = wt.BOOL

    def _run(self, ready):
        w = self._win32
        WNDPROC = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)

        def proc(h, m, wp, lp):
            if m in (0x0007, self.WM_APP_FOCUS) and self.edit:  # WM_SETFOCUS / focus request
                w.SetFocus(self.edit)
                return 0
            if m == 0x0112 and (wp & 0xFFF0) == 0xF100:  # WM_SYSCOMMAND / SC_KEYMENU
                # Host has no menu bar; ignore bare Alt menu activation so it
                # can never swallow the next keystroke.
                return 0
            if m == 0x0002:  # WM_DESTROY
                w.PostQuitMessage(0)
                return 0
            return w.DefWindowProcW(h, m, wp, lp)

        self._proc = WNDPROC(proc)

        class WNDCLASSW(ctypes.Structure):
            _fields_ = [
                ("style", wt.UINT), ("lpfnWndProc", WNDPROC),
                ("cbClsExtra", ctypes.c_int), ("cbWndExtra", ctypes.c_int),
                ("hInstance", wt.HINSTANCE), ("hIcon", wt.HICON),
                ("hCursor", wt.HANDLE), ("hbrBackground", wt.HBRUSH),
                ("lpszMenuName", wt.LPCWSTR), ("lpszClassName", wt.LPCWSTR),
            ]

        hinst = self._k32.GetModuleHandleW(None)
        wc = WNDCLASSW(lpfnWndProc=self._proc, hInstance=hinst, lpszClassName="RtNativeEditHost")
        w.RegisterClassW(ctypes.byref(wc))
        # WS_VISIBLE | WS_OVERLAPPEDWINDOW
        self.hwnd = w.CreateWindowExW(
            0, "RtNativeEditHost", "RightType review edit test",
            0x10CF0000, 120, 120, 520, 220, None, None, hinst, None,
        )
        # WS_CHILD | WS_VISIBLE | WS_BORDER | ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL
        self.edit = w.CreateWindowExW(
            0, "EDIT", "", 0x508000C4,
            12, 12, 480, 150, self.hwnd, None, hinst, None,
        )
        w.SetFocus(self.edit)
        ready.set()
        msg = wt.MSG()
        while w.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            w.TranslateMessage(ctypes.byref(msg))
            w.DispatchMessageW(ctypes.byref(msg))

    def _has_edit_focus(self):
        w = self._win32
        if w.GetForegroundWindow() != self.hwnd:
            return False
        gui = _GUITHREADINFO(cbSize=ctypes.sizeof(_GUITHREADINFO))
        tid = w.GetWindowThreadProcessId(self.hwnd, None)
        if not w.GetGUIThreadInfo(tid, ctypes.byref(gui)):
            return False
        # GUI_INMENUMODE (0x0004) must be clear so no menu loop eats the next key.
        return gui.hwndFocus == self.edit and (gui.flags & 0x0004) == 0

    def focus(self):
        w = self._win32
        if not self._has_edit_focus():
            fg = w.GetForegroundWindow()
            if fg != self.hwnd:
                # Attach briefly to the current foreground thread so
                # SetForegroundWindow succeeds without tapping Alt (a bare Alt
                # tap activates SC_KEYMENU on a WS_OVERLAPPEDWINDOW and swallows
                # the next keystroke).
                fg_tid = w.GetWindowThreadProcessId(fg, None) if fg else 0
                cur_tid = self._k32.GetCurrentThreadId()
                edit_tid = w.GetWindowThreadProcessId(self.hwnd, None)
                att_fg = bool(
                    fg_tid
                    and fg_tid != cur_tid
                    and w.AttachThreadInput(cur_tid, fg_tid, True)
                )
                att_edit = bool(
                    edit_tid
                    and edit_tid != cur_tid
                    and edit_tid != fg_tid
                    and w.AttachThreadInput(cur_tid, edit_tid, True)
                )
                try:
                    w.ShowWindow(self.hwnd, 5)  # SW_SHOW
                    w.BringWindowToTop(self.hwnd)
                    w.SetForegroundWindow(self.hwnd)
                finally:
                    if att_edit:
                        w.AttachThreadInput(cur_tid, edit_tid, False)
                    if att_fg:
                        w.AttachThreadInput(cur_tid, fg_tid, False)
            w.SendMessageW(self.hwnd, self.WM_APP_FOCUS, 0, 0)
            deadline = time.time() + 2.0
            clicked = False
            while time.time() < deadline:
                if self._has_edit_focus():
                    break
                if not clicked and w.GetForegroundWindow() != self.hwnd:
                    clicked = True
                    rect = wt.RECT()
                    if w.GetWindowRect(self.edit, ctypes.byref(rect)):
                        from pywinauto import mouse
                        mouse.click(
                            button="left",
                            coords=(
                                (rect.left + rect.right) // 2,
                                (rect.top + rect.bottom) // 2,
                            ),
                        )
                else:
                    w.SendMessageW(self.hwnd, self.WM_APP_FOCUS, 0, 0)
                time.sleep(0.05)
        time.sleep(0.2)

    def clear(self):
        self.focus()
        empty = ctypes.create_unicode_buffer("")
        self._win32.SendMessageW(self.edit, 0x000C, 0, ctypes.addressof(empty))  # WM_SETTEXT
        self._win32.SendMessageW(self.edit, 0x00B1, 0, 0)  # EM_SETSEL(0, 0)
        time.sleep(0.2)

    def read(self):
        n = self._win32.SendMessageW(self.edit, 0x000E, 0, 0)  # WM_GETTEXTLENGTH
        buf = ctypes.create_unicode_buffer(n + 1)
        self._win32.SendMessageW(self.edit, 0x000D, n + 1, ctypes.addressof(buf))  # WM_GETTEXT
        return buf.value

    def layout(self, hkl):
        self._win32.PostMessageW(self.edit, 0x0050, 0, hkl)
        self._win32.PostMessageW(self.hwnd, 0x0050, 0, hkl)
        time.sleep(0.4)

    def close(self):
        if self.hwnd:
            self._win32.PostMessageW(self.hwnd, 0x0010, 0, 0)  # WM_CLOSE
            self._thread.join(timeout=3.0)


def fix_field():
    return cs.palette_search("fix this", settle=1.5)


def cases(t):
    # Sanity: with no review open, Left passes straight to the app.
    fs.run(
        t,
        "review: Left moves caret when no review is open",
        "abc",
        "abxc",
        then=[lambda: fs.tap(LEFT), lambda: fs.type_keys("x")],
    )
    # Three wrong words -> Fix field -> Left moves marker to middle word ->
    # Shift+Backspace gives back only the middle word; the others stay fixed.
    fs.run(
        t,
        "review: give back middle word with Left and Shift+Backspace",
        TYPED,
        MIDDLE_BACK,
        then=[fix_field(), lambda: fs.tap(LEFT), cs.flip],
        settle=1.2,
    )
    # Without moving the marker, Shift+Backspace gives back the last fixed word.
    fs.run(
        t,
        "review: Shift+Backspace alone gives back last fixed word",
        TYPED,
        LAST_BACK,
        then=[fix_field(), cs.flip],
        settle=1.2,
    )
    # Esc ends the review immediately; Left then moves the caret.
    fs.run(
        t,
        "review: Esc ends review so Left moves caret",
        TYPED,
        LEFT_THEN_X,
        then=[fix_field(), lambda: fs.tap(ESC), lambda: fs.tap(LEFT), lambda: fs.type_keys("x")],
        settle=1.0,
    )
    # After 7 s (past the 6 s review window), Left moves the caret again.
    fs.run(
        t,
        "review: after 7 s Left moves the caret",
        TYPED,
        LEFT_THEN_X,
        then=[
            fix_field(),
            lambda: time.sleep(7.0),
            lambda: fs.tap(LEFT),
            lambda: fs.type_keys("x"),
        ],
        settle=1.0,
    )


def main():
    cs.user32.LoadKeyboardLayoutW("0000041E", 0)
    cs.user32.LoadKeyboardLayoutW("00000409", 0)
    manual_config()
    try:
        # 1. Chrome text box.
        proc = fs.start_rt()
        cs.CURRENT[0] = proc
        t = cs.Page()
        try:
            if cs.user32.GetKeyState(fs.CAPS) & 1:
                cs.tap(fs.CAPS)
            fs.check(t.name, "mode is manual", str(fs.config_value("mode")), "manual")
            cases(t)
        finally:
            t.close()

        # 2. Native Win32 Edit box.
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
        proc = fs.start_rt()
        cs.CURRENT[0] = proc
        e = NativeEdit()
        try:
            if cs.user32.GetKeyState(fs.CAPS) & 1:
                cs.tap(fs.CAPS)
            cases(e)
        finally:
            e.close()
    finally:
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
    caps_end = cs.user32.GetKeyState(fs.CAPS) & 1
    fs.check("end", "CapsLock ends at 0", str(caps_end), "0")
    rows = list(fs.RESULTS)
    failed = [r for r in rows if not r[2]]
    print(f"review: {len(rows)} cases, {len(failed)} failed", flush=True)
    print(f"CapsLock at the end: {caps_end}", flush=True)
    os._exit(1 if failed or not rows or caps_end != 0 else 0)


if __name__ == "__main__":
    main()
