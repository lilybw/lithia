# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Times each case natively: median, range, tail and allocations per iteration, per CPU count."""

import json
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

from .build import held


def once(binary: Path, case: str, cpus: int, lock: Path | None) -> tuple[dict[str, float], dict[str, object]]:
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
    figures: dict[str, float] = {
        "median_ns": float(raw["median_ns"]),  # type: ignore[arg-type]
        "min_ns": float(raw["min_ns"]),  # type: ignore[arg-type]
        "max_ns": float(raw["max_ns"]),  # type: ignore[arg-type]
        "p99_ns": float(tail.get("p99_ns", 0.0)),
        "allocations": float(raw.get("allocations_per_iteration") or 0.0),  # type: ignore[arg-type]
        "bytes": float(raw.get("allocated_bytes_per_iteration") or 0.0),  # type: ignore[arg-type]
    }
    return figures, document["environment"]  # type: ignore[return-value]


def measure(binary: Path, cases: list[str], cpus: list[int], repeats: int,
            lock: Path | None) -> tuple[dict[str, dict[str, dict[str, float]]], dict[str, object]]:
    """Every case at every CPU count, repeats interleaved: the median of medians, the widest range."""
    runs: dict[tuple[str, int], list[dict[str, float]]] = {}
    environment: dict[str, object] = {}
    for repeat in range(repeats):
        order: list[str] = cases if repeat % 2 == 0 else list(reversed(cases))
        for n in cpus:
            for case in order:
                figures: dict[str, float]
                env: dict[str, object]
                figures, env = once(binary, case, n, lock)
                environment = environment or env
                runs.setdefault((case, n), []).append(figures)
                print(f"  time {case} at {n} CPU{'s' if n > 1 else ''}: {figures['median_ns'] / 1000:,.1f} µs", flush=True)
    result: dict[str, dict[str, dict[str, float]]] = {}
    for (case, n), samples in runs.items():
        result.setdefault(case, {})[str(n)] = {
            "median_ns": statistics.median(s["median_ns"] for s in samples),
            "min_ns": min(s["min_ns"] for s in samples),
            "max_ns": max(s["max_ns"] for s in samples),
            "p99_ns": statistics.median(s["p99_ns"] for s in samples),
            "allocations": statistics.median(s["allocations"] for s in samples),
            "bytes": statistics.median(s["bytes"] for s in samples),
        }
    return result, environment
