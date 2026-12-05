# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Times each case natively: median, range, tail and allocations per iteration, per CPU count.

With two runners, each run of one is followed by the same run of the other, the first switching every
repeat, so a change in the machine's load falls on both alike.
"""

import json
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

from .build import held

Figures = dict[str, float]
# Case -> CPU count -> figures.
Timed = dict[str, dict[str, Figures]]


def once(binary: Path, case: str, cpus: int, lock: Path | None) -> tuple[Figures, dict[str, object]]:
    """One harness run of `case` on `cpus` CPUs: its figures and the run's environment."""
    with tempfile.TemporaryDirectory() as scratch, held(lock):
        done: subprocess.CompletedProcess[str] = subprocess.run(
            [str(binary), "--only", "lithia", "--case", case, "--cpus", str(cpus), "--out", scratch],
            capture_output=True, encoding="utf-8")
        if done.returncode != 0:
            sys.exit(f"profile: {case} failed at {cpus} CPUs:\n{done.stderr[-2000:]}")
        document: dict[str, object] = json.loads(next(Path(scratch).glob("lithia/*.json")).read_text(encoding="utf-8"))
    entry: dict[str, object] = next(c for c in document["cases"] if c["name"] == case)  # type: ignore[attr-defined]
    raw: dict[str, object] = entry["stats"]  # type: ignore[assignment]
    tail: dict[str, float] = raw.get("tail") or {}  # type: ignore[assignment]
    figures: Figures = {
        "median_ns": float(raw["median_ns"]),  # type: ignore[arg-type]
        "min_ns": float(raw["min_ns"]),  # type: ignore[arg-type]
        "max_ns": float(raw["max_ns"]),  # type: ignore[arg-type]
        "p99_ns": float(tail.get("p99_ns", 0.0)),
        "allocations": float(raw.get("allocations_per_iteration") or 0.0),  # type: ignore[arg-type]
        "bytes": float(raw.get("allocated_bytes_per_iteration") or 0.0),  # type: ignore[arg-type]
    }
    return figures, document["environment"]  # type: ignore[return-value]


def schedule(runners: int, cases: list[str], cpus: list[int], repeats: int) -> list[tuple[int, str, int]]:
    """The runs in order, as (runner, case, CPUs): the cases reversed every other repeat, and each
    case run by every runner in turn, the runners' order reversed every other repeat."""
    order: list[tuple[int, str, int]] = []
    for repeat in range(repeats):
        each: list[str] = cases if repeat % 2 == 0 else list(reversed(cases))
        turns: list[int] = list(range(runners)) if repeat % 2 == 0 else list(reversed(range(runners)))
        for n in cpus:
            for case in each:
                order += [(runner, case, n) for runner in turns]
    return order


def combine(samples: list[Figures]) -> Figures:
    """One case's repeats at one CPU count: the median of medians and the widest range."""
    return {
        "median_ns": statistics.median(s["median_ns"] for s in samples),
        "min_ns": min(s["min_ns"] for s in samples),
        "max_ns": max(s["max_ns"] for s in samples),
        "p99_ns": statistics.median(s["p99_ns"] for s in samples),
        "allocations": statistics.median(s["allocations"] for s in samples),
        "bytes": statistics.median(s["bytes"] for s in samples),
    }


def measure(binaries: list[Path], cases: list[str], cpus: list[int], repeats: int,
            lock: Path | None) -> list[tuple[Timed, dict[str, object]]]:
    """Every case at every CPU count on each runner, interleaved: its figures and its environment."""
    runs: dict[tuple[int, str, int], list[Figures]] = {}
    environments: dict[int, dict[str, object]] = {}
    for runner, case, n in schedule(len(binaries), cases, cpus, repeats):
        figures: Figures
        env: dict[str, object]
        figures, env = once(binaries[runner], case, n, lock)
        environments.setdefault(runner, env)
        runs.setdefault((runner, case, n), []).append(figures)
        which: str = f", {binaries[runner].stem}" if len(binaries) > 1 else ""
        print(f"  time {case} at {n} CPU{'s' if n > 1 else ''}{which}: {figures['median_ns'] / 1000:,.1f} µs", flush=True)
    results: list[tuple[Timed, dict[str, object]]] = []
    for runner in range(len(binaries)):
        timed: Timed = {case: {str(n): combine(runs[(runner, case, n)]) for n in cpus} for case in cases}
        results.append((timed, environments.get(runner, {})))
    return results
