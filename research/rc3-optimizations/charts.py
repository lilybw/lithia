#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Draws how each experiment compares with the baseline on one machine.

  charts.py --machine NAME

Reads research/rc3-optimizations/<name>/<machine>/cpus-<n>/<os>.json and writes, under comparisons/<machine>,
<os>-light.svg and <os>-dark.svg: a panel per case plus the widest and the workless parallel runs,
time per write against CPUs, a line per experiment, the baseline dashed. README.md beside them tables
each experiment's speed-up over the baseline and says where it is within noise.
"""

import json
import math
import sys
from typing import cast
from html import escape
from pathlib import Path

HUB: Path = Path(__file__).resolve().parent
sys.path.insert(0, str(HUB.parents[1] / ".github/scripts"))
import compare_plot as plot  # noqa: E402

RESERVED: set[str] = {"main", "comparisons", "experiments", "reference", "survey"}
# The reference palette's categorical steps, light and dark; the baseline is drawn in the text colour.
SLOTS: list[tuple[str, str]] = [
    ("#257de0", "#338ced"), ("#f47230", "#e76624"), ("#00b894", "#00a888"), ("#f2a600", "#d28e05"),
    ("#ee7fac", "#e24d8b"), ("#008a17", "#0aac23"), ("#6a4ce2", "#9887ef"), ("#ec4647", "#eb6263"),
]
WIDTH: int = 960
MARGIN: int = 36
COLUMNS: int = 3
GAP: int = 28
PANEL_W: float = (WIDTH - 2 * MARGIN - (COLUMNS - 1) * GAP) / COLUMNS
PANEL_H: float = 150

Stats = dict[str, float]
# Panel -> experiment -> CPUs -> stats.
Grid = dict[str, dict[str, dict[int, Stats]]]


def panels(document: dict[str, object]) -> dict[str, Stats]:
    """Each case's stats, and the series' widest and workless points, by panel title."""
    found: dict[str, Stats] = {}
    for case in plot.entries(document, "cases"):
        found[str(case.get("name"))] = cast(Stats, case["stats"])
    for line in plot.entries(document, "series"):
        points: list[dict[str, object]] = plot.entries(line, "points")
        if not points:
            continue
        pick: dict[str, object] = (max(points, key=lambda p: plot.number(p.get("x")))
                                   if line.get("name") in ("width", "fields")
                                   else min(points, key=lambda p: plot.number(p.get("x"))))
        found[f"{line.get('name')} at {plot.grouped(plot.number(pick.get('x')))}"] = cast(Stats, pick["stats"])
    return found


def load(machine: str) -> dict[str, tuple[Grid, dict[str, object]]]:
    """Per OS: the grid of results, and one result's environment for the footer."""
    systems: dict[str, tuple[Grid, dict[str, object]]] = {}
    for folder in sorted(HUB.iterdir()):
        if not folder.is_dir() or folder.name in RESERVED or not (folder / machine).is_dir():
            continue
        for path in sorted((folder / machine).glob("cpus-*/*.json")):
            document: dict[str, object] = json.loads(path.read_text(encoding="utf-8"))
            cpus: int = int(path.parent.name.removeprefix("cpus-"))
            grid, env = systems.setdefault(path.stem, ({}, {}))
            if not env and isinstance(document.get("environment"), dict):
                env.update(cast(dict[str, object], document["environment"]))
                # The chart spans CPU counts, so the footer names none of them.
                env.pop("cpus", None)
            for title, stats in panels(document).items():
                grid.setdefault(title, {}).setdefault(folder.name, {})[cpus] = stats
    return systems


def colors(names: list[str], dark: bool, theme: dict[str, str]) -> dict[str, str]:
    others: list[str] = [n for n in names if n != "baseline"]
    picked: dict[str, str] = {n: SLOTS[i % len(SLOTS)][1 if dark else 0] for i, n in enumerate(others)}
    return {"baseline": theme["fg"], **picked}


