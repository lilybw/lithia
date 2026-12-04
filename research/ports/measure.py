#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Counts instructions per iteration under callgrind for the ports research, on this checkout.

  measure.py overhead [--against COMMIT] [--machine NAME]   the compare cases: this checkout against BASE
  measure.py variants [--machine NAME]                       a cell of 8 ports with 4 readers each
  measure.py sweep [--quick] [--machine NAME]                cost per port, per changed port, per creation

Each count is (110 - 10 fixed iterations) / 100, every thread, one worker, as research/scheduling does.
`--against` measures against another commit (a stacked experiment's parent) instead of BASE. The
examples' `ports` variant is built only where the engine has ports. Results go to
research/ports/<name>/instructions/<machine>.json, <name> being this checkout's experiment.
"""

import json
import platform
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
HUB: Path = ROOT / "research/ports"
PREFIX: str = "research/ports/"
sys.path.insert(0, str(ROOT / "research/scheduling"))
import instructions as sched  # noqa: E402

COMPARE: Path = ROOT / "crates/compare"
EXAMPLES: Path = COMPARE / "target/release/examples"
PORTS: list[int] = [1, 2, 4, 8, 16, 32, 64]


def base() -> str:
    """The round's BASE: this checkout's file, else the hub's on origin."""
    local: Path = HUB / "BASE"
    if local.exists():
        return local.read_text(encoding="utf-8").split()[0]
    return sched.git("show", f"origin/{PREFIX}main:research/ports/BASE").split()[0]


def has_ports() -> bool:
    return (ROOT / "crates/lithia/src/graph/ports.rs").exists()


def callgrind(command: list[str]) -> int:
    with tempfile.TemporaryDirectory() as scratch:
        done: subprocess.CompletedProcess[str] = subprocess.run(
            ["valgrind", "--tool=callgrind", f"--callgrind-out-file={scratch}/out", *command],
            capture_output=True, encoding="utf-8")
    found: re.Match[str] | None = re.search(r"Collected : (\d+)", done.stderr)
    if done.returncode != 0 or found is None:
        sys.exit(f"callgrind failed on {command}:\n{done.stderr[-2000:]}")
    return int(found.group(1))


def per_iteration(example: str, args: list[str]) -> tuple[float, float]:
    """Instructions and runs per iteration of `example` with `args`, ITERATIONS appended."""
    binary: str = str(EXAMPLES / example)
    counts: list[int] = [callgrind([binary, *args, str(n)]) for n in (sched.SHORT, sched.LONG)]
    runs: list[int] = [int(subprocess.run([binary, *args, str(n)], capture_output=True, encoding="utf-8",
                                          check=True).stdout.split()[1]) for n in (sched.SHORT, sched.LONG)]
    span: int = sched.LONG - sched.SHORT
    return (counts[1] - counts[0]) / span, (runs[1] - runs[0]) / span


def supported(example: str, args: list[str]) -> bool:
    """Whether this engine runs `example` with `args` at all: a ports variant past its port limit does not."""
    done: subprocess.CompletedProcess[str] = subprocess.run([str(EXAMPLES / example), *args, "1"],
                                                            capture_output=True, encoding="utf-8")
    return done.returncode == 0


def build_examples() -> list[str]:
    """Builds the examples; returns the variants this engine offers."""
    features: list[str] = ["--features", "ports"] if has_ports() else []
    built: int = subprocess.run(["cargo", "build", "--release", "--locked", "-q", "--examples", *features],
                                cwd=COMPARE).returncode
    if built != 0:
        sys.exit("failed to build the ports examples")
    return (["ports"] if has_ports() else []) + ["projections", "plain"]


def overhead(against: str) -> dict[str, dict[str, float]]:
    tree: Path = sched.WORK / "worktrees" / f"base-{against[:12]}"
    if not tree.exists():
        sched.git("worktree", "add", "--detach", "--force", str(tree), against)
    binaries: dict[str, Path] = {"base": sched.build(tree, "base"), "branch": sched.build(ROOT, "branch")}
    results: dict[str, dict[str, float]] = {}
    for case in sched.CASES:
        before: float = sched.per_iteration(binaries["base"], case)
        after: float = sched.per_iteration(binaries["branch"], case)
        results[case] = {"base": before, "branch": after, "ratio": after / before}
        print(f"{case:10} {before:12,.0f} {after:12,.0f} {after / before - 1:+7.2%}", flush=True)
    return results


def variants() -> dict[str, dict[str, float]]:
    results: dict[str, dict[str, float]] = {}
    for variant in build_examples():
        for change in ["one", "all"]:
            instructions, runs = per_iteration("ports", [variant, change])
            results[f"{variant}/{change}"] = {"instructions": instructions, "runs": runs}
            print(f"{variant:12} {change:4} {instructions:12,.0f} {runs:5.0f} runs", flush=True)
    return results


def sweep(quick: bool) -> dict[str, dict[str, float]]:
    """Commits alone (no readers), one reader per port with one port changed, K of 16 and 64, creation."""
    offered: list[str] = build_examples()
    ports: list[int] = [1, 8, 64] if quick else PORTS
    configs: list[tuple[str, str, int, int, int]] = []
    for p in ports:
        configs += [("write", v, p, k, 0) for v in ("ports", "plain") for k in sorted({1, p})]
        configs += [("write", v, p, 1, 1) for v in ("ports", "projections", "plain")]
    for p in (16, 64):
        configs += [("write", v, p, k, 1) for v in ("ports", "projections", "plain") for k in (1, 2, 4, 8, 16, 32, 64)
                    if k <= p and (not quick or k in (1, p))]
    for p in (1, 8, 64):
        configs += [("create", v, p, p, 1) for v in ("ports", "projections", "plain")]
    results: dict[str, dict[str, float]] = {}
    for mode, variant, p, k, r in dict.fromkeys(configs):
        args: list[str] = [mode, variant, str(p), str(k), str(r)]
        if variant not in offered or not supported("ports_sweep", args):
            continue
        key: str = f"{mode}/{variant}/P{p}/K{k}/R{r}"
        instructions, runs = per_iteration("ports_sweep", args)
        results[key] = {"instructions": instructions, "runs": runs}
        print(f"{key:32} {instructions:12,.0f} {runs:6.0f} runs", flush=True)
    return results


def main(argv: list[str]) -> int:
    which: str = argv[0] if argv else ""
    if which not in ("overhead", "variants", "sweep"):
        sys.exit(__doc__)
    given: str = sched.option(argv, "--machine") or platform.node()
    host: str = re.sub(r"[^a-z0-9-]+", "-", given.split(".")[0].lower()).strip("-") or "this-machine"
    branch: str = sched.git("branch", "--show-current")
    name: str = branch.removeprefix(PREFIX) if branch.startswith(PREFIX) else "local"
    name = "baseline" if name == "main" else name
    target: Path = HUB / name / "instructions" / f"{host}.json"
    document: dict[str, object] = json.loads(target.read_text(encoding="utf-8")) if target.exists() else {}
    if which == "overhead":
        against: str = sched.option(argv, "--against") or base()
        key: str = "overhead" if against == base() else f"overhead-against-{against[:12]}"
        document[key] = {"against": against, "cases": overhead(against)}
    elif which == "variants":
        document["variants"] = {"cell": "8 ports, 4 readers each", "results": variants()}
    else:
        document["sweep"] = {"key": "mode/variant/P ports/K changed per write/R readers per port",
                             "results": sweep("--quick" in argv)}
    document.update({"base": base(), "commit": sched.git("rev-parse", "HEAD"), "machine": host, "cpus": 1,
                     "method": "callgrind Ir, (110 - 10 fixed iterations) / 100, every thread, one worker"})
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {target.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
