#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Counts the instructions and locked instructions one read of each cell costs, under callgrind.

  count.py BINARY [--survey DIR] [--reads N]

Runs `BINARY count CELL N` and `BINARY count CELL 11N` under callgrind with per-instruction counts;
one read costs their difference over 10N. Locked instructions (a lock prefix, or xchg with memory) are
counted in BINARY's code as the hub's survey/deep_cost.py counts them; DIR is that survey folder.
"""

import subprocess
import sys
import tempfile
from pathlib import Path

CELLS: list[str] = ["base", "borrow", "arc-swap", "arc-swap-guard", "epoch", "epoch-borrow", "word"]


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def main(argv: list[str]) -> int:
    binary: Path = Path(argv[0]).resolve()
    survey: Path = Path(option(argv, "--survey") or Path(__file__).resolve().parents[2] / "survey")
    reads: int = int(option(argv, "--reads") or "10000")
    sys.path.insert(0, str(survey))
    import deep_cost  # noqa: E402

    locked_at: set[int] = deep_cost.locked_addresses(binary)
    print("cell\tinstructions per read\tlocked per read")
    with tempfile.TemporaryDirectory() as scratch:
        for cell in CELLS:
            totals: list[tuple[int, int]] = []
            for n in (reads, 11 * reads):
                out: Path = Path(scratch) / f"{cell}-{n}.out"
                subprocess.run(["valgrind", "--tool=callgrind", "--dump-instr=yes", f"--callgrind-out-file={out}",
                                str(binary), "count", cell, str(n)], check=True, capture_output=True)
                costs: deep_cost.Costs = deep_cost.parse(out)
                load: int = deep_cost.load_offset(costs, binary)
                ir: int = sum(costs.by_address.values())
                locked: int = sum(count for address, count in costs.by_address.items()
                                  if costs.objects.get(address, "").endswith(binary.name)
                                  and address - load in locked_at)
                totals.append((ir, locked))
            per: float = 10.0 * reads
            print(f"{cell}\t{(totals[1][0] - totals[0][0]) / per:.1f}\t{(totals[1][1] - totals[0][1]) / per:.2f}",
                  flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
