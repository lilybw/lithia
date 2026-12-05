#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs each case under callgrind with cache, branch and per-instruction counts, and under DHAT.

  deep_run.py BINARY OUTDIR [--lock FILE] CASE...

Each case runs at a short and a long fixed count, as profile_run.py does, on one CPU; every run holds
FILE's lock when given, so it alternates with other work on a shared machine. Writes
OUTDIR/<case>-<n>.cg (callgrind) and OUTDIR/<case>-<n>.dhat (DHAT's JSON).
"""

import subprocess
import sys
from pathlib import Path

COUNTS: dict[str, tuple[int, int]] = {"create": (5, 25), "store-create": (5, 25)}
DEFAULT: tuple[int, int] = (10, 110)
CALLGRIND: list[str] = ["valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes", "--dump-instr=yes"]
DHAT: list[str] = ["valgrind", "--tool=dhat"]


def main(argv: list[str]) -> int:
    lock: list[str] = []
    if "--lock" in argv:
        at: int = argv.index("--lock")
        lock = ["flock", argv[at + 1]]
        argv = argv[:at] + argv[at + 2:]
    binary: Path = Path(argv[0])
    out: Path = Path(argv[1])
    out.mkdir(parents=True, exist_ok=True)
    for case in argv[2:]:
        for n in COUNTS.get(case, DEFAULT):
            harness: list[str] = [str(binary), "--only", "lithia", "--cpus", "1", "--case", case, "--fixed", str(n),
                                  "--out", str(out / "results")]
            for tool, suffix, flag in ((CALLGRIND, "cg", "--callgrind-out-file"), (DHAT, "dhat", "--dhat-out-file")):
                target: Path = out / f"{case}-{n}.{suffix}"
                if target.exists():
                    continue
                done: subprocess.CompletedProcess[str] = subprocess.run(
                    lock + tool + [f"{flag}={target}"] + harness, capture_output=True, encoding="utf-8")
                status: str = "ok" if done.returncode == 0 else f"failed {done.returncode}: {done.stderr[-400:]}"
                print(f"{case} --fixed {n} {suffix}: {status}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
