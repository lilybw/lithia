# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""What a profile adds up to: shares weighed alike across cases, and the places to look first."""

import re
import statistics

from .callgrind import EVENTS

Summary = dict[str, object]
Case = dict[str, object]


def display(function: str) -> str:
    """A function's name without paths and generic arguments: `<lithia::graph::node::Node<u64>>::read` is
    `Node::read`."""
    name: str = function
    while True:
        shorter: str = re.sub(r"(?<=[\w\]:])<[^<>]*>", "", name)
        if shorter == name:
            shorter = re.sub(r"<([^<>]*?)(?: as [^<>]*)?>", r"\1", name)
        if shorter == name:
            break
        name = shorter
    parts: list[str] = [p for p in name.split("::") if p]
    named: list[int] = [i for i, part in enumerate(parts) if not part.startswith("{closure")]
    last: int = named[-1] if named else 0
    keep: list[str] = parts[-2:] if last == len(parts) - 1 else parts[last:]
    return "::".join(keep) or function[:60]


def traced(cases: dict[str, Case]) -> list[str]:
    return [name for name, case in cases.items() if "trace" in case]


def mean_shares(cases: dict[str, Case], key: str) -> dict[str, dict[str, float]]:
    """Each phase's or kind's mean share of each event over the traced cases, every case weighed alike."""
    names: list[str] = traced(cases)
    result: dict[str, dict[str, float]] = {}
    for name in names:
        trace: dict[str, object] = cases[name]["trace"]  # type: ignore[assignment]
        totals: dict[str, float] = trace["totals"]  # type: ignore[assignment]
        for part, values in trace[key].items():  # type: ignore[attr-defined]
            row: dict[str, float] = result.setdefault(part, {event: 0.0 for event in EVENTS})
            for event in EVENTS:
                if totals[event]:
                    row[event] += values[event] / totals[event] / len(names)
    return result


def hot_functions(cases: dict[str, Case], top: int) -> list[dict[str, object]]:
    """The functions with the largest mean share of instructions, with their share of locked instructions."""
    names: list[str] = traced(cases)
    rows: dict[str, dict[str, object]] = {}
    for name in names:
        trace: dict[str, object] = cases[name]["trace"]  # type: ignore[assignment]
        totals: dict[str, float] = trace["totals"]  # type: ignore[assignment]
        for function, values in trace["functions"].items():  # type: ignore[attr-defined]
            row: dict[str, object] = rows.setdefault(function, {"function": function, "name": display(function),
                                                                "instructions": 0.0, "locked": 0.0, "largest": 0.0,
                                                                "in": ""})
            share: float = values["instructions"] / totals["instructions"] if totals["instructions"] else 0.0
            row["instructions"] = float(row["instructions"]) + share / len(names)  # type: ignore[arg-type]
            if totals["locked"]:
                row["locked"] = float(row["locked"]) + values["locked"] / totals["locked"] / len(names)  # type: ignore[arg-type]
            if share > float(row["largest"]):  # type: ignore[arg-type]
                row["largest"], row["in"] = share, name
    return sorted(rows.values(), key=lambda r: -float(r["instructions"]))[:top]  # type: ignore[arg-type]


def per_case(cases: dict[str, Case]) -> dict[str, dict[str, float]]:
    """Per case: time, instructions, instructions a nanosecond, locks, misses, allocations, kernel share."""
    result: dict[str, dict[str, float]] = {}
    for name, case in cases.items():
        row: dict[str, float] = {}
        times: dict[str, dict[str, float]] = case.get("times", {})  # type: ignore[assignment]
        one: dict[str, float] | None = times.get("1")
        if one is not None:
            row["median_ns"] = one["median_ns"]
            row["allocations"] = one.get("allocations", 0.0)
        if "trace" in case:
            totals: dict[str, float] = case["trace"]["totals"]  # type: ignore[index]
            row.update({f"traced_{k}": v for k, v in totals.items()})
            if one is not None and one["median_ns"]:
                row["instructions_per_ns"] = totals["instructions"] / one["median_ns"]
        threads: dict[str, dict[str, float]] = case.get("threads", {})  # type: ignore[assignment]
        single: dict[str, float] | None = threads.get("1")
        if single is not None:
            cpu: float = single["user_us"] + single["kernel_us"]
            if cpu > 0 and 0 <= single["kernel_us"] <= cpu:
                row["kernel_share"] = single["kernel_us"] / cpu
            row["switches"] = max(0.0, single["voluntary_switches"] + single["involuntary_switches"])
        result[name] = row
    return result