def chart(machine: str, system: str, grid: Grid, env: dict[str, object], mode: str) -> str:
    theme: dict[str, str] = plot.THEMES[mode]
    dark: bool = mode == "dark"
    names: list[str] = sorted({n for runs in grid.values() for n in runs}, key=lambda n: (n != "baseline", n))
    color: dict[str, str] = colors(names, dark, theme)
    body: list[str] = [plot.text(MARGIN, 44, "rc.3 experiments against the baseline", 22, theme["fg"], 600)]
    note: str = (f"{machine}: {plot.hardware(env)}; {env.get('os_version') or system}. Time per write against the "
                 "CPUs the run may use, median of the repeats' medians; bands span the fastest and slowest sample. "
                 "Each panel has its own time axis from zero; the CPU axis doubles at each step.")
    lines: list[str] = plot.wrap(note, 124)
    for i, line in enumerate(lines):
        body.append(plot.text(MARGIN, 68 + 18 * i, line, 13, theme["muted"]))
    y: float = 68 + 18 * len(lines) + 14
    x: float = MARGIN
    for name in names:
        dash: str = ' stroke-dasharray="5 4"' if name == "baseline" else ""
        body.append(f'<line x1="{x:.1f}" y1="{y - 4:.1f}" x2="{x + 18:.1f}" y2="{y - 4:.1f}" stroke="{color[name]}" '
                    f'stroke-width="2.5"{dash}/>')
        body.append(plot.text(x + 24, y, name, 12, theme["fg"]))
        x += 24 + 7.5 * len(name) + 24
    y += 30
    titles: list[str] = list(grid)
    for start in range(0, len(titles), COLUMNS):
        for column, title in enumerate(titles[start:start + COLUMNS]):
            body.append(panel(MARGIN + column * (PANEL_W + GAP), y, title, grid[title], color, theme))
        y += PANEL_H + 64
    return str(plot.svg(body, y + 8, f"rc.3 experiments on {machine}, {system}", theme))


def panel(x: float, y: float, title: str, runs: dict[str, dict[int, Stats]], color: dict[str, str],
          theme: dict[str, str]) -> str:
    out: list[str] = [plot.text(x, y + 12, title, 13, theme["fg"], 600)]
    top_y: float = y + 24
    cpus: list[int] = sorted({c for by_cpus in runs.values() for c in by_cpus})
    top: float = max((float(s["max_ns"]) for by_cpus in runs.values() for s in by_cpus.values()), default=1.0)
    axis: list[float] = plot.ticks(top)
    left: float = x + 46
    right: float = x + PANEL_W - 6

    def px(c: int) -> float:
        if len(cpus) < 2:
            return (left + right) / 2
        return left + (math.log2(c) - math.log2(cpus[0])) / (math.log2(cpus[-1]) - math.log2(cpus[0])) * (right - left)

    def py(ns: float) -> float:
        return top_y + PANEL_H - ns / axis[-1] * PANEL_H

    for value in axis:
        out.append(f'<line x1="{left:.1f}" y1="{py(value):.1f}" x2="{right:.1f}" y2="{py(value):.1f}" '
                   f'stroke="{theme["grid"]}"/>')
        out.append(plot.text(left - 6, py(value) + 3, plot.tick(value, axis[-1]), 9, theme["muted"], anchor="end"))
    for c in cpus:
        out.append(plot.text(px(c), top_y + PANEL_H + 14, str(c), 9, theme["muted"], anchor="middle"))
    out.append(plot.text((left + right) / 2, top_y + PANEL_H + 28, "CPUs", 10, theme["muted"], anchor="middle"))
    for name, by_cpus in sorted(runs.items(), key=lambda r: r[0] == "baseline"):
        xs: list[int] = sorted(by_cpus)
        band: str = (" ".join(f"{px(c):.1f},{py(float(by_cpus[c]['max_ns'])):.1f}" for c in xs) + " "
                     + " ".join(f"{px(c):.1f},{py(float(by_cpus[c]['min_ns'])):.1f}" for c in reversed(xs)))
        out.append(f'<polygon points="{band}" fill="{color[name]}" opacity="0.10"/>')
        path: str = " ".join(f"{px(c):.1f},{py(float(by_cpus[c]['median_ns'])):.1f}" for c in xs)
        dash: str = ' stroke-dasharray="5 4"' if name == "baseline" else ""
        out.append(f'<polyline points="{path}" fill="none" stroke="{color[name]}" stroke-width="2"{dash}/>')
        for c in xs:
            s: Stats = by_cpus[c]
            detail: str = (f"{name}, {c} CPUs: median {plot.duration(float(s['median_ns']))}, fastest "
                           f"{plot.duration(float(s['min_ns']))}, slowest {plot.duration(float(s['max_ns']))}")
            out.append(f'<g><title>{escape(detail)}</title><circle cx="{px(c):.1f}" cy="{py(float(s["median_ns"])):.1f}" '
                       f'r="3.5" fill="{color[name]}" stroke="{theme["bg"]}" stroke-width="1.5"/></g>')
    return "\n".join(out)


