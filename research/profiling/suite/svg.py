# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Charts as SVG without scripts: a heatmap and ranked bars, light and dark, with tooltips from `<title>`."""

from collections.abc import Callable
from html import escape

# The sequential ramp, light to dark (one hue, blue); a light page shows step 0 nearest the surface.
RAMP: list[str] = ["#cce3fd", "#b6d5f8", "#9dc8f7", "#84b9f3", "#6aabf1", "#519ced", "#338ced", "#257de0",
                   "#2370cd", "#1b64be", "#1757ac", "#0f4a96", "#0e3d7e"]
# The diverging pair: blue for less, red for more, gray for no change; six steps an arm, then each mode's.
LESS_LIGHT: list[str] = ["#dbeafc", "#b6d5f8", "#84b9f3", "#519ced", "#257de0", "#1757ac"]
MORE_LIGHT: list[str] = ["#fbdcdc", "#f7b4b4", "#f38a8b", "#ef6566", "#ec4647", "#c42f30"]
LESS_DARK: list[str] = ["#1d2f45", "#1d4f86", "#1f64b0", "#2a7bd6", "#338ced", "#84b9f3"]
MORE_DARK: list[str] = ["#45282a", "#7e3232", "#a33a3b", "#c84647", "#eb6263", "#f39495"]
STEPS: int = len(RAMP) - 1
ARM: int = len(LESS_LIGHT)
CHAR: float = 6.4


