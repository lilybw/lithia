# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Engines to profile, the harness built on them, and the machine's lock."""

import contextlib
import os
import platform
import re
import shutil
import subprocess
import sys
from collections.abc import Iterator
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[3]
EXE: str = ".exe" if platform.system() == "Windows" else ""


def git(*args: str, cwd: Path = ROOT) -> str:
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, encoding="utf-8", check=True).stdout.strip()


@contextlib.contextmanager
def held(lock: Path | None) -> Iterator[None]:
    """Holds `lock` exclusively, where the platform has advisory locks, so other work on the machine waits."""
    if lock is None or platform.system() == "Windows":
        yield
        return
    import fcntl
    with lock.open("a") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(handle, fcntl.LOCK_UN)


def engine(ref: str | None, work: Path) -> tuple[Path, str]:
    """The checkout of `ref`'s engine, a worktree under `work`, or this checkout for none; and its commit."""
    if ref is None:
        dirty: str = git("status", "--porcelain", "--", "crates/lithia", "crates/macro")
        commit: str = git("rev-parse", "HEAD")
        return ROOT, commit + ("+changes" if dirty else "")
    commit = git("rev-parse", "--verify", f"{ref}^{{commit}}")
    tree: Path = work / "engines" / commit[:12]
    if not tree.exists():
        git("worktree", "add", "--detach", "--force", str(tree), commit)
    return tree, commit


def harness(tree: Path, name: str, work: Path, mimalloc: bool, lock: Path | None) -> Path:
    """This checkout's harness built in release, with line tables, on the engine at `tree`."""
    source: Path = ROOT / "crates/compare"
    copy: Path = work / "harness" / name
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(source, copy, ignore=shutil.ignore_patterns("target"))
    manifest: Path = copy / "Cargo.toml"
    text: str = manifest.read_text(encoding="utf-8")
    engine_path: str = (tree / "crates/lithia").as_posix()
    manifest.write_text(re.sub(r'path = "\.\./lithia"', f'path = "{engine_path}"', text), encoding="utf-8", newline="\n")
    env: dict[str, str] = {**os.environ, "CARGO_TARGET_DIR": str(work / "build"),
                           "CARGO_PROFILE_RELEASE_DEBUG": "line-tables-only"}
    command: list[str] = ["cargo", "build", "--release", "--locked", "-q", "--manifest-path", str(manifest)]
    if mimalloc:
        command += ["--features", "mimalloc"]
    with held(lock):
        if subprocess.run(command, cwd=copy, env=env).returncode != 0:
            sys.exit(f"profile: the harness failed to build on {tree}")
    binary: Path = work / "bin" / f"{name}{EXE}"
    binary.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(work / "build" / "release" / f"lithia-compare{EXE}", binary)
    return binary