def table(machine: str, systems: dict[str, tuple[Grid, dict[str, object]]]) -> str:
    out: list[str] = ["<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->", "<!-- SPDX-License-Identifier: MPL-2.0 -->",
                      "", f"# rc.3 experiments on {machine}", "",
                      "Speed-up over the baseline: the baseline's median time divided by the experiment's, per CPU "
                      "count. *≈* marks a result within noise, where the experiment's fastest-to-slowest range "
                      "overlaps the baseline's.", ""]
    for system, (grid, env) in systems.items():
        out += [f"## {env.get('os_version') or system}", "", f"{plot.hardware(env)}; {env.get('rustc')}; "
                f"{env.get('allocator') or 'system'} allocator; base `{str(env.get('base') or '?')[:12]}`.", ""]
        for title, runs in grid.items():
            base: dict[int, Stats] = runs.get("baseline", {})
            cpus: list[int] = sorted({c for by_cpus in runs.values() for c in by_cpus})
            out += [f"### {title}", "", "| experiment | " + " | ".join(f"{c} CPU{'s' if c > 1 else ''}" for c in cpus) + " |",
                    "|---|" + "---:|" * len(cpus)]
            for name, by_cpus in sorted(runs.items(), key=lambda r: (r[0] != "baseline", r[0])):
                cells: list[str] = []
                for c in cpus:
                    s: Stats | None = by_cpus.get(c)
                    b: Stats | None = base.get(c)
                    if s is None or b is None:
                        cells.append("—")
                        continue
                    overlap: bool = float(s["min_ns"]) <= float(b["max_ns"]) and float(b["min_ns"]) <= float(s["max_ns"])
                    ratio: float = float(b["median_ns"]) / float(s["median_ns"])
                    cells.append(f"{'≈' if overlap and name != 'baseline' else ''}{ratio:.2f}× "
                                 f"({plot.duration(float(s['median_ns']))})")
                out.append(f"| {name} | " + " | ".join(cells) + " |")
            out.append("")
    return "\n".join(out)


def main(argv: list[str]) -> int:
    if "--machine" not in argv[:-1]:
        print(__doc__, file=sys.stderr)
        return 2
    machine: str = argv[argv.index("--machine") + 1]
    systems: dict[str, tuple[Grid, dict[str, object]]] = load(machine)
    if not systems:
        print(f"no results for {machine}")
        return 0
    out: Path = HUB / "comparisons" / machine
    out.mkdir(parents=True, exist_ok=True)
    for system, (grid, env) in systems.items():
        for mode in plot.THEMES:
            path: Path = out / f"{system}-{mode}.svg"
            path.write_text(chart(machine, system, grid, env, mode), encoding="utf-8", newline="\n")
            print(f"wrote {path}")
    (out / "README.md").write_text(table(machine, systems), encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
