#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Charts the comparison results lithia-compare writes, one light and one dark SVG per OS.

  compare_plot.py [--data DIR]

Reads DIR/<library>/<os>.json (default docs/comparative) and writes DIR/charts/<os>-light.svg,
DIR/charts/<os>-dark.svg and DIR/README.md, which lists every number and the environment it came from.
Every case gets its own panel and its own linear axis from zero: bars are medians, whiskers span
the fastest and slowest sample, and each value is printed.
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
# Light and dark steps of a palette checked for colour-vision separation; identity is also in each row's label.
COLORS: dict[str, tuple[str, str]] = {
    "lithia": ("#257de0", "#338ced"), "leptos": ("#f47230", "#e76624"),
    "dioxus": ("#00b894", "#00a888"), "sycamore": ("#f2a600", "#d28e05"),
}
THEMES: dict[str, dict[str, str]] = {
    "light": {"bg": "#ffffff", "fg": "#1d1d1f", "muted": "#6e6e73", "grid": "#e8e8ed", "whisker": "#1d1d1f"},
    "dark": {"bg": "#0d1117", "fg": "#e6edf3", "muted": "#8b949e", "grid": "#30363d", "whisker": "#e6edf3"},
}
FONT: str = "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI', 'Helvetica Neue', Helvetica, Arial, sans-serif"

WIDTH: int = 960
MARGIN: int = 36
GAP: int = 36
PANEL: int = (WIDTH - 2 * MARGIN - GAP) // 2
LABEL: int = 70
VALUE: int = 76
ROW: int = 26
BAR: int = 14

Result = dict[str, object]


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


def cases(document: Result) -> list[dict[str, object]]:
    listed: object = document.get("cases", [])
    return [c for c in listed if isinstance(c, dict)] if isinstance(listed, list) else []


def duration(ns: float) -> str:
    if ns < 1_000:
        return f"{ns:.0f} ns"
    unit: str
    scaled: float
    unit, scaled = ("µs", ns / 1e3) if ns < 1e6 else (("ms", ns / 1e6) if ns < 1e9 else ("s", ns / 1e9))
    digits: int = 0 if scaled >= 100 else (1 if scaled >= 10 else 2)
    return f"{scaled:.{digits}f} {unit}"


def tick(value: float, top: float) -> str:
    """An axis label in the unit of the axis's top, without trailing zeros."""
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
    count: int = math.ceil(top / step)
    return [i * step for i in range(count + 1)]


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


def bar(x: float, y: float, length: float, color: str) -> str:
    """A bar anchored at the axis, its data end rounded."""
    r: float = min(4.0, length / 2, BAR / 2)
    if length <= 0:
        return ""
    return (f'<path d="M{x:.1f},{y:.1f} h{length - r:.1f} a{r},{r} 0 0 1 {r},{r} v{BAR - 2 * r:.1f} '
            f'a{r},{r} 0 0 1 {-r},{r} h{-(length - r):.1f} z" fill="{color}"/>')


def panel(x: float, y: float, width: float, name: str, what: str, rows: dict[str, dict[str, object] | None],
          theme: dict[str, str], dark: bool) -> tuple[str, float]:
    """One case's panel at (x, y); returns its SVG and height."""
    out: list[str] = [text(x, y + 14, name, 15, theme["fg"], 600)]
    lines: list[str] = wrap(what, int(width / 7))
    for i, line in enumerate(lines):
        out.append(text(x, y + 34 + 16 * i, line, 12, theme["muted"]))
    top: float = y + 34 + 16 * len(lines)
    plot_x: float = x + LABEL
    plot_w: float = width - LABEL - VALUE
    highest: float = max((number(r.get("max_ns")) for r in rows.values() if r), default=0.0)
    axis: list[float] = ticks(highest)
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
        result: dict[str, object] | None = rows.get(library)
        if not result:
            out.append(text(plot_x + 4, mid + 4, "no result", 11, theme["muted"]))
            continue
        median: float = number(result.get("median_ns"))
        low: float = number(result.get("min_ns"))
        high: float = number(result.get("max_ns"))
        out.append(bar(plot_x, row_y, median * scale, COLORS[library][1 if dark else 0]))
        lx: float = plot_x + low * scale
        hx: float = plot_x + high * scale
        out.append(f'<g stroke="{theme["whisker"]}" stroke-width="1.25" opacity="0.7">'
                   f'<line x1="{lx:.1f}" y1="{mid:.1f}" x2="{hx:.1f}" y2="{mid:.1f}"/>'
                   f'<line x1="{lx:.1f}" y1="{mid - 4:.1f}" x2="{lx:.1f}" y2="{mid + 4:.1f}"/>'
                   f'<line x1="{hx:.1f}" y1="{mid - 4:.1f}" x2="{hx:.1f}" y2="{mid + 4:.1f}"/></g>')
        detail: str = f"{library}: median {duration(median)}, fastest {duration(low)}, slowest {duration(high)}"
        out.append(f'<g><title>{escape(detail)}</title>'
                   + text(max(hx, plot_x + median * scale) + 6, mid + 4, duration(median), 12, theme["fg"], 500)
                   + "</g>")
    return "\n".join(out), (top - y) + rows_h + 22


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
    image: object = env.get("runner_image")
    version: object = env.get("runner_image_version")
    if isinstance(image, str):
        return f"GitHub-hosted {image}" + (f" ({version})" if isinstance(version, str) else "")
    return f"{env.get('os', '?')} {env.get('arch', '')}".strip()


