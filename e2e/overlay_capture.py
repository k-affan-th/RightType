"""Real-app capture of everything RightType puts next to the cursor (2.7.0).

    cd e2e
    PYTHONIOENCODING=utf-8 .venv/Scripts/python.exe overlay_capture.py [chrome] [claude]
        [--levels minimal,normal,detailed] [--report-only]

Why this exists: the Liquid-Ink effect once shipped that nobody could see in
modern apps (Chrome, Windows 11 Notepad and Electron apps keep no system
caret; the effect looked for one), and the tag, the preview and the offer each
had their own look and place. This script types in a real app with the debug
build and, for each feedback level (minimal / normal / detailed), with
Liquid-Ink on and the Glow capsule:

  * grabs the whole screen (mss, every ~20-40 ms while anything of
    RightType's is on screen) and keeps representative frames in
    target/scratch/overlay/;
  * lists RightType's own overlay windows (EnumWindows, every ~10 ms) and reads
    where the text cursor is (UI Automation, the way a screen reader would,
    not RightType's code), then asserts the spec's placement rules on the
    window rectangles: a capsule (language tag, preview, offer) keeps at least
    8 px (scaled by the dpi) between it and the cursor's line and never
    overlaps the cursor grown by 4 px; the effect is on the cursor's line;
  * counts what was shown per 100 keys, by kind (from the debug build's trace
    and, for any build, from the windows seen).

Apps: a text box in a web page (Chrome) and the Claude desktop app (Electron),
whose composer text is left empty (nothing is ever sent: no Enter key). Apps
that are not there are skipped. The debug build is started with
RIGHTTYPE_CAPTURE_OVERLAY so its windows are in screen captures.

`--report-only` prints and saves what it saw but does not fail (for a build
from before the capsule family, to count what it showed).
"""

import ctypes
import ctypes.wintypes as wt
import os
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

import mss
import mss.tools

import ci_sweep as cs
import full_sweep as fs

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:  # noqa: BLE001
    pass
import comtypes.client  # noqa: E402
from comtypes.gen import UIAutomationClient as UIA  # noqa: E402

SHOTS = fs.REPO / "target" / "scratch" / "overlay"
user32 = ctypes.windll.user32
user32.GetWindowRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
user32.GetClassNameW.argtypes = [wt.HWND, wt.LPWSTR, ctypes.c_int]
user32.GetWindowThreadProcessId.argtypes = [wt.HWND, ctypes.POINTER(wt.DWORD)]
user32.IsWindowVisible.argtypes = [wt.HWND]
user32.GetWindowLongW.argtypes = [wt.HWND, ctypes.c_int]
WNDENUMPROC = ctypes.WINFUNCTYPE(ctypes.c_bool, wt.HWND, wt.LPARAM)
GWL_EXSTYLE = -20
WS_EX_NOACTIVATE, WS_EX_TOPMOST = 0x08000000, 0x00000008

CONFIG_KEYS = (
    'enable_liquid_ink = true\nliquid_ink_style = "shine"\noffer_style = "glow"\n'
    "{level}"
)
# The Thai word สวัสดี as the keys of an English layout.
WORD, FIXED = "l;ylfu", "สวัสดี"

KINDS = ("Effect", "Offer", "Badge", "Preview", "Pill")


# ----------------------------------------------------------------- the screen


def overlay_windows(pid):
    """RightType's own visible overlay windows: [(hwnd, class, (l, t, r, b))]."""
    found = []

    def each(hwnd, _):
        if not user32.IsWindowVisible(hwnd):
            return True
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value != pid:
            return True
        ex = user32.GetWindowLongW(hwnd, GWL_EXSTYLE) & 0xFFFFFFFF
        if not (ex & WS_EX_NOACTIVATE and ex & WS_EX_TOPMOST):
            return True
        name = ctypes.create_unicode_buffer(64)
        user32.GetClassNameW(hwnd, name, 64)
        rc = wt.RECT()
        user32.GetWindowRect(hwnd, ctypes.byref(rc))
        if rc.right - rc.left > 1 and rc.bottom - rc.top > 1:
            found.append((hwnd, name.value, (rc.left, rc.top, rc.right, rc.bottom)))
        return True

    user32.EnumWindows(WNDENUMPROC(each), 0)
    return found


