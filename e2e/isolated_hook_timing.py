"""Run the Windows hook fixture on a disposable desktop.

Usage: python e2e/isolated_hook_timing.py <fixture-exe> <output> [--downstream-us 500]
This temporarily switches the visible desktop and restores it after the run.
"""

import argparse
import ctypes
from ctypes import wintypes
import msvcrt
import os
from pathlib import Path
import site
import subprocess
import sys
import time
import uuid


USER32 = ctypes.WinDLL("user32", use_last_error=True)
KERNEL32 = ctypes.WinDLL("kernel32", use_last_error=True)
HANDLE = wintypes.HANDLE
LRESULT = ctypes.c_ssize_t
HOOKPROC = ctypes.WINFUNCTYPE(LRESULT, ctypes.c_int, wintypes.WPARAM, wintypes.LPARAM)
SWITCH_DESKTOP = 0x0100
DESKTOP_ACCESS = 0x01FF


class StartupInfo(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD), ("reserved", wintypes.LPWSTR),
        ("desktop", wintypes.LPWSTR), ("title", wintypes.LPWSTR),
        ("x", wintypes.DWORD), ("y", wintypes.DWORD), ("x_size", wintypes.DWORD),
        ("y_size", wintypes.DWORD), ("x_chars", wintypes.DWORD),
        ("y_chars", wintypes.DWORD), ("fill", wintypes.DWORD), ("flags", wintypes.DWORD),
        ("show", wintypes.WORD), ("reserved_size", wintypes.WORD),
        ("reserved_bytes", ctypes.c_void_p), ("stdin", HANDLE), ("stdout", HANDLE),
        ("stderr", HANDLE),
    ]


class ProcessInfo(ctypes.Structure):
    _fields_ = [
        ("process", HANDLE), ("thread", HANDLE), ("process_id", wintypes.DWORD),
        ("thread_id", wintypes.DWORD),
    ]


def declare(dll, name, result, *arguments):
    function = getattr(dll, name)
    function.restype = result
    function.argtypes = arguments
    return function


open_input_desktop = declare(
    USER32, "OpenInputDesktop", HANDLE, wintypes.DWORD, wintypes.BOOL, wintypes.DWORD
)
create_desktop = declare(
    USER32, "CreateDesktopW", HANDLE, wintypes.LPCWSTR, wintypes.LPCWSTR,
    ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p,
)
switch_desktop = declare(USER32, "SwitchDesktop", wintypes.BOOL, HANDLE)
close_desktop = declare(USER32, "CloseDesktop", wintypes.BOOL, HANDLE)
thread_desktop = declare(USER32, "GetThreadDesktop", HANDLE, wintypes.DWORD)
thread_id = declare(KERNEL32, "GetCurrentThreadId", wintypes.DWORD)
object_info = declare(
    USER32, "GetUserObjectInformationW", wintypes.BOOL, HANDLE, ctypes.c_int,
    ctypes.c_void_p, wintypes.DWORD, ctypes.POINTER(wintypes.DWORD),
)
install_hook = declare(
    USER32, "SetWindowsHookExW", HANDLE, ctypes.c_int, HOOKPROC, HANDLE, wintypes.DWORD
)
remove_hook = declare(USER32, "UnhookWindowsHookEx", wintypes.BOOL, HANDLE)
next_hook = declare(
    USER32, "CallNextHookEx", LRESULT, HANDLE, ctypes.c_int, wintypes.WPARAM, wintypes.LPARAM
)
module_handle = declare(KERNEL32, "GetModuleHandleW", HANDLE, wintypes.LPCWSTR)
create_process = declare(
    KERNEL32, "CreateProcessW", wintypes.BOOL, wintypes.LPCWSTR, wintypes.LPWSTR,
    ctypes.c_void_p, ctypes.c_void_p, wintypes.BOOL, wintypes.DWORD,
    ctypes.c_void_p, wintypes.LPCWSTR, ctypes.POINTER(StartupInfo),
    ctypes.POINTER(ProcessInfo),
)
close_handle = declare(KERNEL32, "CloseHandle", wintypes.BOOL, HANDLE)
wait_handle = declare(KERNEL32, "WaitForSingleObject", wintypes.DWORD, HANDLE, wintypes.DWORD)
exit_code = declare(KERNEL32, "GetExitCodeProcess", wintypes.BOOL, HANDLE,
                    ctypes.POINTER(wintypes.DWORD))
