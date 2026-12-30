#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs cargo-mutants in place on a few files, as `extended.yml` does, and summarises what it found.

  generated_faults.py FILE... [--re REGEX] [--list] [-- CARGO_TEST_ARGS...]

In place means the warm `target/` is reused, so a handful of generated faults takes minutes, not hours. The
files are saved first and put back afterwards even if cargo-mutants is interrupted. Without test
arguments it runs the tests `extended.yml` runs: `--skip compile_errors` over lithia,
lithia-validation and lithia-test. Results stay in target/mutants.out. Each generated fault's outcome is
printed as it lands. On Linux every process it starts may map at most LITHIA_GENERATED_FAULTS_MEMORY_GB
(default 10) of memory, so a fault that leaks without bound fails its tests instead of exhausting the
machine.
"""

from __future__ import annotations

import io
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Callable

ROOT: Path = Path(__file__).resolve().parents[2]
OUT: Path = ROOT / "target/mutants.out"
VERSION: str = "27.1.0"
PACKAGES: str = "lithia-core,lithia-validation,lithia-test"


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    split: int = argv.index("--") if "--" in argv else len(argv)
    own: list[str] = argv[:split]
    test_args: list[str] = argv[split + 1 :] or ["--", "--skip", "compile_errors"]
    files: list[str] = []
    selection: list[str] = []
    listing: bool = False
    while own:
        arg: str = own.pop(0)
        if arg == "--re" and own:
            selection += ["--re", own.pop(0)]
        elif arg == "--list":
            listing = True
        elif (ROOT / arg).is_file():
            files.append(arg)
        else:
            print(f"not a file: {arg}\n{__doc__}", file=sys.stderr)
            return 2
    if not files:
        print(__doc__, file=sys.stderr)
        return 2
    if subprocess.run(["cargo", "mutants", "--version"], capture_output=True).returncode != 0:
        print(f"cargo-mutants is missing: cargo install cargo-mutants --locked --version {VERSION}", file=sys.stderr)
        return 2
    command: list[str] = ["cargo", "mutants", "--no-shuffle"]
    for f in files:
        command += ["--file", f]
    command += selection
    if listing:
        return subprocess.run([*command, "--list"], cwd=ROOT).returncode
    saved: dict[str, bytes] = {f: (ROOT / f).read_bytes() for f in files}
    command += ["--in-place", "--caught", "--unviable", "--timeout", "600", "--test-package", PACKAGES, "--output", str(ROOT / "target"),
                "--", *test_args]
    try:
        subprocess.run(command, cwd=ROOT, stderr=subprocess.DEVNULL, preexec_fn=memory_cap())
    finally:
        restored: list[str] = [f for f, text in saved.items() if (ROOT / f).read_bytes() != text]
        for f in restored:
            (ROOT / f).write_bytes(saved[f])
        if restored:
            print(f"put back files still holding a fault: {', '.join(restored)}", file=sys.stderr)
    return report()


def memory_cap() -> Callable[[], None] | None:
    """On Linux, a hook that caps the address space of cargo-mutants and everything it starts."""
    if not sys.platform.startswith("linux"):
        return None
    import resource
    limit: int = int(float(os.environ.get("LITHIA_GENERATED_FAULTS_MEMORY_GB", "10")) * 1024 ** 3)

    def cap() -> None:
        resource.setrlimit(resource.RLIMIT_AS, (limit, limit))
    return cap


def report() -> int:
    try:
        outcomes: dict[str, object] = json.loads((OUT / "outcomes.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        print("cargo-mutants wrote no outcomes; see target/mutants.out/debug.log", file=sys.stderr)
        return 1
    counts: list[str] = [f"{key} {outcomes[key]}" for key in ("caught", "missed", "timeout", "unviable") if key in outcomes]
    print(f"{outcomes.get('total_mutants', '?')} generated faults: {', '.join(counts)}")
    missed: Path = OUT / "missed.txt"
    for line in (missed.read_text(encoding="utf-8").splitlines() if missed.is_file() else []):
        print(f"  missed: {line}")
    # Timeouts go to the log too, since a job's artifacts are not always reachable where it is read.
    timeouts: Path = OUT / "timeout.txt"
    for line in (timeouts.read_text(encoding="utf-8").splitlines() if timeouts.is_file() else []):
        print(f"  timeout: {line}")
    baseline: object = outcomes.get("outcomes")
    if isinstance(baseline, list) and baseline and isinstance(baseline[0], dict):
        summary: object = baseline[0].get("summary")
        if summary not in (None, "Success"):
            print(f"  the tests did not pass without a fault ({summary}): fix them first", file=sys.stderr)
            return 1
    return 0 if not missed.is_file() or not missed.read_text(encoding="utf-8").strip() else 1


if __name__ == "__main__":
    if "--report" in sys.argv[1:]:
        sys.exit(report())
    if shutil.which("cargo") is None:
        sys.exit("cargo is missing")
    sys.exit(main(sys.argv[1:]))
