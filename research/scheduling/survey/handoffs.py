#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Times a harness case and counts its context switches per write, with threads pinned as asked.

  handoffs.py BINARY --case NAME --cpus N [--fixed SHORT,LONG] [--repeats R] [--pin PLAN]

Runs `BINARY --only lithia --case NAME --cpus N --fixed K` for K = SHORT and LONG. The time per
write is the harness's own for LONG. Context switches and CPU time come from the children's rusage,
as the difference between the two runs over LONG - SHORT, so they count every thread and cancel
set-up. PLAN re-pins threads once the runtime's workers exist: `main:0,workers:0` puts the block_on
thread and every worker on CPU 0, `main:1,workers:0` splits them. Linux only.
"""

import json
import os
import re
import resource
import statistics
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path
from typing import cast


@dataclass
class Run:
    """One harness run: its time per write, and each thread's switches shortly before it ended."""
    ns_per_write: float
    threads: dict[str, tuple[int, int]]


def threads(pid: int) -> dict[int, str]:
    found: dict[int, str] = {}
    try:
        for entry in os.listdir(f"/proc/{pid}/task"):
            try:
                found[int(entry)] = Path(f"/proc/{pid}/task/{entry}/comm").read_text(encoding="utf-8").strip()
            except OSError:
                pass
    except OSError:
        pass
    return found


def switches(pid: int) -> dict[str, tuple[int, int]]:
    """Voluntary and involuntary switches of each live thread, keyed by name and id."""
    counts: dict[str, tuple[int, int]] = {}
    for tid, name in threads(pid).items():
        try:
            status: str = Path(f"/proc/{pid}/task/{tid}/status").read_text(encoding="utf-8")
        except OSError:
            continue
        voluntary: re.Match[str] | None = re.search(r"^voluntary_ctxt_switches:\s+(\d+)", status, re.M)
        involuntary: re.Match[str] | None = re.search(r"^nonvoluntary_ctxt_switches:\s+(\d+)", status, re.M)
        if voluntary and involuntary:
            counts[f"{name}#{tid - pid}"] = (int(voluntary.group(1)), int(involuntary.group(1)))
    return counts


def pin(pid: int, plan: str, workers: int) -> None:
    """Waits for the runtime's workers, then pins the main thread and the workers as `plan` says."""
    places: dict[str, set[int]] = {}
    for part in plan.split(","):
        role, _, cpus = part.partition(":")
        places[role] = {int(cpu) for cpu in cpus.split("+")}
    deadline: float = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        found: dict[int, str] = threads(pid)
        named: list[int] = [tid for tid, name in found.items() if name.startswith(("tokio-rt-worker", "tokio-runtime-w"))]
        if len(named) >= workers:
            if "main" in places:
                os.sched_setaffinity(pid, places["main"])
            for tid in named:
                if "workers" in places:
                    os.sched_setaffinity(tid, places["workers"])
            return
    sys.exit("the runtime's workers never appeared")


def run(binary: str, case: str, cpus: int, fixed: int, plan: str | None) -> Run:
    with tempfile.TemporaryDirectory() as scratch:
        process: subprocess.Popen[bytes] = subprocess.Popen(
            [binary, "--only", "lithia", "--case", case, "--cpus", str(cpus), "--fixed", str(fixed), "--out", scratch],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if plan is not None:
            pin(process.pid, plan, cpus)
        last: dict[str, tuple[int, int]] = {}
        while process.poll() is None:
            seen: dict[str, tuple[int, int]] = switches(process.pid)
            if seen:
                last = seen
            time.sleep(0.02)
        document: dict[str, object] = json.loads((Path(scratch) / "lithia/linux.json").read_text(encoding="utf-8"))
    cases: list[dict[str, object]] = cast(list[dict[str, object]], document["cases"])
    stats: dict[str, float] = cast(dict[str, float], cases[0]["stats"])
    return Run(stats["median_ns"], last)


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def main(argv: list[str]) -> int:
    if len(argv) < 1 or option(argv, "--case") is None or option(argv, "--cpus") is None:
        sys.exit(__doc__)
    binary: str = argv[0]
    case: str = option(argv, "--case") or ""
    cpus: int = int(option(argv, "--cpus") or "1")
    short, long = (int(k) for k in (option(argv, "--fixed") or "1000,11000").split(","))
    repeats: int = int(option(argv, "--repeats") or "3")
    plan: str | None = option(argv, "--pin")
    times: list[float] = []
    voluntary: list[float] = []
    involuntary: list[float] = []
    cpu_time: list[float] = []
    system_time: list[float] = []
    for _ in range(repeats):
        # Children's rusage accumulates, so each run is measured against the totals before it.
        before: resource.struct_rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
        small: Run = run(binary, case, cpus, short, plan)
        middle: resource.struct_rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
        large: Run = run(binary, case, cpus, long, plan)
        after: resource.struct_rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
        span: int = long - short
        small_v: float = middle.ru_nvcsw - before.ru_nvcsw
        large_v: float = after.ru_nvcsw - middle.ru_nvcsw
        small_i: float = middle.ru_nivcsw - before.ru_nivcsw
        large_i: float = after.ru_nivcsw - middle.ru_nivcsw
        small_c: float = (middle.ru_utime + middle.ru_stime) - (before.ru_utime + before.ru_stime)
        large_c: float = (after.ru_utime + after.ru_stime) - (middle.ru_utime + middle.ru_stime)
        times.append(large.ns_per_write)
        voluntary.append((large_v - small_v) / span)
        involuntary.append((large_i - small_i) / span)
        cpu_time.append((large_c - small_c) / span * 1e9)
        small_s: float = middle.ru_stime - before.ru_stime
        large_s: float = after.ru_stime - middle.ru_stime
        system_time.append((large_s - small_s) / span * 1e9)
        print(f"  {case} cpus={cpus} pin={plan}: {large.ns_per_write / 1000:7.1f} us/write, "
              f"{voluntary[-1]:5.2f} voluntary + {involuntary[-1]:5.2f} involuntary switches/write, "
              f"{cpu_time[-1] / 1000:7.1f} us CPU/write, {system_time[-1] / 1000:7.1f} in the kernel; threads {large.threads}", flush=True)
    print(f"{case:10} cpus={cpus} pin={plan or '-':22} median {statistics.median(times) / 1000:7.1f} us/write  "
          f"vol {statistics.median(voluntary):5.2f}  invol {statistics.median(involuntary):5.2f}  "
          f"cpu {statistics.median(cpu_time) / 1000:7.1f} us/write  sys {statistics.median(system_time) / 1000:6.1f}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
