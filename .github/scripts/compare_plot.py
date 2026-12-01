#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Charts the comparison results lithia-compare writes, in light and dark SVGs per OS.

  compare_plot.py [--data DIR]
  compare_plot.py --readme

Reads DIR/<library>/<os>.json (default docs/comparative) and writes, under DIR/charts, for each OS:
<os>-cases-<mode>.svg, a panel per case; <os>-width-<mode>.svg, <os>-throughput-<mode>.svg and
<os>-work-<mode>.svg, a line per library as the parallel work grows. DIR/README.md lists every number and the environment behind it.
Time axes are linear from zero; medians are drawn, with the fastest and slowest sample around them.
--readme rewrites docs/comparative/README.md, an index of every machine's set under docs/comparative,
and the chart block of the repository's README, from whatever sets are there.
"""

import datetime
import json
import math
import sys
from html import escape
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
LIBRARIES: list[str] = ["lithia", "leptos", "dioxus", "sycamore"]
SYSTEMS: dict[str, str] = {"linux": "Linux", "macos": "macOS", "windows": "Windows"}
# Cases run and listed in README.md but left out of the charts.
UNCHARTED: set[str] = {"tree", "create"}
# Light and dark steps checked for colour-vision separation across all pairs; every series is also labelled.
COLORS: dict[str, tuple[str, str]] = {
    "lithia": ("#a8549c", "#a9579e"), "leptos": ("#257de0", "#338ced"),
    "dioxus": ("#00b894", "#00a888"), "sycamore": ("#f47230", "#e76624"),
}
THEMES: dict[str, dict[str, str]] = {
    "light": {"bg": "#ffffff", "fg": "#1d1d1f", "muted": "#6e6e73", "grid": "#e8e8ed", "whisker": "#1d1d1f"},
    "dark": {"bg": "#0d1117", "fg": "#e6edf3", "muted": "#8b949e", "grid": "#30363d", "whisker": "#e6edf3"},
}
REPO: str = "lilybw/lithia"
RAW: str = f"https://raw.githubusercontent.com/{REPO}"
# The folder of GitHub-hosted runners' results, on the `stats` branch.
RUNNERS: str = "github-runner"
README_START: str = "<!-- comparison charts: written by .github/scripts/compare_plot.py --readme; edits here are replaced -->"
README_END: str = "<!-- end of comparison charts -->"
# Each chart by file name, with what it shows, in the order a README shows them.
ALT: dict[str, str] = {
    "width": "Time per write as more nodes do work",
    "throughput": "Nodes computed per second as more nodes do work",
    "work": "Time per write as each node's work grows",
    "cases": "Time per write in one parallel and four synchronous cases",
}
FONT: str = "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI', 'Helvetica Neue', Helvetica, Arial, sans-serif"
# Each line chart: the series it draws and what it plots of it, time per write or nodes per second.
CHARTS: dict[str, tuple[str, str]] = {"width": ("width", "time"), "throughput": ("width", "rate"), "work": ("work", "time")}
TITLES: dict[str, tuple[str, str]] = {
    "throughput": ("Nodes computed per second as more nodes do work",
                   "The width runs again, as throughput: nodes divided by the time from the write until every node "
                   "is read, each node doing 20 000 xorshift rounds."),
    "width": ("Time per write as more nodes do work",
              "From 10 to 10 000 nodes, each doing 20 000 xorshift rounds after the write; lithia runs them on its "
              "worker threads, the others on the reading thread."),
    "work": ("Time per write as each node's work grows",
             "64 nodes, each doing that many xorshift rounds after the write; at 0 the time is the library's own "
             "cost, and the lines cross where running in parallel starts to pay."),
}

WIDTH: int = 960
MARGIN: int = 36
GAP: int = 36
PANEL: int = (WIDTH - 2 * MARGIN - GAP) // 2
LABEL: int = 70
VALUE: int = 76
ROW: int = 26
BAR: int = 14

Result = dict[str, object]
Entry = dict[str, object]


def load(data: Path) -> dict[str, dict[str, Result]]:
    """Results by OS, then by library."""
    found: dict[str, dict[str, Result]] = {}
    for library in LIBRARIES:
        for path in sorted((data / library).glob("*.json")):
            document: Result = json.loads(path.read_text(encoding="utf-8"))
            found.setdefault(path.stem, {})[library] = document
    return found


def number(value: object) -> float:
    return float(value) if isinstance(value, (int, float)) else 0.0


def entries(container: object, key: str) -> list[Entry]:
    listed: object = container.get(key, []) if isinstance(container, dict) else []
    return [e for e in listed if isinstance(e, dict)] if isinstance(listed, list) else []


def stat(entry: Entry, key: str) -> float:
    stats: object = entry.get("stats")
    return number(stats.get(key)) if isinstance(stats, dict) else 0.0


def duration(ns: float) -> str:
    if ns < 1_000:
        return f"{ns:.0f} ns"
    unit: str
    scaled: float
    unit, scaled = ("µs", ns / 1e3) if ns < 1e6 else (("ms", ns / 1e6) if ns < 1e9 else ("s", ns / 1e9))
    digits: int = 0 if scaled >= 100 else (1 if scaled >= 10 else 2)
    return f"{scaled:.{digits}f} {unit}"


def tick(value: float, top: float) -> str:
    """An axis label in the unit of `top`, the axis's top or, on a log axis, the value; no trailing zeros."""
    if value == 0:
        return "0"
    unit: str
    divisor: float
    unit, divisor = ("ns", 1.0) if top < 1e3 else (("µs", 1e3) if top < 1e6 else (("ms", 1e6) if top < 1e9 else ("s", 1e9)))
    return f"{value / divisor:g} {unit}"


