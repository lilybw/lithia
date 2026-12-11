#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Attributes callgrind's instruction counts to phases, functions and source files, per iteration.

  callgrind_cost.py LONG.out SHORT.out --per N [--top K] [--json PATH] [--inclusive REGEX]
                    [--callers REGEX] [--callees REGEX] [--phase-detail PHASE] [--count REGEX]

LONG and SHORT are callgrind profiles of one case run with two `--fixed` counts N apart; every cost
printed is (LONG - SHORT) / N, one iteration's, with set-up and tear-down cancelled out.

Phases follow the call graph: a function named in `PHASES` takes its own phase, and any other
function shares out its exclusive cost among its callers' phases in proportion to what each call
cost, so the allocator, memcpy and drop glue count towards the step that called them. Code inlined
from a lithia file in `FILE_PHASES` takes that file's phase instead. Kinds classify each
instruction by the source it came from: the allocator, atomics, locks, collections and so on.
"""

import json
import re
import sys
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

# Shortens paths so tables stay readable.
SHORTEN: list[tuple[str, str]] = [
    (r"^/.+?/crates/(?=(lithia|macro|compare)/)", ""),
    (r"^/root/\.cargo/registry/src/index\.crates\.io-[0-9a-f]+/", ""),
    (r"^/rustc/[0-9a-f]+/library/", "std:"),
    (r"^\./", "libc:"),
]

# Phases by function name, tried in order; the first match wins. Helpers several steps call
# (subscriber lists, writer sets, release records) are left out, so they follow their callers.
PHASES: list[tuple[str, str]] = [
    ("harness", r"^lithia_compare::|lithia_compare::lithia::run::\{closure"),
    ("diagnostics", r"lithia::diag::|RateWindow"),
    ("outputs: emit and land", r"lithia::graph::outputs::|OutputCell|Node<.*?>>::land_item|Node<.*?>>::publish_host"),
    ("ports", r"lithia::graph::ports::|lithia::access::|PortVersions|PortSet|Ports>::(tell|stamp_for|boxed)|Told>::changed"
              r"|lithia_compare::lithia::differs"),
    ("lifetime and support", r"lithia::lifetime::|take_generation|KeyedSet>::(merge|drain_into)|wake_gated|link::standing"
                             r"|Lineage|lineage|drop_glue::<lithia::handles::|DropBatch"),
    ("epoch tokens", r"lithia::graph::epoch::Tokens|<lithia::graph::epoch::Epoch>::(close|open|sub)|fast_path::close_later"
                     r"|SmallVec<\[\(alloc::sync::Arc<lithia::graph::epoch::Epoch>, u32\); 2\]>"),
    ("flush and scope wait", r"lithia::api::flush|Scope>::wait_settled|wait_subtree|tokio::sync::notify"),
    ("write: delivery and framing walk", r"handles::SourceNode<.*>>::(set|modify|try_modify|update)|Node<.*?>>::write|deliver::deliver_outside|deliver::deliver$"
                                         r"|deliver::deliver_into|propagate::frame|Sched>::open_entry|deliver::deliver_framed|frame_child"
                                         r"|wave_under_way|chain_root|written_children|upgrade_nodes|upgrade_sorted"),
    ("value storage and equality", r"Node<.*?>>::publish|Node<.*?>>::commit|Displaced|arc_swap|read_or_panic|Readable|ArcCell|stamp_version"),
    ("run end", r"lifecycle::finalize|lifecycle::end_first_poll|lifecycle::end_poll"),
    ("run start", r"lifecycle::start_run|lifecycle::begin_run|Entries>::take_where"),
    ("releases and decide", r"propagate::release_children|propagate::decide|propagate::settle|propagate::evaluate"
                            r"|propagate::join_run|parents_changed_since|address_releases|release_or_fold|deliver_children|entry_carry|carry_published"),
    ("delivery after a poll", r"lifecycle::after_poll"),
    ("gathered work (Work)", r"protocol::work::|lithia::protocol::work::Work|drop_glue::<lithia::protocol::work"),
    ("fast path and run tasks", r"exec::fast_path::|AnyNode>::run_here|AnyNode>::spawn_run|RunFuture<.*?>>::new"
                                r"|drop_glue::<lithia::run::future::RunFuture"),
    ("run poll scaffolding", r"RunFuture<.*?> as core::future::future::Future>::poll|lithia::context::|RunFuture<.*?>>::prepare"
                             r"|drop_glue::<lithia::run::future::RunState|lithia::run::control"),
    ("tokio", r"tokio::|<tokio::"),
]

# Phases by the lithia file that inlined code came from, which win over the function's phase.
FILE_PHASES: list[tuple[str, str]] = [
    ("epoch tokens", r"^lithia/src/graph/epoch\.rs"),
    ("ports", r"^lithia/src/(graph|access)/ports\.rs"),
    ("outputs: emit and land", r"^lithia/src/graph/outputs\.rs"),
    ("lifetime and support", r"^lithia/src/lifetime/"),
    ("diagnostics", r"^lithia/src/diag"),
]

# Kinds by "file:function" of the site, tried in order.
KINDS: list[tuple[str, str]] = [
    ("allocator", r"^libc:malloc/|:__rdl_|:__rust_(alloc|dealloc|realloc)|^std:alloc/src/alloc\.rs|^std:std/src/sys/alloc/"),
    ("memcpy", r"^libc:string/"),
    ("kernel and libc", r"^libc:|^\?\?\?:"),
    ("atomics and Arc counts", r"^std:core/src/sync/atomic\.rs|^std:alloc/src/sync\.rs"),
    ("locks and once cells", r"^parking_lot|^lock_api|^std:std/src/sys/sync/|^std:std/src/sync/|^lithia/src/sync\.rs"),
    ("thread-locals", r"thread_local|^std:std/src/thread/local\.rs"),
    ("collections and moves", r"^smallvec|^std:alloc/src/(vec|collections|raw_vec|boxed|slice)|^std:core/src/(ptr|mem|slice|iter|option|result|cell|cmp|num)"),
    ("tokio code", r"^tokio"),
    ("lithia code", r"^lithia/"),
    ("harness code", r"^compare/"),
]


@dataclass
class Profile:
    """Instruction counts from one callgrind file."""
    total: int = 0
    by_site: dict[tuple[str, str], int] = field(default_factory=lambda: defaultdict(int))
    calls: dict[tuple[str, str], int] = field(default_factory=lambda: defaultdict(int))
    counts: dict[tuple[str, str], int] = field(default_factory=lambda: defaultdict(int))


def shorten(path: str) -> str:
    for pattern, replacement in SHORTEN:
        path = re.sub(pattern, replacement, path)
    return path


def parse(path: Path) -> Profile:
    """Reads a callgrind file with `positions: line` and the one event Ir."""
    profile: Profile = Profile()
    files: dict[str, str] = {}
    functions: dict[str, str] = {}
    current_file: str = ""
    current_fn: str = ""
    callee: str = ""
    call_next: bool = False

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
                cost: int = int(parts[1]) if len(parts) > 1 else 0
                if call_next:
                    profile.calls[(current_fn, callee)] += cost
                    call_next = False
                else:
                    profile.by_site[(current_file, current_fn)] += cost
                    profile.total += cost
                continue
            key, _, value = line.partition("=")
            if key in ("fl", "fi", "fe"):
                current_file = shorten(named(files, value))
            elif key in ("cfi", "cfl"):
                named(files, value)
            elif key == "fn":
                current_fn = named(functions, value)
            elif key == "cfn":
                callee = named(functions, value)
            elif key == "calls":
                call_next = True
                profile.counts[(current_fn, callee)] += int(value.split()[0])
    return profile


def per_iteration(long: dict[tuple[str, str], int], short: dict[tuple[str, str], int], per: int) -> dict[tuple[str, str], float]:
    keys: set[tuple[str, str]] = set(long) | set(short)
    return {key: (long.get(key, 0) - short.get(key, 0)) / per for key in keys}


def first_match(rules: list[tuple[str, str]], text: str) -> str | None:
    for name, pattern in rules:
        if re.search(pattern, text):
            return name
    return None


def phase_shares(functions: set[str], calls: dict[tuple[str, str], float]) -> dict[str, dict[str, float]]:
    """Each function's phase mix: its own phase if named, else its callers' mixes weighted by call cost."""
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
        if weight <= 0:
            result: dict[str, float] = {"unattributed": 1.0}
        else:
            result = defaultdict(float)
            for caller, w in inbound:
                for phase, share in mix(caller, seen | {function}).items():
                    result[phase] += share * w / weight
            result = dict(result)
        if not seen:
            shares[function] = result
        return result

    for function in functions:
        mix(function, frozenset())
    return shares


def table(rows: list[tuple[str, float]], total: float, top: int, title: str) -> None:
    print(f"\n## {title}\n")
    print(f"{'instructions':>13} {'share':>6}  name")
    for label, cost in sorted(rows, key=lambda row: -abs(row[1]))[:top]:
        print(f"{cost:13,.0f} {cost / total:6.1%}  {label[:200]}")


def option(argv: list[str], name: str) -> list[str]:
    return [argv[i + 1] for i, arg in enumerate(argv[:-1]) if arg == name]


def main(argv: list[str]) -> int:
    valued: set[str] = {"--per", "--top", "--json", "--inclusive", "--callers", "--callees", "--phase-detail", "--count"}
    paths: list[str] = [arg for i, arg in enumerate(argv) if not arg.startswith("--") and (i == 0 or argv[i - 1] not in valued)]
    if len(paths) != 2 or not option(argv, "--per"):
        sys.exit(__doc__)
    per: int = int(option(argv, "--per")[0])
    top: int = int((option(argv, "--top") or ["40"])[0])
    long: Profile = parse(Path(paths[0]))
    short: Profile = parse(Path(paths[1]))
    total: float = (long.total - short.total) / per
    print(f"instructions per iteration: {total:,.0f}")

    sites: dict[tuple[str, str], float] = per_iteration(long.by_site, short.by_site, per)
    calls: dict[tuple[str, str], float] = per_iteration(long.calls, short.calls, per)
    functions: set[str] = {function for _, function in sites} | {f for pair in calls for f in pair}
    shares: dict[str, dict[str, float]] = phase_shares(functions, calls)
    exclusive: dict[str, float] = defaultdict(float)
    files: dict[str, float] = defaultdict(float)
    phases: dict[str, float] = defaultdict(float)
    kinds: dict[str, float] = defaultdict(float)
    grid: dict[tuple[str, str], float] = defaultdict(float)
    detail: dict[str, dict[str, float]] = defaultdict(lambda: defaultdict(float))
    for (file, function), cost in sites.items():
        exclusive[function] += cost
        files[file] += cost
        kind: str = first_match(KINDS, f"{file}:{function}") or "other"
        kinds[kind] += cost
        by_file: str | None = first_match(FILE_PHASES, file)
        mixture: dict[str, float] = {by_file: 1.0} if by_file is not None else shares.get(function, {"unattributed": 1.0})
        for phase, share in mixture.items():
            phases[phase] += cost * share
            grid[(phase, kind)] += cost * share
            detail[phase][function] += cost * share
    inclusive: dict[str, float] = dict(exclusive)
    for (caller, callee), cost in calls.items():
        if caller != callee:
            inclusive[caller] = inclusive.get(caller, 0.0) + cost

    table(list(phases.items()), total, top, "By phase (call-graph attribution)")
    table(list(kinds.items()), total, top, "By kind (source of the instruction)")
    kind_names: list[str] = [name for name, _ in sorted(kinds.items(), key=lambda item: -item[1])]
    print("\n## Phase x kind\n")
    print(f"{'phase':34}" + "".join(f"{name[:11]:>12}" for name in kind_names))
    for phase, _ in sorted(phases.items(), key=lambda item: -item[1]):
        print(f"{phase[:34]:34}" + "".join(f"{grid.get((phase, name), 0.0):12,.0f}" for name in kind_names))
    for wanted in option(argv, "--phase-detail"):
        table(list(detail[wanted].items()), total, top, f"Phase {wanted}, by function")
    table(list(exclusive.items()), total, top, "Exclusive by function (inlined code included)")
    table(list(files.items()), total, top, "Exclusive by source file (where inlined code came from)")
    for pattern in option(argv, "--inclusive"):
        rows: list[tuple[str, float]] = [(name, cost) for name, cost in inclusive.items() if re.search(pattern, name)]
        table(rows, total, top, f"Inclusive, functions matching {pattern}")
    for pattern in option(argv, "--callers"):
        rows = [(f"{caller} -> {callee}", cost) for (caller, callee), cost in calls.items() if re.search(pattern, callee)]
        table(rows, total, top, f"Calls into functions matching {pattern}, by caller")
    for pattern in option(argv, "--callees"):
        rows = [(f"{caller} -> {callee}", cost) for (caller, callee), cost in calls.items() if re.search(pattern, caller)]
        table(rows, total, top, f"Calls from functions matching {pattern}, by callee")
    counted: dict[tuple[str, str], float] = per_iteration(long.counts, short.counts, per)
    for pattern in option(argv, "--count"):
        by_callee: dict[str, float] = defaultdict(float)
        for (caller, callee), count in counted.items():
            if re.search(pattern, callee) and caller != callee:
                by_callee[callee] += count
        print(f"\n## Calls per iteration into functions matching {pattern}\n")
        for name, count in sorted(by_callee.items(), key=lambda item: -item[1])[:top]:
            print(f"{count:13,.1f}  {name[:160]}")
    for target in option(argv, "--json"):
        document: dict[str, object] = {
            "per_iteration": total,
            "phases": dict(phases),
            "kinds": dict(kinds),
            "grid": {f"{phase}|{kind}": cost for (phase, kind), cost in grid.items()},
            "inclusive": {name: cost for name, cost in inclusive.items() if abs(cost) >= total * 0.002},
        }
        Path(target).write_text(json.dumps(document, indent=1) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
