#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs TLC on models and checks each against its recorded state count, one summary line per model.

  tlc.py [MODEL...] [--tier TIER[,TIER]] [--record] [--workers N | --jobs N]
  tlc.py --list TIER[,TIER]
  tlc.py --record-from LOG...

A model whose distinct-state count or depth differs from `docs/tla/models/counts.tsv` fails, so a
change to a model or the spec shows up; `--record` writes the new figures instead. A model recorded
as `bounded MINUTES` runs that long and passes if TLC finds no error within it and was still running
when stopped, or finished the search (then its figures are printed for `--record`); a TLC that
exits before its bound without finishing fails, with its exit status, its last lines and the
memory and disk left, so a CI log says why. `MODEL/D` is MODEL searched to depth D: its
invariants, `Progress` among them, without the property `Acyclic`. `--tier` adds every model of the
tiers counts.tsv gives (quick, ci, extended); `--list` prints their names as JSON.
`--jobs N` runs N models at once, each on one worker with a fingerprint set an Nth of TLC's default.
`--record-from` records the figures of every finished model in saved output of this script, such as
the log of a CI job.
`TLC_HEAP_PERCENT` is the share of memory Java's heap may take, 75 unless given.
The full output of each run goes to `target/tlc/MODEL.log`; a failure also prints TLC's error and its
trace, as the first state and what each step changes.
"""

from __future__ import annotations

import io
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from concurrent.futures import Future, ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
MODELS: Path = ROOT / "docs/tla/models"
COUNTS: Path = MODELS / "counts.tsv"
LOGS: Path = ROOT / "target/tlc"
# The heap in percent of memory: less where TLC shares the machine with a build.
HEAP: int = int(os.environ.get("TLC_HEAP_PERCENT", "75"))
TIERS: tuple[str, ...] = ("quick", "ci", "extended")
# The release TLC runs from, as `docs/tla/tlc.sh` fetches it.
JAR_URL: str = "https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar"
NAME: re.Pattern[str] = re.compile(r"(MC\w+?)(?:/(\d+))?")
ERRORS: re.Pattern[str] = re.compile(r"^Error:|is violated|Deadlock reached|Temporal properties were violated|^TLC threw")
# TLC's own lines once it has explored every state the model (or its depth bound) allows.
FINISHED: re.Pattern[str] = re.compile(r"^Model checking completed|depth of the complete state graph search is", re.MULTILINE)
# How many lines of a violation's trace a failure prints: the first state, then what each step changes.
TRACE: int = 600
# How many of TLC's last lines a run that stopped early prints.
TAIL: int = 40


@dataclass(frozen=True)
class Ran:
    output: str
    seconds: float
    # TLC's exit status through tlc.sh: 137 is SIGKILL, as the kernel's out-of-memory killer sends.
    status: int | None
    # tlc.py's own timeout stopped it: a bounded model reached its bound.
    stopped: bool


def read_counts() -> dict[str, list[str]]:
    """Each model's row after its name: states (or `bounded`), depth (or minutes), tier."""
    rows: dict[str, list[str]] = {}
    for line in COUNTS.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            fields: list[str] = line.split("\t")
            rows[fields[0]] = fields[1:4] + ["ci"] * (4 - len(fields))
    return rows


def write_counts(rows: dict[str, list[str]]) -> None:
    header: list[str] = [line for line in COUNTS.read_text(encoding="utf-8").splitlines() if line.startswith("#")]
    body: list[str] = ["\t".join([model, *rows[model]]) for model in sorted(rows)]
    COUNTS.write_text("\n".join(header + body) + "\n", encoding="utf-8", newline="\n")