def ticks(top: float) -> list[float]:
    """Round axis values from zero past `top`, three to five of them."""
    if top <= 0:
        return [0.0, 1.0]
    raw: float = top / 4
    power: float = 10 ** math.floor(math.log10(raw))
    step: float = next(m * power for m in (1, 2, 2.5, 5, 10) if m * power >= raw)
    return [i * step for i in range(math.ceil(top / step) + 1)]


def grouped(n: float) -> str:
    """An integer with thin groups of three digits, as `20 000`."""
    return f"{n:,.0f}".replace(",", " ")


def wrap(text: str, width: int) -> list[str]:
    lines: list[str] = []
    line: str = ""
    for word in text.split():
        if line and len(line) + 1 + len(word) > width:
            lines.append(line)
            line = word
        else:
            line = f"{line} {word}".strip()
    return lines + ([line] if line else [])


def text(x: float, y: float, content: str, size: int, fill: str, weight: int = 400, anchor: str = "start") -> str:
    return (f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" font-weight="{weight}" fill="{fill}" '
            f'text-anchor="{anchor}">{escape(content)}</text>')


def color(library: str, dark: bool) -> str:
    return COLORS[library][1 if dark else 0]


def environment(documents: dict[str, Result]) -> dict[str, object]:
    for library in LIBRARIES:
        env: object = documents.get(library, {}).get("environment")
        if isinstance(env, dict):
            return env
    return {}


def when(env: dict[str, object]) -> str:
    stamp: float = number(env.get("unix_time"))
    return datetime.datetime.fromtimestamp(stamp, datetime.UTC).strftime("%Y-%m-%d") if stamp else "unknown date"


def runner(env: dict[str, object]) -> str:
    """The GitHub runner image, or the operating system a local run reported."""
    image: object = env.get("runner_image")
    version: object = env.get("runner_image_version")
    if isinstance(image, str):
        return f"GitHub-hosted {image}" + (f" ({version})" if isinstance(version, str) else "")
    system: str = f"{env.get('os_version') or env.get('os', '?')} {env.get('arch', '')}".strip()
    return f"{env['host']}, {system}" if isinstance(env.get("host"), str) else system


def hardware(env: dict[str, object]) -> str:
    """The CPU, its cores and threads, and the memory, as the run detected them."""
    logical: object = env.get("logical_cores")
    physical: object = env.get("physical_cores")
    cores: str = (f"{physical} cores, {logical} threads" if isinstance(physical, int) and physical != logical
                  else f"{logical} cores")
    memory: float = number(env.get("memory_bytes"))
    used: object = env.get("cpus")
    limited: str = (f", run on {used} of them ({env.get('cpu_limit')})"
                    if isinstance(used, int) and isinstance(logical, int) and used < logical else "")
    return f"{env.get('cpu') or 'CPU unknown'}, {cores}" + (f", {memory / 2 ** 30:.0f} GiB" if memory else "") + limited


