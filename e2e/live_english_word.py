"""Check live Thai-to-English in a disposable Word document, including proofing."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from win32com.client import DispatchEx

from live_english import Desktop, lib, send_keys, tap, type_letters, verify_thai_layout, wait_for


def exercise(root):
    data = root / "rtdata"
    data.mkdir()
    (data / "config.toml").write_text(
        'enabled = true\nmode = "auto"\nonboarded = true\n', encoding="utf-8"
    )
    with (root / "righttype.log").open("w", encoding="utf-8") as trace:
        rt = subprocess.Popen(
            [str(lib.EXE)], stderr=trace,
            env={**os.environ, "RIGHTTYPE_E2E_ACCEPT_INJECTED": "1",
                 "RIGHTTYPE_E2E_DATA_DIR": str(data)},
        )
        word = None
        document = None
        try:
            time.sleep(1.5)
            if rt.poll() is not None:
                raise RuntimeError("isolated RightType exited before the Word test")
            word = DispatchEx("Word.Application")
            word.Visible = True
            document = word.Documents.Add()
            win = Desktop(backend="uia").window(handle=int(word.ActiveWindow.Hwnd)).wrapper_object()
            win.set_focus()
            lib.set_layout(win.handle, "en")
            send_keys("Marker", pause=0.04)
            tap(0x20)
            for token, expected in [
                ("hello", "Marker hello"),
                ("youtube", "Marker hello youtube"),
            ]:
                verify_thai_layout(win)
                type_letters(token)
                wait_for(lambda: document.Content.Text.strip(), lambda s: s == expected,
                         f"Word text before Space after {token}")
                end = document.Content.End - 1
                language = document.Range(end - len(token), end).LanguageID
                if language != 1033:
                    raise AssertionError(f"{token} proofing language is {language}, expected en-US")
                print(f"PASS Word: {expected!r} with en-US proofing before Space", flush=True)
                tap(0x20)
        finally:
            try:
                if document is not None:
                    document.Close(False)
            finally:
                try:
                    if word is not None:
                        word.Quit(False)
                finally:
                    rt.terminate()
                    rt.wait(timeout=10)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    with tempfile.TemporaryDirectory(prefix="rt-live-english-word-") as temp:
        root = Path(temp)
        try:
            exercise(root)
        except Exception:
            trace = root / "righttype.log"
            if trace.exists():
                print("\n".join(trace.read_text(encoding="utf-8", errors="replace").splitlines()[-40:]))
            raise
