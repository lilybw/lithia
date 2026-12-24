#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Measures the line, region and function coverage of the workspace's tests with cargo-llvm-cov.

  coverage.py [--out FILE]
  coverage.py --table FILE

Runs the tests `cargo test --workspace --features lithia-bench/counters` runs, instrumented, and
reports the crates in REPORTED. Writes cargo-llvm-cov's JSON summary to FILE (default
target/coverage/summary.json) and prints a table per crate, which also goes to the GitHub step
summary; `--table` prints that of a summary already written. Needs cargo-llvm-cov and rustup's
llvm-tools-preview component.
"""

from __future__ import annotations

import functools
import io
import json
import os
import shlex
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Any

ROOT: Path = Path(__file__).resolve().parents[2]
# lithia's own code. The tests of every workspace crate run, but the report leaves out the
# benchmarks and the harness's cases, the validation cases and the test helpers. A crate in neither
# list fails the run, so a new one is never counted or left out unnoticed.
REPORTED: list[str] = ["lithia-core", "lithia-macro", "lithia-parsing", "lithia-ecosystem"]
UNREPORTED: list[str] = ["lithia-bench", "lithia-validation", "lithia-test", "lithia-renamed"]
METRICS: list[str] = ["lines", "regions", "functions"]
COMMAND: list[str] = [
    "cargo", "llvm-cov", "--workspace", "--features", "lithia-bench/counters", "--locked",
    *[arg for name in UNREPORTED for arg in ("--exclude-from-report", name)],
    "--json", "--summary-only",
]


@dataclass
class Count:
    covered: int = 0
    count: int = 0

    def add(self, summary: dict[str, Any]) -> None:
        self.covered += int(summary["covered"])
        self.count += int(summary["count"])

    def show(self) -> str:
        percent: str = f"{100 * self.covered / self.count:.1f}%" if self.count else "-"
        return f"{percent} ({self.covered}/{self.count})"


@functools.cache
def package(directory: Path) -> str | None:
    manifest: Path = ROOT / directory / "Cargo.toml"
    if not manifest.is_file():
        return None
    name: object = tomllib.loads(manifest.read_text(encoding="utf-8")).get("package", {}).get("name")
    return name if isinstance(name, str) else None


def crate(file: Path, root: Path) -> str:
    """The package of the nearest manifest above a file, read from this checkout."""
    try:
        relative: Path = file.relative_to(root)
    except ValueError:
        return "other"
    for parent in relative.parents:
        name: str | None = package(parent)
        if name:
            return name
    return "other"


def tally(summary: Any) -> dict[str, dict[str, Count]]:
    """Each metric per crate and in total, from cargo-llvm-cov's `--json --summary-only` output."""
    tool: dict[str, Any] = summary.get("cargo_llvm_cov", {})
    root: Path = Path(tool["manifest_path"]).parent if "manifest_path" in tool else ROOT
    rows: dict[str, dict[str, Count]] = {}
    total: dict[str, Count] = {metric: Count() for metric in METRICS}
    for export in summary["data"]:
        for file in export["files"]:
            row: dict[str, Count] = rows.setdefault(crate(Path(file["filename"]), root),
                                                    {metric: Count() for metric in METRICS})
            for metric in METRICS:
                row[metric].add(file["summary"][metric])
        # The total badges.py reads, rather than the rows' sum.
        for metric in METRICS:
            total[metric].add(export["totals"][metric])
    return {**dict(sorted(rows.items())), "total": total}


def report(rows: dict[str, dict[str, Count]]) -> None:
    width: int = max(len(name) for name in rows)
    print((f"{'crate':<{width}}  " + "  ".join(f"{metric:<24}" for metric in METRICS)).rstrip())
    for name, row in rows.items():
        print((f"{name:<{width}}  " + "  ".join(f"{row[metric].show():<24}" for metric in METRICS)).rstrip())
    step: str | None = os.environ.get("GITHUB_STEP_SUMMARY")
    if step:
        lines: list[str] = [
            "### Coverage of the workspace's tests", "",
            "| Crate | " + " | ".join(metric.capitalize() for metric in METRICS) + " |",
            "| --- |" + " ---: |" * len(METRICS),
            *[f"| {name} | " + " | ".join(row[metric].show() for metric in METRICS) + " |"
              for name, row in rows.items()],
        ]
        with open(step, "a", encoding="utf-8") as out:
            out.write("\n".join(lines) + "\n")


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    if len(argv) == 2 and argv[0] in ("--out", "--table"):
        path: Path = Path(argv[1]).resolve()
    elif not argv:
        path = ROOT / "target/coverage/summary.json"
    else:
        print(__doc__, file=sys.stderr)
        return 2
    if argv[:1] != ["--table"]:
        if subprocess.run(["cargo", "llvm-cov", "--version"], capture_output=True).returncode != 0:
            print("cargo-llvm-cov is missing: cargo install cargo-llvm-cov --locked, and "
                  "rustup component add llvm-tools-preview", file=sys.stderr)
            return 2
        path.parent.mkdir(parents=True, exist_ok=True)
        command: list[str] = [*COMMAND, "--output-path", str(path)]
        print(shlex.join(command), flush=True)
        if subprocess.run(command, cwd=ROOT).returncode != 0:
            return 1
    rows: dict[str, dict[str, Count]] = tally(json.loads(path.read_text(encoding="utf-8")))
    report(rows)
    if not rows["total"]["lines"].count:
        print(f"{path}: no lines measured", file=sys.stderr)
        return 1
    others: set[str] = set(rows) - {"total"} - set(REPORTED)
    if others:
        print(f"{', '.join(sorted(others))} in the report: add each to REPORTED or UNREPORTED", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