def allocator(documents: dict[str, Result]) -> str:
    """The allocator the results ran on, or each library's when they differ."""
    used: dict[str, str] = {}
    for library in LIBRARIES:
        env: object = documents.get(library, {}).get("environment")
        if isinstance(env, dict):
            used[library] = str(env.get("allocator") or "system")
    if len(set(used.values())) <= 1:
        return f"{next(iter(used.values()), 'system')} allocator"
    return "allocators differ: " + ", ".join(f"{lib} {name}" for lib, name in used.items())


def versions(documents: dict[str, Result]) -> str:
    return ", ".join(f"{d.get('package')} {d.get('version')}" for lib in LIBRARIES if (d := documents.get(lib)))


def header(system: str, env: dict[str, object], title: str, note: str, theme: dict[str, str],
           dark: bool) -> tuple[list[str], float]:
    """Title, subtitle and legend; returns them and the y below."""
    body: list[str] = [text(MARGIN, 44, title, 22, theme["fg"], 600)]
    lines: list[str] = wrap(f"{SYSTEMS.get(system, system)}, {runner(env)}. {note}", 124)
    for i, line in enumerate(lines):
        body.append(text(MARGIN, 68 + 18 * i, line, 13, theme["muted"]))
    y: float = 68 + 18 * len(lines) + 14
    x: float = MARGIN
    for library in LIBRARIES:
        body.append(f'<rect x="{x:.1f}" y="{y - 10:.1f}" width="12" height="12" rx="3" fill="{color(library, dark)}"/>')
        body.append(text(x + 18, y, library, 12, theme["fg"]))
        x += 18 + 8 * len(library) + 28
    return body, y + 28


def footer(system: str, documents: dict[str, Result], y: float, theme: dict[str, str]) -> tuple[list[str], float]:
    """The machine and versions, with an ⓘ whose hover gives every detail; returns them and the height."""
    env: dict[str, object] = environment(documents)
    detail: list[str] = [f"{SYSTEMS.get(system, system)}: {runner(env)}", f"Machine: {hardware(env)}",
                         f"Compiler: {env.get('rustc')}, "
                         f"{env.get('profile')} build, {allocator(documents)}; tokio {env.get('tokio')}"]
    for library in LIBRARIES:
        if d := documents.get(library):
            detail.append(f"{d.get('package')} {d.get('version')}: {d.get('api')}; {d.get('how')}")
    detail.append(f"Commit {str(env.get('commit') or 'unknown')[:12]}, run {env.get('run') or 'local'}, {when(env)}")
    lines: list[str] = [wrapped for line in (f"{runner(env)} · {hardware(env)} · {env.get('rustc')}",
                                             f"{allocator(documents)} · {versions(documents)} · {when(env)}")
                        for wrapped in wrap(line, 140)]
    body: list[str] = [
        f'<line x1="{MARGIN}" y1="{y:.1f}" x2="{WIDTH - MARGIN}" y2="{y:.1f}" stroke="{theme["grid"]}"/>',
        f'<g><title>{escape(chr(10).join(detail))}</title><circle cx="{MARGIN + 9}" cy="{y + 25:.1f}" r="9" '
        f'fill="none" stroke="{theme["muted"]}" stroke-width="1.5"/>'
        + text(MARGIN + 9, y + 30, "i", 12, theme["muted"], 700, "middle") + "</g>",
    ]
    for i, line in enumerate(lines):
        body.append(text(MARGIN + 28, y + 22 + 16 * i, line, 11, theme["muted"]))
    return body, 26 + 16 * len(lines)


def svg(body: list[str], height: float, label: str, theme: dict[str, str]) -> str:
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height:.0f}" '
            f'viewBox="0 0 {WIDTH} {height:.0f}" font-family="{FONT}" role="img">\n<title>{escape(label)}</title>\n'
            f'<rect width="100%" height="100%" fill="{theme["bg"]}"/>\n' + "\n".join(body) + "\n</svg>\n")


