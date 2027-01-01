#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs the checks a change must pass, one summary line per step; full output goes to target/check/.

  check.py [quick|full] [--only STEP,...]

`quick` (the default): fmt, clippy, rustdoc, the workspace tests, the compile errors of lithia without its
features, the harness tools, the profiling suite's tests, the spec citations, the access modules' names
(access.py), lithia's use of the locks and atomics loom sees, the fault-injection (FI) tests' targets and those of
the TLA+ specs.
`full`: also clippy under `--cfg lithia_loom`, the loom models with and without the fast path, and that each
FI test that is new, changed or in a changed file compiles.
Steps: fmt, clippy, clippy-scaling, clippy-runner, clippy-loom, doc, test, features-off (the compile errors
of lithia without its features), loom, loom-slow, tools, profiling, spec-refs, access, unseen-by-loom (no std atomic
or parking_lot mutex named past `sync.rs`), fi-tests (each FI test
still finds its code), fi-tests-compile (each FI test that changed since `origin/research-and-development`, or
whose file did, compiles), tla-fi-tests (each FI test of the TLA+ specs still finds its text).
`tools` adds mypy where it is installed, and `solid`, tsc on the Solid runner, and `solid-cases`, the runner
reading lithia-bench's cases.json, where `npm ci --prefix crates/compare/solid` has installed its packages. Exits 1 if
any fails.
"""

from __future__ import annotations

import io
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
LOGS: Path = ROOT / "target/check"
LOOM: dict[str, str] = {"RUSTFLAGS": "--cfg lithia_loom", "CARGO_TARGET_DIR": "target/loom"}
PYTHON: list[str] = [".github/scripts", "tools", "research/profiling", "research/tla-performance",
                     "research/scheduling/survey"]
SOLID: Path = ROOT / "crates/compare/solid"


@dataclass(frozen=True)
class Step:
    name: str
    command: list[str]
    env: dict[str, str] = field(default_factory=dict)


# std's atomics and parking_lot's `Mutex`, which loom cannot see; std's `Ordering` is only a word to pass.
UNSEEN_BY_LOOM: re.Pattern[str] = re.compile(
    r"(?:std|core)::(?:\{[^;]*?\b)?sync::(?:atomic\b(?!::Ordering\b)|\{[^;]*?\batomic\b(?!::Ordering\b))"
    r"|parking_lot::(?:\{[^;]*?)?(?:\*|\bMutex\b)"
)


def unseen_by_loom() -> list[str]:
    """Each place lithia names one outside `sync.rs` under no `allow`, which reaches to the next blank line."""
    found: list[str] = []
    for path in sorted((ROOT / "crates/lithia/src").rglob("*.rs")):
        source: str = path.read_text(encoding="utf-8")
        if path.name == "sync.rs" or re.search(r"^#!\[.*\bdisallowed_types\b", source, re.M):
            continue
        for named in UNSEEN_BY_LOOM.finditer(source):
            if "allow(clippy::disallowed_types" not in source[: named.start()].rsplit("\n\n", 1)[-1]:
                line: int = source.count("\n", 0, named.start()) + 1
                found.append(f"FAIL {path.relative_to(ROOT).as_posix()}:{line}: {named.group()}")
    return found


STEPS: list[Step] = [
    Step("fmt", ["cargo", "fmt", "--all", "--check"]),
    # The runner's counters and their test build only with lithia-bench's `counters` feature.
    Step("clippy", ["cargo", "clippy", "--workspace", "--all-targets", "--features", "lithia-bench/counters",
                    "--locked", "--", "-D", "warnings"]),
    # `--all-targets` leaves out benches marked `bench = false`, which run only on request.
    Step("clippy-scaling", ["cargo", "clippy", "-p", "lithia-bench", "--bench", "scaling", "--bench", "cut_short",
                            "--locked", "--", "-D", "warnings"]),
    # It leaves out the runner too, which requires `tokio-full`.
    Step("clippy-runner", ["cargo", "clippy", "-p", "lithia-bench", "--bin", "lithia-bench", "--features",
                           "tokio-full,counters", "--locked", "--", "-D", "warnings"]),
    Step("clippy-loom", ["cargo", "clippy", "-p", "lithia-core", "-p", "lithia-test", "--all-targets", "--locked", "--",
                         "-D", "warnings"], LOOM),
    # With `test-util`, so `lithia::testing` is documented as docs.rs shows it.
    Step("doc", ["cargo", "doc", "--no-deps", "-p", "lithia-core", "-p", "lithia-macro", "-p", "lithia-parsing",
                  "-p", "lithia-ecosystem", "--features", "lithia-core/test-util", "--locked"],
         {"RUSTDOCFLAGS": "-D warnings"}),
    Step("test", ["cargo", "test", "--workspace", "--features", "lithia-bench/counters", "--locked"]),
    # lithia without its features, from a workspace of its own, where lithia-test cannot turn them on (spec §4.6).
    Step("features-off", ["cargo", "test", "--manifest-path", "crates/validation/features-off/Cargo.toml",
                          "--locked"]),
    Step("loom", ["cargo", "test", "-p", "lithia-test", "--test", "loom", "--release", "--locked"], LOOM),
    Step("loom-slow", ["cargo", "test", "-p", "lithia-test", "--test", "loom", "--release", "--locked"],
         {**LOOM, "LITHIA_LOOM_FAST_PATH": "off"}),
    Step("tools", [sys.executable, "-m", "unittest", "discover", "-s", "tools", "-q"]),
    Step("profiling", [sys.executable, "-m", "unittest", "discover", "-s", "research/profiling", "-q"]),
    # The sections the code cites, and the links to the site of the citations rustdoc shows (spec_links.py).
    Step("spec-refs", [sys.executable, ".github/scripts/spec_refs.py", "--check"]),
    Step("access", [sys.executable, ".github/scripts/access.py", "--check"]),
    Step("unseen-by-loom", [sys.executable, ".github/scripts/check.py", "--unseen-by-loom"]),
    Step("fi-tests", [sys.executable, ".github/scripts/fault_injection.py", "--check"]),
    Step("fi-tests-compile", [sys.executable, ".github/scripts/fault_injection.py", "--compiles"]),
    Step("tla-fi-tests", [sys.executable, ".github/scripts/tla_fault_injection.py", "--check"]),
]
QUICK: list[str] = ["fmt", "clippy", "clippy-scaling", "clippy-runner", "doc", "test", "features-off", "tools",
                     "profiling", "spec-refs", "access", "unseen-by-loom", "fi-tests", "tla-fi-tests"]


def summary(step: Step, output: str) -> str:
    """What a step's output says, in a few words."""
    results: list[tuple[int, int, int]] = [
        (int(m[0]), int(m[1]), int(m[2]))
        for m in re.findall(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", output)
    ]
    if results:
        passed: int = sum(r[0] for r in results)
        failed: int = sum(r[1] for r in results)
        ignored: int = sum(r[2] for r in results)
        return f"{passed} passed, {failed} failed" + (f", {ignored} ignored" if ignored else "")
    ran: re.Match[str] | None = re.search(r"Ran (\d+) tests?", output)
    return f"{ran.group(1)} tests" if ran else ""


def failures(output: str) -> list[str]:
    """The lines worth reading first when a step fails."""
    named: list[str] = re.findall(r"^test (\S+) \.\.\. FAILED", output, re.M)
    if named:
        return [f"failed: {name}" for name in named[:20]]
    errors: list[str] = [
        line for line in output.splitlines() if re.match(r"^(error|warning)(\[\w+\])?:|^Diff in|^FAIL", line)
    ]
    return errors[:20] or output.splitlines()[-15:]


def run(step: Step) -> bool:
    LOGS.mkdir(parents=True, exist_ok=True)
    started: float = time.monotonic()
    done: subprocess.CompletedProcess[str] = subprocess.run(
        step.command, cwd=ROOT, env={**os.environ, **step.env}, capture_output=True, encoding="utf-8", errors="replace",
    )
    output: str = done.stdout + done.stderr
    (LOGS / f"{step.name}.log").write_text(output, encoding="utf-8", newline="\n")
    seconds: float = time.monotonic() - started
    took: str = f"{seconds / 60:.1f} min" if seconds >= 120 else f"{seconds:.0f} s"
    said: str = summary(step, output)
    if done.returncode == 0:
        print(f"ok    {step.name:<15} {took:>8}  {said}")
        return True
    print(f"FAIL  {step.name:<15} {took:>8}  {said}  (log target/check/{step.name}.log)")
    for line in failures(output):
        print(f"      {line}")
    return False


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    if argv == ["--unseen-by-loom"]:
        found: list[str] = unseen_by_loom()
        print("\n".join(found))
        return 1 if found else 0
    names: list[str] = QUICK
    args: list[str] = list(argv)
    if args and args[0] in ("quick", "full"):
        names = QUICK if args.pop(0) == "quick" else [s.name for s in STEPS]
    if len(args) == 2 and args[0] == "--only":
        names = args[1].split(",")
    elif args:
        print(__doc__, file=sys.stderr)
        return 2
    unknown: list[str] = [n for n in names if n not in {s.name for s in STEPS}]
    if unknown:
        print(f"unknown steps: {', '.join(unknown)}\n{__doc__}", file=sys.stderr)
        return 2
    if "tools" in names and shutil.which("mypy"):
        STEPS.append(Step("mypy", ["mypy", "--strict", *PYTHON],
                          {"MYPYPATH": "tools:research/profiling"}))
        names = [*names, "mypy"]
    # Its tsconfig is strict and emits nothing; the installed packages carry the types it checks against.
    tsc: str | None = shutil.which("tsc", path=str(SOLID / "node_modules/.bin"))
    if "tools" in names and tsc is not None:
        STEPS.append(Step("solid", [tsc, "-p", str(SOLID)]))
        STEPS.append(Step("solid-cases", ["node", str(SOLID / "src/main.ts"), "--check"]))
        names = [*names, "solid", "solid-cases"]
    ok: bool = True
    for step in STEPS:
        if step.name in names:
            ok = run(step) and ok
    return 0 if ok else 1


if __name__ == "__main__":
    if hasattr(signal, "SIGPIPE"):
        signal.signal(signal.SIGPIPE, signal.SIG_DFL)  # `| head` ends the output quietly
    sys.exit(main(sys.argv[1:]))
