#!/usr/bin/env python3
"""Build righttype-report-*.json from the RESULT lines the probe scripts printed.

Contract: docs/MAC_TEST_PLAN.md. Standard library only (python3 ships with the macOS command line tools).
Last result per (id, app) wins, so a provisional "unknown" written at the start of a step is replaced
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
    out = {"id": r["id"], "status": status, "observed": str(r.get("observed", ""))[:600], "metrics": {}}
    m = r.get("metrics")
    if isinstance(m, dict):
        for k, v in m.items():
            if isinstance(v, (int, float)) and not isinstance(v, bool):
                out["metrics"][str(k)] = v
    if r.get("app"):
        out["app"] = str(r["app"])[:100]
    if r.get("notes"):
        out["notes"] = str(r["notes"])[:200]
    return out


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
    with open(a.lines, encoding="utf-8", errors="replace") as f:
        for line in f:
            if not line.startswith("RESULT "):
                continue
            try:
                r = clean(json.loads(line[7:]))
            except ValueError:
                continue
            if r:
                found[(r["id"], r.get("app", ""))] = r

    results = []
    for i in IDS:
        if i == "M1":
            results.append({"id": "M1", "status": "pass" if a.os_version else "unknown", "observed": a.m1, "metrics": {}})
            continue
        rows = [found[k] for k in sorted(found) if k[0] == i]
        if rows:
            results.extend(rows)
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
