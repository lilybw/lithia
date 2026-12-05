#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Per-iteration cycle estimates, cache misses, mispredictions, locked instructions and allocation sites.

  deep_cost.py BINARY OUTDIR --json PATH CASE...

Reads deep_run.py's files in OUTDIR: callgrind with cache and branch simulation and per-instruction
counts, and DHAT. Every figure is (long - short) / their difference, one iteration's. Estimated cycles
follow callgrind's own estimate, Ir + 10 × (L1 misses + mispredicted branches) + 100 × last-level
misses, plus 20 per locked instruction (an uncontended atomic read-modify-write on x86), counted in
BINARY's own code only: libc's are left out. Phases and kinds are callgrind_cost.py's.
"""

import json
import re
import subprocess
import sys
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from callgrind_cost import FILE_PHASES, KINDS, first_match, phase_shares, shorten  # noqa: E402

COUNTS: dict[str, tuple[int, int]] = {"create": (5, 25), "store-create": (5, 25)}
DEFAULT: tuple[int, int] = (10, 110)
# Derived events per site, from callgrind's columns.
DERIVED: list[str] = ["Ir", "l1_misses", "last_level", "mispredicted", "locked", "CEst"]
# Frames an allocation passes through before reaching the code that asked for it.
ALLOC_FRAMES: str = (r"alloc::|__rust_|__rdl_|malloc|calloc|realloc|<alloc::|core::ptr::|smallvec::|hashbrown::"
                     r"|RawVec|<\[.*\]>::to_vec|::clone$|Arc<.*>::new|Box<.*>::new|::with_capacity|::reserve|::push"
                     r"|::extend|::from_iter|::collect|::insert|::to_owned|::new_uninit|try_reserve|grow_")


@dataclass
class Costs:
    """Derived event totals by (file, function) and call edge, and executions by instruction address."""
    by_site: dict[tuple[str, str], list[float]] = field(default_factory=lambda: defaultdict(lambda: [0.0] * 6))
    calls: dict[tuple[str, str], float] = field(default_factory=lambda: defaultdict(float))
    by_address: dict[int, int] = field(default_factory=lambda: defaultdict(int))
    function_at: dict[int, tuple[str, str]] = field(default_factory=dict)
    objects: dict[int, str] = field(default_factory=dict)


def derived(events: list[str], values: list[int]) -> list[float]:
    """Ir, L1 misses, last-level misses, mispredictions, 0 locked and the estimate without locks."""
    row: dict[str, int] = dict(zip(events, values))
    l1: int = row.get("I1mr", 0) + row.get("D1mr", 0) + row.get("D1mw", 0)
    ll: int = row.get("ILmr", 0) + row.get("DLmr", 0) + row.get("DLmw", 0)
    bm: int = row.get("Bcm", 0) + row.get("Bim", 0)
    ir: int = row.get("Ir", 0)
    return [float(ir), float(l1), float(ll), float(bm), 0.0, float(ir + 10 * (l1 + bm) + 100 * ll)]


def parse(path: Path) -> Costs:
    """Reads a callgrind file with `positions: instr line` and the cache and branch events."""
    costs: Costs = Costs()
    events: list[str] = []
    files: dict[str, str] = {}
    functions: dict[str, str] = {}
    objects: dict[str, str] = {}
    current_file: str = ""
    current_fn: str = ""
    current_ob: str = ""
    callee: str = ""
    call_next: bool = False
    address: int = 0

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
            head: str = line[0]
            if head.isdigit() or head in "+-*":
                parts: list[str] = line.split()
                position: str = parts[0]
                if position.startswith("0x"):
                    address = int(position, 16)
                elif position[0] in "+-":
                    address += int(position)
                values: list[int] = [int(v) for v in parts[2:]]
                values += [0] * (len(events) - len(values))
                row: list[float] = derived(events, values)
                if call_next:
                    costs.calls[(current_fn, callee)] += row[5]
                    call_next = False
                else:
                    site: list[float] = costs.by_site[(current_file, current_fn)]
                    for i, amount in enumerate(row):
                        site[i] += amount
                    costs.by_address[address] += values[0]
                    costs.function_at[address] = (current_file, current_fn)
                    costs.objects[address] = current_ob
                continue
            key, _, value = line.partition("=")
            if line.startswith("events:"):
                events = line.split()[1:]
            elif key in ("fl", "fi", "fe"):
                current_file = shorten(named(files, value))
            elif key in ("cfi", "cfl"):
                named(files, value)
            elif key == "ob":
                current_ob = named(objects, value)
            elif key == "cob":
                named(objects, value)
            elif key == "fn":
                current_fn = named(functions, value)
            elif key == "cfn":
                callee = named(functions, value)
            elif key == "calls":
                call_next = True
    return costs


def locked_addresses(binary: Path) -> set[int]:
    """Addresses of locked instructions in `binary`: a lock prefix, or xchg with memory."""
    found: set[int] = set()
    dump: subprocess.Popen[str] = subprocess.Popen(["objdump", "-d", "--no-show-raw-insn", str(binary)],
                                                    stdout=subprocess.PIPE, encoding="utf-8", errors="replace")
    assert dump.stdout is not None
    pattern: re.Pattern[str] = re.compile(r"^\s*([0-9a-f]+):\s+(lock\b|xchg\b[^\n]*\()")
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
    raise ValueError(f"no symbol {name}")


def add_locks(costs: Costs, binary: Path, locked: set[int], load: int) -> None:
    """Counts locked instructions executed in `binary`'s code into each site's locked and estimate."""
    for address, count in costs.by_address.items():
        if costs.objects.get(address, "").endswith(binary.name) and address - load in locked:
            site: list[float] = costs.by_site[costs.function_at[address]]
            site[4] += count
            site[5] += 20 * count


def load_offset(costs: Costs, binary: Path) -> int:
    """Where valgrind loaded `binary`: `main`'s lowest executed address against its symbol."""
    lowest: int = min(a for a, (_, fn) in costs.function_at.items() if fn == "main"
                      and costs.objects.get(a, "").endswith(binary.name))
    return lowest - symbol(binary, "main")