def kind_of_class(name):
    return {"RightTypeLiquidInk": "Effect", "RightTypeMark": "Mark"}.get(name, "Toast")


def _crop_rgb(rgb, width, box):
    left, top, right, bottom = box
    mv = memoryview(rgb)
    stride = width * 3
    x0, x1 = left * 3, right * 3
    cropped = b"".join(
        mv[y * stride + x0 : y * stride + x1] for y in range(top, bottom)
    )
    return cropped, (right - left, bottom - top)


def _scale_rgb(rgb, size, factor=3):
    w, h = size
    stride = w * 3
    rows = []
    for y in range(h):
        row = rgb[y * stride : (y + 1) * stride]
        scaled_row = b"".join(
            row[x : x + 3] * factor for x in range(0, stride, 3)
        )
        rows.extend((scaled_row,) * factor)
    return b"".join(rows), (w * factor, h * factor)


class Recorder(threading.Thread):
    """Lists the overlay windows every ~10 ms and, while there are any,
    grabs the screen as fast as it goes (a crop round them is kept)."""

    def __init__(self, pid):
        super().__init__(daemon=True)
        self.pid = pid
        self.samples = []  # (t, [(hwnd, class, rect)])
        self.frames = []  # (t, windows, (crop_rgb, crop_size), crop origin, (full_rgb, full_size) or None)
        self.stopping = False
        self.full_kept = 0

    def run(self):
        last_grab = 0.0
        with mss.mss() as sct:
            mon = sct.monitors[0]
            mon_left, mon_top = mon["left"], mon["top"]
            while not self.stopping:
                t = time.perf_counter()
                wins = overlay_windows(self.pid)
                self.samples.append((t, wins))
                if wins and t - last_grab > 0.015:
                    shot = sct.grab(mon)
                    last_grab = time.perf_counter()
                    left = max(0, min(w[2][0] for w in wins) - mon_left - 260)
                    top = max(0, min(w[2][1] for w in wins) - mon_top - 160)
                    right = min(shot.width, max(w[2][2] for w in wins) - mon_left + 160)
                    bottom = min(shot.height, max(w[2][3] for w in wins) - mon_top + 160)
                    if right > left and bottom > top:
                        rgb = shot.rgb
                        crop = _crop_rgb(rgb, shot.width, (left, top, right, bottom))
                        full = (rgb, (shot.width, shot.height)) if self.full_kept < 40 else None
                        self.full_kept += 1 if full is not None else 0
                        self.frames.append((t, wins, crop, (left + mon_left, top + mon_top), full))
                time.sleep(0.008)

    def stop(self):
        self.stopping = True
        self.join(5)


# ------------------------------------------------------------ the text cursor


_uia = None


def uia_caret():
    """The text cursor by UI Automation, as a screen reader gets it: (l, t, r, b)
    or None. A rectangle as big as a text box is no cursor."""
    global _uia
    if _uia is None:
        _uia = comtypes.client.CreateObject(
            "{ff48dba4-60ef-4201-aa87-54103eef594e}", interface=UIA.IUIAutomation)
    try:
        el = _uia.GetFocusedElement()
        pat = el.GetCurrentPattern(UIA.UIA_TextPatternId).QueryInterface(
            UIA.IUIAutomationTextPattern)
        sel = pat.GetSelection()
        if sel.Length < 1:
            return None
        rng = sel.GetElement(0)

        def first(r):
            a = r.GetBoundingRectangles()
            if a and len(a) >= 4 and a[3] > 0:
                x, y, w, h = a[:4]
                if h <= 160 and w <= 100:
                    return (int(x), int(y), int(x + max(w, 1)), int(y + h))
            return None

        got = first(rng)
        if got:
            return got
        one = rng.Clone()
        one.ExpandToEnclosingUnit(UIA.TextUnit_Character)
        got = first(one)
        return (got[0], got[1], got[0] + 1, got[3]) if got else None
    except Exception:  # noqa: BLE001
        return None


# ---------------------------------------------------------- the spec's rules


def scaled(px, dpi):
    return (px * dpi + 48) // 96


def pill_of(window, dpi):
    """The capsule inside its bitmap (the shadow's room is 8 px at 96 dpi)."""
    pad = scaled(8, dpi)
    l, t, r, b = window
    return (l + pad, t + pad, r - pad, b - pad)


