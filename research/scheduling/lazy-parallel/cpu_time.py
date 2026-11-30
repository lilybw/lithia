#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""CPU time per write on two harness binaries, interleaved: an experiment against BASE.

  cpu_time.py --base BIN --branch BIN [--cases diamonds,broad] [--cpus 1,2] [--repeats 3] [--out FILE]

Each case runs for a short and a long fixed number of iterations; the children's user and system
time over both, from getrusage, gives the CPU time of one iteration with set-up and tear-down
cancelled out, over every thread of the process. The long run's own timing gives the wall time per
iteration beside it. Reports per case and CPU count the median over repeats, with the fastest and
slowest. Hold the machine's CPU lock around it when others share it.
"""

import json
import resource
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

# Short and long iteration counts per case, the long run about half a second.
ITERATIONS: dict[str, tuple[int, int]] = {
    "deep": (200, 2_200),
    "broad": (50, 550),
    "diamonds": (300, 4_300),
    "tree": (500, 6_500),
    "avoidable": (500, 5_500),
    "parallel": (40, 340),
}


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def children_cpu() -> float:
    usage: resource.struct_rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def fixed(binary: str, case: str, cpus: int, iterations: int) -> tuple[float, float]:
    """CPU seconds of one fixed run, and its wall nanoseconds per iteration."""
    with tempfile.TemporaryDirectory() as scratch:
        before: float = children_cpu()
        done: subprocess.CompletedProcess[str] = subprocess.run(
            [binary, "--only", "lithia", "--case", case, "--cpus", str(cpus), "--fixed", str(iterations),
             "--out", scratch], capture_output=True, encoding="utf-8")
        cpu: float = children_cpu() - before
        if done.returncode != 0:
            sys.exit(f"{binary} failed on {case} at {cpus} CPUs:\n{done.stderr[-2000:]}")
        document: dict[str, object] = json.loads(next(Path(scratch).glob("lithia/*.json")).read_text(encoding="utf-8"))
    entry: dict[str, object] = next(c for c in document["cases"] if c["name"] == case)  # type: ignore[attr-defined]
    stats: dict[str, float] = {k: float(v) for k, v in entry["stats"].items()}  # type: ignore[attr-defined]
    return cpu, stats["median_ns"]


def per_write(binary: str, case: str, cpus: int) -> tuple[float, float]:
    """CPU and wall microseconds per iteration."""
    short, long = ITERATIONS[case]
    cpu_short, _ = fixed(binary, case, cpus, short)
    cpu_long, wall_ns = fixed(binary, case, cpus, long)
    return (cpu_long - cpu_short) / (long - short) * 1e6, wall_ns / 1e3


def summary(values: list[float]) -> dict[str, float]:
    return {"median": statistics.median(values), "min": min(values), "max": max(values)}


def main(argv: list[str]) -> int:
    base: str | None = option(argv, "--base")
    branch: str | None = option(argv, "--branch")
    if not base or not branch:
        print(__doc__, file=sys.stderr)
        return 2
    cases: list[str] = (option(argv, "--cases") or "diamonds,broad,parallel").split(",")
    cpus: list[int] = [int(n) for n in (option(argv, "--cpus") or "1,2").split(",")]
    repeats: int = int(option(argv, "--repeats") or 3)
    samples: dict[tuple[str, int, str], list[tuple[float, float]]] = {}
    for repeat in range(repeats):
        for n in cpus:
            for case in cases:
                order: list[tuple[str, str]] = [("base", base), ("branch", branch)]
                for side, binary in order if repeat % 2 == 0 else order[::-1]:
                    samples.setdefault((case, n, side), []).append(per_write(binary, case, n))
    results: list[dict[str, object]] = []
    print(f"{'case':10} {'CPUs':>4} {'BASE cpu':>10} {'branch cpu':>11} {'ratio':>6} {'BASE wall':>10} {'branch wall':>12}")
    for case in cases:
        for n in cpus:
            sides: dict[str, dict[str, dict[str, float]]] = {
                side: {"cpu_us": summary([s[0] for s in samples[(case, n, side)]]),
                       "wall_us": summary([s[1] for s in samples[(case, n, side)]])}
                for side in ("base", "branch")}
            ratio: float = sides["branch"]["cpu_us"]["median"] / sides["base"]["cpu_us"]["median"]
            results.append({"case": case, "cpus": n, "iterations": ITERATIONS[case], **sides, "cpu_ratio": ratio})
            print(f"{case:10} {n:>4} {sides['base']['cpu_us']['median']:>9.1f}µ {sides['branch']['cpu_us']['median']:>10.1f}µ"
                  f" {ratio:>6.2f} {sides['base']['wall_us']['median']:>9.1f}µ {sides['branch']['wall_us']['median']:>11.1f}µ",
                  flush=True)
    out: str | None = option(argv, "--out")
    if out:
        document: dict[str, object] = {
            "method": "getrusage(RUSAGE_CHILDREN) user+system over a long and a short --fixed run, "
                      "difference per iteration; wall is the long run's own median per iteration",
            "repeats": repeats, "results": results}
        Path(out).parent.mkdir(parents=True, exist_ok=True)
        Path(out).write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