def bar(x: float, y: float, length: float, fill: str) -> str:
    """A bar anchored at the axis, its data end rounded."""
    if length <= 0:
        return ""
    r: float = min(4.0, length / 2, BAR / 2)
    return (f'<path d="M{x:.1f},{y:.1f} h{length - r:.1f} a{r},{r} 0 0 1 {r},{r} v{BAR - 2 * r:.1f} '
            f'a{r},{r} 0 0 1 {-r},{r} h{-(length - r):.1f} z" fill="{fill}"/>')


def panel(x: float, y: float, width: float, name: str, what: str, rows: dict[str, Entry | None],
          theme: dict[str, str], dark: bool) -> tuple[str, float]:
    """One case's panel at (x, y); returns its SVG and height."""
    out: list[str] = [text(x, y + 14, name, 15, theme["fg"], 600)]
    lines: list[str] = wrap(what, int(width / 7))
    for i, line in enumerate(lines):
        out.append(text(x, y + 34 + 16 * i, line, 12, theme["muted"]))
    top: float = y + 34 + 16 * len(lines)
    plot_x: float = x + LABEL
    plot_w: float = width - LABEL - VALUE
    axis: list[float] = ticks(max((stat(r, "max_ns") for r in rows.values() if r), default=0.0))
    scale: float = plot_w / axis[-1]
    rows_h: float = ROW * len(LIBRARIES)
    for value in axis:
        gx: float = plot_x + value * scale
        out.append(f'<line x1="{gx:.1f}" y1="{top:.1f}" x2="{gx:.1f}" y2="{top + rows_h:.1f}" '
                   f'stroke="{theme["grid"]}" stroke-width="1"/>')
        out.append(text(gx, top + rows_h + 14, tick(value, axis[-1]), 10, theme["muted"], anchor="middle"))
    for i, library in enumerate(LIBRARIES):
        row_y: float = top + ROW * i + (ROW - BAR) / 2
        mid: float = row_y + BAR / 2
        out.append(text(x, mid + 4, library, 12, theme["fg"]))
        result: Entry | None = rows.get(library)
        if not result:
            out.append(text(plot_x + 4, mid + 4, "no result", 11, theme["muted"]))
            continue
        median: float = stat(result, "median_ns")
        low: float = stat(result, "min_ns")
        high: float = stat(result, "max_ns")
        out.append(bar(plot_x, row_y, median * scale, color(library, dark)))
        lx: float = plot_x + low * scale
        hx: float = plot_x + high * scale
        out.append(f'<g stroke="{theme["whisker"]}" stroke-width="1.25" opacity="0.7">'
                   f'<line x1="{lx:.1f}" y1="{mid:.1f}" x2="{hx:.1f}" y2="{mid:.1f}"/>'
                   f'<line x1="{lx:.1f}" y1="{mid - 4:.1f}" x2="{lx:.1f}" y2="{mid + 4:.1f}"/>'
                   f'<line x1="{hx:.1f}" y1="{mid - 4:.1f}" x2="{hx:.1f}" y2="{mid + 4:.1f}"/></g>')
        detail: str = f"{library}: median {duration(median)}, fastest {duration(low)}, slowest {duration(high)}"
        out.append(f'<g><title>{escape(detail)}</title>'
                   + text(max(hx, plot_x + median * scale) + 6, mid + 4, duration(median), 12, theme["fg"], 500) + "</g>")
    return "\n".join(out), (top - y) + rows_h + 22


