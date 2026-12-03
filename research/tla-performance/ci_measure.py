#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs measure.py in CI, one job per experiment and row, and gathers the jobs into measure.json files.

  ci_measure.py plan                                 the jobs' matrix, from REQUEST, as JSON
  ci_measure.py job ROW BASE_TREE BRANCH_TREE JAR    one row in one job; prints its JSON to the log
  ci_measure.py collect RUN_ID [--repo R] [--out DIR] each experiment's measure.json from a run's logs

REQUEST (`ci-measure` beside this script) has a line `base SHA`, then one line per experiment:
`NAME SHA [MODELS]`, MODELS a models file beside this script (default BASELINE). A push of the hub
that changes REQUEST starts `.github/workflows/tla-measure.yml`. Each job runs measure.py on one row,
BASE and the branch alternating on one runner, so a ratio compares runs of one machine; rows of one
experiment may run on different machines, so the set's total is a sum over runners.
"""

from __future__ import annotations

import base64
import gzip
import json
import platform
import re
import subprocess
import sys
import tempfile
from dataclasses import asdict
from pathlib import Path
from typing import Any

HERE: Path = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import measure  # noqa: E402

REQUEST: Path = HERE / "ci-measure"
MARK: str = "MEASURE-JSON "
REPEATS: int = 5
SHA: re.Pattern[str] = re.compile(r"[0-9a-f]{40}")


def request() -> tuple[str, list[tuple[str, str, str]]]:
    """BASE's commit and each experiment's name, commit and models file."""
    base: str = ""
    runs: list[tuple[str, str, str]] = []
    for line in REQUEST.read_text(encoding="utf-8").splitlines():
        words: list[str] = line.split("#", 1)[0].split()
        if not words:
            continue
        if len(words) < 2 or not SHA.fullmatch(words[1]) or len(words) > 3:
            raise SystemExit(f"ci_measure.py: not `NAME SHA [MODELS]` with a full SHA: {line}")
        if words[0] == "base":
            base = words[1]
        else:
            runs.append((words[0], words[1], words[2] if len(words) == 3 else "BASELINE"))
    if not base:
        raise SystemExit("ci_measure.py: REQUEST names no `base SHA`")
    return base, runs


def plan() -> int:
    base: str
    runs: list[tuple[str, str, str]]
    base, runs = request()
    jobs: list[dict[str, str]] = [
        {"name": name, "ref": ref, "base": base, "row": row}
        for name, ref, models in runs for row in measure.read_models(HERE / models)
    ]
    print(json.dumps(jobs, separators=(",", ":")))
    return 0


def job(row: str, base: str, branch: str, jar: str) -> int:
    with tempfile.TemporaryDirectory() as scratch:
        models: Path = Path(scratch) / "models"
        models.write_text(row + "\n", encoding="utf-8")
        out: Path = Path(scratch) / "measure.json"
        code: int = subprocess.run([
            sys.executable, str(HERE / "measure.py"), base, branch, "--models", str(models), "--repeats", str(REPEATS),
            "--out", str(out), "--lock", str(Path(scratch) / "cpu.lock"), "--jar", jar,
        ]).returncode
        if not out.is_file():
            return code or 1
        data: dict[str, Any] = json.loads(out.read_text(encoding="utf-8"))
    cpu: list[str] = [line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                      if line.startswith("model name")]
    data["runner"] = f"{cpu[0] if cpu else platform.processor()} x{len(cpu)}"
    print(MARK + base64.b64encode(gzip.compress(json.dumps(data).encode())).decode(), flush=True)
    return code


def gh(path: str) -> str:
    return subprocess.run(["gh", "api", path], capture_output=True, text=True, check=True).stdout


def side(data: dict[str, Any]) -> measure.Side:
    runs: list[measure.Run] = [measure.Run(**r) for r in data["runs"]]
    return measure.Side(str(data["tree"]), data["recorded"], runs)


def collect(run: str, repo: str, out: Path) -> int:
    jobs: list[dict[str, Any]] = []
    page: int = 1
    while True:
        listed: dict[str, Any] = json.loads(gh(f"repos/{repo}/actions/runs/{run}/jobs?per_page=100&page={page}"))
        batch: list[dict[str, Any]] = listed["jobs"]
        jobs += batch
        if len(batch) < 100:
            break
        page += 1
    found: dict[str, list[dict[str, Any]]] = {}
    missing: list[str] = []
    for entry in jobs:
        name: str = str(entry["name"])
        if not name.startswith("measure ("):
            continue
        log: str = gh(f"repos/{repo}/actions/jobs/{entry['id']}/logs") if entry["conclusion"] else ""
        hit: re.Match[str] | None = re.search(re.escape(MARK) + r"(\S+)", log)
        if not hit:
            missing.append(f"{name}: {entry['status']} {entry['conclusion']}")
            continue
        data: dict[str, Any] = json.loads(gzip.decompress(base64.b64decode(hit[1])))
        experiment: str = name[len("measure ("):].split(",", 1)[0]
        found.setdefault(experiment, []).append(data)
    order: dict[str, list[str]] = {}
    for experiment, _, models in request()[1]:
        order[experiment] = measure.read_models(HERE / models)
    out.mkdir(parents=True, exist_ok=True)
    for experiment, parts in found.items():
        rows: list[str] = [m for m in order.get(experiment, []) if any(m in p["models"] for p in parts)]
        results: dict[str, dict[str, measure.Side]] = {}
        runners: dict[str, str] = {}
        jars: set[str] = set()
        for part in parts:
            model: str = part["models"][0]
            sides: dict[str, dict[str, Any]] = part["results"][model]
            results[model] = {name: side(sides[name]) for name in measure.SIDES}
            runners[model] = str(part["runner"])
            jars.add(part["jar"]["sha256"])
        first: dict[str, Any] = parts[0]
        text: str = measure.report(rows, results)
        merged: dict[str, Any] = {
            "trees": first["trees"], "jar": first["jar"] if len(jars) == 1 else sorted(jars),
            "repeats": first["repeats"], "workers": 1, "models": rows, "ci_run": run, "runners": runners,
            "results": {m: {n: asdict(s) for n, s in results[m].items()} for m in rows},
            "report": text.splitlines(),
        }
        (out / f"{experiment}.json").write_text(json.dumps(merged, indent=1) + "\n", encoding="utf-8")
        print(f"== {experiment} ({len(rows)} rows; {len(set(runners.values()))} runner CPU kinds)\n{text}\n")
    for line in missing:
        print(f"no result: {line}")
    return 1 if missing else 0


def main(argv: list[str]) -> int:
    if argv[:1] == ["plan"] and len(argv) == 1:
        return plan()
    if argv[:1] == ["job"] and len(argv) == 5:
        return job(*argv[1:])
    if argv[:1] == ["collect"] and len(argv) >= 2:
        repo: str = "lilybw/lithia"
        out: Path = Path("ci")
        rest: list[str] = argv[2:]
        while rest:
            flag: str = rest.pop(0)
            if flag == "--repo" and rest:
                repo = rest.pop(0)
            elif flag == "--out" and rest:
                out = Path(rest.pop(0))
            else:
                print(f"ci_measure.py: unknown argument {flag}\n{__doc__}", file=sys.stderr)
                return 2
        return collect(argv[1], repo, out)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
