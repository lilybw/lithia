#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Times lithia's cases on two harness binaries, interleaved: an experiment against BASE.

  ab_time.py --base BIN --branch BIN [--cases deep,avoidable] [--cpus 1,2] [--repeats 3] [--out FILE]

For each repeat, CPU count and case it runs the two binaries one after the other, alternating which
goes first, and reports per case and CPU count the median of each side's medians, the ratio and
whether the two sides' fastest-to-slowest ranges overlap (within noise). --out writes it all as JSON,
with the environment of the first run. Hold the machine's CPU lock around it when others share it.
"""

import io
import json
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

CASES: list[str] = ["deep", "broad", "diamonds", "tree", "avoidable", "create", "parallel",
                    "store", "store-all", "store-split", "store-projections", "store-create", "cell",
                    "store-outputs", "cell-outputs"]


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def once(binary: str, case: str, cpus: int) -> tuple[dict[str, float], dict[str, object]]:
    """One run of one case: its stats and the run's environment."""
    with tempfile.TemporaryDirectory() as scratch:
        done: subprocess.CompletedProcess[str] = subprocess.run(
            [binary, "--only", "lithia", "--case", case, "--cpus", str(cpus), "--out", scratch],
            capture_output=True, encoding="utf-8")
        if done.returncode != 0:
            sys.exit(f"{binary} failed on {case} at {cpus} CPUs:\n{done.stderr[-2000:]}")
        document: dict[str, object] = json.loads(next(Path(scratch).glob("lithia/*.json")).read_text(encoding="utf-8"))
    entry: dict[str, object] = next(c for c in document["cases"] if c["name"] == case)  # type: ignore[attr-defined]
    raw: dict[str, object] = entry["stats"]  # type: ignore[assignment]
    stats: dict[str, float] = {k: float(v) for k, v in raw.items() if isinstance(v, (int, float))}
    tail: object = raw.get("tail")
    if isinstance(tail, dict):
        stats["p99_ns"] = float(tail["p99_ns"])
    return stats, document["environment"]  # type: ignore[return-value]


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    base: str | None = option(argv, "--base")
    branch: str | None = option(argv, "--branch")
    if not base or not branch:
        print(__doc__, file=sys.stderr)
        return 2
    cases: list[str] = (option(argv, "--cases") or ",".join(CASES)).split(",")
    cpus: list[int] = [int(n) for n in (option(argv, "--cpus") or "1,2").split(",")]
    repeats: int = int(option(argv, "--repeats") or 3)
    runs: dict[tuple[str, int, str], list[dict[str, float]]] = {}
    environment: dict[str, object] = {}
    for repeat in range(repeats):
        for n in cpus:
            for case in cases:
                order: list[tuple[str, str]] = [("base", base), ("branch", branch)]
                for side, binary in order if repeat % 2 == 0 else list(reversed(order)):
                    stats: dict[str, float]
                    env: dict[str, object]
                    stats, env = once(binary, case, n)
                    environment = environment or env
                    runs.setdefault((case, n, side), []).append(stats)
    results: list[dict[str, object]] = []
    print(f"{'case':17} {'CPUs':>4} {'BASE':>12} {'branch':>12} {'ratio':>7}   p99 BASE / branch, allocations")
    for case in cases:
        for n in cpus:
            sides: dict[str, dict[str, float]] = {}
            for side in ("base", "branch"):
                each: list[dict[str, float]] = runs[(case, n, side)]
                sides[side] = {"median_ns": statistics.median(s["median_ns"] for s in each),
                               "min_ns": min(s["min_ns"] for s in each), "max_ns": max(s["max_ns"] for s in each)}
                # The tail and the allocations, as the median over repeats, where the runs recorded them.
                for key in ("p99_ns", "allocations_per_iteration"):
                    if all(key in s for s in each):
                        sides[side][key] = statistics.median(s[key] for s in each)
            b: dict[str, float] = sides["base"]
            e: dict[str, float] = sides["branch"]
            overlap: bool = e["min_ns"] <= b["max_ns"] and b["min_ns"] <= e["max_ns"]
            ratio: float = e["median_ns"] / b["median_ns"]
            results.append({"case": case, "cpus": n, "base": b, "branch": e, "ratio": ratio, "within_noise": overlap})
            extra: str = ""
            if "p99_ns" in b and "p99_ns" in e:
                extra += f"   {b['p99_ns'] / 1e3:.1f} / {e['p99_ns'] / 1e3:.1f}µs"
            if "allocations_per_iteration" in b and "allocations_per_iteration" in e:
                extra += f", {b['allocations_per_iteration']:.1f} / {e['allocations_per_iteration']:.1f}"
            print(f"{case:17} {n:>4} {b['median_ns'] / 1e3:10.1f}µs {e['median_ns'] / 1e3:10.1f}µs "
                  f"{ratio:6.2f}{' ≈' if overlap else '  '}{extra}", flush=True)
    out: str | None = option(argv, "--out")
    if out:
        environment.pop("cpus", None)
        document: dict[str, object] = {"repeats": repeats, "environment": environment, "results": results}
        Path(out).parent.mkdir(parents=True, exist_ok=True)
        Path(out).write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