def cases_chart(system: str, documents: dict[str, Result], mode: str) -> str:
    theme: dict[str, str] = THEMES[mode]
    dark: bool = mode == "dark"
    body: list[str]
    y: float
    body, y = header(system, environment(documents), "From one write until every reader has the new value",
                     "Median of each case's samples; the whisker spans the fastest and slowest sample. Each case has "
                     "its own scale, starting at zero. Shorter is faster.", theme, dark)
    order: list[tuple[str, str]] = []
    rows: dict[str, dict[str, Entry | None]] = {}
    for library in LIBRARIES:
        for case in entries(documents.get(library), "cases"):
            name: str = str(case.get("name"))
            if name in UNCHARTED:
                continue
            if name not in rows:
                order.append((name, str(case.get("what", ""))))
                rows[name] = {lib: None for lib in LIBRARIES}
            rows[name][library] = case
    out: str
    tall: float
    y += 12
    # The parallel case leads, at full width: it is the work lithia is built for.
    for name, what in [c for c in order if c[0] == "parallel"]:
        body.append(text(MARGIN, y, "Parallel work", 17, theme["fg"], 600))
        out, tall = panel(MARGIN, y + 16, WIDTH - 2 * MARGIN, name, what, rows[name], theme, dark)
        body.append(out)
        y += 16 + tall + 30
    rest: list[tuple[str, str]] = [c for c in order if c[0] != "parallel"]
    if rest:
        body.append(text(MARGIN, y, "Synchronous work", 17, theme["fg"], 600))
        y += 16
    for start in range(0, len(rest), 2):
        heights: list[float] = []
        for column, (name, what) in enumerate(rest[start:start + 2]):
            out, tall = panel(MARGIN + column * (PANEL + GAP), y, PANEL, name, what, rows[name], theme, dark)
            body.append(out)
            heights.append(tall)
        y += max(heights) + 18
    foot: list[str]
    foot, tall = footer(system, documents, y + 6, theme)
    return svg(body + foot, y + 6 + tall, f"lithia, Leptos, Dioxus and Sycamore in each case on "
               f"{SYSTEMS.get(system, system)}", theme)


def rate(per_second: float) -> str:
    """Nodes per second, as `2.1 M/s`."""
    if per_second <= 0:
        return "0"
    for limit, suffix in ((1e9, "G"), (1e6, "M"), (1e3, "k")):
        if per_second >= limit:
            return f"{per_second / limit:.3g} {suffix}/s"
    return f"{per_second:.3g} /s"


