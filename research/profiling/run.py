#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Profiles lithia's engine on lithia-bench's cases and writes a report of where its time goes.

  run.py [--engine REF] [--against REF] [--label NAME] [--cases A,B | --quick] [--cpus 1,2]
             [--stages times,trace,allocations,threads,compile] [--units N] [--repeats N]
             [--mimalloc] [--machine NAME]
             [--lock FILE] [--out DIR] [--publish DIR] [--fresh]
  run.py diff BASE_DIR BRANCH_DIR [--out DIR]
  run.py report DIR

Without --engine it profiles this checkout's engine; with it, REF's, in a worktree. --against REF
profiles REF too and adds a diff of this engine against it. Each case is timed natively at each CPU
count, traced under callgrind (instructions, cache misses, mispredicted branches, locked instructions,
by phase and function), traced under DHAT (allocations by the line that asked), and measured for
kernel time and thread switches; and node!'s forms are compiled in a probe crate of --units copies each. Results go to DIR (target/profiling/<label>/ by default): raw files,
measurements.json, summary.json, report.html, report.md and charts/. --publish copies the report,
summary and charts into another folder, such as a research hub's. `report` renders DIR again from
what it measured, after the phase rules change; `diff` compares two such folders. See README.md.
"""

import json
import os
import platform
import re
import shutil
import sys
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from suite import callgrind, compile, dhat, report, threads, times  # noqa: E402
from suite.build import ROOT, engine, git, harness  # noqa: E402
from suite.config import CASES, QUICK, TIMED_ONLY, counts  # noqa: E402
from suite.summary import Case, Summary, assemble  # noqa: E402

STAGES: list[str] = ["times", "trace", "allocations", "threads", "compile"]
VALUED: set[str] = {"--engine", "--against", "--label", "--cases", "--cpus", "--stages", "--repeats", "--machine",
                    "--lock", "--out", "--publish", "--units"}
FLAGS: set[str] = {"--quick", "--mimalloc", "--fresh"}


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def slug(text: str) -> str:
    return re.sub(r"[^a-z0-9.-]+", "-", text.lower()).strip("-") or "local"


def unavailable(stage: str) -> str | None:
    """Why `stage` cannot run on this machine, or None."""
    if stage in ("trace", "allocations"):
        if platform.system() != "Linux":
            return "valgrind runs on Linux only"
        missing: list[str] = [t for t in ("valgrind", "objdump", "nm") if shutil.which(t) is None]
        return f"{', '.join(missing)} not installed" if missing else None
    if stage == "threads" and platform.system() == "Windows":
        return "Windows has no rusage"
    return None


def measure(argv: list[str], ref: str | None, label: str, out: Path) -> Path:
    """Profiles the engine at `ref` (this checkout for None) into `out`; returns `out`."""
    lock_name: str | None = option(argv, "--lock") or os.environ.get("LITHIA_PROFILE_LOCK")
    lock: Path | None = Path(lock_name) if lock_name else None
    chosen: list[str] = (option(argv, "--cases") or "").split(",") if option(argv, "--cases") else (
        QUICK if "--quick" in argv else CASES)
    logical: int = os.cpu_count() or 1
    cpus: list[int] = sorted({int(n) for n in option(argv, "--cpus").split(",")}) if option(argv, "--cpus") else (  # type: ignore[union-attr]
        sorted({1, logical}))
    repeats: int = int(option(argv, "--repeats") or 3)
    wanted: list[str] = (option(argv, "--stages") or ",".join(STAGES)).split(",")
    skipped: dict[str, str] = {}
    stages: list[str] = []
    for stage in wanted:
        why: str | None = unavailable(stage)
        if why is None:
            stages.append(stage)
        else:
            skipped[stage] = why
    work: Path = ROOT / "target/profiling/work"
    tree, commit = engine(ref, work)
    earlier: Path = out / "measurements.json"
    stale: bool = commit.endswith("+changes") or (earlier.exists() and json.loads(
        earlier.read_text(encoding="utf-8"))["meta"]["commit"] != commit)
    if "--fresh" in argv or stale:
        shutil.rmtree(out, ignore_errors=True)
    raw: Path = out / "raw"
    raw.mkdir(parents=True, exist_ok=True)
    print(f"profile: {label} ({commit[:12]}), cases {', '.join(chosen)}, CPUs {cpus}, stages {', '.join(stages)}",
          flush=True)
    binary: Path = harness(tree, slug(label), work, "--mimalloc" in argv, lock)
    traced: list[str] = [c for c in chosen if c not in TIMED_ONLY]
    measured: dict[str, object] = {"cases": {c: {} for c in chosen}}
    cases: dict[str, Case] = measured["cases"]  # type: ignore[assignment]
    environment: dict[str, object] = {}
    if "times" in stages:
        timed: dict[str, dict[str, dict[str, float]]]
        timed, environment = times.measure(binary, chosen, cpus, repeats, lock)
        for case, figures in timed.items():
            cases[case]["times"] = figures
    if "threads" in stages:
        medians: dict[str, dict[str, float]] = {
            c: {n: f["median_ns"] for n, f in cases[c].get("times", {}).items()} for c in traced}  # type: ignore[attr-defined]
        for case, figures in threads.measure(binary, traced, cpus, repeats, lock, medians).items():
            cases[case]["threads"] = figures
    for stage, module in (("trace", callgrind), ("allocations", dhat)):
        if stage in stages:
            for case in traced:
                print(f"  {stage} {case}", flush=True)
                module.run(binary, case, raw, lock)
    if "compile" in stages:
        measured["compile"] = compile.measure(tree, work, list(compile.FORMS), int(option(argv, "--units") or 200),
                                              repeats, lock)
    measured["meta"] = {
        "label": label, "engine": ref or "this checkout", "commit": commit,
        "machine": option(argv, "--machine") or slug(platform.node().split(".")[0]),
        "cpu": environment.get("cpu", platform.processor() or platform.machine()),
        "os": environment.get("os_version", platform.platform()), "allocator": environment.get(
            "allocator", "mimalloc" if "--mimalloc" in argv else "system"),
        "logical_cores": logical, "rustc": environment.get("rustc", ""),
        "date": datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "cases": chosen, "cpus": cpus, "repeats": repeats, "stages": stages, "skipped": skipped,
        "binary": str(binary),
    }
    (out / "measurements.json").write_text(json.dumps(measured, indent=1) + "\n", encoding="utf-8")
    render(out)
    return out


def render(out: Path) -> Summary:
    """Summarizes OUT's measurements and raw traces, and writes its report."""
    measured: dict[str, object] = json.loads((out / "measurements.json").read_text(encoding="utf-8"))
    meta: dict[str, object] = measured["meta"]  # type: ignore[assignment]
    cases: dict[str, Case] = measured["cases"]  # type: ignore[assignment]
    stages: list[str] = meta["stages"]  # type: ignore[assignment]
    raw: Path = out / "raw"
    binary: Path = Path(str(meta["binary"]))
    locked: set[int] = callgrind.locked_addresses(binary) if "trace" in stages and binary.exists() else set()
    for name, case in cases.items():
        if name in TIMED_ONLY:
            continue
        if "trace" in stages and all((raw / f"{name}-{n}.cg").exists() for n in counts(name)):
            case["trace"] = callgrind.per_iteration(binary, raw, name, locked)
        if "allocations" in stages and all((raw / f"{name}-{n}.dhat").exists() for n in counts(name)):
            case["allocations"] = dhat.per_iteration(raw, name)
    summary: Summary = assemble(meta, cases, measured.get("compile"))  # type: ignore[arg-type]
    (out / "summary.json").write_text(json.dumps(summary, indent=1) + "\n", encoding="utf-8")
    report.write(summary, out)
    print(f"profile: report at {out / 'report.html'}", flush=True)
    return summary


