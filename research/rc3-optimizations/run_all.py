#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs every experiment at every core count on this machine and records the results.

  run_all.py [--machine NAME] [--only A,B] [--cpus 1,2,4] [--cases deep,broad] [--repeats 3]
             [--mimalloc] [--no-reference] [--no-commit] [--no-push]

Builds each branch research/rc3-optimizations/<name> on origin that was created from BASE, each with this
hub's crates/compare, then runs lithia's cases at each core count, repeats interleaved, and writes
research/rc3-optimizations/<name>/<machine>/cpus-<n>/<os>.json. Leptos, Dioxus and Sycamore run once into
reference/<machine>. Then charts.py draws comparisons/<machine>, and the results are committed on the
hub and pushed. The machine is named by its host name unless --machine names it. See PROTOCOL.md.
"""

import io
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
HUB: Path = ROOT / "research/rc3-optimizations"
WORK: Path = ROOT / "target/research"
PREFIX: str = "research/rc3-optimizations/"
RESERVED: set[str] = {"main", "comparisons", "experiments", "reference", "survey"}
OTHERS: list[str] = ["leptos", "dioxus", "sycamore"]
EXE: str = ".exe" if os.name == "nt" else ""

Document = dict[str, object]


def git(*args: str, cwd: Path = ROOT) -> str:
    done: subprocess.CompletedProcess[str] = subprocess.run(
        ["git", *args], cwd=cwd, capture_output=True, encoding="utf-8", check=True)
    return done.stdout.strip()


def run(command: list[str], cwd: Path = ROOT, env: dict[str, str] | None = None) -> None:
    print("$ " + " ".join(command), flush=True)
    if subprocess.run(command, cwd=cwd, env=env).returncode != 0:
        sys.exit(f"failed: {' '.join(command)}")


def option(argv: list[str], name: str) -> str | None:
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def machine_name(argv: list[str]) -> str:
    """--machine, or this machine's host name, as a folder name."""
    given: str = option(argv, "--machine") or platform.node()
    return re.sub(r"[^a-z0-9-]+", "-", given.split(".")[0].lower()).strip("-") or "this-machine"


def base() -> str:
    return (HUB / "BASE").read_text(encoding="utf-8").split()[0]


def experiments(only: list[str] | None) -> list[str]:
    """The experiment branches on origin, `baseline` first."""
    refs: list[str] = git("for-each-ref", "--format=%(refname:short)", f"refs/remotes/origin/{PREFIX}").splitlines()
    names: list[str] = sorted(r.removeprefix(f"origin/{PREFIX}") for r in refs if r.startswith(f"origin/{PREFIX}"))
    names = [n for n in names if n not in RESERVED and "/" not in n and (only is None or n in only)]
    return sorted(names, key=lambda n: (n != "baseline", n))


def cpu_counts(given: str | None) -> list[int]:
    """--cpus, or 1, 2, 4, … up to the CPUs this process may use, and that count itself."""
    if given:
        return [int(n) for n in given.split(",")]
    available: int = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else (os.cpu_count() or 1)
    counts: list[int] = [n for n in (2 ** i for i in range(8)) if n <= available]
    return counts + ([available] if available not in counts else [])


def build(name: str, mimalloc: bool) -> Path | None:
    """The harness binary for one experiment, built in its own worktree with the hub's harness."""
    branch: str = f"origin/{PREFIX}{name}"
    if subprocess.run(["git", "merge-base", "--is-ancestor", base(), branch], cwd=ROOT).returncode != 0:
        print(f"skipped {name}: not created from BASE {base()[:12]}")
        return None
    tree: Path = WORK / "worktrees" / name
    if tree.exists():
        git("checkout", "--detach", "--force", branch, cwd=tree)
    else:
        git("worktree", "add", "--detach", "--force", str(tree), branch)
    harness: Path = tree / "crates/compare"
    shutil.rmtree(harness / "src", ignore_errors=True)
    shutil.copytree(ROOT / "crates/compare/src", harness / "src")
    for file in ("Cargo.toml", "Cargo.lock", "build.rs"):
        shutil.copy2(ROOT / "crates/compare" / file, harness / file)
    env: dict[str, str] = {**os.environ, "CARGO_TARGET_DIR": str(WORK / "build")}
    command: list[str] = ["cargo", "build", "--release", "--locked", "--manifest-path", str(harness / "Cargo.toml")]
    run(command + (["--features", "mimalloc"] if mimalloc else []), cwd=tree, env=env)
    binary: Path = WORK / "bin" / f"{name}{EXE}"
    binary.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(WORK / "build/release" / f"lithia-compare{EXE}", binary)
    return binary


def stats(entries: list[dict[str, object]]) -> dict[str, object]:
    """Repeats of one measurement as one: the median of medians, and the extremes of every sample."""
    each: list[dict[str, float]] = [e["stats"] for e in entries if isinstance(e.get("stats"), dict)]  # type: ignore[misc]
    medians: list[float] = [float(s["median_ns"]) for s in each]
    merged: dict[str, object] = {
        "median_ns": statistics.median(medians),
        "min_ns": min(float(s["min_ns"]) for s in each),
        "max_ns": max(float(s["max_ns"]) for s in each),
        "samples": sum(int(s["samples"]) for s in each),
        "iterations_per_sample": int(each[0]["iterations_per_sample"]),
        "repeat_medians_ns": medians,
    }
    # The tail of every repeat's single iterations: the median of their percentiles, the slowest of all.
    tails: list[dict[str, float]] = [t for s in each if isinstance(t := s.get("tail"), dict)]  # type: ignore[misc]
    if tails:
        merged["tail"] = {"iterations": sum(int(t["iterations"]) for t in tails),
                          **{k: statistics.median(float(t[k]) for t in tails) for k in ("p50_ns", "p99_ns", "p999_ns")},
                          "max_ns": max(float(t["max_ns"]) for t in tails)}
    for key in ("allocations_per_iteration", "allocated_bytes_per_iteration"):
        counts: list[float] = [float(c) for s in each if (c := s.get(key)) is not None]
        if counts:
            merged[key] = statistics.median(counts)
    return merged