def line_chart(system: str, documents: dict[str, Result], chart: str, mode: str) -> str:
    """A line per library over a series: time per write, or for `throughput`, nodes computed per second."""
    theme: dict[str, str] = THEMES[mode]
    dark: bool = mode == "dark"
    series: str
    metric: str
    series, metric = CHARTS[chart]
    title: str
    note: str
    title, note = TITLES.get(chart, (chart, ""))
    lines: dict[str, list[Entry]] = {}
    axis_name: str = ""
    for library in LIBRARIES:
        for line in entries(documents.get(library), "series"):
            if line.get("name") == series:
                lines[library] = sorted(entries(line, "points"), key=lambda e: number(e.get("x")))
                axis_name = str(line.get("axis", ""))

    def values(point: Entry) -> tuple[float, float, float]:
        """The point's median and its band's two ends, in the chart's unit."""
        if metric == "rate":
            x: float = number(point.get("x"))
            per: list[float] = [x * 1e9 / stat(point, key) if stat(point, key) else 0.0
                                for key in ("median_ns", "max_ns", "min_ns")]
            return per[0], per[1], per[2]
        return stat(point, "median_ns"), stat(point, "min_ns"), stat(point, "max_ns")

    xs: list[float] = sorted({number(p.get("x")) for points in lines.values() for p in points})
    lows: list[float] = [values(p)[1] for points in lines.values() for p in points]
    top: float = max((values(p)[2] for points in lines.values() for p in points), default=0.0)
    # A sweep over powers of ten has a logarithmic x axis, and a logarithmic time axis, so every point stays
    # readable; throughput keeps a linear axis from zero.
    log_x: bool = bool(xs) and xs[0] > 0 and xs[-1] / xs[0] >= 100
    log_y: bool = log_x and metric == "time" and min(lows, default=0.0) > 0
    scale_note: str
    if log_y:
        scale_note = (" Both axes are logarithmic: each gridline is ten times the last, and equal gaps between lines "
                      "are equal ratios.")
    elif log_x:
        scale_note = f" The {axis_name} axis is logarithmic; the throughput axis is linear from zero."
    else:
        scale_note = " The time axis starts at zero."
    body: list[str]
    y: float
    body, y = header(system, environment(documents), title, note + " Lines join medians; bands span the fastest and "
                     "slowest sample." + scale_note, theme, dark)
    left: float = MARGIN + 62
    right: float = WIDTH - MARGIN - 104
    plot_top: float = y + 8
    plot_h: float = 320
    axis: list[float]
    if log_y:
        axis = [10.0 ** e for e in range(math.floor(math.log10(min(lows))), math.ceil(math.log10(top)) + 1)]
    else:
        axis = ticks(top)

    def px(value: float) -> float:
        if log_x:
            return left + (math.log10(value) - math.log10(xs[0])) / (math.log10(xs[-1]) - math.log10(xs[0])) * (right - left)
        span: float = (xs[-1] - xs[0]) if len(xs) > 1 else 1.0
        return left + (value - xs[0]) / span * (right - left)

    def py(value: float) -> float:
        if log_y:
            share: float = (math.log10(value) - math.log10(axis[0])) / (math.log10(axis[-1]) - math.log10(axis[0]))
            return plot_top + plot_h - share * plot_h
        return plot_top + plot_h - value / axis[-1] * plot_h

    def label(value: float) -> str:
        if metric == "rate":
            return rate(value)
        return tick(value, value) if log_y else tick(value, axis[-1])

    for value in axis:
        gy: float = py(value)
        body.append(f'<line x1="{left:.1f}" y1="{gy:.1f}" x2="{right:.1f}" y2="{gy:.1f}" stroke="{theme["grid"]}"/>')
        body.append(text(left - 10, gy + 4, label(value), 11, theme["muted"], anchor="end"))
    for value in xs:
        body.append(text(px(value), plot_top + plot_h + 18, grouped(value), 11, theme["muted"], anchor="middle"))
    body.append(text((left + right) / 2, plot_top + plot_h + 40, axis_name, 12, theme["muted"], anchor="middle"))
    ends: list[tuple[float, str]] = []
    for library in LIBRARIES:
        points: list[Entry] = lines.get(library, [])
        if not points:
            continue
        fill: str = color(library, dark)
        band: str = (" ".join(f"{px(number(p.get('x'))):.1f},{py(values(p)[2]):.1f}" for p in points) + " "
                     + " ".join(f"{px(number(p.get('x'))):.1f},{py(values(p)[1]):.1f}" for p in reversed(points)))
        body.append(f'<polygon points="{band}" fill="{fill}" opacity="0.14"/>')
        path: str = " ".join(f"{px(number(p.get('x'))):.1f},{py(values(p)[0]):.1f}" for p in points)
        body.append(f'<polyline points="{path}" fill="none" stroke="{fill}" stroke-width="2" '
                    f'stroke-linejoin="round" stroke-linecap="round"/>')
        for p in points:
            mid: float
            low: float
            high: float
            mid, low, high = values(p)
            kind: str = "nodes computed per second" if metric == "rate" else "per write"
            detail: str = (f"{library}, {grouped(number(p.get('x')))} {axis_name}: {label(mid)} {kind} (median; "
                           f"samples from {label(low)} to {label(high)})")
            body.append(f'<g><title>{escape(detail)}</title><circle cx="{px(number(p.get("x"))):.1f}" '
                        f'cy="{py(mid):.1f}" r="4" fill="{fill}" stroke="{theme["bg"]}" stroke-width="2"/></g>')
        ends.append((py(values(points[-1])[0]), library))
    # Direct labels at the lines' ends, nudged apart so none overlap.
    ends.sort()
    placed: list[float] = []
    for end_y, library in ends:
        label_y: float = max(end_y, placed[-1] + 16) if placed else end_y
        placed.append(label_y)
        body.append(f'<rect x="{right + 14:.1f}" y="{label_y - 6:.1f}" width="10" height="3" rx="1.5" '
                    f'fill="{color(library, dark)}"/>')
        body.append(text(right + 30, label_y, library, 12, theme["fg"]))
    foot: list[str]
    tall: float
    bottom: float = plot_top + plot_h + 60
    foot, tall = footer(system, documents, bottom, theme)
    return svg(body + foot, bottom + tall, f"{title}, lithia, Leptos, Dioxus and Sycamore on "
               f"{SYSTEMS.get(system, system)}", theme)


