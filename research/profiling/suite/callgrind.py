# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Instructions, simulated cache misses, mispredicted branches and locked instructions, by phase and function.

Each case runs under callgrind at one CPU and two fixed counts; one iteration is their difference.
Phases follow the call graph: a function a rule in `config.PHASES` names takes that phase, any other
shares its cost among its callers' phases by what each call cost, and code inlined from a file in
`config.FILE_PHASES` takes that file's phase. Locked instructions (a `lock` prefix, or `xchg` with
memory) are counted in the harness binary's own code; libc's are left out.
"""

import re
import subprocess
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

from .build import held
from .config import FILE_PHASES, KINDS, PHASES, SHORTEN, counts

# Per site: instructions, L1 misses, last-level misses, mispredicted branches, locked instructions.
EVENTS: list[str] = ["instructions", "l1_misses", "last_level_misses", "mispredicted", "locked"]
TOOL: list[str] = ["valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes", "--dump-instr=yes"]


def run(binary: Path, case: str, out: Path, lock: Path | None) -> None:
    """Writes OUT/<case>-<n>.cg for the short and the long count, unless already there."""
    for n in counts(case):
        target: Path = out / f"{case}-{n}.cg"
        if target.exists():
            continue
        with held(lock):
            done: subprocess.CompletedProcess[str] = subprocess.run(
                TOOL + [f"--callgrind-out-file={target}", str(binary), "--only", "lithia", "--cpus", "1",
                        "--case", case, "--fixed", str(n), "--out", str(out / "results")],
                capture_output=True, encoding="utf-8")
        if done.returncode != 0:
            target.unlink(missing_ok=True)
            raise RuntimeError(f"callgrind failed on {case}:\n{done.stderr[-1500:]}")


def shorten(path: str) -> str:
    for pattern, replacement in SHORTEN:
        path = re.sub(pattern, replacement, path)
    return path


def first_match(rules: list[tuple[str, str]], text: str) -> str | None:
    for name, pattern in rules:
        if re.search(pattern, text):
            return name
    return None


@dataclass
class Costs:
    """One callgrind file: events by (file, function), call costs by edge, executions by address."""
    sites: dict[tuple[str, str], list[float]] = field(default_factory=lambda: defaultdict(lambda: [0.0] * 5))
    calls: dict[tuple[str, str], float] = field(default_factory=lambda: defaultdict(float))
    executed: dict[int, int] = field(default_factory=lambda: defaultdict(int))
    site_at: dict[int, tuple[str, str]] = field(default_factory=dict)
    object_at: dict[int, str] = field(default_factory=dict)


def events_of(names: list[str], values: list[int]) -> list[float]:
    row: dict[str, int] = dict(zip(names, values))
    return [float(row.get("Ir", 0)),
            float(row.get("I1mr", 0) + row.get("D1mr", 0) + row.get("D1mw", 0)),
            float(row.get("ILmr", 0) + row.get("DLmr", 0) + row.get("DLmw", 0)),
            float(row.get("Bcm", 0) + row.get("Bim", 0)),
            0.0]


def parse(path: Path) -> Costs:
    """Reads a callgrind file written with `--dump-instr=yes` (`positions: instr line`)."""
    costs: Costs = Costs()
    names: list[str] = []
    tables: dict[str, dict[str, str]] = {"fl": {}, "fn": {}, "ob": {}}
    current: dict[str, str] = {"fl": "", "fn": "", "ob": ""}
    own_file: str = ""
    callee: str = ""
    call_next: bool = False
    address: int = 0
    kinds: dict[str, str] = {"fl": "fl", "fi": "fl", "fe": "fl", "cfi": "fl", "cfl": "fl", "fn": "fn", "cfn": "fn",
                             "ob": "ob", "cob": "ob"}

    def named(table: dict[str, str], token: str) -> str:
        found: re.Match[str] | None = re.match(r"\((\d+)\)(?: (.*))?$", token)
        if found is None:
            return token
        if found.group(2) is not None:
            table[found.group(1)] = found.group(2)
        return table.get(found.group(1), token)

    with path.open(encoding="utf-8", errors="replace") as lines:
        for raw in lines:
            line: str = raw.rstrip("\n")
            if not line:
                continue
            if line[0].isdigit() or line[0] in "+-*":
                parts: list[str] = line.split()
                position: str = parts[0]
                if position.startswith("0x"):
                    address = int(position, 16)
                elif position[0] in "+-":
                    address += int(position)
                values: list[int] = [int(v) for v in parts[2:]]
                row: list[float] = events_of(names, values)
                if call_next:
                    costs.calls[(current["fn"], callee)] += row[0]
                    call_next = False
                else:
                    site: list[float] = costs.sites[(current["fl"], current["fn"])]
                    for i, amount in enumerate(row):
                        site[i] += amount
                    costs.executed[address] += int(row[0])
                    costs.site_at[address] = (current["fl"], current["fn"])
                    costs.object_at[address] = current["ob"]
                continue
            if line.startswith("events:"):
                names = line.split()[1:]
                continue
            key, _, value = line.partition("=")
            kind: str | None = kinds.get(key)
            if kind is None:
                if key == "calls":
                    call_next = True
                continue
            resolved: str = named(tables[kind], value)
            if key == "fl":
                own_file = current["fl"] = shorten(resolved)
            elif key in ("fi", "fe"):
                current["fl"] = shorten(resolved)
            elif key == "fn":
                current["fn"] = resolved
                current["fl"] = own_file
            elif key == "ob":
                current["ob"] = resolved
            elif key == "cfn":
                callee = resolved
    return costs


def locked_addresses(binary: Path) -> set[int]:
    """Addresses of locked instructions in `binary`: a `lock` prefix, or `xchg` with memory."""
    found: set[int] = set()
    dump: subprocess.Popen[str] = subprocess.Popen(["objdump", "-d", "--no-show-raw-insn", str(binary)],
                                                    stdout=subprocess.PIPE, encoding="utf-8", errors="replace")
    assert dump.stdout is not None
    pattern: re.Pattern[str] = re.compile(r"^\s*([0-9a-f]+):\s+(?:lock\b|xchg\b[^\n]*\()")
    for line in dump.stdout:
        hit: re.Match[str] | None = pattern.match(line)
        if hit is not None:
            found.add(int(hit.group(1), 16))
    dump.wait()
    return found


def symbol(binary: Path, name: str) -> int:
    listing: str = subprocess.run(["nm", str(binary)], capture_output=True, encoding="utf-8").stdout
    for line in listing.splitlines():
        parts: list[str] = line.split()
        if len(parts) == 3 and parts[2] == name:
            return int(parts[0], 16)
    raise ValueError(f"no symbol {name} in {binary}")


def count_locks(costs: Costs, binary: Path, locked: set[int]) -> None:
    """Adds the locked instructions executed in `binary`'s code to each site."""
    own: list[int] = [a for a, ob in costs.object_at.items() if ob.endswith(binary.name)]
    starts: list[int] = [a for a in own if costs.site_at[a][1] == "main"]
    if not starts:
        return
    load: int = min(starts) - symbol(binary, "main")
    for address in own:
        if address - load in locked:
            costs.sites[costs.site_at[address]][4] += costs.executed[address]