terminate = declare(KERNEL32, "TerminateProcess", wintypes.BOOL, HANDLE, wintypes.UINT)


def checked(value):
    if not value:
        raise ctypes.WinError(ctypes.get_last_error())
    return value


def desktop_name(handle):
    name = ctypes.create_unicode_buffer(256)
    size = wintypes.DWORD()
    checked(object_info(handle, 2, name, ctypes.sizeof(name), ctypes.byref(size)))
    return name.value


class DesktopProcess:
    def __init__(self, command, desktop, env, stdout=None, stderr=None):
        startup = StartupInfo()
        startup.cb = ctypes.sizeof(startup)
        startup.desktop = f"WinSta0\\{desktop}"
        startup.flags = 0x100
        startup.stdin = msvcrt.get_osfhandle(sys.stdin.fileno())
        startup.stdout = msvcrt.get_osfhandle((stdout or sys.stdout).fileno())
        startup.stderr = msvcrt.get_osfhandle((stderr or sys.stderr).fileno())
        handles = {handle: os.get_handle_inheritable(handle)
                   for handle in {startup.stdin, startup.stdout, startup.stderr} if handle > 0}
        try:
            for handle in handles:
                os.set_handle_inheritable(handle, True)
            process = ProcessInfo()
            command_line = ctypes.create_unicode_buffer(subprocess.list2cmdline(command))
            environment = ctypes.create_unicode_buffer(
                "\0".join(f"{key}={value}" for key, value in sorted(env.items())) + "\0\0"
            )
            checked(create_process(
                command[0], command_line, None, None, True, 0x400, environment, None,
                ctypes.byref(startup), ctypes.byref(process),
            ))
        finally:
            for handle, inheritable in handles.items():
                os.set_handle_inheritable(handle, inheritable)
        close_handle(process.thread)
        self.handle = process.process
        self.returncode = None

    def poll(self):
        if self.handle and wait_handle(self.handle, 0) == 0:
            code = wintypes.DWORD()
            checked(exit_code(self.handle, ctypes.byref(code)))
            self.returncode = code.value
            close_handle(self.handle)
            self.handle = None
        return self.returncode

    def wait(self, timeout):
        if self.handle and wait_handle(self.handle, int(timeout * 1000)) != 0:
            raise TimeoutError("Desktop process timed out")
        return self.poll()

    def terminate(self):
        if self.poll() is None:
            checked(terminate(self.handle, 1))


def run_downstream(delay_us, ready_file):
    @HOOKPROC
    def callback(code, wparam, lparam):
        if code == 0:
            until = time.perf_counter_ns() + delay_us * 1_000
            while time.perf_counter_ns() < until:
                pass
        return next_hook(None, code, wparam, lparam)

    handle = checked(install_hook(13, callback, module_handle(None), 0))
    try:
        ready_file.touch()
        message = wintypes.MSG()
        while USER32.GetMessageW(ctypes.byref(message), None, 0, 0) > 0:
            USER32.DispatchMessageW(ctypes.byref(message))
    finally:
        remove_hook(handle)


def wait_ready(process, ready_file):
    until = time.monotonic() + 10
    while not ready_file.exists():
        if process.poll() is not None or time.monotonic() > until:
            raise RuntimeError("The downstream test hook failed to start")
        time.sleep(0.05)


