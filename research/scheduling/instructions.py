#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Counts the instructions one iteration of each case costs, on this checkout and on BASE, under callgrind.

  instructions.py [--machine NAME] [--cases deep,broad,...] [--no-write]

Instruction counts barely move between runs, so on two noisy cores they tell a change from noise
where timings cannot. Each case runs on one CPU for 10 and for 110 fixed iterations; the difference
over 100 is what one iteration costs, with set-up and tear-down cancelled out. The counts include
every thread's work. Results go to research/scheduling/<name>/instructions/<machine>.json, <name>
being this checkout's experiment branch. Needs valgrind.
"""

import io
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
HUB: Path = ROOT / "research/scheduling"
WORK: Path = ROOT / "target/research"
PREFIX: str = "research/scheduling/"
CASES: list[str] = ["deep", "broad", "diamonds", "tree", "avoidable", "create"]
SHORT: int = 10
LONG: int = 110


def git(*args: str, cwd: Path = ROOT) -> str:
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, encoding="utf-8", check=True).stdout.strip()


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def build(tree: Path, name: str) -> Path:
    """The harness of the checkout at `tree`, built in release."""
    env: dict[str, str] = {**os.environ, "CARGO_TARGET_DIR": str(WORK / "build")}
    command: list[str] = ["cargo", "build", "--release", "--locked", "-q", "--manifest-path",
                          str(tree / "crates/compare/Cargo.toml")]
    if subprocess.run(command, cwd=tree, env=env).returncode != 0:
        sys.exit(f"failed to build {tree}")
    binary: Path = WORK / "bin" / f"instructions-{name}"
    binary.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(WORK / "build/release/lithia-compare", binary)
    return binary


def collected(binary: Path, case: str, iterations: int) -> int:
    with tempfile.TemporaryDirectory() as scratch:
        done: subprocess.CompletedProcess[str] = subprocess.run(
            ["valgrind", "--tool=callgrind", f"--callgrind-out-file={scratch}/out", str(binary), "--only", "lithia",
             "--case", case, "--fixed", str(iterations), "--cpus", "1", "--out", scratch],
            capture_output=True, encoding="utf-8")
    found: re.Match[str] | None = re.search(r"Collected : (\d+)", done.stderr)
    if done.returncode != 0 or found is None:
        sys.exit(f"callgrind failed on {case}:\n{done.stderr[-2000:]}")
    return int(found.group(1))


def per_iteration(binary: Path, case: str) -> float:
    return (collected(binary, case, LONG) - collected(binary, case, SHORT)) / (LONG - SHORT)


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if shutil.which("valgrind") is None:
        sys.exit("needs valgrind")
    given: str = option(argv, "--machine") or platform.node()
    host: str = re.sub(r"[^a-z0-9-]+", "-", given.split(".")[0].lower()).strip("-") or "this-machine"
    branch: str = git("branch", "--show-current")
    name: str = branch.removeprefix(PREFIX) if branch.startswith(PREFIX) else "local"
    name = "local" if name in ("main", "comparisons", "reference", "survey") else name
    # A branch created from BASE predates the BASE file; the hub on origin has it.
    recorded: Path = HUB / "BASE"
    text: str = (recorded.read_text(encoding="utf-8") if recorded.exists()
                 else git("show", f"origin/{PREFIX}main:research/scheduling/BASE"))
    base: str = text.split()[0]
    tree: Path = WORK / "worktrees" / f"base-{base[:12]}"
    if not tree.exists():
        git("worktree", "add", "--detach", "--force", str(tree), base)
    binaries: dict[str, Path] = {"base": build(tree, "base"), "branch": build(ROOT, name)}
    cases_arg: str | None = option(argv, "--cases")
    results: dict[str, dict[str, float]] = {}
    print(f"{'case':10} {'BASE':>14} {name:>14} {'change':>8}")
    for case in cases_arg.split(",") if cases_arg else CASES:
        before: float = per_iteration(binaries["base"], case)
        after: float = per_iteration(binaries["branch"], case)
        results[case] = {"base": before, "branch": after, "ratio": after / before if before else 0.0}
        print(f"{case:10} {before:14,.0f} {after:14,.0f} {after / before - 1 if before else 0:+8.1%}", flush=True)
    if "--no-write" not in argv and name != "local":
        target: Path = HUB / name / "instructions" / f"{host}.json"
        target.parent.mkdir(parents=True, exist_ok=True)
        document: dict[str, object] = {
            "base": base, "commit": git("rev-parse", "HEAD"), "machine": host, "cpus": 1,
            "method": f"callgrind Ir, ({LONG} - {SHORT} fixed iterations) / {LONG - SHORT}, every thread",
            "instructions_per_iteration": results,
        }
        target.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
        print(f"wrote {target}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