def shallow(base: str, depth: str, models: Path = MODELS) -> str:
    """Writes the module and configuration that search `base` to `depth`; returns the module's name."""
    name: str = f"Shallow_{base}_{depth}"
    (models / f"{name}.tla").write_text(
        "\\* SPDX-FileCopyrightText: 2026 lithia Authors\n\\* SPDX-License-Identifier: MPL-2.0\n"
        f"\\* Written by tlc.py for one run: {base} searched to depth {depth}.\n"
        f"---- MODULE {name} ----\nEXTENDS {base}, TLC\nShallow == TLCGet(\"level\") <= {depth}\n====\n",
        encoding="utf-8", newline="\n",
    )
    config: list[str] = []
    for line in (models / f"{base}.cfg").read_text(encoding="utf-8").splitlines():
        # Invariants only: Progress fails on a stuck state; cycles are left to the full model's Acyclic.
        if line.startswith("PROPERTIES"):
            line = " ".join(word for word in line.split() if word != "Acyclic")
            if line == "PROPERTIES":
                continue
        config.append(line)
    (models / f"{name}.cfg").write_text("\n".join([*config, "CONSTRAINT Shallow"]) + "\n", encoding="utf-8", newline="\n")
    return name


JAR_LOCK: threading.Lock = threading.Lock()


def jar() -> Path:
    """TLA_TOOLS, or target/tla2tools.jar, fetched once if missing, however many models ask at once."""
    path: Path = Path(os.environ.get("TLA_TOOLS", str(ROOT / "target/tla2tools.jar")))
    with JAR_LOCK:
        if not path.is_file():
            path.parent.mkdir(parents=True, exist_ok=True)
            part: Path = path.with_name(f"{path.name}.part.{os.getpid()}")
            # GitHub's release downloads fail now and then (HTTP 618), so a failed fetch is retried.
            for attempt in range(5):
                try:
                    with urllib.request.urlopen(JAR_URL) as response:
                        part.write_bytes(response.read())
                    break
                except OSError:
                    if attempt == 4:
                        raise
                    time.sleep(2 ** attempt)
            part.replace(path)
    return path


def run(model: str, workers: str, minutes: int | None, models: Path = MODELS, fpmem: str | None = None) -> Ran:
    """TLC's whole output for `model`, its time and exit status; stops it after `minutes` if given."""
    LOGS.mkdir(parents=True, exist_ok=True)
    started: float = time.monotonic()
    found: re.Match[str] | None = NAME.fullmatch(model)
    assert found is not None
    module: str = shallow(found[1], found[2], models) if found[2] else model
    # Workers in parallel may reach a state first by a longer path, which would move the bound's cut.
    workers = "1" if found[2] else workers
    # Java directly, as tlc.sh would start it: on Windows `bash` may be WSL's launcher, not Git's.
    states: tempfile.TemporaryDirectory[str] = tempfile.TemporaryDirectory(prefix="tlc-states-")
    command: list[str] = [
        "java", "-XX:+UseParallelGC", f"-XX:MaxRAMPercentage={HEAP}", "-DTLA-Library=..", "-cp", str(jar()),
        "tlc2.TLC", "-workers", workers, "-checkpoint", "0", "-difftrace", "-metadir", states.name,
    ]
    command += ["-fpmem", fpmem] if fpmem else []
    command.append(module)
    tlc: subprocess.Popen[str]
    # A process group of its own, so a timeout stops Java with the script that started it.
    if sys.platform == "win32":
        tlc = subprocess.Popen(
            command, cwd=models, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
            errors="replace", creationflags=subprocess.CREATE_NEW_PROCESS_GROUP,
        )
    else:
        tlc = subprocess.Popen(
            command, cwd=models, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
            errors="replace", start_new_session=True,
        )
    output: str
    stopped: bool = False
    try:
        output = tlc.communicate(timeout=minutes * 60 if minutes else None)[0]
    except subprocess.TimeoutExpired:
        stopped = True
        if sys.platform == "win32":
            subprocess.run(["taskkill", "/F", "/T", "/PID", str(tlc.pid)], capture_output=True)
        else:
            os.killpg(tlc.pid, signal.SIGTERM)
        output = tlc.communicate()[0] + f"\n(stopped after {minutes} minutes)\n"
    finally:
        states.cleanup()
        if module != model:
            for suffix in (".tla", ".cfg"):
                (models / f"{module}{suffix}").unlink(missing_ok=True)
    output = "\n".join(line for line in output.splitlines() if not line.startswith("Picked up JAVA_TOOL_OPTIONS"))
    (LOGS / f"{model.replace('/', '@')}.log").write_text(output, encoding="utf-8", newline="\n")
    return Ran(output, time.monotonic() - started, tlc.returncode, stopped)