def versions(documents: dict[str, Result]) -> str:
    return ", ".join(f"{d.get('package')} {d.get('version')}" for lib in LIBRARIES if (d := documents.get(lib)))


def chart(system: str, documents: dict[str, Result], mode: str) -> str:
    theme: dict[str, str] = THEMES[mode]
    dark: bool = mode == "dark"
    env: dict[str, object] = environment(documents)
    body: list[str] = [text(MARGIN, 44, "From one write until every reader has the new value", 22, theme["fg"], 600)]
    for i, line in enumerate(wrap(f"{SYSTEMS.get(system, system)}, {runner(env)}. Median of each case's samples; the "
                                  "whisker spans the fastest and slowest sample. Each case has its own scale, "
                                  "starting at zero. Shorter is faster.", 120)):
        body.append(text(MARGIN, 68 + 18 * i, line, 13, theme["muted"]))
    legend_y: float = 118
    lx: float = MARGIN
    for library in LIBRARIES:
        body.append(f'<rect x="{lx:.1f}" y="{legend_y - 10:.1f}" width="12" height="12" rx="3" '
                    f'fill="{COLORS[library][1 if dark else 0]}"/>')
        body.append(text(lx + 18, legend_y, library, 12, theme["fg"]))
        lx += 18 + 8 * len(library) + 28
    order: list[tuple[str, str]] = []
    rows: dict[str, dict[str, dict[str, object] | None]] = {}
    for library in LIBRARIES:
        for case in cases(documents.get(library, {})):
            name: str = str(case.get("name"))
            if name not in rows:
                order.append((name, str(case.get("what", ""))))
                rows[name] = {lib: None for lib in LIBRARIES}
            rows[name][library] = case
    y: float = legend_y + 40
    svg: str
    tall: float
    # The parallel case leads, at full width: it is the work lithia is built for.
    lead: list[tuple[str, str]] = [c for c in order if c[0] == "parallel"]
    rest: list[tuple[str, str]] = [c for c in order if c[0] != "parallel"]
    for name, what in lead:
        body.append(text(MARGIN, y, "Parallel work", 17, theme["fg"], 600))
        svg, tall = panel(MARGIN, y + 16, WIDTH - 2 * MARGIN, name, what, rows[name], theme, dark)
        body.append(svg)
        y += 16 + tall + 30
    if rest:
        body.append(text(MARGIN, y, "Synchronous work", 17, theme["fg"], 600))
        y += 16
    for start in range(0, len(rest), 2):
        heights: list[float] = []
        for column, (name, what) in enumerate(rest[start:start + 2]):
            svg, tall = panel(MARGIN + column * (PANEL + GAP), y, PANEL, name, what, rows[name], theme, dark)
            body.append(svg)
            heights.append(tall)
        y += max(heights) + 18
    detail: list[str] = [f"{SYSTEMS.get(system, system)}: {runner(env)}", f"CPU: {env.get('cpu') or 'unknown'}, "
                         f"{env.get('logical_cores')} logical cores", f"Compiler: {env.get('rustc')}, "
                         f"{env.get('profile')} build; tokio {env.get('tokio')}"]
    for library in LIBRARIES:
        if d := documents.get(library):
            detail.append(f"{d.get('package')} {d.get('version')}: {d.get('api')}; {d.get('how')}")
    detail.append(f"Commit {str(env.get('commit') or 'unknown')[:12]}, run {env.get('run') or 'local'}, {when(env)}")
    foot: list[str] = [f"{runner(env)} · {env.get('cpu') or 'CPU unknown'}, {env.get('logical_cores')} logical cores · "
                       f"{env.get('rustc')}", f"{versions(documents)} · {when(env)}"]
    y += 6
    body.append(f'<line x1="{MARGIN}" y1="{y:.1f}" x2="{WIDTH - MARGIN}" y2="{y:.1f}" stroke="{theme["grid"]}"/>')
    body.append(f'<g><title>{escape(chr(10).join(detail))}</title>'
                f'<circle cx="{MARGIN + 9}" cy="{y + 25:.1f}" r="9" fill="none" stroke="{theme["muted"]}" stroke-width="1.5"/>'
                + text(MARGIN + 9, y + 30, "i", 12, theme["muted"], 700, "middle") + "</g>")
    for i, line in enumerate(foot):
        body.append(text(MARGIN + 28, y + 22 + 16 * i, line, 11, theme["muted"]))
    height: float = y + 58
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height:.0f}" '
            f'viewBox="0 0 {WIDTH} {height:.0f}" font-family="{FONT}" role="img">\n'
            f'<title>lithia compared with Leptos, Dioxus and Sycamore on {SYSTEMS.get(system, system)}</title>\n'
            f'<rect width="100%" height="100%" fill="{theme["bg"]}"/>\n' + "\n".join(body) + "\n</svg>\n")


