#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Measures this machine's set for the README's "How it compares", every library on mimalloc.

  marketing.py [--engine BRANCH] [--machine NAME] [--no-commit] [--no-push]

Checks out origin's BRANCH (research/scheduling/rc2 unless given) in a worktree of its own and runs
its compare_local.py there with --mimalloc, for lithia, Leptos, Dioxus and Sycamore alike, into
research/scheduling/marketing/<machine>: each library's results, the charts and index.html. A result
not built on mimalloc is refused. The set is committed on the hub and pushed. To make it the README's,
copy the folder to docs/comparative/<machine> on verify/compare and run compare_plot.py --readme there.
"""

import io
import json
import os
import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
HUB: Path = ROOT / "research/scheduling"
WORK: Path = ROOT / "target/marketing"
VALUED: set[str] = {"--engine", "--machine"}
FLAGS: set[str] = {"--no-commit", "--no-push"}
LIBRARIES: set[str] = {"lithia", "leptos", "dioxus", "sycamore"}


def git(*args: str, cwd: Path = ROOT) -> str:
    """git's output; exits with its message if it fails."""
    done: subprocess.CompletedProcess[str] = subprocess.run(["git", *args], cwd=cwd, capture_output=True, encoding="utf-8")
    if done.returncode != 0:
        sys.exit(f"git {' '.join(args)} failed: {done.stderr.strip()}")
    return done.stdout.strip()


def run(command: list[str], cwd: Path = ROOT, env: dict[str, str] | None = None) -> None:
    print("$ " + " ".join(command), flush=True)
    if subprocess.run(command, cwd=cwd, env=env).returncode != 0:
        sys.exit(f"failed: {' '.join(command)}")


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def check_args(argv: list[str]) -> None:
    """Prints the usage for --help and refuses anything unknown, so a typo never starts a run."""
    if "--help" in argv or "-h" in argv:
        print(__doc__)
        sys.exit(0)
    i: int = 0
    while i < len(argv):
        if argv[i] in VALUED and i + 1 < len(argv):
            i += 2
        elif argv[i] in FLAGS:
            i += 1
        else:
            sys.exit(f"unknown or incomplete argument: {argv[i]} (see --help)")


def machine_name(argv: list[str]) -> str:
    """--machine, or this machine's host name, as a folder name."""
    given: str = option(argv, "--machine") or platform.node()
    return re.sub(r"[^a-z0-9-]+", "-", given.split(".")[0].lower()).strip("-") or "this-machine"


def checked(out: Path) -> list[str]:
    """Each library's result in `out` as `library: allocator`; exits if one is missing or not on mimalloc."""
    seen: list[str] = []
    for library in sorted(LIBRARIES):
        files: list[Path] = sorted((out / library).glob("*.json"))
        if not files:
            sys.exit(f"no result for {library} in {out}")
        for file in files:
            environment: dict[str, object] = json.loads(file.read_text(encoding="utf-8"))["environment"]
            allocator: object = environment.get("allocator")
            if allocator != "mimalloc":
                sys.exit(f"{file} ran on {allocator}, not mimalloc: the set is not comparable with the others")
            seen.append(f"{library}: {allocator}, lithia at {str(environment.get('commit'))[:12]}")
    return seen


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    check_args(argv)
    host: str = machine_name(argv)
    engine: str = option(argv, "--engine") or "research/scheduling/rc2"
    commit: bool = "--no-commit" not in argv
    if commit and git("branch", "--show-current") != "research/scheduling/main":
        sys.exit("run this on a checkout of research/scheduling/main, or pass --no-commit")
    run(["git", "fetch", "origin"])
    known: subprocess.CompletedProcess[str] = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", f"origin/{engine}"], cwd=ROOT, capture_output=True, encoding="utf-8")
    if known.returncode != 0:
        sys.exit(f"origin has no branch {engine}: it is not pushed yet, or name another with --engine")
    tree: Path = WORK / "engine"
    if tree.exists():
        git("checkout", "--detach", "--force", f"origin/{engine}", cwd=tree)
    else:
        git("worktree", "add", "--detach", "--force", str(tree), f"origin/{engine}")
    sha: str = git("rev-parse", "HEAD", cwd=tree)
    script: Path = tree / ".github/scripts/compare_local.py"
    if not script.is_file():
        sys.exit(f"origin/{engine} has no .github/scripts/compare_local.py")
    out: Path = HUB / "marketing" / host
    shutil.rmtree(out, ignore_errors=True)
    # A target directory of its own: built with mimalloc, the harness must not reuse run_all.py's build.
    env: dict[str, str] = {**os.environ, "CARGO_TARGET_DIR": str(WORK / "build")}
    run([sys.executable, str(script), "--mimalloc", "--out", str(out), "--no-open"], cwd=tree, env=env)
    for line in checked(out):
        print(line)
    if commit:
        run(["git", "add", "--", str(out)])
        if subprocess.run(["git", "diff", "--cached", "--quiet"], cwd=ROOT).returncode != 0:
            message: str = f"research/scheduling: comparison set from {host}, {engine} at {sha[:12]}, mimalloc"
            run(["git", "commit", "-q", "-m", message])
            if "--no-push" not in argv:
                run(["git", "push", "origin", "HEAD:research/scheduling/main"])
    print(f"Set in {out}; its charts are in {out / 'index.html'}.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
