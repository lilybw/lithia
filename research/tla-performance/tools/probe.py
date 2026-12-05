#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Checks extra definitions on models of a tree's Scheduling.tla, in a scratch copy.

  probe.py TREE DEFS INVARIANTS MODEL...   (env PROPS: properties to check; WORK: the scratch folder)

DEFS is appended to Scheduling.tla; INVARIANTS (comma-separated, may be empty) join each .cfg's, whose
PROPERTIES are dropped. A DEFS that defines Init0 and Post counts TLCSet registers. One worker.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path


def main(argv: list[str]) -> int:
    if len(argv) < 4 or argv[0].startswith("-"):
        print(__doc__, file=sys.stderr)
        return 2
    tree: str = argv[0]
    defs: str = Path(argv[1]).read_text(encoding="utf-8")
    invs: str = argv[2]
    work: Path = Path(os.environ.get("WORK", "/tmp/probe-work"))
    shutil.rmtree(work, ignore_errors=True)
    shutil.copytree(Path(tree) / "docs/tla", work)
    spec: Path = work / "Scheduling.tla"
    text: str = spec.read_text(encoding="utf-8")
    end: int = text.rstrip().rindex("\n=") + 1
    spec.write_text(text[:end] + defs + "\n" + text[end:], encoding="utf-8")
    for model in argv[3:]:
        cfg: Path = work / "models" / f"{model}.cfg"
        c: str = re.sub(r"^PROPERTIES.*$", "", cfg.read_text(encoding="utf-8"), flags=re.M)
        if "Init0" in defs:
            c = re.sub(r"^SPECIFICATION \w+$", "INIT Init0\nNEXT Next", c, flags=re.M) + "\nPOSTCONDITION Post\n"
        if invs:
            c = re.sub(r"^INVARIANTS", "INVARIANTS " + invs.replace(",", " "), c, flags=re.M)
        if os.environ.get("PROPS"):
            c += "\nPROPERTIES " + os.environ["PROPS"] + "\n"
        cfg.write_text(c, encoding="utf-8")
        start: float = time.time()
        run: subprocess.CompletedProcess[str] = subprocess.run(
            ["java", "-XX:+UseParallelGC", "-XX:MaxRAMPercentage=40", "-DTLA-Library=..", "-cp",
             os.environ["TLA_TOOLS"], "tlc2.TLC", "-workers", "1", "-metadir", str(work / "meta" / model),
             "-config", f"{model}.cfg", f"{model}.tla"],
            cwd=work / "models", capture_output=True, text=True, check=False)
        out: str = run.stdout + run.stderr
        (work / f"{model}.out").write_text(out, encoding="utf-8")
        keep: list[str] = [line for line in out.splitlines()
                           if re.search(r"distinct states found, 0 states|is violated|^Error|depth of", line)]
        regs: str = " ".join(out[out.find('<< "all"'):].split(">>")[0].split()) if '<< "all"' in out else ""
        print(f"{model} ({time.time() - start:.0f}s): " + " | ".join(keep[:4]) + (f" | {regs}>>" if regs else ""),
              flush=True)
        shutil.rmtree(work / "meta" / model, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