def look_here(cases: dict[str, Case], phases: dict[str, dict[str, float]],
              functions: list[dict[str, object]]) -> list[str]:
    """Plain findings: cases that behave unlike the others first, then what dominates, then allocations."""
    odd: list[str] = []
    common: list[str] = []
    heavy: list[str] = []
    rows: dict[str, dict[str, float]] = per_case(cases)
    rates: list[float] = [r["instructions_per_ns"] for r in rows.values() if "instructions_per_ns" in r]
    typical: float = statistics.median(rates) if rates else 0.0
    for name, row in rows.items():
        if row.get("kernel_share", 0.0) > 0.10:
            odd.append(f"{name} spends {row['kernel_share']:.0%} of its CPU time in the kernel, with "
                       f"{row['switches']:,.0f} thread switches an iteration: look at what wakes threads.")
        rate: float | None = row.get("instructions_per_ns")
        if rate is not None and typical and rate < 0.6 * typical:
            odd.append(f"{name} runs {rate:.1f} instructions a nanosecond against a typical {typical:.1f}:"
                       " its time is not in its instructions (stalls, the kernel or waiting).")
        allocations: dict[str, dict[str, float]] = cases[name].get("allocations", {})  # type: ignore[assignment]
        whole: float = sum(v["allocations"] for v in allocations.values())
        if whole >= 5:
            site, figures = max(allocations.items(), key=lambda kv: kv[1]["allocations"])
            if figures["allocations"] >= 0.4 * whole:
                heavy.append(f"{name}: {figures['allocations']:,.1f} of its {whole:,.1f} allocations an iteration come"
                             f" from {display(site.split(' (')[0])} ({site.rsplit('(', 1)[-1].rstrip(')')}).")
    ranked: list[tuple[str, dict[str, float]]] = sorted(
        ((p, v) for p, v in phases.items() if p not in ("harness", "unattributed")), key=lambda kv: -kv[1]["instructions"])
    if ranked:
        top: str = ", ".join(f"{p} {v['instructions']:.0%}" for p, v in ranked[:3])
        common.append(f"Largest phases by mean share of instructions: {top}.")
    locks: list[tuple[str, dict[str, float]]] = sorted(phases.items(), key=lambda kv: -kv[1]["locked"])
    if locks and locks[0][1]["locked"] > 1.5 * max(locks[0][1]["instructions"], 0.01):
        p, v = locks[0]
        common.append(f"{p[:1].upper()}{p[1:]} holds {v['locked']:.0%} of locked instructions against"
                      f" {v['instructions']:.0%} of instructions: it matters more at many cores than its instructions say.")
    if functions:
        f: dict[str, object] = functions[0]
        common.append(f"Hottest function: {f['name']}, {float(f['instructions']):.1%} of instructions on average"  # type: ignore[arg-type]
                      f" and {float(f['largest']):.0%} of {f['in']}.")  # type: ignore[arg-type]
    unattributed: float = phases.get("unattributed", {}).get("instructions", 0.0)
    if unattributed > 0.03:
        common.append(f"{unattributed:.0%} of instructions fall in no phase: the phase rules in suite/config.py"
                      " need updating for this engine.")
    # Lines that start with a case name keep its case; prose starts with a capital.
    return odd + [line[:1].upper() + line[1:] for line in common] + heavy


def compile_findings(compiled: dict[str, object] | None) -> list[str]:
    """What stands out in node!'s compile times: the dearest form and where its time goes."""
    if not compiled:
        return []
    forms: dict[str, dict[str, object]] = compiled["forms"]  # type: ignore[assignment]
    if not forms:
        return []
    uses: dict[str, int] = {f: int(str(v["invocations"])) for f, v in forms.items()}
    per_use: dict[str, float] = {f: float(str(v["check_ms"])) / uses[f] for f, v in forms.items()}
    dearest: str = max(per_use, key=lambda f: per_use[f])
    passes: dict[str, float] = forms[dearest]["check_passes_ms"]  # type: ignore[assignment]
    top: str = max(passes, key=lambda p: passes[p]) if passes else "?"
    cheapest: float = min(per_use.values())
    return [f"node! takes {cheapest:.2f}–{per_use[dearest]:.2f} ms to check an invocation; {dearest} costs most, its"
            f" largest share in {top} ({passes.get(top, 0.0) / uses[dearest]:.2f} ms)."]


def layout_findings(layout: dict[str, object] | None) -> list[str]:
    """What each kind of node keeps allocated while it lives, and its largest allocation."""
    if not layout or not layout.get("held"):
        return []
    held: dict[str, dict[str, object]] = layout["held"]  # type: ignore[assignment]
    kept: str = ", ".join(f"{kind} {float(str(v['bytes'])):,.0f} in {float(str(v['allocations'])):,.0f}".replace(",", " ")
                          for kind, v in held.items())
    line: str = f"Bytes each kind of node keeps allocated while it lives, and in how many allocations: {kept}."
    types: dict[str, dict[str, object]] = layout.get("types", {})  # type: ignore[assignment]
    record: dict[str, object] | None = types.get("ArcInner<Node<u64>>")
    if record is not None:
        size: int = int(str(record["size"]))
        figure: str = f"{size:,}".replace(",", " ")
        line += f" A node's record, with its Arc's counts, is {figure} bytes"
        line += f", {size - 1024} over 1 KiB." if size > 1024 else "."
    # A record per kind of node: `ArcInner<Node<u64, Kind>>` for each kind.
    kinds: list[tuple[str, int]] = [(re.sub(r"^ArcInner<Node<u64, (.+)>>$", r"\1", label), int(str(t["size"])))
                                    for label, t in types.items() if re.fullmatch(r"ArcInner<Node<u64, .+>>", label)]
    if kinds:
        listed: str = ", ".join(f"{kind} {size:,}".replace(",", " ") for kind, size in kinds)
        line += f" Each kind's record, with its Arc's counts: {listed} bytes."
    return [line]


# What measurements.json's meta holds for this machine only, such as the runner's local path, and a
# summary, which is published, leaves out.
LOCAL: set[str] = {"binary"}


def assemble(meta: dict[str, object], cases: dict[str, Case], compiled: dict[str, object] | None = None,
             layout: dict[str, object] | None = None) -> Summary:
    phases: dict[str, dict[str, float]] = mean_shares(cases, "phases")
    functions: list[dict[str, object]] = hot_functions(cases, 25)
    return {
        "schema": 1, "meta": {k: v for k, v in meta.items() if k not in LOCAL}, "cases": cases,
        "compile": compiled or {}, "layout": layout or {},
        "derived": {
            "phases": phases, "kinds": mean_shares(cases, "kinds"), "functions": functions,
            "per_case": per_case(cases),
            "look_here": look_here(cases, phases, functions) + compile_findings(compiled) + layout_findings(layout),
        },
    }
