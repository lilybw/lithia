# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0
"""S38 on MCPortsDerived without AbsorbedReleased in its invariants, in TREE: does ScopeConsistent still fail?"""
import sys
import tempfile
from pathlib import Path
sys.path.insert(0, "/home/claude/tlx-suite-trim/.github/scripts")
import tla_mutations as tm

tree: Path = Path(sys.argv[1])
tm.TLA = tree / "docs/tla"
m = next(x for x in tm.MUTATIONS if x.id == "S38")
with tempfile.TemporaryDirectory() as tmp:
    dest: Path = tm.mutated(m, Path(tmp) / "tla")
    cfg: Path = dest / "models/MCPortsDerived.cfg"
    cfg.write_text(cfg.read_text().replace(" AbsorbedReleased", ""))
    out, sec = tm.tlc(dest / "models", "MCPortsDerived", 15)
    print(tree, tm.violation(out), tm.STATES.findall(out)[-1:], f"{sec:.0f} s")
