#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Writes the verification badges the README shows, as shields.io endpoint JSON.

  badges.py [--out DIR] [--tests N] [--coverage FILE]

TLA+ models and their states come from docs/tla/models/counts.tsv, loom models from
crates/test/tests/loom, and the number of tests from `cargo test --workspace -- --list` unless
--tests gives it. With --coverage, the line coverage in cargo-llvm-cov's JSON summary FILE, as
coverage.py writes it; without, the coverage badge is left as it is.
"""

import json
import math
import re
import subprocess
import sys
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
COLOR: str = "2f6fdf"


def tla() -> tuple[int, int, int]:
    """Models, the states of those that finish, and how many are bounded instead."""
    models: int = 0
    states: int = 0
    bounded: int = 0
    for line in (ROOT / "docs/tla/models/counts.tsv").read_text(encoding="utf-8").splitlines():
        fields: list[str] = line.split("\t")
        # MODEL/D rows bound a model already counted: the quick tier's shallow searches.
        if line.startswith("#") or len(fields) < 2 or "/" in fields[0]:
            continue
        models += 1
        if fields[1].isdigit():
            states += int(fields[1])
        else:
            bounded += 1
    return models, states, bounded


def loom() -> int:
    return sum(len(re.findall(r"#\[test\]", path.read_text(encoding="utf-8")))
               for path in (ROOT / "crates/test/tests/loom").glob("*.rs"))


def tests() -> int:
    done: subprocess.CompletedProcess[str] = subprocess.run(
        ["cargo", "test", "--workspace", "--quiet", "--", "--list", "--format", "terse"],
        cwd=ROOT, capture_output=True, encoding="utf-8", check=True,
    )
    return sum(1 for line in done.stdout.splitlines() if line.endswith(": test"))


def coverage(summary: Path) -> str:
    """The total line coverage of a cargo-llvm-cov JSON summary, to a whole percent."""
    lines: dict[str, int] = json.loads(summary.read_text(encoding="utf-8"))["data"][0]["totals"]["lines"]
    if not lines["count"]:
        raise SystemExit(f"{summary}: no lines measured")
    return f"{math.floor(100 * lines['covered'] / lines['count'] + 0.5)}%"


def millions(n: int) -> str:
    return f"{n / 1e6:.0f}M" if n >= 10_000_000 else f"{n / 1e6:.1f}M"


def write(out: Path, name: str, label: str, message: str) -> None:
    badge: dict[str, object] = {"schemaVersion": 1, "label": label, "message": message, "color": COLOR}
    (out / f"{name}.json").write_text(json.dumps(badge) + "\n", encoding="utf-8", newline="\n")
    print(f"{name}: {label} | {message}")


def main(argv: list[str]) -> int:
    out: Path = Path(argv[argv.index("--out") + 1]) if "--out" in argv[:-1] else ROOT / "docs/badges"
    count: int = int(argv[argv.index("--tests") + 1]) if "--tests" in argv[:-1] else tests()
    covered: str | None = coverage(Path(argv[argv.index("--coverage") + 1])) if "--coverage" in argv[:-1] else None
    out.mkdir(parents=True, exist_ok=True)
    models: int
    states: int
    bounded: int
    models, states, bounded = tla()
    write(out, "tla", "TLA+", f"{models} models · {millions(states)}{'+' if bounded else ''} states")
    write(out, "loom", "loom", f"{loom()} models")
    write(out, "tests", "tests", f"{count}")
    if covered is not None:
        write(out, "coverage", "coverage", covered)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
