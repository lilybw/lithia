# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Allocations by the lithia function and line that asked for them, from DHAT."""

import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path

from .build import held
from .config import counts

# Functions an allocation passes through on its way from the code that asked for it.
PLUMBING: str = (r"alloc::|__rust_|__rdl_|malloc|calloc|realloc|<alloc::|core::ptr::|smallvec::|hashbrown::"
                 r"|RawVec|::clone$|Arc<.*>::new|Box<.*>::new|::with_capacity|::reserve|::push|::extend"
                 r"|::from_iter|::collect|::to_owned|::new_uninit|try_reserve|grow_")


def run(binary: Path, case: str, out: Path, lock: Path | None) -> None:
    """Writes OUT/<case>-<n>.dhat for the short and the long count, unless already there."""
    for n in counts(case):
        target: Path = out / f"{case}-{n}.dhat"
        if target.exists():
            continue
        with held(lock):
            done: subprocess.CompletedProcess[str] = subprocess.run(
                ["valgrind", "--tool=dhat", f"--dhat-out-file={target}", str(binary), "--only", "lithia", "--cpus", "1",
                 "--case", case, "--fixed", str(n), "--out", str(out / "results")],
                capture_output=True, encoding="utf-8")
        if done.returncode != 0:
            target.unlink(missing_ok=True)
            raise RuntimeError(f"DHAT failed on {case}:\n{done.stderr[-1500:]}")


def sites(path: Path, blocks: str = "tbk", size: str = "tb", ours: str = "lithia") -> dict[str, tuple[int, int]]:
    """Blocks and bytes by the first function on the stack whose name `ours` matches, lithia's by default, with
    its file and line; all made by default, or those of DHAT's other counts, such as `ebk` and `eb` for those
    still allocated at exit."""
    document: dict[str, object] = json.loads(path.read_text(encoding="utf-8"))
    frames: list[str] = document["ftbl"]  # type: ignore[assignment]
    found: dict[str, list[int]] = defaultdict(lambda: [0, 0])
    for pp in document["pps"]:  # type: ignore[attr-defined]
        site: str = "outside lithia"
        for index in pp["fs"]:
            frame: re.Match[str] | None = re.match(r"^0x[0-9A-Fa-f]+: (.*?)(?: \(([^()]*)\))?$", frames[index])
            if frame is None:
                continue
            name: str = frame.group(1)
            if re.search(ours, name) and not re.search(PLUMBING, name):
                site = f"{name} ({frame.group(2) or '?'})"
                break
        found[site][0] += int(pp[blocks])
        found[site][1] += int(pp[size])
    return {site: (v[0], v[1]) for site, v in found.items()}


def per_iteration(out: Path, case: str) -> dict[str, dict[str, float]]:
    """One iteration's allocations and bytes by site; sites under 0.05 allocations an iteration left out."""
    short_n, long_n = counts(case)
    per: int = long_n - short_n
    long: dict[str, tuple[int, int]] = sites(out / f"{case}-{long_n}.dhat")
    short: dict[str, tuple[int, int]] = sites(out / f"{case}-{short_n}.dhat")
    result: dict[str, dict[str, float]] = {}
    for site in set(long) | set(short):
        a: tuple[int, int] = long.get(site, (0, 0))
        b: tuple[int, int] = short.get(site, (0, 0))
        blocks: float = (a[0] - b[0]) / per
        if abs(blocks) >= 0.05:
            result[site] = {"allocations": blocks, "bytes": (a[1] - b[1]) / per}
    return result