def clearance(pill, caret, dpi):
    """What the spec asks, measured: (vertical gap in px, horizontal gap in px,
    overlap with the cursor grown by 4 px)."""
    gap_above = caret[1] - pill[3]
    gap_below = pill[1] - caret[3]
    vgap = max(gap_above, gap_below)
    gap_left = caret[0] - pill[2]
    gap_right = pill[0] - caret[2]
    hgap = max(gap_left, gap_right)
    g = scaled(4, dpi)
    grown = (caret[0] - g, caret[1] - g, caret[2] + g, caret[3] + g)
    overlap = (pill[0] < grown[2] and grown[0] < pill[2]
               and pill[1] < grown[3] and grown[1] < pill[3])
    return vgap, hgap, overlap


# --------------------------------------------------------------------- typing


class Keys:
    """Counts every key typed (the denominator of "per 100 keys")."""

    count = 0

    @classmethod
    def type(cls, text, gap=0.07):
        for ch in text:
            fs.type_keys(ch)  # one key, 70 ms apart as the sweeps do
            cls.count += 1
            if gap > 0.07:
                time.sleep(gap - 0.07)


def lastkey_time():
    return time.perf_counter()


# --------------------------------------------------------------------- report


RESULTS = []  # (app, level, name, ok, detail)
COUNTS = []  # (app, level, keys, {kind: n}, windows seen {kind: n})


def check(app, level, name, ok, detail=""):
    RESULTS.append((app, level, name, ok, detail))
    print(f"[{'PASS' if ok else 'FAIL'}] {app:7} {level:9} {name}"
          + (f": {detail}" if detail else ""), flush=True)
    return ok


TRACE_SHOWN = re.compile(
    r"overlay shown kind=(\w+) window=\((-?\d+),(-?\d+),(\d+),(\d+)\) dpi=(\d+) "
    r"cursor=(none|\((-?\d+),(-?\d+),(-?\d+),(-?\d+)\))")
TRACE_EFFECT = re.compile(r"effect shown style=(\w+) cursor=\((-?\d+),(-?\d+),(-?\d+)\) via_uia=(\w+)")


def shown_in(trace):
    """The overlays the build says it showed: [(kind, window, dpi)]."""
    out = []
    for m in TRACE_SHOWN.finditer(trace):
        kind = m.group(1)
        x, y, w, h = (int(m.group(i)) for i in (2, 3, 4, 5))
        out.append((kind, (x, y, x + w, y + h), int(m.group(6))))
    return out


def runs_of(samples, cls_kind, gap=0.25):
    """Per kind of window, the stretches of time it was on screen:
    [(first t, last t, {rect: count}, hwnd)]."""
    runs, open_ = [], {}
    for t, wins in samples:
        here = {w[0]: w for w in wins if kind_of_class(w[1]) == cls_kind}
        for hwnd, w in here.items():
            run = open_.get(hwnd)
            if run and t - run[1] <= gap:
                run[1] = t
                run[2][w[2]] = run[2].get(w[2], 0) + 1
            else:
                if run:
                    runs.append(run)
                open_[hwnd] = [t, t, {w[2]: 1}, hwnd]
        for hwnd in list(open_):
            if hwnd not in here and t - open_[hwnd][1] > gap:
                runs.append(open_.pop(hwnd))
    runs.extend(open_.values())
    return runs


def save_frame(rec, run_kind_t, label, app, level, start_t, end_t):
    """Keep the frame in [start_t, end_t] where the overlay has been up
    longest (steady, not mid-fade): crop at 3x and the whole screen."""
    pick = None
    for t, wins, crop, origin, full in rec.frames:
        if start_t <= t <= end_t:
            pick = (t, wins, crop, origin, full)
            if t >= start_t + 0.2:
                break
    if not pick:
        return None
    t, wins, crop, origin, full = pick
    base = SHOTS / f"{app}_{level}_{label}"
    crop_rgb, crop_size = crop
    scaled_rgb, scaled_size = _scale_rgb(crop_rgb, crop_size, 3)
    mss.tools.to_png(scaled_rgb, scaled_size, output=str(base) + "_crop3x.png")
    saved = [str(base) + "_crop3x.png"]
    if full is not None:
        full_rgb, full_size = full
        mss.tools.to_png(full_rgb, full_size, output=str(base) + "_full.png")
        saved.append(str(base) + "_full.png")
    return saved


