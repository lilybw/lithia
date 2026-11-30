#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Counts instructions (parent against branch) and locked instructions (BASE, parent, branch) per iteration.

  measure.py parent WORKTREE PARENT_BIN BRANCH_BIN OUT.json [--cases a,b]
  measure.py locked WORKTREE BASE_BIN PARENT_BIN BRANCH_BIN OUT.json [--cases a,b]

Instructions use `per_iteration` from the worktree's research/scheduling/instructions.py; locked
instructions use locked.py beside this script, the method `floor` used.
"""

import json
import subprocess
import sys
from pathlib import Path

HERE: Path = Path(__file__).resolve().parent
NODES: dict[str, int] = {"deep": 100, "broad": 1000, "diamonds": 30, "tree": 8, "avoidable": 101, "create": 1000}


def git(tree: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=tree, capture_output=True, encoding="utf-8", check=True).stdout.strip()


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def parent(argv: list[str]) -> None:
    tree: Path = Path(argv[1])
    sys.path.insert(0, str(tree / "research/scheduling"))
    import instructions  # noqa: E402  (the worktree's own copy)

    parent_bin: Path = Path(argv[2])
    branch_bin: Path = Path(argv[3])
    out: Path = Path(argv[4])
    cases: list[str] = (option(argv, "--cases") or "deep,broad,diamonds,tree,avoidable,create").split(",")
    results: dict[str, dict[str, float]] = {}
    for case in cases:
        before: float = instructions.per_iteration(parent_bin, case)
        after: float = instructions.per_iteration(branch_bin, case)
        results[case] = {"parent": before, "branch": after, "ratio": after / before if before else 0.0}
        print(f"{case:10} {before:14,.0f} {after:14,.0f} {after / before - 1:+8.2%}", flush=True)
    document: dict[str, object] = {
        "parent": "e756ba1",
        "parent_binary": str(parent_bin),
        "commit": git(tree, "rev-parse", "HEAD"),
        "machine": "claude-cloud",
        "cpus": 1,
        "method": "callgrind Ir, (110 - 10 fixed iterations) / 100, every thread; per_iteration from "
        "research/scheduling/instructions.py, the parent's harness binary against this branch's",
        "instructions_per_iteration": results,
    }
    out.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {out}")


def locked_count(binary: Path, case: str) -> tuple[float, float]:
    scratch: Path = HERE / f"locked-{binary.name}-{case}.json"
    subprocess.run([sys.executable, str(HERE / "locked.py"), str(binary), "--case", case, "--json", str(scratch)],
                   check=True, capture_output=True, encoding="utf-8")
    document: dict[str, float] = json.loads(scratch.read_text(encoding="utf-8"))
    return float(document["locked"]), float(document["instructions"])


def locked(argv: list[str]) -> None:
    tree: Path = Path(argv[1])
    binaries: dict[str, Path] = {"base": Path(argv[2]), "parent": Path(argv[3]), "branch": Path(argv[4])}
    out: Path = Path(argv[5])
    cases: list[str] = (option(argv, "--cases") or "deep,broad,diamonds,tree,avoidable").split(",")
    per_iteration: dict[str, dict[str, float]] = {}
    per_node: dict[str, dict[str, float]] = {}
    for case in cases:
        row: dict[str, float] = {}
        for side, binary in binaries.items():
            count, _ = locked_count(binary, case)
            row[side] = count
        per_iteration[case] = row
        per_node[case] = {side: value / NODES[case] for side, value in row.items()}
        print(f"{case:10} " + " ".join(f"{side} {value / NODES[case]:7.2f}" for side, value in row.items()), flush=True)
    document: dict[str, object] = {
        "base": "876162faeaea5cf61f42d6bd5764e990df8d03d9",
        "parent": "e756ba1",
        "commit": git(tree, "rev-parse", "HEAD"),
        "machine": "claude-cloud",
        "cpus": 1,
        "binaries": {side: str(path) for side, path in binaries.items()},
        "method": "callgrind --dump-instr=yes, 1 CPU, (110 - 10 fixed iterations) / 100; executions of every "
        "lock-prefixed or xchg instruction objdump finds in the harness binary itself (libc not included), "
        "as floor counted them",
        "nodes": {case: NODES[case] for case in cases},
        "locked_per_iteration": per_iteration,
        "locked_per_node": per_node,
    }
    out.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {out}")


def main(argv: list[str]) -> int:
    if argv[1] == "parent":
        parent(argv[1:])
    elif argv[1] == "locked":
        locked(argv[1:])
    else:
        sys.exit(__doc__)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
