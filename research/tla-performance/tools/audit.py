#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Audits the bounds a Scheduling model reaches: the largest `nextE`, the largest clock, and whether
any cut-rerun hook is ever recorded or a hook slot taken, over every reachable state.

Usage: audit.py TREE MODEL... Runs each model of TREE/docs/tla/models in a scratch copy, through a
module that extends it with a recording invariant and a POSTCONDITION, from INIT/NEXT with the
model's invariants and no temporal properties (the reachable states are the same), one worker, the
jar TLA_TOOLS. Prints one line per model: states, depth, max nextE, max clock, hooks used, seconds.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PROBE: str = r"""\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE Audit_{m} ----
EXTENDS {m}, TLC
Init0 == Init /\ TLCSet(41, 0) /\ TLCSet(42, 0) /\ TLCSet(43, 0)
Rec == /\ IF nextE > TLCGet(41) THEN TLCSet(41, nextE) ELSE TRUE
       /\ IF hookFree # 1..MaxHooks \/ \E e \in PropagationWindow : hooks[e] # {{}} THEN TLCSet(42, 1) ELSE TRUE
       /\ IF clock > TLCGet(43) THEN TLCSet(43, clock) ELSE TRUE
Post == PrintT(<<"audit", TLCGet(41), TLCGet(42), TLCGet(43)>>)
====
"""


def config(cfg: str) -> str:
    """The model's configuration from INIT/NEXT, without PROPERTIES, with the recorder added."""
    out: list[str] = []
    for line in cfg.splitlines():
        if line.startswith("SPECIFICATION"):
            out += ["INIT Init0", "NEXT Next"]
        elif not line.startswith("PROPERTIES"):
            out.append(line)
    return "\n".join([*out, "INVARIANT Rec", "POSTCONDITION Post"]) + "\n"


def audit(tree: Path, model: str) -> str:
    with tempfile.TemporaryDirectory(prefix="audit-") as tmp:
        tla: Path = Path(tmp) / "tla"
        shutil.copytree(tree / "docs/tla", tla)
        models: Path = tla / "models"
        (models / f"Audit_{model}.tla").write_text(PROBE.format(m=model), encoding="utf-8")
        (models / f"Audit_{model}.cfg").write_text(
            config((models / f"{model}.cfg").read_text(encoding="utf-8")), encoding="utf-8")
        started: float = time.monotonic()
        out: str = subprocess.run(
            ["java", "-XX:+UseParallelGC", "-Xmx3g", "-DTLA-Library=..", "-cp", os.environ["TLA_TOOLS"],
             "tlc2.TLC", "-workers", "1", "-metadir", str(Path(tmp) / "states"), f"Audit_{model}"],
            cwd=models, capture_output=True, encoding="utf-8", errors="replace",
        ).stdout
        seconds: float = time.monotonic() - started
    states: list[str] = re.findall(r"([\d,]+) distinct states found", out)
    depth: list[str] = re.findall(r"depth of the complete state graph search is (\d+)", out)
    found: list[tuple[str, str, str]] = re.findall(r'<<"audit", (\d+), (\d+), (\d+)>>', out)
    errors: list[str] = [line for line in out.splitlines() if line.startswith("Error")]
    if not found or not depth or errors:
        return f"{model}\tFAILED\t{' | '.join(errors or out.strip().splitlines()[-3:])}"
    e, h, c = found[-1]
    return f"{model}\t{states[-1].replace(',', '')}\t{depth[-1]}\t{e}\t{c}\t{h}\t{seconds:.0f}"


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    tree: Path = Path(argv[0])
    print("model\tstates\tdepth\tmax_nextE\tmax_clock\thooks_used\tseconds", flush=True)
    for model in argv[1:]:
        print(audit(tree, model), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
