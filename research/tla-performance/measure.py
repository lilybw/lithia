#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Times TLC on the baseline set in two worktrees, BASE against a branch, by the protocol's rules.

  measure.py BASE_TREE BRANCH_TREE [--models FILE] [--repeats N] [--out JSON] [--lock FILE] [--jar FILE]

Each model of FILE (default: BASELINE beside this script; one name per line, `#` starts a comment)
runs in each tree from that tree's own `docs/tla`, through that tree's `.github/scripts/tlc.py`
(its `run`, so `MODEL/D` rows are searched as `tlc.py` searches them), on one worker. The trees
alternate, the first of each pair switching every repeat, N times (default 3). Each TLC run takes the
CPU lock (default the machine's `cpu.lock`) and lets it go when TLC ends, so other jobs interleave:
do not run this script itself under `flock` on the same file, which would wait on itself forever.
Both trees run one TLC jar, passed to `tlc.sh` as TLA_TOOLS: `--jar`, else $TLA_TOOLS, else the round's
pinned jar; it must exist, so `tlc.sh` never fetches the rolling release.

Prints per model and for the set the median wall seconds with the fastest and slowest, the ratio of
the branch's median to BASE's, and whether the two ranges overlap (a difference counts only if they
do not), and the ratio of the fastest runs: about one run in five here is 1.3-1.5 times slow, never
fast (experiments/survey.md#profile), so the fastest is the steadier figure; flags a model whose states or depth differ between the trees or from the tree's counts.tsv.
JSON (default `measure.json` in the current directory) is rewritten after every run.
"""

from __future__ import annotations

import fcntl
import hashlib
import importlib.machinery
import importlib.util
import json
import os
import re
import statistics
import subprocess
import sys
import time
from collections.abc import Callable
from dataclasses import asdict, dataclass, field
from pathlib import Path
from types import ModuleType

HERE: Path = Path(__file__).resolve().parent
LOCK: Path = Path("/tmp/claude-0/-home-claude/2f651456-48d8-55bd-9132-cde6a4fba1ca/scratchpad/cpu.lock")
# TLC 2026.11.28 (v1.8.0 rolling release, git 40a7882), sha256 df7cef5d37bcca87…
JAR: Path = Path("/tmp/claude-0/-home-claude/2f651456-48d8-55bd-9132-cde6a4fba1ca/scratchpad/tla2tools-pinned.jar")
SIDES: tuple[str, str] = ("base", "branch")
STATES: re.Pattern[str] = re.compile(r"([\d,]+) distinct states found")
DEPTH: re.Pattern[str] = re.compile(r"depth of the complete state graph search is (\d+)")
ERRORS: re.Pattern[str] = re.compile(r"^Error:|is violated|Deadlock reached|Temporal properties were violated|^TLC threw", re.M)
VERSION: re.Pattern[str] = re.compile(r"^TLC2 Version (\S+)", re.M)


@dataclass
class Run:
    """One TLC run: what it found and how long it took."""

    seconds: float
    states: int | None
    depth: int | None
    error: str | None
    tlc: str | None


@dataclass
class Side:
    """One tree's runs of one model."""

    tree: str
    recorded: list[str] | None
    runs: list[Run] = field(default_factory=list)


@dataclass
class Tree:
    """A worktree, its commit and its `tlc.py`."""

    path: Path
    commit: str
    module: ModuleType

    def run(self, model: str) -> tuple[str, float]:
        """TLC's output for `model` from this tree, on one worker, and the seconds it took."""
        call: Callable[[str, str, int | None], object] = getattr(self.module, "run")
        ran: object = call(model, "1", None)
        if isinstance(ran, tuple):  # tlc.py before T10 returns (output, seconds), later a `Ran`
            output: str = ran[0]
            seconds: float = ran[1]
            return output, seconds
        return getattr(ran, "output"), getattr(ran, "seconds")

    def recorded(self, model: str) -> list[str] | None:
        """The model's row in this tree's counts.tsv: states, depth, tier."""
        rows: dict[str, list[str]] = getattr(self.module, "read_counts")()
        return rows.get(model)


def load(path: Path, name: str) -> Tree:
    """The worktree at `path` with its own `tlc.py` loaded as module `name`."""
    script: Path = path / ".github/scripts/tlc.py"
    spec: importlib.machinery.ModuleSpec | None = importlib.util.spec_from_file_location(name, script)
    if spec is None or spec.loader is None or not (path / "docs/tla/models").is_dir():
        raise SystemExit(f"measure.py: {path} is not a lithia worktree with docs/tla and {script}")
    module: ModuleType = importlib.util.module_from_spec(spec)
    sys.modules[name] = module  # dataclasses look their module up there
    spec.loader.exec_module(module)
    head: subprocess.CompletedProcess[str] = subprocess.run(
        ["git", "-C", str(path), "describe", "--always", "--dirty", "--abbrev=12"], capture_output=True, text=True,
    )
    return Tree(path, head.stdout.strip() or "?", module)


def read_models(file: Path) -> list[str]:
    """The model names in `file`, one per line, without comments."""
    models: list[str] = []
    for line in file.read_text(encoding="utf-8").splitlines():
        name: str = line.split("#", 1)[0].strip()
        if name:
            if not re.fullmatch(r"MC\w+(?:/\d+)?", name):
                raise SystemExit(f"measure.py: not a model name in {file}: {name}")
            models.append(name)
    return models


def timed(tree: Tree, model: str, lock: Path) -> Run:
    """Runs `model` in `tree` under the CPU lock."""
    with open(lock, "a", encoding="utf-8") as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        output: str
        seconds: float
        try:
            output, seconds = tree.run(model)
        finally:
            fcntl.flock(held, fcntl.LOCK_UN)
    states: list[str] = STATES.findall(output)
    depth: list[str] = DEPTH.findall(output)
    error: re.Match[str] | None = ERRORS.search(output)
    version: re.Match[str] | None = VERSION.search(output)
    if not error and not (states and depth):
        tail: list[str] = output.strip().splitlines()[-1:] or ["no output"]
        return Run(seconds, None, None, f"TLC did not finish: {tail[0]}", version[1] if version else None)
    return Run(
        seconds, int(states[-1].replace(",", "")) if states else None, int(depth[-1]) if depth else None,
        output[error.start():].splitlines()[0] if error else None, version[1] if version else None,
    )


def spread(values: list[float]) -> tuple[float, float, float]:
    """Median, fastest and slowest."""
    return statistics.median(values), min(values), max(values)


def fmt(values: list[float]) -> str:
    if not values:
        return "-"
    mid: float
    low: float
    high: float
    mid, low, high = spread(values)
    return f"{mid:8.1f} [{low:.1f}–{high:.1f}]"


def compare(base: list[float], branch: list[float]) -> str:
    """The branch's median over BASE's, and whether their ranges overlap."""
    if not base or not branch:
        return ""
    ratio: float = statistics.median(branch) / statistics.median(base)
    if min(len(base), len(branch)) < 2:
        return f"{ratio:5.3f}  one run"
    overlap: bool = max(base) >= min(branch) and max(branch) >= min(base)
    return f"{ratio:5.3f}  {'overlap' if overlap else 'faster' if ratio < 1 else 'slower'}"


def fastest(base: list[float], branch: list[float]) -> str:
    """The branch's fastest run over BASE's: this machine's noise only ever slows a run down."""
    return f"{min(branch) / min(base):.3f}" if base and branch else ""


def notes(model: str, sides: dict[str, Side]) -> list[str]:
    """What is off about a model's figures: errors, moves between runs, trees or counts.tsv."""
    found: list[str] = []
    figures: dict[str, set[tuple[int | None, int | None]]] = {}
    for name, side in sides.items():
        figures[name] = {(r.states, r.depth) for r in side.runs}
        found += [f"{name}: {r.error}" for r in side.runs if r.error][:1]
        if len(figures[name]) > 1:
            found.append(f"{name}: figures differ between repeats {sorted(figures[name], key=str)}")
        recorded: list[str] | None = side.recorded
        if recorded and recorded[0].isdigit() and figures[name] != {(int(recorded[0]), int(recorded[1]))}:
            found.append(f"{name}: counts.tsv has {recorded[0]} states, depth {recorded[1]}")
    if all(figures.values()) and figures["base"] != figures["branch"]:
        found.append("states or depth differ between the trees: the equivalence gate must argue the reduction")
    return found


def report(models: list[str], results: dict[str, dict[str, Side]]) -> str:
    lines: list[str] = [f"{'model':24} {'states':>9} {'depth':>5}  {'BASE s, median [range]':>24}  "
                        f"{'branch s, median [range]':>24}  ratio  verdict   fastest  states/s BASE→branch"]
    totals: dict[str, list[float]] = {name: [] for name in SIDES}
    mins: dict[str, list[list[float]]] = {name: [[r.seconds for r in results[m][name].runs] for m in models] for name in SIDES}
    mins = {name: [t for t in lists if t] for name, lists in mins.items()}
    for model in models:
        sides: dict[str, Side] = results[model]
        times: dict[str, list[float]] = {name: [r.seconds for r in sides[name].runs] for name in SIDES}
        first: Run | None = next((r for r in sides["base"].runs if r.states is not None), None)
        rates: list[str] = []
        for name in SIDES:
            done: list[Run] = [r for r in sides[name].runs if r.states is not None]
            rates.append(f"{done[0].states / statistics.median([r.seconds for r in done]):.0f}" if done and done[0].states else "-")
        lines.append(f"{model:24} {first.states if first else '-':>9} {first.depth if first else '-':>5}  "
                     f"{fmt(times['base']):>24}  {fmt(times['branch']):>24}  {compare(times['base'], times['branch']):14}  "
                     f"{fastest(times['base'], times['branch']):7}  {rates[0]}→{rates[1]}")
        lines += [f"    note: {n}" for n in notes(model, sides)]
    # The set's total per repeat: the sum over models of each repeat's time, for repeats every model finished.
    for name in SIDES:
        counts: list[int] = [len(results[m][name].runs) for m in models]
        for repeat in range(min(counts) if counts else 0):
            totals[name].append(sum(results[m][name].runs[repeat].seconds for m in models))
    least: dict[str, float] = {name: sum(min(t) for t in mins[name]) for name in SIDES}
    lines.append(f"{'total':24} {'':>9} {'':>5}  {fmt(totals['base']):>24}  {fmt(totals['branch']):>24}  "
                 f"{compare(totals['base'], totals['branch']):14}  "
                 + (f"{least['branch'] / least['base']:.3f} (sums of each model's fastest: {least['base']:.1f} s, {least['branch']:.1f} s)" if least['base'] else ""))
    return "\n".join(lines)


def save(
    out: Path, trees: dict[str, Tree], repeats: int, models: list[str], results: dict[str, dict[str, Side]], jar: dict[str, str],
) -> None:
    data: dict[str, object] = {
        "trees": {name: {"path": str(tree.path), "commit": tree.commit} for name, tree in trees.items()},
        "jar": jar,
        "repeats": repeats, "workers": 1, "models": models,
        "results": {m: {name: asdict(side) for name, side in sides.items()} for m, sides in results.items()},
        "report": report(models, results).splitlines(),
    }
    out.write_text(json.dumps(data, indent=1) + "\n", encoding="utf-8")


def main(argv: list[str]) -> int:
    if argv[:1] in (["-h"], ["--help"]):
        print(__doc__)
        return 0
    paths: list[Path] = []
    file: Path = HERE / "BASELINE"
    repeats: int = 3
    out: Path = Path("measure.json")
    lock: Path = LOCK
    jar: Path = Path(os.environ.get("TLA_TOOLS", str(JAR)))
    args: list[str] = list(argv)
    while args:
        arg: str = args.pop(0)
        if arg == "--models" and args:
            file = Path(args.pop(0))
        elif arg == "--repeats" and args and args[0].isdigit() and int(args[0]) > 0:
            repeats = int(args.pop(0))
        elif arg == "--out" and args:
            out = Path(args.pop(0))
        elif arg == "--jar" and args:
            jar = Path(args.pop(0))
        elif arg == "--lock" and args:
            lock = Path(args.pop(0))
        elif not arg.startswith("-") and len(paths) < 2:
            paths.append(Path(arg).resolve())
        else:
            print(f"measure.py: unknown or incomplete argument: {arg}\n{__doc__}", file=sys.stderr)
            return 2
    if len(paths) != 2:
        print(f"measure.py: give BASE_TREE and BRANCH_TREE\n{__doc__}", file=sys.stderr)
        return 2
    models: list[str] = read_models(file)
    jar = jar.resolve()
    if not jar.is_file():
        print(f"measure.py: no TLC jar at {jar}", file=sys.stderr)
        return 2
    os.environ["TLA_TOOLS"] = str(jar)  # tlc.sh runs this jar in both trees
    pinned: dict[str, str] = {"path": str(jar), "sha256": hashlib.sha256(jar.read_bytes()).hexdigest()}
    trees: dict[str, Tree] = {name: load(path, f"tlc_{name}") for name, path in zip(SIDES, paths)}
    results: dict[str, dict[str, Side]] = {}
    for model in models:
        base: str = model.split("/")[0]
        for name, tree in trees.items():
            if not (tree.path / f"docs/tla/models/{base}.tla").is_file():
                raise SystemExit(f"measure.py: {tree.path} has no model {base}")
            recorded: list[str] | None = tree.recorded(model)
            if recorded and recorded[0] == "bounded":
                raise SystemExit(f"measure.py: {model} is bounded in {tree.path}: time it in CI, not here")
        results[model] = {name: Side(str(tree.path), tree.recorded(model)) for name, tree in trees.items()}
    print(f"BASE {trees['base'].path} at {trees['base'].commit}; branch {trees['branch'].path} at "
          f"{trees['branch'].commit}; {len(models)} models, {repeats} repeats, one worker; jar {jar} "
          f"(sha256 {pinned['sha256'][:16]}…)", flush=True)
    started: float = time.monotonic()
    for repeat in range(repeats):
        order: tuple[str, ...] = SIDES if repeat % 2 == 0 else SIDES[::-1]
        for model in models:
            for name in order:
                run: Run = timed(trees[name], model, lock)
                results[model][name].runs.append(run)
                print(f"  {repeat + 1}/{repeats} {name:6} {model:24} {run.seconds:7.1f} s  "
                      f"{run.states} states, depth {run.depth}" + (f"  {run.error}" if run.error else ""), flush=True)
                save(out, trees, repeats, models, results, pinned)
    versions: set[str | None] = {r.tlc for sides in results.values() for side in sides.values() for r in side.runs}
    print(report(models, results))
    if len(versions) > 1:
        print(f"warning: the trees ran different TLC versions: {sorted(map(str, versions))}")
    print(f"{(time.monotonic() - started) / 60:.0f} min; results in {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
