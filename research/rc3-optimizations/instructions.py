#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Counts the instructions one iteration of each case costs, on this checkout and on BASE, under callgrind.

  instructions.py [--machine NAME] [--cases deep,broad,...] [--no-write]

Instruction counts barely move between runs, so on two noisy cores they tell a change from noise
where timings cannot. Each case runs on one CPU for 10 and for 110 fixed iterations (`create` and
`store-create` 5 and 25); the difference is what one iteration costs, with set-up and tear-down
cancelled out. The counts include every thread's work. Both engines are built with the hub's
harness, set up beside them so neither checkout changes. Results go to
research/rc3-optimizations/<name>/instructions/<machine>.json, <name> being this checkout's experiment
branch. Needs valgrind.
"""

import io
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
HUB: Path = ROOT / "research/rc3-optimizations"
WORK: Path = ROOT / "target/research"
PREFIX: str = "research/rc3-optimizations/"
HUB_BRANCH: str = PREFIX + "main"
CASES: list[str] = ["deep", "broad", "diamonds", "tree", "avoidable", "create",
                    "store", "store-all", "store-split", "store-projections", "store-create", "cell",
                    "store-outputs", "cell-outputs"]
# Short and long fixed counts; the cases that build a graph per iteration take fewer.
COUNTS: dict[str, tuple[int, int]] = {"create": (5, 25), "store-create": (5, 25)}
DEFAULT: tuple[int, int] = (10, 110)


def git(*args: str, cwd: Path = ROOT) -> str:
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, encoding="utf-8", check=True).stdout.strip()


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def hub_harness(into: Path) -> None:
    """Writes the hub's `crates/compare` into `into`: this checkout's when it is the hub, else the hub branch's."""
    if git("branch", "--show-current") == HUB_BRANCH:
        shutil.copytree(ROOT / "crates/compare", into, ignore=shutil.ignore_patterns("target"))
        return
    local: bool = subprocess.run(["git", "rev-parse", "--verify", "-q", HUB_BRANCH], cwd=ROOT,
                                 capture_output=True).returncode == 0
    ref: str = HUB_BRANCH if local else f"origin/{HUB_BRANCH}"
    archive: bytes = subprocess.run(["git", "archive", ref, "crates/compare"], cwd=ROOT, capture_output=True,
                                    check=True).stdout
    with tempfile.TemporaryDirectory() as scratch:
        with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
            tar.extractall(scratch, filter="data")
        shutil.copytree(Path(scratch) / "crates/compare", into)


def build(tree: Path, name: str) -> Path:
    """The hub's harness on the engine of the checkout at `tree`, built in release."""
    harness: Path = WORK / "harness" / name
    shutil.rmtree(harness, ignore_errors=True)
    hub_harness(harness)
    manifest: Path = harness / "Cargo.toml"
    text: str = manifest.read_text(encoding="utf-8")
    engine: str = (tree / "crates/lithia").as_posix()
    manifest.write_text(re.sub(r'path = "\.\./lithia"', f'path = "{engine}"', text), encoding="utf-8", newline="\n")
    env: dict[str, str] = {**os.environ, "CARGO_TARGET_DIR": str(WORK / "build")}
    command: list[str] = ["cargo", "build", "--release", "--locked", "-q", "--manifest-path", str(manifest)]
    if subprocess.run(command, cwd=harness, env=env).returncode != 0:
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
    counts: tuple[int, int] = COUNTS.get(case, DEFAULT)
    return (collected(binary, case, counts[1]) - collected(binary, case, counts[0])) / (counts[1] - counts[0])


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
                 else git("show", f"origin/{PREFIX}main:research/rc3-optimizations/BASE"))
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
            "method": f"callgrind Ir, (long - short fixed iterations) / their difference, every thread; "
                      f"{DEFAULT[1]} and {DEFAULT[0]}, create and store-create {COUNTS['create'][1]} and "
                      f"{COUNTS['create'][0]}",
            "instructions_per_iteration": results,
        }
        target.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
        print(f"wrote {target}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
