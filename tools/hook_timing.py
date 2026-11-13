#!/usr/bin/env python3
"""Summarise what a `hook-timing` build of RightType wrote (docs/HOOK_TIMING.md).

    python tools/hook_timing.py hook.txt [more.txt ...]
    python tools/hook_timing.py --check --workload ordinary \\
        --baseline base1.ns base2.ns base3.ns --candidate new1.ns new2.ns new3.ns

Each file holds one duration in nanoseconds per line: every call of the
keyboard hook, and (in `<file>.space`) the calls for a typed Space. A key
waits for the hook, so the tail (p99, max) matters more than the median.

`--check` is the release gate. The whole callback includes Windows' own work
and every other program's hook, so it has no fixed limit: the candidate must
not be slower than the baseline build measured in the same session. One run
is not enough (the same build differs by tens of percent between runs), so
the gate compares the median of several runs per side.
"""
import argparse
from pathlib import Path
from statistics import median

# A candidate may be this much slower than the baseline before the gate fails.
TOLERANCE = 0.15
# Fewer runs per side than this cannot pass: one run says too little.
MIN_RUNS = 3


def load(path: Path) -> list[int]:
    values = sorted(int(value) for value in path.read_text().split())
    if not values or values[0] < 0:
        raise ValueError("expected nonnegative duration samples")
    return values


def mean_us(values: list[int]) -> float:
    return sum(values) / len(values) / 1000


def p99_us(values: list[int]) -> float:
    return values[len(values) * 99 // 100] / 1000


def summary(path: Path, values: list[int]) -> str:
    def q(p: float) -> float:
        return values[min(len(values) - 1, int(len(values) * p))] / 1000

    return (
        f"{path}: n={len(values)}  mean {mean_us(values):.3f} us  "
        f"p50 {q(.5):.3f} us  p99 {q(.99):.3f} us  "
        f"p99.9 {q(.999):.0f} us  max {values[-1] / 1000:.0f} us"
    )


def within(candidate: float, baseline: float, tolerance: float) -> bool:
    """The candidate is at most `tolerance` slower than the baseline."""
    return candidate <= baseline * (1 + tolerance)


def compare(
    baseline: list[list[int]],
    candidate: list[list[int]],
    tolerance: float = TOLERANCE,
    min_runs: int = MIN_RUNS,
) -> tuple[bool, str]:
    """Gate verdict and the line that explains it, from the runs of each side."""
    if min(len(baseline), len(candidate)) < min_runs:
        return False, (
            f"FAIL: {len(baseline)} baseline and {len(candidate)} candidate runs; "
            f"the gate needs {min_runs} of each"
        )
    lines = []
    passed = True
    for name, measure in (("mean", mean_us), ("p99", p99_us)):
        base = median(measure(run) for run in baseline)
        cand = median(measure(run) for run in candidate)
        ok = within(cand, base, tolerance)
        passed &= ok
        lines.append(
            f"{name} {cand:.1f} us vs {base:.1f} us ({(cand / base - 1) * 100:+.1f}%)"
            f"{'' if ok else ' over'}"
        )
    return passed, f"{'PASS' if passed else 'FAIL'}: " + ", ".join(lines)


def main() -> None:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--check", action="store_true",
                        help="fail when the candidate runs are slower than the baseline runs")
    parser.add_argument("--workload", default="callback",
                        help="name printed with the verdict")
    parser.add_argument("--baseline", nargs="+", type=Path, default=[],
                        help="traces of the baseline build, one per run")
    parser.add_argument("--candidate", nargs="+", type=Path, default=[],
                        help="traces of the candidate build, one per run")
    parser.add_argument("--tolerance", type=float, default=TOLERANCE,
                        help="how much slower the candidate may be (0.15 = 15%%)")
    parser.add_argument("traces", nargs="*", type=Path, help="traces to summarise only")
    args = parser.parse_args()
    if args.check and not (args.baseline and args.candidate):
        parser.error("--check needs --baseline and --candidate traces")

    readable = True
    sides: dict[str, list[list[int]]] = {"baseline": [], "candidate": []}
    listed = [(None, path) for path in args.traces]
    listed += [("baseline", path) for path in args.baseline]
    listed += [("candidate", path) for path in args.candidate]
    for side, base in listed:
        for path in (base, base.with_name(base.name + ".space")):
            try:
                values = load(path)
            except (OSError, ValueError) as error:
                print(f"{path}: {error}")
                if path == base:
                    readable = False
                continue
            print(summary(path, values))
            if side and path == base:
                sides[side].append(values)

    if args.baseline or args.candidate:
        passed, line = compare(sides["baseline"], sides["candidate"], args.tolerance)
        print(f"{args.workload} gate {line}")
        if args.check and not (passed and readable):
            raise SystemExit(1)
    elif not readable:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