def merge(files: list[Path], name: str, commit: str) -> Document:
    """One result document from every repeat and case run of one experiment at one core count."""
    documents: list[Document] = [json.loads(f.read_text(encoding="utf-8")) for f in files]
    first: Document = documents[0]
    cases: dict[str, list[dict[str, object]]] = {}
    points: dict[tuple[str, float], list[dict[str, object]]] = {}
    series: dict[str, dict[str, object]] = {}
    for document in documents:
        for case in document.get("cases", []):  # type: ignore[attr-defined]
            cases.setdefault(str(case["name"]), []).append(case)
        for line in document.get("series", []):  # type: ignore[attr-defined]
            series.setdefault(str(line["name"]), {k: v for k, v in line.items() if k != "points"})
            for point in line["points"]:
                points.setdefault((str(line["name"]), float(point["x"])), []).append(point)
    environment: dict[str, object] = dict(first["environment"])  # type: ignore[call-overload]
    environment.update({"base": base(), "experiment": name, "experiment_commit": commit,
                        "repeats": max(len(v) for v in cases.values()) if cases else 0})
    return {
        **{k: v for k, v in first.items() if k not in ("cases", "series", "environment")},
        "environment": environment,
        "cases": [{"name": n, "what": e[0].get("what"), "stats": stats(e)} for n, e in cases.items()],
        "series": [{**meta, "points": [{"x": x, "nodes": p[0].get("nodes"), "rounds": p[0].get("rounds"),
                                        "stats": stats(p)} for (s, x), p in sorted(points.items()) if s == key]}
                   for key, meta in series.items()],
    }


VALUED: set[str] = {"--machine", "--only", "--cpus", "--cases", "--repeats"}
FLAGS: set[str] = {"--mimalloc", "--no-reference", "--no-commit", "--no-push"}


def check_args(argv: list[str]) -> None:
    """Prints the usage for --help and refuses anything unknown, so a typo never starts a full run."""
    if "--help" in argv or "-h" in argv:
        print(__doc__)
        sys.exit(0)
    i: int = 0
    while i < len(argv):
        if argv[i] in VALUED and i + 1 < len(argv):
            i += 2
        elif argv[i] in FLAGS:
            i += 1
        else:
            sys.exit(f"unknown or incomplete argument: {argv[i]} (see --help)")


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    check_args(argv)
    host: str = machine_name(argv)
    commit: bool = "--no-commit" not in argv
    if commit and git("branch", "--show-current") != f"{PREFIX}main":
        sys.exit(f"run this on a checkout of {PREFIX}main, or pass --no-commit")
    run(["git", "fetch", "origin"])
    only_arg: str | None = option(argv, "--only")
    names: list[str] = experiments(only_arg.split(",") if only_arg else None)
    if not names:
        sys.exit("no experiment branches on origin")
    mimalloc: bool = "--mimalloc" in argv
    binaries: dict[str, Path] = {}
    for name in names:
        if (binary := build(name, mimalloc)) is not None:
            binaries[name] = binary
    counts: list[int] = cpu_counts(option(argv, "--cpus"))
    cases_arg: str | None = option(argv, "--cases")
    case_runs: list[list[str]] = [["--case", c] for c in cases_arg.split(",")] if cases_arg else [[]]
    repeats: int = int(option(argv, "--repeats") or 3)
    raw: Path = WORK / "raw" / host
    shutil.rmtree(raw, ignore_errors=True)
    order: list[str] = list(binaries)
    for repeat in range(repeats):
        # The order rotates, so warm-up and drift fall on every experiment alike.
        rotated: list[str] = order[repeat % len(order):] + order[:repeat % len(order)]
        for n in counts:
            for name in rotated:
                for index, extra in enumerate(case_runs):
                    out: Path = raw / name / f"cpus-{n}" / f"r{repeat}-{index}"
                    run([str(binaries[name]), "--only", "lithia", "--cpus", str(n), "--out", str(out), *extra])
    for name in binaries:
        sha: str = git("rev-parse", f"origin/{PREFIX}{name}")
        for n in counts:
            files: list[Path] = sorted((raw / name / f"cpus-{n}").glob("*/lithia/*.json"))
            for system in sorted({f.stem for f in files}):
                target: Path = HUB / name / host / f"cpus-{n}" / f"{system}.json"
                target.parent.mkdir(parents=True, exist_ok=True)
                document: Document = merge([f for f in files if f.stem == system], name, sha)
                target.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
    if "--no-reference" not in argv:
        reference: Path = binaries.get("baseline") or next(iter(binaries.values()))
        for library in OTHERS:
            run([str(reference), "--only", library, "--out", str(HUB / "reference" / host)])
    run([sys.executable, str(HUB / "charts.py"), "--machine", host])
    if commit:
        paths: list[str] = [str(p) for p in HUB.glob(f"*/{host}")] + [str(HUB / "comparisons" / host)]
        run(["git", "add", "--", *paths])
        if subprocess.run(["git", "diff", "--cached", "--quiet"], cwd=ROOT).returncode != 0:
            run(["git", "commit", "-q", "-m", f"research/rc3-optimizations: results from {host}"])
            if "--no-push" not in argv:
                run(["git", "push", "origin", f"HEAD:{PREFIX}main"])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