def left() -> str:
    """The memory and the temporary directory's disk space left now, where TLC keeps its states."""
    memory: str = "?"
    try:
        info: str = Path("/proc/meminfo").read_text(encoding="utf-8")
        found: re.Match[str] | None = re.search(r"^MemAvailable:\s+(\d+) kB", info, re.MULTILINE)
        memory = f"{int(found[1]) // 1024} MB" if found else "?"
    except OSError:
        pass
    where: str = tempfile.gettempdir()
    free: int = shutil.disk_usage(where).free // 2**20
    total: int = shutil.disk_usage(where).total // 2**20
    return f"memory available {memory}, disk free {free} MB of {total} MB in {where}"


def early(model: str, ran: Ran, took: str, log: str, why: str) -> str:
    """The failure of a run that ended without finishing: exit status, resources left, TLC's last lines."""
    started: list[str] = [line for line in ran.output.splitlines() if line.startswith("Running ")]
    return "\n".join([
        f"FAIL     {model}: {why} (exit status {ran.status}; {took}; log {log})",
        f"         {left()}",
        *started[:1],
        f"--- TLC's last {TAIL} lines:",
        *ran.output.splitlines()[-TAIL:],
    ])


def check(
    model: str, recorded: list[str] | None, record: bool, workers: str, fpmem: str | None = None,
) -> tuple[bool, list[str] | None, str]:
    """Runs `model`; returns whether it passed, the figures to record and its summary to print."""
    bounded: int | None = int(recorded[1]) if recorded and recorded[0] == "bounded" else None
    ran: Ran = run(model, workers, bounded, fpmem=fpmem)
    output: str = ran.output
    seconds: float = ran.seconds
    log: str = f"target/tlc/{model.replace('/', '@')}.log"
    errors: list[str] = [line for line in output.splitlines() if ERRORS.search(line)]
    states: list[str] = re.findall(r"([\d,]+) distinct states found", output)
    depth: list[str] = re.findall(r"depth of the complete state graph search is (\d+)", output)
    took: str = f"{seconds / 60:.0f} min" if seconds >= 120 else f"{seconds:.0f} s"
    if errors:
        lines: list[str] = output.splitlines()
        first: int = next(i for i, line in enumerate(lines) if ERRORS.search(line))
        return False, None, "\n".join([f"FAIL     {model}: {errors[0]} ({took}; log {log})", *lines[first : first + TRACE]])
    found: list[str] = [states[-1].replace(",", ""), depth[-1]] if states and depth else []
    figures: str = f"{int(found[0]):,}".replace(",", " ") + f" states, depth {found[1]}" if found else ""
    if bounded is not None:
        reached: str = states[-1] if states else "?"
        if not ran.stopped and not FINISHED.search(output):
            why: str = f"TLC stopped before its {bounded}-min bound without finishing ({reached} distinct states)"
            return False, None, early(model, ran, took, log, why)
        if ran.stopped or not found:
            return True, recorded, f"ok       {model}: no error within {bounded} min ({reached} distinct states)"
        # The whole search fit in the bound: its figures, which --record or --record-from keep.
        if record:
            return True, found, f"recorded {model}: {figures} ({took}), the whole search within its {bounded}-min bound"
        return True, recorded, (f"ok       {model}: {figures} ({took}), the whole search within its {bounded}-min"
                                " bound; --record makes it a counted model")
    if not found:
        return False, None, early(model, ran, took, log, "TLC did not finish")
    if recorded is not None and recorded[:2] == found:
        return True, found, f"ok       {model}: {figures} ({took})"
    if record:
        return True, found, f"recorded {model}: {figures} ({took})" + (f", was {' / '.join(recorded[:2])}" if recorded else "")
    if recorded is None:
        return True, None, f"new      {model}: {figures} ({took}); not in counts.tsv, add it with --record"
    return False, None, (f"CHANGED  {model}: {figures}, recorded {recorded[0]} states, depth {recorded[1]} ({took});"
                         " if the model changed on purpose, rerun with --record")


