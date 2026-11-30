#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Counts executions of locked instructions (lock-prefixed or xchg) per iteration under callgrind.

  locked.py count BINARY --case CASE [--short 10 --long 110] [--attribute] [--top N] [--json OUT]

Runs the harness under callgrind with --dump-instr=yes for SHORT and LONG fixed iterations on one
CPU, sums the executions of every lock-prefixed or xchg instruction objdump finds in the binary
itself, and reports (LONG - SHORT) / (LONG - SHORT iterations). With --attribute, each locked
address is named by addr2line's inline chain (needs line tables).
"""

import json
import re
import subprocess
import sys
import tempfile
from collections import defaultdict
from pathlib import Path


def locked_addresses(binary: Path) -> set[int]:
    """Addresses of lock-prefixed and xchg instructions in the binary's text."""
    found: set[int] = set()
    dump: subprocess.Popen[str] = subprocess.Popen(
        ["objdump", "-d", "--no-show-raw-insn", str(binary)], stdout=subprocess.PIPE, encoding="utf-8"
    )
    assert dump.stdout is not None
    pattern: re.Pattern[str] = re.compile(r"^\s*([0-9a-f]+):\s+(lock\b|xchg\b)")
    for line in dump.stdout:
        match: re.Match[str] | None = pattern.match(line)
        if match is not None:
            found.add(int(match.group(1), 16))
    dump.wait()
    return found


def instruction_costs(path: Path, binary: Path) -> dict[int, int]:
    """Self cost (Ir) per instruction address of `binary`'s own object in a callgrind file with
    `positions: instr`; other objects (libc, libm, ld.so) have addresses of their own."""
    costs: dict[int, int] = defaultdict(int)
    last: int = 0
    call_next: bool = False
    objects: dict[str, str] = {}
    current: str = ""
    target: str = str(binary.resolve())
    with path.open(encoding="utf-8", errors="replace") as lines:
        for raw in lines:
            line: str = raw.rstrip("\n")
            if not line:
                continue
            if line.startswith(("ob=", "cob=")):
                # Names are compressed once, on whichever of the two lines first mentions them.
                key, _, value = line.partition("=")
                found: re.Match[str] | None = re.match(r"\((\d+)\)(?: (.*))?$", value)
                name: str = value
                if found is not None:
                    if found.group(2) is not None:
                        objects[found.group(1)] = found.group(2)
                    name = objects.get(found.group(1), "")
                if key == "ob":
                    current = name
                continue
            head: str = line[0]
            if head.isdigit() or head in "+-*":
                parts: list[str] = line.split()
                token: str = parts[0]
                if token.startswith("0x"):
                    last = int(token, 16)
                elif token.startswith("+"):
                    last += int(token[1:], 16) if token[1:].startswith("0x") else int(token[1:])
                elif token.startswith("-"):
                    last -= int(token[1:], 16) if token[1:].startswith("0x") else int(token[1:])
                elif token == "*":
                    pass
                else:
                    last = int(token, 16) if token.startswith("0x") else int(token)
                cost: int = int(parts[1]) if len(parts) > 1 else 0
                if call_next:
                    call_next = False
                elif current == target:
                    costs[last] += cost
                continue
            if line.startswith("calls="):
                call_next = True
    return costs


def run(binary: Path, case: str, iterations: int, scratch: Path) -> dict[int, int]:
    out: Path = scratch / f"cg-{iterations}.out"
    done: subprocess.CompletedProcess[str] = subprocess.run(
        ["valgrind", "--tool=callgrind", "--dump-instr=yes", "--dump-line=no", f"--callgrind-out-file={out}",
         str(binary), "--only", "lithia", "--case", case, "--fixed", str(iterations), "--cpus", "1",
         "--out", str(scratch)],
        capture_output=True, encoding="utf-8")
    if done.returncode != 0:
        sys.exit(f"callgrind failed:\n{done.stderr[-2000:]}")
    return instruction_costs(out, binary)


def attribute(binary: Path, addresses: list[int]) -> dict[int, str]:
    """addr2line's inline chain for each address, innermost first, as `fn@file:line` joined by ' < '."""
    if not addresses:
        return {}
    done: subprocess.CompletedProcess[str] = subprocess.run(
        ["addr2line", "-f", "-i", "-C", "-a", "-e", str(binary), *[hex(a) for a in addresses]],
        capture_output=True, encoding="utf-8", check=True)
    names: dict[int, str] = {}
    current: int = -1
    chain: list[str] = []
    lines: list[str] = done.stdout.splitlines()
    index: int = 0
    while index < len(lines):
        line: str = lines[index]
        if line.startswith("0x"):
            if current >= 0:
                names[current] = " < ".join(chain)
            current = int(line, 16)
            chain = []
            index += 1
            continue
        function: str = re.sub(r"<[^<>]*>", "", line)
        function = re.sub(r"<[^<>]*>", "", function)
        location: str = lines[index + 1] if index + 1 < len(lines) else "?"
        location = re.sub(r"^.*/(crates|library|src|registry/src/[^/]+)/", "", location)
        chain.append(f"{function.split('::')[-2:] and '::'.join(function.split('::')[-2:])}@{location}")
        index += 2
    if current >= 0:
        names[current] = " < ".join(chain)
    return names


def main(argv: list[str]) -> int:
    binary: Path = Path(argv[1])
    case: str = argv[argv.index("--case") + 1]
    short: int = int(argv[argv.index("--short") + 1]) if "--short" in argv else 10
    long: int = int(argv[argv.index("--long") + 1]) if "--long" in argv else 110
    top: int = int(argv[argv.index("--top") + 1]) if "--top" in argv else 60
    locked: set[int] = locked_addresses(binary)
    with tempfile.TemporaryDirectory() as directory:
        scratch: Path = Path(directory)
        long_costs: dict[int, int] = run(binary, case, long, scratch)
        short_costs: dict[int, int] = run(binary, case, short, scratch)
    per: int = long - short
    total_long: int = sum(long_costs.values())
    total_short: int = sum(short_costs.values())
    rows: dict[int, float] = {}
    for address in locked:
        delta: int = long_costs.get(address, 0) - short_costs.get(address, 0)
        if delta:
            rows[address] = delta / per
    total: float = sum(rows.values())
    print(f"{case}: instructions {(total_long - total_short) / per:,.1f}, locked {total:.1f} per iteration")
    result: dict[str, object] = {"case": case, "instructions": (total_long - total_short) / per, "locked": total}
    if "--attribute" in argv:
        names: dict[int, str] = attribute(binary, sorted(rows))
        grouped: dict[str, float] = defaultdict(float)
        for address, count in rows.items():
            grouped[names.get(address, hex(address))] += count
        ordered: list[tuple[str, float]] = sorted(grouped.items(), key=lambda item: -item[1])
        for name, count in ordered[:top]:
            print(f"{count:9.2f}  {name}")
        result["by_site"] = dict(ordered)
        full: subprocess.CompletedProcess[str] = subprocess.run(
            ["addr2line", "-f", "-C", "-a", "-e", str(binary), *[hex(a) for a in sorted(rows)]],
            capture_output=True, encoding="utf-8", check=True)
        triples: list[str] = full.stdout.splitlines()
        outer: dict[int, str] = {int(triples[i], 16): triples[i + 1] for i in range(0, len(triples) - 2, 3)}
        result["by_address"] = {hex(a): [rows[a], outer.get(a, "?"), names.get(a, "?")] for a in sorted(rows)}
    if "--json" in argv:
        Path(argv[argv.index("--json") + 1]).write_text(json.dumps(result, indent=1) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
