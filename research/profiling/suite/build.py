# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Engines to profile, lithia-bench's runner built on them, and the machine's lock."""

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
        dirty: str = git("status", "--porcelain", "--", "crates/lithia", "crates/macro", "crates/parsing")
        commit: str = git("rev-parse", "HEAD")
        return ROOT, commit + ("+changes" if dirty else "")
    commit = git("rev-parse", "--verify", f"{ref}^{{commit}}")
    tree: Path = work / "engines" / commit[:12]
    if not tree.exists():
        git("worktree", "add", "--detach", "--force", str(tree), commit)
    return tree, commit


def workspace(tree: Path, bench: Path = ROOT) -> str:
    """The workspace manifest of `bench`'s checkout, this one by default, with lithia-bench its only member
    and lithia's crates those at `tree`, whatever their version, so the bench crate inherits its settings
    and dependencies as there."""
    def engine_path(match: re.Match[str]) -> str:
        return f'path = "{(tree / match[1]).as_posix()}"'

    text: str = (bench / "Cargo.toml").read_text(encoding="utf-8")
    text = re.sub(r"(?m)^members = \[[^\]]*\]", 'members = ["bench"]', text)
    return re.sub(r'path = "(crates/[\w-]+)"(?:, version = "[^"]*")?', engine_path, text)


def probe(folder: Path, name: str, engine: Path, targets: str = "", dependencies: str = "") -> None:
    """Writes the manifest of the probe crate `name` in `folder`: a library, `lib.rs`, on the engine at `engine`, with
    that engine's lock file, and with more `targets` and `dependencies` where given, as the manifest writes them."""
    (folder / "Cargo.toml").write_text(
        f'[package]\nname = "{name}"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
        f'[workspace]\n\n[lib]\npath = "lib.rs"\n\n{targets}[dependencies]\n'
        f'lithia = {{ package = "lithia-core", path = "{(engine / "crates/lithia").as_posix()}" }}\n{dependencies}',
        encoding="utf-8", newline="\n")
    if (engine / "Cargo.lock").exists():
        shutil.copy2(engine / "Cargo.lock", folder / "Cargo.lock")


def harness(tree: Path, name: str, work: Path, mimalloc: bool, lock: Path | None, dest: Path,
            own: bool = False) -> Path:
    """lithia-bench's runner from this checkout, or with `own` from the engine's, built in release with line
    tables on the engine at `tree`, as `dest/name`. Runs sharing `work` take turns on `lock`, which covers the
    copy, the build and the binary."""
    bench: Path = tree if own else ROOT
    copy: Path = work / "harness" / name
    env: dict[str, str] = {**os.environ, "CARGO_TARGET_DIR": str(work / "build"),
                           "CARGO_PROFILE_RELEASE_DEBUG": "line-tables-only"}
    command: list[str] = ["cargo", "build", "--release", "-q", "-p", "lithia-bench", "--bin", "lithia-bench",
                          "--features", "tokio-full,mimalloc" if mimalloc else "tokio-full",
                          "--manifest-path", str(copy / "Cargo.toml")]
    binary: Path = dest / f"{name}{EXE}"
    with held(lock):
        shutil.rmtree(copy, ignore_errors=True)
        shutil.copytree(bench / "crates/bench", copy / "bench", ignore=shutil.ignore_patterns("target"))
        (copy / "Cargo.toml").write_text(workspace(tree, bench), encoding="utf-8", newline="\n")
        # lithia-compare's lock, so lithia runs on the versions compare measures it with; Cargo drops the rest.
        shutil.copy2(bench / "crates/compare/Cargo.lock", copy / "Cargo.lock")
        if subprocess.run(command, cwd=copy, env=env).returncode != 0:
            sys.exit(f"profile: the harness failed to build on {tree}")
        binary.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(work / "build" / "release" / f"lithia-bench{EXE}", binary)
    return binary
