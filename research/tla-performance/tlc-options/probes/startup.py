#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0
"""Times TLC on small models under JVM flag variants, interleaved: startup.py JAR MODELS_DIR OUT REPEATS MODEL..."""

from __future__ import annotations

import json
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SCRATCH: Path = Path(__file__).resolve().parent
ARCHIVE: Path = SCRATCH / "tlc.jsa"
BASE_FLAGS: list[str] = ["-XX:+UseParallelGC", "-XX:MaxRAMPercentage=75"]
VARIANTS: dict[str, list[str]] = {
    "base": BASE_FLAGS,
    "cds": BASE_FLAGS + [f"-XX:SharedArchiveFile={ARCHIVE}", "-XX:+AutoCreateSharedArchive"],
    "serialgc": ["-XX:+UseSerialGC", "-XX:MaxRAMPercentage=75"],
    "noperf": BASE_FLAGS + ["-XX:-UsePerfData"],
    "cds+noperf": BASE_FLAGS + [f"-XX:SharedArchiveFile={ARCHIVE}", "-XX:+AutoCreateSharedArchive", "-XX:-UsePerfData"],
}


def run(jar: str, models: Path, model: str, flags: list[str]) -> tuple[float, str]:
    with tempfile.TemporaryDirectory(prefix="t7-states-") as states:
        command: list[str] = ["java", *flags, "-DTLA-Library=..", "-cp", jar, "tlc2.TLC", "-workers", "1",
                              "-metadir", states, model]
        started: float = time.monotonic()
        out: str = subprocess.run(command, cwd=models, capture_output=True, text=True).stdout
        took: float = time.monotonic() - started
    found: list[str] = re.findall(r"([\d,]+) distinct states found", out)
    return took, found[-1] if found else "?"


def main(argv: list[str]) -> int:
    jar, models, out, repeats = argv[0], Path(argv[1]), Path(argv[2]), int(argv[3])
    names: list[str] = argv[4:]
    ARCHIVE.unlink(missing_ok=True)
    run(jar, models, names[0], VARIANTS["cds"])  # writes the archive at exit
    results: dict[str, dict[str, list[float]]] = {m: {v: [] for v in VARIANTS} for m in names}
    states: dict[str, set[str]] = {m: set() for m in names}
    for _ in range(repeats):
        for model in names:
            for variant, flags in VARIANTS.items():
                took, found = run(jar, models, model, flags)
                results[model][variant].append(took)
                states[model].add(found)
    summary: dict[str, object] = {"archive_bytes": ARCHIVE.stat().st_size if ARCHIVE.exists() else 0, "rows": {}}
    for model in names:
        row: dict[str, object] = {"states": sorted(states[model])}
        for variant, times in results[model].items():
            row[variant] = {"median": round(statistics.median(times), 3), "min": round(min(times), 3),
                            "max": round(max(times), 3), "runs": [round(t, 3) for t in times]}
        summary["rows"][model] = row  # type: ignore[index]
    out.write_text(json.dumps(summary, indent=1) + "\n", encoding="utf-8")
    for model in names:
        line: str = " ".join(f"{v}={results[model][v] and statistics.median(results[model][v]):.2f}" for v in VARIANTS)
        print(f"{model} {sorted(states[model])} {line}")
    shutil.rmtree(SCRATCH / "unused", ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
