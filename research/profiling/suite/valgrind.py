# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs recorded by valgrind's tools, each once."""

import subprocess
from pathlib import Path

from .build import held


def record(tool: list[str], option: str, target: Path, program: list[str], lock: Path | None, failure: str) -> None:
    """Writes `target`, which `option` names to valgrind, by running `program` under `tool`, unless already there."""
    if target.exists():
        return
    with held(lock):
        done: subprocess.CompletedProcess[str] = subprocess.run(
            ["valgrind", *tool, f"--{option}={target}", *program], capture_output=True, encoding="utf-8")
    if done.returncode != 0:
        target.unlink(missing_ok=True)
        raise RuntimeError(f"{failure}:\n{done.stderr[-1500:]}")


def runner_command(binary: Path, case: str, n: int, out: Path) -> list[str]:
    """The runner's command for `n` iterations of `case` on one CPU, its results beside the records in `out`."""
    return [str(binary), "--only", "lithia", "--cpus", "1", "--case", case, "--fixed", str(n),
            "--out", str(out / "results")]