def table(found: dict[str, dict[str, Result]]) -> str:
    out: list[str] = [
        "<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->", "<!-- SPDX-License-Identifier: MPL-2.0 -->", "",
        "# Comparison results", "",
        "Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which "
        "`crates/compare` writes on GitHub-hosted runners. Times are per iteration: one write, then "
        "reading every leaf. Each sample times enough iterations to take about 10 ms; each library is "
        "checked to have computed the right values after every sample.", "",
    ]
    for system in sorted(found, key=lambda s: list(SYSTEMS).index(s) if s in SYSTEMS else 99):
        documents: dict[str, Result] = found[system]
        env: dict[str, object] = environment(documents)
        out += [f"## {SYSTEMS.get(system, system)}", "",
                f"{runner(env)}; {env.get('cpu') or 'CPU unknown'}, {env.get('logical_cores')} logical cores; "
                f"{env.get('rustc')}, {env.get('profile')} build; tokio {env.get('tokio')}; commit "
                f"`{str(env.get('commit') or 'unknown')[:12]}`, run {env.get('run') or 'local'}, {when(env)}.", ""]
        for library in LIBRARIES:
            if d := documents.get(library):
                out.append(f"- **{library}** (`{d.get('package')}` {d.get('version')}): {d.get('api')}; {d.get('how')}.")
        out += ["", "| case | " + " | ".join(LIBRARIES) + " |", "|---|" + "---:|" * len(LIBRARIES)]
        names: list[str] = []
        for library in LIBRARIES:
            names += [str(c.get("name")) for c in cases(documents.get(library, {})) if str(c.get("name")) not in names]
        for name in names:
            cells: list[str] = []
            for library in LIBRARIES:
                hit: list[dict[str, object]] = [c for c in cases(documents.get(library, {})) if c.get("name") == name]
                cells.append(f"{duration(number(hit[0].get('median_ns')))} ({duration(number(hit[0].get('min_ns')))}"
                             f"–{duration(number(hit[0].get('max_ns')))})" if hit else "—")
            out.append(f"| {name} | " + " | ".join(cells) + " |")
        out += ["", "Each cell: median (fastest–slowest sample).", ""]
    return "\n".join(out)


def main(argv: list[str]) -> int:
    data: Path = Path(argv[argv.index("--data") + 1]) if "--data" in argv[:-1] else ROOT / "docs/comparative"
    found: dict[str, dict[str, Result]] = load(data)
    if not found:
        print(f"no results under {data}: nothing to chart")
        return 0
    charts: Path = data / "charts"
    charts.mkdir(parents=True, exist_ok=True)
    for system, documents in found.items():
        for mode in THEMES:
            path: Path = charts / f"{system}-{mode}.svg"
            path.write_text(chart(system, documents, mode), encoding="utf-8", newline="\n")
            print(f"wrote {path}")
    (data / "README.md").write_text(table(found), encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
