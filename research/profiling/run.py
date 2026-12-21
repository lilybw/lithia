#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Profiles lithia's engine on lithia-bench's cases and writes a report of where its time goes.

  run.py [--engine REF] [--against REF] [--label NAME] [--cases A,B | --quick] [--cpus 1,2]
             [--stages times,trace,allocations,threads,compile,layout] [--units N] [--repeats N]
             [--mimalloc] [--own-bench] [--machine NAME]
             [--lock FILE] [--out DIR] [--publish DIR] [--fresh]
  run.py diff BASE_DIR BRANCH_DIR [--out DIR]
  run.py report DIR

Without --engine it profiles this checkout's engine; with it, REF's, in a worktree. --against REF
profiles REF too, times the two engines interleaved run by run, and adds a diff of this engine against
it. Each engine runs this checkout's lithia-bench, or with --own-bench the one of its own commit, for an
engine the current bench crate no longer builds on. Each case is timed natively at each CPU count, traced under callgrind (instructions, cache misses,
mispredicted branches, locked instructions, by phase and function), traced under DHAT (allocations by
the line that asked), and measured for kernel time and thread switches; node!'s forms are compiled in a
probe crate of --units copies each; and lithia's records and handles are measured, as rustc lays them out
and as the heap each kind of node keeps. Results go to DIR (target/profiling/<label>/ by default): raw
files, measurements.json, summary.json, report.html, report.md and charts/. --publish copies the
report, summary and charts into another folder, such as a research hub's. `report` renders DIR again
from what it measured, after the phase rules change; `diff` compares two such folders. See README.md.
"""

import json
import os
import platform
import re
import shutil
import sys
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from suite import callgrind, compile, dhat, layout, report, threads, times  # noqa: E402
from suite.build import ROOT, engine, git, harness  # noqa: E402
from suite.config import CASES, QUICK, TIMED_ONLY, counts  # noqa: E402
from suite.summary import Case, Summary, assemble  # noqa: E402

STAGES: list[str] = ["times", "trace", "allocations", "threads", "compile", "layout"]
VALUED: set[str] = {"--engine", "--against", "--label", "--cases", "--cpus", "--stages", "--repeats", "--machine",
                    "--lock", "--out", "--publish", "--units"}
FLAGS: set[str] = {"--quick", "--mimalloc", "--fresh", "--own-bench"}


@dataclass(frozen=True)
class Plan:
    """What to measure, as the command line asks."""

    cases: list[str]
    cpus: list[int]
    repeats: int
    stages: list[str]
    skipped: dict[str, str]
    lock: Path | None


@dataclass(frozen=True)
class Engine:
    """One engine profiled: its name, its checkout and commit, where its results go, its runner."""

    label: str
    ref: str | None
    tree: Path
    commit: str
    out: Path
    binary: Path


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


def plan(argv: list[str]) -> Plan:
    """The cases, CPU counts, repeats and stages `argv` asks for, less the stages this machine lacks."""
    lock_name: str | None = option(argv, "--lock") or os.environ.get("LITHIA_PROFILE_LOCK")
    named: str | None = option(argv, "--cases")
    listed: str | None = option(argv, "--cpus")
    stages: list[str] = []
    skipped: dict[str, str] = {}
    for stage in (option(argv, "--stages") or ",".join(STAGES)).split(","):
        why: str | None = unavailable(stage)
        if why is None:
            stages.append(stage)
        else:
            skipped[stage] = why
    return Plan(
        cases=named.split(",") if named else (QUICK if "--quick" in argv else CASES),
        cpus=sorted({int(n) for n in listed.split(",")}) if listed else sorted({1, os.cpu_count() or 1}),
        repeats=int(option(argv, "--repeats") or 3), stages=stages, skipped=skipped,
        lock=Path(lock_name) if lock_name else None)


def prepare(argv: list[str], chosen: Plan, ref: str | None, label: str, out: Path, name: str) -> Engine:
    """The engine at `ref` (this checkout for None) checked out, its runner built as `name`, and `out`
    emptied unless it holds results of the same commit."""
    work: Path = ROOT / "target/profiling/work"
    tree, commit = engine(ref, work)
    earlier: Path = out / "measurements.json"
    stale: bool = commit.endswith("+changes") or (earlier.exists() and json.loads(
        earlier.read_text(encoding="utf-8"))["meta"]["commit"] != commit)
    if "--fresh" in argv or stale:
        shutil.rmtree(out, ignore_errors=True)
    (out / "raw").mkdir(parents=True, exist_ok=True)
    print(f"profile: {label} ({commit[:12]}), cases {', '.join(chosen.cases)}, CPUs {chosen.cpus}, "
          f"stages {', '.join(chosen.stages)}", flush=True)
    binary: Path = harness(tree, name, work, "--mimalloc" in argv, chosen.lock, out / "bin", "--own-bench" in argv)
    return Engine(label, ref, tree, commit, out, binary)


def measure(argv: list[str], chosen: Plan, profiled: Engine, timed: times.Timed, environment: dict[str, object],
            beside: Engine | None) -> None:
    """Runs every stage but times on `profiled`, and writes its measurements, with `timed`, and its report.
    `beside` is the engine its times were interleaved with."""
    traced: list[str] = [c for c in chosen.cases if c not in TIMED_ONLY]
    measured: dict[str, object] = {"cases": {c: {} for c in chosen.cases}}
    cases: dict[str, Case] = measured["cases"]  # type: ignore[assignment]
    for case, figures in timed.items():
        cases[case]["times"] = figures
    lock: Path | None = chosen.lock
    if "threads" in chosen.stages:
        medians: dict[str, dict[str, float]] = {
            c: {n: f["median_ns"] for n, f in cases[c].get("times", {}).items()} for c in traced}  # type: ignore[attr-defined]
        for case, usage in threads.measure(profiled.binary, traced, chosen.cpus, chosen.repeats, lock, medians).items():
            cases[case]["threads"] = usage
    for stage, module in (("trace", callgrind), ("allocations", dhat)):
        if stage in chosen.stages:
            for case in traced:
                print(f"  {stage} {case}", flush=True)
                module.run(profiled.binary, case, profiled.out / "raw", lock)
    if "compile" in chosen.stages:
        measured["compile"] = compile.measure(profiled.tree, ROOT / "target/profiling/work", list(compile.FORMS),
                                              int(option(argv, "--units") or 200), chosen.repeats, lock)
    if "layout" in chosen.stages:
        heap: bool = unavailable("allocations") is None
        measured["layout"] = layout.measure(profiled.tree, profiled.out / "raw", ROOT / "target/profiling/work", lock,
                                            heap)
        if not heap:
            chosen.skipped["layout's heap"] = str(unavailable("allocations"))
    meta: dict[str, object] = {
        "label": profiled.label, "engine": profiled.ref or "this checkout", "commit": profiled.commit,
        "machine": option(argv, "--machine") or slug(platform.node().split(".")[0]),
        "cpu": environment.get("cpu", platform.processor() or platform.machine()),
        "os": environment.get("os_version", platform.platform()), "allocator": environment.get(
            "allocator", "mimalloc" if "--mimalloc" in argv else "system"),
        "logical_cores": os.cpu_count() or 1, "rustc": environment.get("rustc", ""),
        "date": datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "cases": chosen.cases, "cpus": chosen.cpus, "repeats": chosen.repeats, "stages": chosen.stages,
        "skipped": chosen.skipped, "binary": str(profiled.binary),
        "bench": "the engine's own" if "--own-bench" in argv else "this checkout's",
    }
    if beside is not None and timed:
        meta["interleaved_with"] = beside.commit
    measured["meta"] = meta
    (profiled.out / "measurements.json").write_text(json.dumps(measured, indent=1) + "\n", encoding="utf-8")
    render(profiled.out)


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
    shape: dict[str, object] | None = measured.get("layout")  # type: ignore[assignment]
    if shape is not None and "held" in shape:
        shape["held"] = layout.heap_kept(raw) or shape["held"]
    summary: Summary = assemble(meta, cases, measured.get("compile"), shape)  # type: ignore[arg-type]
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


def diff(base_dir: Path, branch_dir: Path, out: Path) -> None:
    """Writes OUT/diff.html and OUT/diff.md from two results, and prints the cases' table."""
    base: Summary = json.loads((base_dir / "summary.json").read_text(encoding="utf-8"))
    branch: Summary = json.loads((branch_dir / "summary.json").read_text(encoding="utf-8"))
    print(report.write_diff(base, branch, out))
    print(f"profile: diff at {out / 'diff.html'}", flush=True)


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, __import__("io").TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if argv[:1] == ["diff"] and len(argv) >= 3:
        diff(Path(argv[1]), Path(argv[2]), Path(option(argv, "--out") or argv[2]))
        return 0
    if argv[:1] == ["report"] and len(argv) == 2:
        render(Path(argv[1]))
        return 0
    unknown: list[str] = [a for i, a in enumerate(argv) if a.startswith("--") and a not in VALUED | FLAGS]
    if unknown or any(a not in VALUED | FLAGS and not (i and argv[i - 1] in VALUED) for i, a in enumerate(argv)):
        print(__doc__, file=sys.stderr)
        return 2
    chosen: Plan = plan(argv)
    if chosen.repeats < 1:
        print(f"profile: --repeats must be at least 1\n{__doc__}", file=sys.stderr)
        return 2
    ref: str | None = option(argv, "--engine")
    branch_name: str = git("branch", "--show-current") if ref is None else ref
    label: str = option(argv, "--label") or slug(branch_name.split("/")[-1] if branch_name else "local")
    out: Path = Path(option(argv, "--out") or ROOT / "target/profiling" / label)
    engines: list[Engine] = [prepare(argv, chosen, ref, label, out, slug(label))]
    against: str | None = option(argv, "--against")
    if against is not None:
        engines.append(prepare(argv, chosen, against, slug(against), out / f"against-{slug(against)}",
                               f"against-{slug(against)}"))
    timed: list[tuple[times.Timed, dict[str, object]]] = (
        times.measure([e.binary for e in engines], chosen.cases, chosen.cpus, chosen.repeats, chosen.lock)
        if "times" in chosen.stages else [({}, {}) for _ in engines])
    for index, profiled in enumerate(engines):
        beside: Engine | None = engines[1 - index] if len(engines) == 2 else None
        measure(argv, chosen, profiled, timed[index][0], timed[index][1], beside)
    if against is not None:
        diff(engines[1].out, out, out)
    target_name: str | None = option(argv, "--publish")
    if target_name is not None:
        publish(out, Path(target_name), ["summary.json", "report.html", "report.md", "diff.html", "diff.md"])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