def table(found: dict[str, dict[str, Result]]) -> str:
    out: list[str] = [
        "<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->", "<!-- SPDX-License-Identifier: MPL-2.0 -->", "",
        "# Comparison results", "",
        "Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which `crates/compare` "
        "writes on GitHub-hosted runners. Times are per iteration: one write, then reading every leaf. Each sample "
        "times enough iterations to take about 10 ms, and each library's values are checked after every sample. "
        f"The charts leave out {' and '.join(sorted(UNCHARTED))}; their numbers are here.", "",
    ]
    for system in sorted(found, key=lambda s: list(SYSTEMS).index(s) if s in SYSTEMS else 99):
        documents: dict[str, Result] = found[system]
        env: dict[str, object] = environment(documents)
        out += [f"## {SYSTEMS.get(system, system)}", "",
                f"{runner(env)}; {hardware(env)}; "
                f"{env.get('rustc')}, {env.get('profile')} build, {allocator(documents)}; tokio {env.get('tokio')}; commit "
                f"`{str(env.get('commit') or 'unknown')[:12]}`, run {env.get('run') or 'local'}, {when(env)}.", ""]
        for library in LIBRARIES:
            if d := documents.get(library):
                out.append(f"- **{library}** (`{d.get('package')}` {d.get('version')}): {d.get('api')}; {d.get('how')}.")
        out += ["", "| case | " + " | ".join(LIBRARIES) + " |", "|---|" + "---:|" * len(LIBRARIES)]
        names: list[str] = []
        for library in LIBRARIES:
            names += [str(c.get("name")) for c in entries(documents.get(library), "cases") if str(c.get("name")) not in names]
        for name in names:
            cells: list[str] = []
            for library in LIBRARIES:
                hit: list[Entry] = [c for c in entries(documents.get(library), "cases") if c.get("name") == name]
                cells.append(cell(hit[0]) if hit else "—")
            out.append(f"| {name} | " + " | ".join(cells) + " |")
        for series in ("width", "work"):
            rows: dict[str, dict[float, Entry]] = {}
            axis_name: str = series
            for library in LIBRARIES:
                for line in entries(documents.get(library), "series"):
                    if line.get("name") == series:
                        axis_name = str(line.get("axis", series))
                        rows[library] = {number(p.get("x")): p for p in entries(line, "points")}
            if not rows:
                continue
            out += ["", f"| {axis_name} | " + " | ".join(LIBRARIES) + " |", "|---:|" + "---:|" * len(LIBRARIES)]
            for x in sorted({x for points in rows.values() for x in points}):
                out.append(f"| {grouped(x)} | " + " | ".join(
                    cell(rows[lib][x]) if x in rows.get(lib, {}) else "—" for lib in LIBRARIES) + " |")
        out += ["", "Each cell: median (fastest–slowest sample).", ""]
    return "\n".join(out)


def cell(entry: Entry) -> str:
    return f"{duration(stat(entry, 'median_ns'))} ({duration(stat(entry, 'min_ns'))}–{duration(stat(entry, 'max_ns'))})"


def picture(base: str, system: str, chart: str, where: str) -> str:
    """A chart in light and dark for a README, linked to the chart on its own."""
    alt: str = f"{ALT[chart]}, lithia, Leptos, Dioxus and Sycamore, {where}"
    return (f'<a href="{base}/{system}-{chart}-light.svg" title="Open the chart; hover ⓘ for the machine and versions">\n'
            f'<picture>\n  <source media="(prefers-color-scheme: dark)" srcset="{base}/{system}-{chart}-dark.svg">\n'
            f'  <img alt="{escape(alt)}" src="{base}/{system}-{chart}-light.svg" width="100%">\n</picture>\n</a>')


def machines(comparative: Path) -> dict[str, dict[str, dict[str, Result]]]:
    """Each machine's results under `comparative`, by OS, then by library; the runners' set lives on `stats`."""
    found: dict[str, dict[str, dict[str, Result]]] = {}
    for folder in sorted(comparative.iterdir() if comparative.is_dir() else []):
        if folder.is_dir() and folder.name != RUNNERS and (results := load(folder)):
            found[folder.name] = results
    return found