def publish(out: Path, target: Path, names: list[str]) -> None:
    target.mkdir(parents=True, exist_ok=True)
    for name in names:
        if (out / name).exists():
            shutil.copy2(out / name, target / name)
    if (out / "charts").exists():
        shutil.copytree(out / "charts", target / "charts", dirs_exist_ok=True)
    print(f"profile: published to {target}", flush=True)


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, __import__("io").TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if argv[:1] == ["diff"] and len(argv) >= 3:
        base: Summary = json.loads((Path(argv[1]) / "summary.json").read_text(encoding="utf-8"))
        branch: Summary = json.loads((Path(argv[2]) / "summary.json").read_text(encoding="utf-8"))
        target: Path = Path(option(argv, "--out") or argv[2])
        report.write_diff(base, branch, target)
        print(f"profile: diff at {target / 'diff.html'}")
        return 0
    if argv[:1] == ["report"] and len(argv) == 2:
        render(Path(argv[1]))
        return 0
    unknown: list[str] = [a for i, a in enumerate(argv) if a.startswith("--") and a not in VALUED | FLAGS]
    if unknown or any(a not in VALUED | FLAGS and not (i and argv[i - 1] in VALUED) for i, a in enumerate(argv)):
        print(__doc__, file=sys.stderr)
        return 2
    ref: str | None = option(argv, "--engine")
    branch_name: str = git("branch", "--show-current") if ref is None else ref
    label: str = option(argv, "--label") or slug(branch_name.split("/")[-1] if branch_name else "local")
    out: Path = Path(option(argv, "--out") or ROOT / "target/profiling" / label)
    measure(argv, ref, label, out)
    against: str | None = option(argv, "--against")
    if against is not None:
        other: Path = out / f"against-{slug(against)}"
        measure(argv, against, f"{slug(against)}", other)
        base_summary: Summary = json.loads((other / "summary.json").read_text(encoding="utf-8"))
        this_summary: Summary = json.loads((out / "summary.json").read_text(encoding="utf-8"))
        report.write_diff(base_summary, this_summary, out)
    target_name: str | None = option(argv, "--publish")
    if target_name is not None:
        publish(out, Path(target_name), ["summary.json", "report.html", "report.md", "diff.html", "diff.md"])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
