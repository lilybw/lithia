#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs each case under callgrind at a short and a long fixed count, as survey/profile.md does.

  profile_run.py BINARY OUTDIR CASE...
"""

import subprocess
import sys
from pathlib import Path

COUNTS: dict[str, tuple[int, int]] = {"create": (5, 25), "store-create": (5, 25)}
DEFAULT: tuple[int, int] = (10, 110)


def main(argv: list[str]) -> int:
    binary: Path = Path(argv[0])
    out: Path = Path(argv[1])
    out.mkdir(parents=True, exist_ok=True)
    for case in argv[2:]:
        for n in COUNTS.get(case, DEFAULT):
            target: Path = out / f"{case}-{n}.out"
            command: list[str] = ["valgrind", "--tool=callgrind", f"--callgrind-out-file={target}", str(binary),
                                  "--only", "lithia", "--cpus", "1", "--case", case, "--fixed", str(n),
                                  "--out", str(out / "results")]
            done: subprocess.CompletedProcess[str] = subprocess.run(command, capture_output=True, encoding="utf-8")
            status: str = "ok" if done.returncode == 0 else f"failed {done.returncode}: {done.stderr[-400:]}"
            print(f"{case} --fixed {n}: {status}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
