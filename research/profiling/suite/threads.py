# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""CPU time in user code and in the kernel, and thread switches, per iteration, from the process's rusage."""

import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

from .build import held
from .config import counts

FIELDS: list[str] = ["user_us", "kernel_us", "voluntary_switches", "involuntary_switches"]


def usage(binary: Path, case: str, cpus: int, fixed: int, lock: Path | None) -> list[float]:
    """User and kernel microseconds and thread switches of one run, over every thread it had."""
    import resource
    with tempfile.TemporaryDirectory() as scratch, held(lock):
        before: resource.struct_rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
        done: subprocess.CompletedProcess[str] = subprocess.run(
            [str(binary), "--only", "lithia", "--case", case, "--cpus", str(cpus), "--fixed", str(fixed),
             "--out", scratch], capture_output=True, encoding="utf-8")
        after: resource.struct_rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
    if done.returncode != 0:
        sys.exit(f"profile: {case} failed at {cpus} CPUs:\n{done.stderr[-2000:]}")
    return [(after.ru_utime - before.ru_utime) * 1e6, (after.ru_stime - before.ru_stime) * 1e6,
            float(after.ru_nvcsw - before.ru_nvcsw), float(after.ru_nivcsw - before.ru_nivcsw)]


def measure(binary: Path, cases: list[str], cpus: list[int], repeats: int,
            lock: Path | None) -> dict[str, dict[str, dict[str, float]]]:
    """Per case and CPU count: one iteration's user and kernel time and switches, the median of repeats."""
    result: dict[str, dict[str, dict[str, float]]] = {}
    for case in cases:
        short_n, long_n = counts(case)
        for n in cpus:
            samples: list[list[float]] = []
            for _ in range(repeats):
                short: list[float] = usage(binary, case, n, short_n, lock)
                long: list[float] = usage(binary, case, n, long_n, lock)
                samples.append([(a - b) / (long_n - short_n) for a, b in zip(long, short)])
            figures: dict[str, float] = {name: statistics.median(s[i] for s in samples) for i, name in enumerate(FIELDS)}
            result.setdefault(case, {})[str(n)] = figures
            print(f"  threads {case} at {n} CPU{'s' if n > 1 else ''}: {figures['kernel_us']:,.1f} µs in the kernel,"
                  f" {figures['voluntary_switches'] + figures['involuntary_switches']:,.1f} switches", flush=True)
    return result
