#!/usr/bin/env python3
"""Build righttype-report-*.json from the RESULT lines the probe scripts printed.

Contract: docs/MAC_TEST_PLAN.md. Standard library only (python3 ships with the macOS command line tools).
Last result per (id, app) wins, then rows of one id are merged (worst status wins; the validator allows one result per id), so a provisional "unknown" written at the start of a step is replaced
by the final one. Ids without any result become "skip". Keys outside the contract are dropped.
"""
import argparse
import datetime
import json
import sys

IDS = ("P1 P2 P3 P4 P5 P6 T1 T2 T3 T4 S1 S2 S3 S4 K1 K2 W1 W2 W3 W4 W5 W6 W7 I1 I2 I3 I4 I5 M1").split()
STATUS = {"pass", "fail", "skip", "unknown"}


def clean(r):
    if not isinstance(r, dict) or r.get("id") not in IDS:
        return None
    status = r.get("status")
    if status not in STATUS:
        status = "unknown"
    out = {"id": r["id"], "status": status, "observed": str(r.get("observed", "")), "metrics": {}}
    m = r.get("metrics")
    if isinstance(m, dict):
        for k, v in m.items():
            if isinstance(v, (int, float)) and not isinstance(v, bool):
                out["metrics"][str(k)[:40]] = v
    if r.get("app"):
        out["app"] = str(r["app"])[:100]
    if r.get("notes"):
        out["notes"] = str(r["notes"])[:200]
    return out


def cut(s, n=200):
    return s if len(s) <= n else s[: n - 1] + "…"


def merge(i, rows):
    """The validator allows one result per id, so per-app rows are folded into one."""
    if len(rows) == 1:
        r = dict(rows[0])
        r["observed"] = cut(r["observed"])
        return r
    sts = [r["status"] for r in rows]
    status = "fail" if "fail" in sts else "pass" if "pass" in sts else "unknown" if "unknown" in sts else "skip"
    obs = " | ".join("%s: %s" % ((r.get("app") or "-").split(".")[-1], r["observed"]) for r in rows)
    notes = " | ".join(r["notes"] for r in rows if r.get("notes"))
    out = {"id": i, "status": status, "observed": cut(obs), "metrics": dict(rows[0]["metrics"])}
    if notes:
        out["notes"] = cut(notes)
    return out


CRASH_IDS = {"P56": ["P5", "P6"], "K": ["K1", "K2"], "S1": ["S1", "S3"]}


def mark_crashes(found, crashes):
    """A step that died leaves its provisional "started; no completion recorded" row behind.
    run.sh also writes `CRASH <step> rc=<n>`; say in that row how the step ended (137 = killed)."""
    for step, rc in crashes:
        ids = CRASH_IDS.get(step) or [step.split("-")[0]]
        for key, r in found.items():
            if key[0] in ids and r["status"] == "unknown" and "no completion recorded" in r["observed"]:
                r["observed"] = ("probe process ended early (exit %s): " % rc) + r["observed"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lines", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--tester", required=True)
    ap.add_argument("--os-version", default="")
    ap.add_argument("--build", default="")
    ap.add_argument("--arch", default="")
    ap.add_argument("--m1", default="", help="observed text for M1 (chip, language)")
    a = ap.parse_args()

    found = {}
    crashes = []
    with open(a.lines, encoding="utf-8", errors="replace") as f:
        for line in f:
            if line.startswith("CRASH "):
                parts = line.split()
                if len(parts) == 3 and parts[2].startswith("rc="):
                    crashes.append((parts[1], parts[2][3:]))
                continue
            if not line.startswith("RESULT "):
                continue
            try:
                r = clean(json.loads(line[7:]))
            except ValueError:
                continue
            if r:
                found[(r["id"], r.get("app", ""))] = r

    mark_crashes(found, crashes)
    results = []
    for i in IDS:
        if i == "M1":
            results.append({"id": "M1", "status": "pass" if a.os_version else "unknown",
                            "observed": cut(a.m1), "metrics": {}})
            continue
        rows = [found[k] for k in sorted(found) if k[0] == i]
        if rows:
            results.append(merge(i, rows))
        else:
            results.append({"id": i, "status": "skip", "observed": "not run", "metrics": {}})

    report = {
        "schema": 1,
        "tester": a.tester,
        "created": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "tool": {"name": "rt-probe", "version": "0.1.0"},
        "machine": {"os": "macOS", "version": a.os_version, "build": a.build, "arch": a.arch},
        "results": results,
    }
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(report, f, ensure_ascii=False, indent=2)
        f.write("\n")
    print("wrote", a.out, "(%d results)" % len(results))


if __name__ == "__main__":
    sys.exit(main())