@dataclass
class Allocations:
    blocks: dict[str, float] = field(default_factory=lambda: defaultdict(float))
    bytes: dict[str, float] = field(default_factory=lambda: defaultdict(float))


def allocation_sites(path: Path) -> tuple[dict[str, int], dict[str, int]]:
    """Blocks and bytes by the first named lithia function on the stack and its line, from a DHAT file."""
    document: dict[str, object] = json.loads(path.read_text(encoding="utf-8"))
    frames: list[str] = document["ftbl"]  # type: ignore[assignment]
    blocks: dict[str, int] = defaultdict(int)
    sizes: dict[str, int] = defaultdict(int)
    for pp in document["pps"]:  # type: ignore[attr-defined]
        site: str = "outside lithia"
        for index in pp["fs"]:
            found: re.Match[str] | None = re.match(r"^0x[0-9A-Fa-f]+: (.*?)(?: \(([^()]*)\))?$", frames[index])
            if found is None:
                continue
            name: str = found.group(1)
            if "lithia" in name and not re.search(ALLOC_FRAMES, name):
                site = f"{name} ({found.group(2) or '?'})"
                break
        blocks[site] += int(pp["tbk"])
        sizes[site] += int(pp["tb"])
    return blocks, sizes


def per_case(binary: Path, out: Path, case: str, locked: set[int]) -> dict[str, object]:
    short_n, long_n = COUNTS.get(case, DEFAULT)
    per: int = long_n - short_n
    long: Costs = parse(out / f"{case}-{long_n}.cg")
    short: Costs = parse(out / f"{case}-{short_n}.cg")
    for costs in (long, short):
        add_locks(costs, binary, locked, load_offset(costs, binary))
    sites: dict[tuple[str, str], list[float]] = {}
    for key in set(long.by_site) | set(short.by_site):
        a: list[float] = long.by_site.get(key, [0.0] * 6)
        b: list[float] = short.by_site.get(key, [0.0] * 6)
        sites[key] = [(x - y) / per for x, y in zip(a, b)]
    calls: dict[tuple[str, str], float] = {k: (long.calls.get(k, 0.0) - short.calls.get(k, 0.0)) / per
                                           for k in set(long.calls) | set(short.calls)}
    functions: set[str] = {fn for _, fn in sites} | {f for pair in calls for f in pair}
    shares: dict[str, dict[str, float]] = phase_shares(functions, calls)
    totals: list[float] = [sum(v[i] for v in sites.values()) for i in range(6)]
    phases: dict[str, list[float]] = defaultdict(lambda: [0.0] * 6)
    kinds: dict[str, list[float]] = defaultdict(lambda: [0.0] * 6)
    by_function: dict[str, list[float]] = defaultdict(lambda: [0.0] * 6)
    for (file, function), values in sites.items():
        kind: str = first_match(KINDS, f"{file}:{function}") or "other"
        by_file: str | None = first_match(FILE_PHASES, file)
        mixture: dict[str, float] = {by_file: 1.0} if by_file is not None else shares.get(function, {"unattributed": 1.0})
        for i, value in enumerate(values):
            kinds[kind][i] += value
            by_function[function][i] += value
            for phase, share in mixture.items():
                phases[phase][i] += value * share
    blocks_long, bytes_long = allocation_sites(out / f"{case}-{long_n}.dhat")
    blocks_short, bytes_short = allocation_sites(out / f"{case}-{short_n}.dhat")
    allocations: dict[str, list[float]] = {
        site: [(blocks_long.get(site, 0) - blocks_short.get(site, 0)) / per,
               (bytes_long.get(site, 0) - bytes_short.get(site, 0)) / per]
        for site in set(blocks_long) | set(blocks_short)}
    keep: float = totals[5] * 0.002
    return {
        "events": DERIVED, "totals": totals,
        "phases": dict(phases), "kinds": dict(kinds),
        "functions": {f: v for f, v in by_function.items() if abs(v[5]) >= keep},
        "allocations": {s: v for s, v in allocations.items() if abs(v[0]) >= 0.05},
    }


def main(argv: list[str]) -> int:
    if "--json" not in argv:
        sys.exit(__doc__)
    at: int = argv.index("--json")
    target: Path = Path(argv[at + 1])
    argv = argv[:at] + argv[at + 2:]
    binary: Path = Path(argv[0])
    out: Path = Path(argv[1])
    locked: set[int] = locked_addresses(binary)
    document: dict[str, object] = {}
    for case in argv[2:]:
        document[case] = per_case(binary, out, case, locked)
        totals: list[float] = document[case]["totals"]  # type: ignore[index]
        print(f"{case:18} Ir {totals[0]:12,.0f}  L1 {totals[1]:9,.0f}  last-level {totals[2]:7,.0f}  mispredicted {totals[3]:8,.0f}"
              f"  locked {totals[4]:7,.0f}  CEst {totals[5]:12,.0f}", flush=True)
    target.write_text(json.dumps(document, indent=1) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