def _luminance(hex_color: str) -> float:
    channels: list[float] = [int(hex_color[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    linear: list[float] = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]


def _ink(fill: str) -> str:
    return "#ffffff" if _luminance(fill) < 0.3 else "#0b0b0b"


def _palette(dark: bool) -> str:
    """The fill and text rules of every ramp step for one mode."""
    ramp: list[str] = list(reversed(RAMP)) if dark else RAMP
    rules: list[str] = [f".c{i}{{fill:{c}}}.ct{i}{{fill:{_ink(c)}}}" for i, c in enumerate(ramp)]
    less: list[str] = LESS_DARK if dark else LESS_LIGHT
    more: list[str] = MORE_DARK if dark else MORE_LIGHT
    middle: str = "#383838" if dark else "#efefef"
    diverging: dict[int, str] = {0: middle, **{-(i + 1): c for i, c in enumerate(less)},
                                 **{i + 1: c for i, c in enumerate(more)}}
    rules += [f".d{k if k >= 0 else 'm' + str(-k)}{{fill:{c}}}.dt{k if k >= 0 else 'm' + str(-k)}{{fill:{_ink(c)}}}"
              for k, c in diverging.items()]
    return "".join(rules)


LIGHT: str = ("--surface:#ffffff;--ink:#191919;--ink2:#666666;--grid:#e7e7e7;--axis:#c2c2c2;--series:#257de0;"
              "--none:#f4f4f4")
DARK: str = ("--surface:#191919;--ink:#efefef;--ink2:#9c9c9c;--grid:#303030;--axis:#474747;--series:#338ced;"
             "--none:#222222")
def style() -> str:
    """The stylesheet every chart needs, light and dark, following the page's `data-theme` where it has one."""
    dark_rules: str = _palette(True)
    scoped_media: str = "".join(f":root:where(:not([data-theme=\"light\"])) .viz {r}}}" for r in dark_rules.split("}") if r)
    scoped_theme: str = "".join(f":root[data-theme=\"dark\"] .viz {r}}}" for r in dark_rules.split("}") if r)
    light_rules: str = "".join(f".viz {r}}}" for r in _palette(False).split("}") if r)
    return (f".viz{{{LIGHT};color-scheme:light}}"
            f"@media (prefers-color-scheme: dark){{:root:where(:not([data-theme=\"light\"])) .viz{{{DARK};color-scheme:dark}}"
            f"{scoped_media}}}"
            f":root[data-theme=\"dark\"] .viz{{{DARK};color-scheme:dark}}{scoped_theme}"
            ".viz text{font:12px system-ui,-apple-system,\"Segoe UI\",sans-serif;fill:var(--ink)}"
            ".viz text.label{fill:var(--ink2)}.viz text.value{font-variant-numeric:tabular-nums}"
            ".viz text.cell-value{font-size:11px;font-variant-numeric:tabular-nums}"
            ".viz .bar{fill:var(--series)}.viz .none{fill:var(--none)}.viz .baseline{stroke:var(--axis);stroke-width:1}"
            f"{light_rules}")


def standalone(svg: str) -> str:
    """`svg` as a file of its own, its stylesheet inside."""
    return svg.replace("<svg ", f"<svg xmlns=\"http://www.w3.org/2000/svg\" ", 1).replace(
        "<!--style-->", f"<style>{style()}</style>", 1)


def heatmap(rows: list[str], columns: list[str], values: list[list[float | None]], scale: float,
            text: Callable[[float], str], tips: list[list[str]], diverging: bool = False,
            label: str = "") -> str:
    """Rows by columns, each cell shaded by its value on [0, scale] (or [-scale, scale] when diverging)."""
    cell_w: float = 54.0
    cell_h: float = 24.0
    left: float = 12 + CHAR * max((len(r) for r in rows), default=4)
    top: float = 12 + 0.62 * CHAR * max((len(c) for c in columns), default=4)
    width: float = left + cell_w * len(columns) + 8 + 0.5 * CHAR * len(columns[-1] if columns else "")
    height: float = top + cell_h * len(rows) + 8
    parts: list[str] = [f'<svg viewBox="0 0 {width:.0f} {height:.0f}" width="{width:.0f}" height="{height:.0f}"'
                        f' role="img" aria-label="{escape(label)}"><!--style--><g class="viz">']
    for j, column in enumerate(columns):
        x: float = left + cell_w * j + cell_w / 2
        parts.append(f'<text class="label" transform="translate({x:.1f},{top - 6:.1f}) rotate(-38)">{escape(column)}</text>')
    for i, row in enumerate(rows):
        y: float = top + cell_h * i
        parts.append(f'<text class="label" x="{left - 8:.1f}" y="{y + cell_h / 2 + 4:.1f}" text-anchor="end">{escape(row)}</text>')
        for j, value in enumerate(values[i]):
            x = left + cell_w * j
            if value is None or abs(value) < 0.0005:
                tip_none: str = escape(tips[i][j]) if tips else ""
                parts.append(f'<g><title>{tip_none}</title>'
                             f'<rect class="none" x="{x + 1:.1f}" y="{y + 1:.1f}" width="{cell_w - 2:.1f}" height="{cell_h - 2:.1f}" rx="3"/></g>')
                continue
            if diverging:
                step: int = round(max(-1.0, min(1.0, value / scale if scale else 0.0)) * ARM)
                name: str = f"{step}" if step >= 0 else f"m{-step}"
                fill, ink = f"d{name}", f"dt{name}"
            else:
                level: int = round(max(0.0, min(1.0, value / scale if scale else 0.0)) * STEPS)
                fill, ink = f"c{level}", f"ct{level}"
            tip: str = escape(tips[i][j]) if tips else ""
            parts.append(f'<g><title>{tip}</title><rect class="{fill}" x="{x + 1:.1f}" y="{y + 1:.1f}"'
                         f' width="{cell_w - 2:.1f}" height="{cell_h - 2:.1f}" rx="3"/>'
                         f'<text class="cell-value {ink}" x="{x + cell_w / 2:.1f}" y="{y + cell_h / 2 + 4:.1f}"'
                         f' text-anchor="middle">{escape(text(value))}</text></g>')
    parts.append("</g></svg>")
    return "".join(parts)


def bars(items: list[tuple[str, float, str]], text: Callable[[float], str], label: str = "",
         length: float = 360.0) -> str:
    """Ranked horizontal bars, one series: each item's name, value and tooltip; the value at the bar's tip."""
    bar_h: float = 18.0
    pitch: float = 26.0
    left: float = 12 + CHAR * max((len(name) for name, _, _ in items), default=4)
    largest: float = max((v for _, v, _ in items), default=1.0) or 1.0
    width: float = left + length + 70
    height: float = pitch * len(items) + 10
    parts: list[str] = [f'<svg viewBox="0 0 {width:.0f} {height:.0f}" width="{width:.0f}" height="{height:.0f}"'
                        f' role="img" aria-label="{escape(label)}"><!--style--><g class="viz">']
    for i, (name, value, tip) in enumerate(items):
        y: float = 5 + pitch * i
        w: float = max(0.0, value) / largest * length
        r: float = min(4.0, w / 2, bar_h / 2)
        path: str = (f"M{left:.1f},{y:.1f}h{w - r:.1f}a{r:.1f},{r:.1f} 0 0 1 {r:.1f},{r:.1f}v{bar_h - 2 * r:.1f}"
                     f"a{r:.1f},{r:.1f} 0 0 1 {-r:.1f},{r:.1f}h{-(w - r):.1f}z") if w > 0 else ""
        parts.append(f'<g><title>{escape(tip)}</title>'
                     f'<text class="label" x="{left - 8:.1f}" y="{y + bar_h / 2 + 4:.1f}" text-anchor="end">{escape(name)}</text>'
                     + (f'<path class="bar" d="{path}"/>' if path else "")
                     + f'<text class="value" x="{left + w + 6:.1f}" y="{y + bar_h / 2 + 4:.1f}">{escape(text(value))}</text></g>')
    parts.append(f'<line class="baseline" x1="{left:.1f}" y1="2" x2="{left:.1f}" y2="{height - 4:.1f}"/></g></svg>')
    return "".join(parts)
