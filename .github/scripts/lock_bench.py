#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs the scaling benchmark once per sweep lock and prints one table per row, a lock per line.

  lock_bench.py [--locks parking_lot,fair,std,spin,ticket] [--rows ROW,...] [--threads 1,2,4,...] [--stats]
                [--features mimalloc]
  lock_bench.py --check    lints lithia built with each lock, as `check.py full` does

Each lock is a build with `--cfg lithia_sweep_lock="NAME"` in its own target directory under
target/locks, so switching between them rebuilds nothing twice. `--stats` adds `--cfg lithia_lock_stats`,
which follows each cell with the lock's acquisitions, mean and longest hold and mean wait; `--features`
passes the benchmark crate's features to Cargo, such as `mimalloc`. The rows are those the sweep lock
takes part in, unless `--rows` names others; `LITHIA_BENCH_PIN` passes through. The report names the
commit measured and also goes to target/locks/results.md. The locks (crates/lithia/src/lifetime/sweep_lock.rs):

  parking_lot  parking_lot's mutex, unfair unlocks (the default build)
  fair         parking_lot's mutex, every unlock handed to the next waiter
  std          the standard library's mutex (a futex on Linux, an SRW lock on Windows)
  spin         parking_lot's mutex, tried for about ten microseconds before parking
  ticket       a ticket lock: first come, first served, spinning then yielding, never parking
"""

from __future__ import annotations

import io
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
OUT: Path = ROOT / "target/locks"
LOCKS: list[str] = ["parking_lot", "fair", "std", "spin", "ticket"]
ROWS: list[str] = ["last-handle", "sweeps", "sweep-10", "sweep-100", "sweep-kept", "sweep-turns", "churn",
                   "create-shared", "rebuild"]
Table = dict[str, list[str]]


def option(argv: list[str], name: str, default: list[str]) -> list[str]:
    """The comma-separated values after `name`, or `default`."""
    if name in argv:
        index: int = argv.index(name)
        if index + 1 >= len(argv):
            raise SystemExit(f"{name} needs a value\n{__doc__}")
        return [v.strip() for v in argv[index + 1].split(",") if v.strip()]
    return default


def run(
    lock: str, rows: list[str], threads: list[str], stats: bool, features: list[str]
) -> tuple[str, list[str], Table]:
    """Builds and runs the benchmark with `lock`: the host line, the thread counts, and each row's cells."""
    env: dict[str, str] = dict(os.environ)
    flags: str = f'--cfg lithia_sweep_lock="{lock}"' + (" --cfg lithia_lock_stats" if stats else "")
    env["RUSTFLAGS"] = f'{env.get("RUSTFLAGS", "")} {flags}'.strip()
    env["CARGO_TARGET_DIR"] = str(OUT / "-".join([lock] + (["stats"] if stats else []) + features))
    env["LITHIA_BENCH"] = ",".join(rows)
    if threads:
        env["LITHIA_BENCH_THREADS"] = ",".join(threads)
    print(f"{lock}: building and running …", file=sys.stderr, flush=True)
    done: subprocess.CompletedProcess[str] = subprocess.run(
        ["cargo", "bench", "-p", "lithia-bench", "--bench", "scaling", "--locked"]
        + (["--features", ",".join(features)] if features else []),
        cwd=ROOT, env=env, capture_output=True, encoding="utf-8", errors="replace",
    )
    (OUT / f"{lock}.log").write_text(done.stdout + done.stderr, encoding="utf-8", newline="\n")
    if done.returncode != 0:
        raise SystemExit(f"{lock}: the benchmark failed; see target/locks/{lock}.log")
    host: str = next((line for line in done.stdout.splitlines() if line.startswith("Host:")), "")
    counts: list[str] = []
    cells: Table = {}
    for line in done.stdout.splitlines():
        parts: list[str] = [p.strip() for p in line.strip().strip("|").split("|")]
        if line.startswith("| Benchmark |"):
            counts = parts[1:-1]
        elif len(parts) > 2 and parts[0] in rows:
            cells[parts[0]] = parts[1:-1]
    return host, counts, cells


def commit() -> str:
    """The commit measured, marked when the work tree differs from it."""
    head: subprocess.CompletedProcess[str] = subprocess.run(
        ["git", "describe", "--always", "--dirty"], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace"
    )
    return head.stdout.strip() or "unknown"


def check() -> int:
    """Lints lithia built with each lock other than the default, so none falls behind the code."""
    failed: list[str] = []
    for lock in LOCKS[1:]:
        env: dict[str, str] = dict(os.environ)
        env["RUSTFLAGS"] = f'{env.get("RUSTFLAGS", "")} --cfg lithia_sweep_lock="{lock}"'.strip()
        env["CARGO_TARGET_DIR"] = str(OUT / "check")
        done: subprocess.CompletedProcess[str] = subprocess.run(
            ["cargo", "clippy", "-p", "lithia-core", "--locked", "--", "-D", "warnings"],
            cwd=ROOT, env=env, capture_output=True, encoding="utf-8", errors="replace",
        )
        print(f"{'ok' if done.returncode == 0 else 'FAIL'}  {lock}")
        if done.returncode != 0:
            print(done.stderr[-3000:])
            failed.append(lock)
    return 1 if failed else 0


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    if "-h" in argv or "--help" in argv:
        print(__doc__)
        return 0
    if argv == ["--check"]:
        return check()
    locks: list[str] = option(argv, "--locks", LOCKS)
    rows: list[str] = option(argv, "--rows", ROWS)
    threads: list[str] = option(argv, "--threads", [])
    features: list[str] = option(argv, "--features", [])
    valued: set[str] = {"--locks", "--rows", "--threads", "--features"}
    stray: list[str] = [a for i, a in enumerate(argv)
                        if a not in valued | {"--stats"} and (i == 0 or argv[i - 1] not in valued)]
    if stray:
        print(f"unknown arguments: {' '.join(stray)}\n{__doc__}", file=sys.stderr)
        return 2
    unknown: list[str] = [lock for lock in locks if lock not in LOCKS]
    if unknown or not all(re.fullmatch(r"\d+", t) for t in threads):
        print(f"unknown locks or thread counts: {', '.join(unknown) or ', '.join(threads)}\n{__doc__}", file=sys.stderr)
        return 2
    OUT.mkdir(parents=True, exist_ok=True)
    results: dict[str, Table] = {}
    host: str = ""
    counts: list[str] = []
    for lock in locks:
        host, counts, results[lock] = run(lock, rows, threads, "--stats" in argv, features)
    report: list[str] = [f"Commit: {commit()}", host, ""]
    for row in rows:
        report += [f"### {row}", "", f"| Lock | {' | '.join(counts)} |", f"|---|{'---|' * len(counts)}"]
        report += [f"| {lock} | {' | '.join(results[lock].get(row, ['?'] * len(counts)))} |" for lock in locks]
        report.append("")
    text: str = "\n".join(report)
    (OUT / "results.md").write_text(text, encoding="utf-8", newline="\n")
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