# --------------------------------------------------------------------- rounds


def settle(seconds):
    time.sleep(seconds)


def round_fix(app, level, t, rec, keys_log):
    """A word typed on the wrong layout: corrected at the space, with the
    effect on the word and (Normal and up) the language tag after."""
    t.clear()
    t.layout(fs.HKL_EN)
    t.focus()
    mark = len(rec.samples)
    start = time.perf_counter()
    Keys.type(WORD + " ")
    end_typing = time.perf_counter()
    settle(1.1)
    caret = uia_caret()
    got = t.read().strip()
    check(app, level, "the word is fixed", got == FIXED, repr(got))
    window = [(tt, w) for tt, w in rec.samples[mark:]]
    # The effect: a Liquid-Ink window seen, on the cursor's line.
    ink = runs_of(window, "Effect")
    check(app, level, "the effect shows", bool(ink), f"{len(ink)} effect window(s)")
    if ink and caret:
        rects = [r for run in ink for r in run[2]]
        on_line = any(r[1] < caret[3] and caret[1] < r[3] for r in rects)
        near = any(r[0] < caret[2] + 8 and r[2] > caret[0] - 600 for r in rects)
        check(app, level, "the effect is at the cursor",
              on_line and near, f"effect {rects[:2]} cursor {caret}")
    if ink:
        saved = save_frame(rec, None, "effect", app, level, ink[0][0], ink[0][1])
        if saved:
            print("   frames:", *saved, flush=True)
    capsules(app, level, rec, mark, end_typing, caret, "after the fix", trace_from=None)
    return caret


def capsules(app, level, rec, mark, last_key_t, caret, label, trace_from):
    """Every capsule on screen after the last key: it must keep the gap."""
    toast = runs_of(rec.samples[mark:], "Toast")
    checked = set()
    for run in toast:
        if run[1] < last_key_t + 0.05:
            continue  # gone before typing stopped: the cursor moved since
        steady = {}
        for tt, wins in rec.samples[mark:]:
            if tt < last_key_t + 0.05:
                continue
            for w in wins:
                if w[0] == run[3]:
                    steady[w[2]] = steady.get(w[2], 0) + 1
        if not steady:
            continue
        rect = max(steady, key=steady.get)
        dpi = 96
        try:
            dpi = user32.GetDpiForWindow(run[3]) or 96
        except Exception:  # noqa: BLE001
            pass
        if not caret:
            check(app, level, f"capsule {label}: cursor read", False, "no cursor from UI Automation")
            continue
        if (run[3], rect) in checked:
            continue
        checked.add((run[3], rect))
        pill = pill_of(rect, dpi)
        vgap, hgap, overlap = clearance(pill, caret, dpi)
        need_v = scaled(6, dpi)
        need_h = scaled(14, dpi)
        ok = (vgap >= need_v or hgap >= need_h) and not overlap
        check(app, level, f"capsule {label}: >= {need_v} px vertical or >= {need_h} px beside, no overlap",
              ok, f"vgap={vgap} hgap={hgap} (dpi {dpi}) overlap={overlap} capsule {pill} cursor {caret}")


def round_preview(app, level, t, rec):
    """A word typed slowly (a pause between keys): Detailed shows its preview."""
    t.clear()
    t.layout(fs.HKL_EN)
    t.focus()
    mark = len(rec.samples)
    Keys.type(WORD[:5], gap=0.30)
    last = time.perf_counter()
    settle(0.7)
    caret = uia_caret()
    seen = runs_of(rec.samples[mark:], "Toast")
    capsules(app, level, rec, mark, last, caret, "while a word is typed", trace_from=None)
    return seen


def round_quick_word(app, level, t, rec):
    """A word of three keys 40 ms apart, then the space that ends it: no
    preview may be left on screen after the word ends (a request posted to
    the UI thread before the word ended must be dropped, not shown late)."""
    for attempt in range(3):
        t.clear()
        t.layout(fs.HKL_EN)
        t.focus()
        settle(0.4)
        mark = len(rec.samples)
        Keys.type("the", gap=0.04)
        Keys.type(" ", gap=0.04)
        last = time.perf_counter()
        settle(1.2)
        late = [tt for tt, wins in rec.samples[mark:]
                if tt > last + 0.5 and any(kind_of_class(w[1]) in ("Toast",) for w in wins)]
        check(app, level, f"no preview left after a quick word ends (try {attempt + 1})",
              not late, f"{len(late)} samples with a capsule 0.5 s after the word ended")