def readme_block(comparative: Path) -> str:
    """The README's charts: GitHub's runners first, then each machine with a set under `comparative`."""
    runners: str = f"{RAW}/stats/docs/comparative/{RUNNERS}/charts"
    out: list[str] = [README_START, "", "### On GitHub's runners", ""]
    out += ["\n\n".join(picture(runners, "linux", chart, "on a GitHub-hosted Linux runner") for chart in ALT), ""]
    for system in ("macos", "windows"):
        name: str = SYSTEMS[system]
        out += ["<details>", f"<summary>{name}</summary>", "",
                "\n\n".join(picture(runners, system, chart, f"on a GitHub-hosted {name} runner") for chart in ALT),
                "", "</details>", ""]
    sets: dict[str, dict[str, dict[str, Result]]] = machines(comparative)
    if sets:
        out += ["### On our own machines", ""]
    for machine, systems in sets.items():
        for system, documents in systems.items():
            env: dict[str, object] = environment(documents)
            base: str = f"{RAW}/nightly/docs/comparative/{machine}/charts"
            drawn: list[str] = [c for c in ALT if (comparative / machine / "charts" / f"{system}-{c}-light.svg").exists()]
            out += ["<details>", f"<summary><b>{escape(machine)}</b>: {escape(hardware(env))}; "
                    f"{escape(str(env.get('os_version') or SYSTEMS.get(system, system)))}; {escape(allocator(documents))}"
                    f"</summary>", "", "\n\n".join(picture(base, system, c, f"on {machine}") for c in drawn), "",
                    "</details>", ""]
    return "\n".join(out + [README_END])


def update_readme(readme: Path, comparative: Path) -> bool:
    """Replaces the README's chart block; true when that changed it."""
    current: str = readme.read_text(encoding="utf-8")
    start: int = current.find(README_START)
    end: int = current.find(README_END)
    if start < 0 or end < start:
        print(f"{readme} has no chart block to replace")
        return False
    updated: str = current[:start] + readme_block(comparative) + current[end + len(README_END):]
    if updated != current:
        readme.write_text(updated, encoding="utf-8", newline="\n")
    return updated != current


def index(comparative: Path) -> str:
    """docs/comparative/README.md: every set of results and where it ran."""
    out: list[str] = [
        "<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->", "<!-- SPDX-License-Identifier: MPL-2.0 -->", "",
        "# Comparison results", "",
        "`crates/compare` runs the same cases on lithia, Leptos, Dioxus and Sycamore. Each folder here holds one "
        "machine's results, written by `.github/scripts/compare_local.py` and named after the machine; the "
        "GitHub-hosted runners' results are written after every release to "
        f"[`{RUNNERS}` on the `stats` branch](https://github.com/{REPO}/blob/stats/docs/comparative/{RUNNERS}/README.md). "
        "Everything below was detected by the runs themselves.", "",
        "| set | machine | system | compiler and allocator | commit | date | results |",
        "|---|---|---|---|---|---|---|",
    ]
    for machine, systems in machines(comparative).items():
        for system, documents in systems.items():
            env: dict[str, object] = environment(documents)
            out.append(f"| {machine} | {hardware(env)} | {env.get('os_version') or SYSTEMS.get(system, system)} "
                       f"{env.get('arch', '')} | {env.get('rustc')}, {allocator(documents)} | "
                       f"`{str(env.get('commit') or 'unknown')[:12]}` | {when(env)} | "
                       f"[numbers]({machine}/README.md), [charts]({machine}/charts) |")
    return "\n".join(out) + "\n"


def main(argv: list[str]) -> int:
    if "--readme" in argv:
        comparative: Path = ROOT / "docs/comparative"
        (comparative / "README.md").write_text(index(comparative), encoding="utf-8", newline="\n")
        print(f"wrote {comparative / 'README.md'}")
        print("README.md's charts " + ("updated" if update_readme(ROOT / "README.md", comparative) else "unchanged"))
        return 0
    data: Path = Path(argv[argv.index("--data") + 1]) if "--data" in argv[:-1] else ROOT / "docs/comparative"
    found: dict[str, dict[str, Result]] = load(data)
    if not found:
        print(f"no results under {data}: nothing to chart")
        return 0
    charts: Path = data / "charts"
    charts.mkdir(parents=True, exist_ok=True)
    for system, documents in found.items():
        for mode in THEMES:
            drawn: dict[str, str] = {"cases": cases_chart(system, documents, mode)}
            for chart, (series, _) in CHARTS.items():
                if any(line.get("name") == series for d in documents.values() for line in entries(d, "series")):
                    drawn[chart] = line_chart(system, documents, chart, mode)
            for name, content in drawn.items():
                path: Path = charts / f"{system}-{name}-{mode}.svg"
                path.write_text(content, encoding="utf-8", newline="\n")
                print(f"wrote {path}")
    (data / "README.md").write_text(table(found), encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
