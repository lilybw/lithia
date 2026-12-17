# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""What `node!` costs to compile, form by form: a probe crate of many invocations, built with rustc's timings.

For each form, the probe holds `units` copies in functions of ten, each function first making the same
four source nodes; a probe with the functions and no copies is the baseline. rustc's `-Z time-passes`
(on a stable compiler through `RUSTC_BOOTSTRAP`, for measuring only) splits each build into expansion,
type checking, borrow checking and code generation, and `-Z macro-stats` counts the lines and bytes each
macro expands to. A unit's cost is (form - baseline) / units, the fastest of the repeats.
"""

import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

from .build import held

# name: (what it is, the unit with `{i}` for its number, node! invocations a unit)
FORMS: dict[str, tuple[str, str, int]] = {
    "source": ("a source node of a value", "let n{i} = node!({i}u64);", 1),
    "derived": ("a derived node of one parent", "let n{i} = node!(|s| *s.get() + {i});", 1),
    "derived-4": ("a derived node of four parents",
                  "let n{i} = node!(|s, t, u, v| *s.get() + *t.get() + *u.get() + *v.get() + {i});", 1),
    "options": ("a derived node with `equals`",
                "let n{i} = node!(|s| *s.get() + {i}, {{ equals: |a: &u64, b: &u64| a == b }});", 1),
    "async": ("an async derived node",
              "let n{i} = node!(async |s| {{ let x: u64 = *s.get(); std::future::ready(x + {i}).await }});", 1),
    "generator": ("a generator", "let n{i} = node!(|s| -> u64 {{ yield *s.get() + {i}; }});", 1),
    "keyed": ("a keyed node made in a body",
              "let n{i} = node!(|s| {{ let k = node!(|s| *s.get() + {i}, {{ key: {i}u64 }}); let _ = k; *s.get() }});", 2),
    "outputs": ("a derived node with two outputs it emits",
                "let n{i} = node!(|s| (low, high) {{ emit {{ low: *s.get() % {m} }}; emit {{ high: *s.get() / {m} }}; }});", 1),
    "fields": ("two source fields and a derived one",
               "let n{i} = node!(w: {i}u64, h: 3u64, area: node!(|w, h| *w.get() * *h.get()));", 2),
    "source-host": ("a source node with two outputs", "let n{i} = node!((a {{ init: 0u64 }}, b) {{ emit {{ a: {i}, b: 2u64 }}; }});", 1),
}
HEADER: str = "let s = node!(0u64); let t = node!(0u64); let u = node!(0u64); let v = node!(0u64);"
# rustc's passes the report splits a build into, by the name -Z time-passes gives each.
PASSES: dict[str, str] = {"macro_expand_crate": "expand", "type_check_crate": "type check",
                          "MIR_borrow_checking": "borrow check", "codegen_crate": "code generation",
                          "LLVM_passes": "LLVM"}


def source(form: str | None, units: int) -> str:
    """The probe's lib.rs: `units` copies of `form` in functions of ten, or the functions alone."""
    count: int = max(1, (units + 9) // 10)
    lines: list[str] = ["#![allow(warnings)]", "use lithia::node;", ""]
    for f in range(count):
        lines.append(f"pub fn unit_{f}() {{\n    {HEADER}\n    let _ = (&s, &t, &u, &v);")
        if form is not None:
            for k in range(10):
                i: int = f * 10 + k
                if i >= units:
                    break
                lines.append("    " + FORMS[form][1].format(i=i, m=i + 2))
                lines.append(f"    let _ = &n{i};")
        lines.append("}")
    return "\n".join(lines) + "\n"


def manifest(engine: Path) -> str:
    return (f'[package]\nname = "lithia-compile-probe"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
            f'[workspace]\n\n[lib]\npath = "lib.rs"\n\n[dependencies]\n'
            f'lithia = {{ package = "lithia-core", path = "{(engine / "crates/lithia").as_posix()}" }}\n')


def build(probe: Path, target: Path, release: bool, lock: Path | None) -> tuple[float, dict[str, float], dict[str, tuple[int, int, int]]]:
    """Builds the probe's own crate once: wall seconds, seconds by pass, and node! uses, lines and bytes."""
    (probe / "lib.rs").touch()
    env: dict[str, str] = {**os.environ, "RUSTC_BOOTSTRAP": "1", "CARGO_TARGET_DIR": str(target),
                           "CARGO_INCREMENTAL": "0"}
    command: list[str] = ["cargo", "rustc", "--lib", "-q", "--manifest-path", str(probe / "Cargo.toml")]
    command += ["--release"] if release else ["--profile", "check"]
    command += ["--", "-Ztime-passes", "-Zmacro-stats"]
    with held(lock):
        started: float = time.perf_counter()
        done: subprocess.CompletedProcess[str] = subprocess.run(command, cwd=probe, env=env, capture_output=True,
                                                                encoding="utf-8")
        took: float = time.perf_counter() - started
    if done.returncode != 0:
        sys.exit(f"profile: the compile probe failed to build:\n{done.stderr[-3000:]}")
    passes, macros = timings(done.stderr)
    return took, passes, macros


def timings(output: str) -> tuple[dict[str, float], dict[str, tuple[int, int, int]]]:
    """Seconds by pass from -Z time-passes, and each macro's uses, lines and bytes from -Z macro-stats."""
    passes: dict[str, float] = {}
    macros: dict[str, tuple[int, int, int]] = {}
    for line in output.splitlines():
        found: re.Match[str] | None = re.match(r"time:\s+([\d.]+);.*\t(\S+)$", line)
        if found is not None and found.group(2) in PASSES:
            passes[PASSES[found.group(2)]] = passes.get(PASSES[found.group(2)], 0.0) + float(found.group(1))
        stat: re.Match[str] | None = re.match(r"macro-stats\s+(\S+!)\s+([\d_]+)\s+([\d_]+)\s+[\d._]+\s+([\d_]+)", line)
        if stat is not None:
            macros[stat.group(1)] = (int(stat.group(2).replace("_", "")), int(stat.group(3).replace("_", "")),
                                     int(stat.group(4).replace("_", "")))
    return passes, macros


def measure(engine: Path, work: Path, forms: list[str], units: int, repeats: int,
            lock: Path | None) -> dict[str, object]:
    """Per form and per unit: seconds to check and to build in release, by pass; node!'s expansion size."""
    probe: Path = work / "compile" / "probe"
    target: Path = work / "compile" / "target"
    shutil.rmtree(probe, ignore_errors=True)
    probe.mkdir(parents=True)
    (probe / "Cargo.toml").write_text(manifest(engine), encoding="utf-8", newline="\n")
    lockfile: Path = engine / "Cargo.lock"
    if lockfile.exists():
        shutil.copy2(lockfile, probe / "Cargo.lock")
    results: dict[str, object] = {"units": units, "forms": {}}

    def best(form: str | None, release: bool) -> tuple[float, dict[str, float], dict[str, tuple[int, int, int]]]:
        (probe / "lib.rs").write_text(source(form, units), encoding="utf-8", newline="\n")
        runs: list[tuple[float, dict[str, float], dict[str, tuple[int, int, int]]]] = [
            build(probe, target, release, lock) for _ in range(repeats)]
        return min(runs, key=lambda r: r[0])

    for release in (False, True):
        best(None, release)  # builds the dependencies, outside the timings
    baseline: dict[bool, tuple[float, dict[str, float], dict[str, tuple[int, int, int]]]] = {
        release: best(None, release) for release in (False, True)}
    forms_out: dict[str, dict[str, object]] = results["forms"]  # type: ignore[assignment]
    for form in forms:
        row: dict[str, object] = {"what": FORMS[form][0], "invocations": FORMS[form][2]}
        for release, kind in ((False, "check"), (True, "release")):
            took, passes, macros = best(form, release)
            base_took, base_passes, base_macros = baseline[release]
            row[f"{kind}_ms"] = (took - base_took) * 1000 / units
            row[f"{kind}_passes_ms"] = {p: (passes.get(p, 0.0) - base_passes.get(p, 0.0)) * 1000 / units
                                        for p in set(passes) | set(base_passes)}
            if not release:
                # node!'s own output and the macros it writes (file!, vec!, ...), per node! the form added.
                added: int = macros.get("node!", (0, 0, 0))[0] - base_macros.get("node!", (0, 0, 0))[0]
                lines: int = sum(v[1] for v in macros.values()) - sum(v[1] for v in base_macros.values())
                size: int = sum(v[2] for v in macros.values()) - sum(v[2] for v in base_macros.values())
                row["expansion_lines"] = lines / added if added else 0.0
                row["expansion_bytes"] = size / added if added else 0.0
        forms_out[form] = row
        print(f"  compile {form}: {float(row['check_ms']):.2f} ms to check a unit,"  # type: ignore[arg-type]
              f" {float(row['release_ms']):.2f} ms to build it in release", flush=True)  # type: ignore[arg-type]
    return results