def tiers(given: str, rows: dict[str, list[str]]) -> list[str] | None:
    """The models of the comma-separated tiers, in counts.tsv's order; None if a tier is unknown."""
    wanted: list[str] = given.split(",")
    if any(tier not in TIERS for tier in wanted):
        return None
    return [model for model, row in rows.items() if row[2] in wanted]


def record_from(logs: list[str], rows: dict[str, list[str]]) -> int:
    """Records the figures of each model's summary line in `logs`, the output of earlier runs."""
    line: re.Pattern[str] = re.compile(r"(?:ok|new|recorded|CHANGED) +(MC\w+(?:/\d+)?): ([\d ]+) states, depth (\d+)")
    for log in logs:
        for found in line.finditer(Path(log).read_text(encoding="utf-8", errors="replace")):
            model: str = found[1]
            tier: str = rows[model][2] if model in rows else ("quick" if "/" in model else "ci")
            rows[model] = [found[2].replace(" ", ""), found[3], tier]
            print(f"recorded {model}: {found[2]} states, depth {found[3]}")
    write_counts(rows)
    return 0


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    rows: dict[str, list[str]] = read_counts()
    if argv[:1] == ["--record-from"] and argv[1:]:
        return record_from(argv[1:], rows)
    record: bool = "--record" in argv
    workers: str = "auto"
    jobs: int = 1
    models: list[str] = []
    args: list[str] = [a for a in argv if a != "--record"]
    while args:
        arg: str = args.pop(0)
        named: re.Match[str] | None = NAME.fullmatch(arg)
        if arg == "--workers" and args:
            workers = args.pop(0)
        elif arg == "--jobs" and args and args[0].isdigit() and int(args[0]) > 0:
            jobs = int(args.pop(0))
        elif arg in ("--tier", "--list") and args and (listed := tiers(args.pop(0), rows)) is not None:
            if arg == "--list":
                print(json.dumps(listed))
                return 0
            models += [m for m in listed if m not in models]
        elif named and (MODELS / f"{named[1]}.tla").is_file():
            models.append(arg)
        else:
            print(f"not a model or tier: {arg}\n{__doc__}", file=sys.stderr)
            return 2
    if not models:
        print(__doc__, file=sys.stderr)
        return 2
    failed: list[str] = []
    # Several at once share the machine: one worker each, and a fingerprint set a share of TLC's 0.25.
    fpmem: str | None = f"{0.25 / jobs:.3f}" if jobs > 1 else None
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        runs: dict[Future[tuple[bool, list[str] | None, str]], str] = {
            pool.submit(check, model, rows.get(model), record, "1" if jobs > 1 else workers, fpmem): model
            for model in models
        }
        for done in as_completed(runs):
            model: str = runs[done]
            ok, found, summary = done.result()
            print(summary, flush=True)
            if not ok:
                failed.append(model)
            if record and found is not None:
                tier: str = rows[model][2] if model in rows else ("quick" if "/" in model else "ci")
                rows[model] = [*found, tier]
    if record:
        write_counts(rows)
    if len(models) > 1:
        print(f"{len(models) - len(failed)} of {len(models)} models passed" + (f"; failed: {' '.join(failed)}" if failed else ""))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