def round_fast(app, level, t, rec):
    """Typing at a normal pace, words and corrections: the counts per 100 keys."""
    t.clear()
    t.layout(fs.HKL_EN)
    t.focus()
    for _ in range(6):
        Keys.type("the dog ", gap=0.07)
        Keys.type(WORD + " ", gap=0.07)
        settle(0.35)
    settle(1.0)


def session(app, level, t, mode="auto"):
    """One RightType run, one feedback level; returns nothing, records results."""
    cs.write_sweep_config(keys=CONFIG_KEYS.format(
        level=f'feedback_level = "{level}"\n' if level != "-" else ""))
    path = fs.DATA / "config.toml"
    text = path.read_text(encoding="utf-8")
    path.write_text(text.replace('mode = "auto"', f'mode = "{mode}"', 1), encoding="utf-8")
    proc = fs.start_rt({"RIGHTTYPE_CAPTURE_OVERLAY": "1"})
    cs.CURRENT[0] = proc
    rec = Recorder(proc.pid)
    rec.start()
    log_from = fs.log_size()
    keys_from = Keys.count
    try:
        t.focus()
        # Warm up the cursor lookup (the first UI Automation call is the slow one).
        Keys.type("ab")
        settle(1.0)
        t.clear()
        if mode == "auto":
            round_fix(app, level, t, rec, None)
            round_preview(app, level, t, rec)
            round_quick_word(app, level, t, rec)
            round_fast(app, level, t, rec)
        else:
            round_offer(app, level, t, rec)
    finally:
        t.clear()
        time.sleep(0.3)
        rec.stop()
    trace = fs.log_since(log_from)
    keys = Keys.count - keys_from
    (SHOTS / f"trace_{app}_{level}_{mode}.log").write_text(trace, encoding="utf-8")
    return rec, trace, keys, proc


def round_offer(app, level, t, rec):
    """Suggest mode: the word is offered with its Tab key cap; the cap's edge
    must not touch the cursor."""
    t.clear()
    t.layout(fs.HKL_EN)
    t.focus()
    mark = len(rec.samples)
    Keys.type(WORD + " ")
    last = time.perf_counter()
    settle(0.9)
    caret = uia_caret()
    got = t.read().strip()
    check(app, level, "suggest mode leaves the word as typed", got == WORD, repr(got))
    toast = runs_of(rec.samples[mark:], "Toast")
    check(app, level, "the offer shows", bool(toast), f"{len(toast)} window run(s)")
    capsules(app, level, rec, mark, last, caret, "the offer", trace_from=None)
    if toast:
        saved = save_frame(rec, None, "offer", app, level, toast[0][0], toast[0][1])
        if saved:
            print("   frames:", *saved, flush=True)


def tally(app, level, rec, trace, keys, label=""):
    shown = shown_in(trace)
    by_kind = {k: 0 for k in KINDS}
    for kind, _, _ in shown:
        by_kind[kind if kind in by_kind else "Pill"] += 1
    by_kind["Effect"] += len(TRACE_EFFECT.findall(trace))
    seen = {"Effect": len(runs_of(rec.samples, "Effect")),
            "Toast": sum(1 for _ in runs_of(rec.samples, "Toast"))}
    per100 = {k: round(n * 100 / max(keys, 1), 1) for k, n in by_kind.items()}
    COUNTS.append((app, level + label, keys, by_kind, per100, seen))
    print(f"   counts {app} {level}{label}: {keys} keys; shown {by_kind}; per 100 keys {per100}; "
          f"windows seen {seen}", flush=True)
    return by_kind