def phase_shares(functions: set[str], calls: dict[tuple[str, str], float]) -> dict[str, dict[str, float]]:
    """Each function's phase mix: its own phase if a rule names it, else its callers' mixes by call cost."""
    named: dict[str, str | None] = {function: first_match(PHASES, function) for function in functions}
    callers: dict[str, list[tuple[str, float]]] = defaultdict(list)
    for (caller, callee), cost in calls.items():
        if caller != callee and cost > 0:
            callers[callee].append((caller, cost))
    shares: dict[str, dict[str, float]] = {}

    def mix(function: str, seen: frozenset[str]) -> dict[str, float]:
        if function in shares:
            return shares[function]
        own: str | None = named.get(function)
        if own is not None:
            shares[function] = {own: 1.0}
            return shares[function]
        inbound: list[tuple[str, float]] = [(c, w) for c, w in callers.get(function, []) if c not in seen]
        weight: float = sum(w for _, w in inbound)
        result: dict[str, float] = defaultdict(float)
        if weight <= 0:
            result["unattributed"] = 1.0
        else:
            for caller, w in inbound:
                for phase, share in mix(caller, seen | {function}).items():
                    result[phase] += share * w / weight
        if not seen:
            shares[function] = dict(result)
        return dict(result)

    for function in functions:
        mix(function, frozenset())
    return shares


def per_iteration(binary: Path, out: Path, case: str, locked: set[int]) -> dict[str, object]:
    """One iteration of `case`: totals, and each event by phase, by kind and by function."""
    short_n, long_n = counts(case)
    per: int = long_n - short_n
    long: Costs = parse(out / f"{case}-{long_n}.cg")
    short: Costs = parse(out / f"{case}-{short_n}.cg")
    count_locks(long, binary, locked)
    count_locks(short, binary, locked)
    sites: dict[tuple[str, str], list[float]] = {}
    for key in set(long.sites) | set(short.sites):
        a: list[float] = long.sites.get(key, [0.0] * 5)
        b: list[float] = short.sites.get(key, [0.0] * 5)
        sites[key] = [(x - y) / per for x, y in zip(a, b)]
    calls: dict[tuple[str, str], float] = {k: (long.calls.get(k, 0.0) - short.calls.get(k, 0.0)) / per
                                           for k in set(long.calls) | set(short.calls)}
    shares: dict[str, dict[str, float]] = phase_shares({fn for _, fn in sites} | {f for pair in calls for f in pair},
                                                       calls)
    totals: list[float] = [sum(v[i] for v in sites.values()) for i in range(5)]
    phases: dict[str, list[float]] = defaultdict(lambda: [0.0] * 5)
    kinds: dict[str, list[float]] = defaultdict(lambda: [0.0] * 5)
    functions: dict[str, list[float]] = defaultdict(lambda: [0.0] * 5)
    for (file, function), values in sites.items():
        kind: str = first_match(KINDS, f"{file}:{function}") or "other"
        by_file: str | None = first_match(FILE_PHASES, file)
        mixture: dict[str, float] = {by_file: 1.0} if by_file is not None else shares.get(function, {"unattributed": 1.0})
        for i, value in enumerate(values):
            kinds[kind][i] += value
            functions[function][i] += value
            for phase, share in mixture.items():
                phases[phase][i] += value * share
    keep: float = abs(totals[0]) * 0.001
    return {
        "totals": dict(zip(EVENTS, totals)),
        "phases": {p: dict(zip(EVENTS, v)) for p, v in phases.items()},
        "kinds": {k: dict(zip(EVENTS, v)) for k, v in kinds.items()},
        "functions": {f: dict(zip(EVENTS, v)) for f, v in functions.items() if abs(v[0]) >= keep or abs(v[4]) >= 1},
    }