def run_fixture(exe, output, workload):
    for directory in os.environ["RIGHTTYPE_TIMING_SITE_PACKAGES"].split(os.pathsep):
        site.addsitedir(directory)
    import wave2_hook

    current = desktop_name(checked(thread_desktop(thread_id())))
    active = checked(open_input_desktop(0, False, 1))
    try:
        input_name = desktop_name(active)
    finally:
        close_desktop(active)
    expected = os.environ["RIGHTTYPE_TIMING_DESKTOP"]
    if current != expected or input_name != expected:
        raise RuntimeError(
            f"Fixture desktop {current}, active input desktop {input_name}, expected {expected}"
        )

    class FixtureFocus:
        def __init__(self, backend):
            assert backend == "win32"

        def window(self, handle):
            self.edit = handle
            return self

        def click_input(self):
            window = wave2_hook.win32gui.GetParent(self.edit)
            target_tid, _ = wave2_hook.win32process.GetWindowThreadProcessId(window)
            message = wintypes.MSG()
            USER32.PeekMessageW(ctypes.byref(message), None, 0, 0, 0)
            attached = USER32.AttachThreadInput(thread_id(), target_tid, True)
            try:
                for _ in range(30):
                    foreground = wave2_hook.win32gui.GetForegroundWindow()
                    if foreground == window:
                        wave2_hook.win32gui.SendMessage(window, wave2_hook.FIXTURE_FOCUS, 0, 0)
                        return
                    USER32.SetActiveWindow(window)
                    USER32.SetForegroundWindow(window)
                    time.sleep(0.05)
            finally:
                if attached:
                    USER32.AttachThreadInput(thread_id(), target_tid, False)
            raise RuntimeError(
                f"Cannot activate fixture {window:#x}; foreground {foreground:#x}, "
                f"desktop {current}, input {input_name}, attached {bool(attached)}"
            )

    wave2_hook.Desktop = FixtureFocus
    wave2_hook.subprocess = type("FixtureProcess", (), {
        "Popen": staticmethod(lambda command, **kwargs: DesktopProcess(command, expected, **kwargs))
    })
    wave2_hook.run(exe, output, workload)


def run(exe, output, downstream_us, workloads):
    output.mkdir(parents=True)
    original = checked(open_input_desktop(0, False, SWITCH_DESKTOP))
    name = f"RightTypeTiming-{uuid.uuid4()}"
    desktop = None
    downstream = None
    try:
        desktop = checked(create_desktop(name, None, None, 0, DESKTOP_ACCESS, None))
        # The Windows venv executable is a redirector. Invoke the actual
        # interpreter so CreateProcess applies lpDesktop to the Python thread.
        env = {
            **os.environ,
            "PYTHONIOENCODING": "utf-8",
            "RIGHTTYPE_TIMING_SITE_PACKAGES": os.pathsep.join(site.getsitepackages()),
            "RIGHTTYPE_TIMING_DESKTOP": name,
        }
        python = sys._base_executable
        checked(switch_desktop(desktop))
        if downstream_us:
            ready = output / "downstream.ready"
            downstream = DesktopProcess(
                [python, __file__, "--downstream-child", str(downstream_us), str(ready)],
                name, env,
            )
            wait_ready(downstream, ready)
        for workload in workloads:
            print(f"Desktop {name}, downstream delay {downstream_us} us, {workload}", flush=True)
            process = DesktopProcess(
                [python, __file__, "--fixture-child", str(exe), str(output), workload],
                name, env,
            )
            try:
                if process.wait(timeout=90) != 0:
                    raise RuntimeError(f"{workload} fixture failed")
            finally:
                process.terminate()
                process.wait(timeout=5)
    finally:
        try:
            checked(switch_desktop(original))
        finally:
            if downstream is not None:
                downstream.terminate()
                downstream.wait(timeout=5)
            if desktop is not None:
                close_desktop(desktop)
            close_desktop(original)


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--downstream-child":
        run_downstream(int(sys.argv[2]), Path(sys.argv[3]))
    elif len(sys.argv) == 5 and sys.argv[1] == "--fixture-child":
        run_fixture(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("exe", type=Path)
        parser.add_argument("output", type=Path)
        parser.add_argument("--downstream-us", type=int, default=0, choices=range(0, 2_001),
                            metavar="0..2000")
        parser.add_argument("--workload", action="append", help="repeat to select fixture workloads")
        args = parser.parse_args()
        run(args.exe.resolve(strict=True), args.output.resolve(), args.downstream_us,
            args.workload or ("ordinary", "boundary", "correction"))