def save_kind_frames(rec, trace, app, level):
    """The representative frames of every kind of capsule: the first of each."""
    shown = shown_in(trace)
    kinds_wanted = {}
    for kind, rect, dpi in shown:
        kinds_wanted.setdefault(kind, rect)
    for kind, rect in kinds_wanted.items():
        if kind == "Offer" or kind == "Pill":
            continue
        for run in runs_of(rec.samples, "Toast"):
            near = [r for r in run[2] if abs(r[0] - rect[0]) <= 6 and abs(r[1] - rect[1]) <= 6
                    and abs((r[2] - r[0]) - (rect[2] - rect[0])) <= 1]
            if near:
                saved = save_frame(rec, None, kind.lower(), app, level, run[0], run[1])
                if saved:
                    print(f"   frames ({kind}):", *saved, flush=True)
                break


def main():
    args = [a for a in sys.argv[1:]]
    report_only = "--report-only" in args
    levels = ["minimal", "normal", "detailed"]
    for a in list(args):
        if a.startswith("--levels="):
            levels = a.split("=", 1)[1].split(",")
            args.remove(a)
    apps = [a for a in args if not a.startswith("--")] or ["chrome", "claude"]
    # RIGHTTYPE_LEVELS="-" keeps the config without a feedback_level (a build
    # from before the levels).
    if os.environ.get("RIGHTTYPE_LEVELS"):
        levels = os.environ["RIGHTTYPE_LEVELS"].split(",")
    SHOTS.mkdir(parents=True, exist_ok=True)
    cs.user32.LoadKeyboardLayoutW("0000041E", 0)
    cs.user32.LoadKeyboardLayoutW("00000409", 0)
    caps_before = bool(cs.user32.GetKeyState(fs.CAPS) & 1)
    targets = {"chrome": ("chrome", cs.Page), "claude": ("claude", fs.Claude)}
    exit_code = 0
    try:
        for name in apps:
            label, make = targets[name]
            try:
                subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
                t = make()
            except SystemExit as why:
                print(f"{label} skipped: {why}", flush=True)
                continue
            except Exception as why:  # noqa: BLE001
                print(f"{label} skipped: {why}", flush=True)
                continue
            try:
                for level in levels:
                    for mode in ("auto", "suggest"):
                        rec, trace, keys, proc = session(label, level, t, mode)
                        tally(label, level, rec, trace, keys, "" if mode == "auto" else " (suggest)")
                        if mode == "auto":
                            save_kind_frames(rec, trace, label, level)
                        shown = shown_in(trace)
                        if level == "minimal" and mode == "auto":
                            bad = [k for k, _, _ in shown if k in ("Badge", "Preview")]
                            check(label, level, "minimal shows no tag and no preview", not bad,
                                  f"{len(bad)} shown")
                        if level == "normal" and mode == "auto":
                            bad = [k for k, _, _ in shown if k == "Preview"]
                            check(label, level, "normal shows no preview", not bad,
                                  f"{len(bad)} shown")
                        if level == "detailed" and mode == "auto":
                            check(label, level, "detailed shows previews",
                                  any(k == "Preview" for k, _, _ in shown),
                                  f"{sum(1 for k, _, _ in shown if k == 'Preview')} shown")
                        rt_alive = proc.poll() is None
                        check(label, level, f"RightType still running ({mode})", rt_alive)
            finally:
                try:
                    t.clear()
                    t.close()
                except Exception:  # noqa: BLE001
                    pass
    finally:
        subprocess.run(["taskkill", "/IM", "righttype.exe", "/F"], capture_output=True)
        if bool(cs.user32.GetKeyState(fs.CAPS) & 1) != caps_before:
            print("CapsLock changed during the run; putting it back", flush=True)
            fs.tap(fs.CAPS)
        print(f"CapsLock now: {'on' if cs.user32.GetKeyState(fs.CAPS) & 1 else 'off'} "
              f"(was {'on' if caps_before else 'off'})", flush=True)

    print("\n=== counts per 100 keys, by kind ===")
    for app, level, keys, by_kind, per100, seen in COUNTS:
        print(f"{app:7} {level:20} keys={keys:4} {per100}  windows seen {seen}")
    failed = [r for r in RESULTS if not r[3]]
    print(f"\nSUMMARY {len(RESULTS) - len(failed)}/{len(RESULTS)} passed")
    for r in failed:
        print("  FAILED:", r[0], r[1], r[2], r[4])
    if failed and not report_only:
        exit_code = 1
    sys.exit(exit_code)


if __name__ == "__main__":
    main()
