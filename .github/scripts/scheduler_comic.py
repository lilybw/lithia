# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0
"""Draws docs/design/scheduler: an app whose async fetcher reads an async and a sync source, as SVG panels."""

from __future__ import annotations

import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Literal, TypeAlias

NodeName: TypeAlias = str
Look: TypeAlias = Literal["idle", "changed", "running", "equal", "quiet"]
Dot: TypeAlias = Literal["waiting", "released"]
StateName: TypeAlias = Literal["Ready", "Pending", "Failed", "Ghost"]
LaneLook: TypeAlias = Literal["event", "newest", "done", "dropped", "note", "wait"]

W: int = 500
H: int = 356
HEAD_W: int = 384
GAP_X: int = 16
GAP_Y: int = 26
LANE_STEP: int = 21
BAND_H: int = 236
CAPTION_CHARS: int = 70

LIGHT: dict[str, str] = {
    "ink": "#1d1a22", "muted": "#6b6575", "surface": "#ffffff", "panel": "#fbf9fd", "line": "#c4bdcc",
    "lithia": "#69008e", "tint": "#f2e7f7", "narr": "#f4f1f6", "quiet": "#9a94a3",
}
DARK: dict[str, str] = {
    "ink": "#ece8f1", "muted": "#a8a1b3", "surface": "#1e1b22", "panel": "#151317", "line": "#4c4654",
    "lithia": "#b771ff", "tint": "#2d2338", "narr": "#221f27", "quiet": "#958e9f",
}
# Each rule's colours name a palette key in braces; the light palette is the default, the dark one follows the reader's
# setting. Plain classes rather than CSS variables, so renderers without custom properties draw it too.
RULES: str = """
.page { fill:{surface}; }
.panel { fill:{panel}; stroke:{ink}; stroke-width:2; }
.title { font:700 17px Inter, system-ui, sans-serif; fill:{ink}; }
.num { font:700 13px Inter, system-ui, sans-serif; fill:{surface}; }
.num.long { font:700 11px Inter, system-ui, sans-serif; }
.numbg { fill:{lithia}; }
.edge { stroke:{line}; stroke-width:2; fill:none; }
.edge.hot { stroke:{lithia}; }
.arrowhead { fill:{line}; }
.arrowhot { fill:{lithia}; }
.node { fill:{surface}; stroke:{line}; stroke-width:1.5; }
.node.changed { fill:{tint}; stroke:{lithia}; stroke-width:2.5; }
.node.running { fill:{surface}; stroke:{lithia}; stroke-width:2.5; stroke-dasharray:6 4; }
.name { font:500 11.5px Inter, system-ui, sans-serif; fill:{muted}; }
.value { font:700 15px Inter, system-ui, sans-serif; fill:{ink}; }
.value.small { font:700 13px Inter, system-ui, sans-serif; }
.value2 { font:500 11.5px Inter, system-ui, sans-serif; fill:{muted}; }
.value.empty { fill:{quiet}; }
.id { font:600 10px Inter, system-ui, sans-serif; fill:{muted}; }
.asyncmark { font:italic 600 9px Inter, system-ui, sans-serif; fill:{lithia}; }
.stamp { font:600 10px "JetBrains Mono", ui-monospace, monospace; fill:{lithia}; }
.tab { fill:{surface}; stroke:{line}; stroke-width:1.2; }
.tab.Pending { stroke:{lithia}; fill:{tint}; }
.tab.Failed { fill:{ink}; stroke:{ink}; }
.tab.Ghost { fill:{panel}; stroke:{quiet}; stroke-dasharray:2 2; }
.tabtext { font:600 9px Inter, system-ui, sans-serif; fill:{muted}; }
.tabtext.Pending { fill:{lithia}; }
.tabtext.Failed { fill:{surface}; }
.entry { fill:{surface}; stroke:{lithia}; stroke-width:1.2; }
.entrytext { font:600 9.5px Inter, system-ui, sans-serif; fill:{lithia}; }
.dot-waiting { fill:{surface}; stroke:{lithia}; stroke-width:1.4; }
.dot-released { fill:{lithia}; }
.packet { fill:{lithia}; }
.packet.none { fill:{quiet}; }
.packettext { font:700 10px "JetBrains Mono", ui-monospace, monospace; fill:{surface}; }
.packettext.small { font:700 8px "JetBrains Mono", ui-monospace, monospace; }
.window { fill:{surface}; stroke:{lithia}; stroke-width:1.2; }
.windowtext { font:600 10px Inter, system-ui, sans-serif; fill:{lithia}; }
.lanesep { stroke:{line}; stroke-width:1; stroke-dasharray:2 3; }
.lanename { font:600 10px Inter, system-ui, sans-serif; fill:{muted}; }
.lanesub { font:400 9px Inter, system-ui, sans-serif; fill:{quiet}; }
.chip { fill:{tint}; stroke:{lithia}; stroke-width:1.2; }
.chip.dropped { fill:{surface}; stroke:{quiet}; stroke-dasharray:3 2; }
.chiptext { font:600 9.5px Inter, system-ui, sans-serif; fill:{lithia}; }
.chiptext.dropped { fill:{muted}; }
.event { font:600 9.5px "JetBrains Mono", ui-monospace, monospace; fill:{muted}; }
.event.newest { fill:{lithia}; }
.note { font:italic 500 9.5px Inter, system-ui, sans-serif; fill:{muted}; }
.wait { stroke:{lithia}; stroke-width:1.4; stroke-dasharray:5 4; fill:none; }
.waittext { font:italic 500 9.5px Inter, system-ui, sans-serif; fill:{lithia}; }
.narr { fill:{narr}; stroke:{ink}; stroke-width:1.5; }
.caption { font:400 13px Inter, system-ui, sans-serif; fill:{ink}; }
.bubble { fill:{surface}; stroke:{ink}; stroke-width:1.5; }
.mask { fill:{surface}; }
.say { font:500 12px Inter, system-ui, sans-serif; fill:{ink}; }
.codeline { font:500 10px "JetBrains Mono", ui-monospace, monospace; fill:{ink}; }
.codekey { font:600 10px "JetBrains Mono", ui-monospace, monospace; fill:{lithia}; }
.card { fill:{surface}; stroke:{line}; stroke-width:1.2; }
.cardhead { font:700 12.5px Inter, system-ui, sans-serif; fill:{ink}; }
.cardtext { font:400 12px Inter, system-ui, sans-serif; fill:{ink}; }
.cardmuted { font:400 11.5px Inter, system-ui, sans-serif; fill:{muted}; }
.option { font:700 13px "JetBrains Mono", ui-monospace, monospace; fill:{lithia}; }
.legendtext { font:400 10.5px Inter, system-ui, sans-serif; fill:{muted}; }
.window { fill:{surface}; stroke:{ink}; stroke-width:1.5; }
.windowbar { fill:{narr}; stroke:{ink}; stroke-width:1.5; }
.windowtext { font:700 15px Inter, system-ui, sans-serif; fill:{ink}; }
.windowsub { font:500 12px Inter, system-ui, sans-serif; fill:{muted}; }
.cell { fill:{surface}; stroke:{line}; stroke-width:1.2; }
.cell.changed { fill:{tint}; stroke:{lithia}; stroke-width:1.6; }
.cellvalue { font:700 12.5px Inter, system-ui, sans-serif; fill:{ink}; }
.colhead { font:600 11px Inter, system-ui, sans-serif; fill:{muted}; }
.mark { font:600 11px Inter, system-ui, sans-serif; fill:{lithia}; }
.later { fill:{lithia}; }
.latertext { font:700 11px Inter, system-ui, sans-serif; fill:{surface}; }
"""


def rules(palette: dict[str, str]) -> str:
    """The style rules with one palette's colours filled in."""
    out: str = RULES
    for key, colour in palette.items():
        out = out.replace("{" + key + "}", colour)
    return out


STYLE: str = (
    "<style>" + rules(LIGHT) + "@media (prefers-color-scheme: dark) {" + rules(DARK) + "}</style>"
)


@dataclass
class NodeBox:
    """Where a node sits in a panel and how big its box is."""

    x: float
    y: float
    width: float = 112
    height: float = 46


BOXES: dict[NodeName, NodeBox] = {
    "region": NodeBox(70, 92),
    "user": NodeBox(70, 206),
    "profile": NodeBox(240, 150),
    "screen": NodeBox(420, 150, 136, 56),
}
IDS: dict[NodeName, int] = {"region": 1, "user": 2, "profile": 3, "screen": 4}
# Nodes whose body is async: their runs get tasks of their own (spec §11.4 step 4).
ASYNC: set[NodeName] = {"user", "profile"}
# Each edge as a cubic curve: start, two control points, end.
EDGES: dict[tuple[NodeName, NodeName], tuple[tuple[float, float], ...]] = {
    ("region", "profile"): ((126, 92), (156, 92), (150, 142), (180, 142)),
    ("user", "profile"): ((126, 206), (156, 206), (150, 158), (180, 158)),
    ("profile", "screen"): ((296, 150), (320, 150), (324, 150), (348, 150)),
    ("user", "screen"): ((126, 216), (250, 264), (334, 252), (360, 182)),
}


def bezier(points: tuple[tuple[float, float], ...], t: float) -> tuple[float, float]:
    """The point at `t` along a cubic curve."""
    (x0, y0), (x1, y1), (x2, y2), (x3, y3) = points
    u: float = 1 - t
    return (
        u ** 3 * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t ** 3 * x3,
        u ** 3 * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t ** 3 * y3,
    )


@dataclass
class Packet:
    """A release on its way along an edge: the stamp it carries, or none for no change."""

    edge: tuple[NodeName, NodeName]
    stamp: str | None


@dataclass
class Bubble:
    """A line a node says in a panel."""

    text: str
    at: tuple[int, int]
    tail: tuple[int, int]


@dataclass
class Panel:
    """One beat: what each node shows, the entries open, the releases travelling, and the caption."""

    number: str
    title: str
    values: dict[NodeName, str]
    states: dict[NodeName, StateName]
    caption: list[str]
    looks: dict[NodeName, Look] = field(default_factory=dict)
    stamps: dict[NodeName, str] = field(default_factory=dict)
    entries: dict[NodeName, list[list[Dot]]] = field(default_factory=dict)
    packets: list[Packet] = field(default_factory=list)
    hot: set[tuple[NodeName, NodeName]] = field(default_factory=set)
    bubbles: list[Bubble] = field(default_factory=list)
    window: str = ""


@dataclass
class LaneItem:
    """One thing in a task's lane, at a beat of its row: an event, a poll or run, a note, or a wait."""

    text: str
    look: LaneLook
    beat: int
    at: float
    until: tuple[int, float] | None = None


@dataclass
class Lane:
    """What one task does across a row's beats, left to right in time."""

    task: str
    sub: str
    items: list[LaneItem]


@dataclass
class Row:
    """One act of the story: a card on the left, its beats, its task lanes, and what fills the row's end."""

    beats: list[Panel]
    lanes: list[Lane]


@dataclass
class PolicyCard:
    """One card of the band: where something acts, and what it does there."""

    option: str
    sections: str
    acts: str
    body: list[str]
    tabs: list[tuple[StateName, str]] = field(default_factory=list)


def esc(text: str) -> str:
    """Escapes text for SVG."""
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def check_caption(number: str, lines: list[str], width: float = W) -> None:
    """Refuses a caption longer than three lines or wider than the narration box of a panel `width` wide."""
    if len(lines) > 3:
        raise ValueError(f"panel {number}: caption has {len(lines)} lines")
    for line in lines:
        if len(line) > CAPTION_CHARS * width / W:
            raise ValueError(f"panel {number}: caption line too long ({len(line)}): {line}")


def frame(number: str, title: str, width: float, height: float) -> list[str]:
    """A panel's border, number and title."""
    out: list[str] = [f'<rect class="panel" x="4" y="4" width="{width - 8}" height="{height - 8}" rx="14"/>']
    if number:
        out.append('<circle class="numbg" cx="30" cy="30" r="13"/>')
        cls: str = "num long" if len(number) > 1 else "num"
        out.append(f'<text class="{cls}" x="30" y="34.5" text-anchor="middle">{esc(number)}</text>')
        out.append(f'<text class="title" x="52" y="36">{esc(title)}</text>')
    else:
        out.append(f'<text class="title" x="20" y="36">{esc(title)}</text>')
    return out


def narration(lines: list[str], top: float, width: float) -> list[str]:
    """The narration box and its caption lines."""
    out: list[str] = [f'<rect class="narr" x="18" y="{top}" width="{width - 36}" height="86" rx="6"/>']
    for i, line in enumerate(lines):
        out.append(f'<text class="caption" x="30" y="{top + 24 + 19 * i}">{esc(line)}</text>')
    return out


def tab_width(state: StateName) -> float:
    """How wide a state tab is drawn."""
    return 10 + 5.2 * len(state)


def state_tab(x: float, y: float, state: StateName) -> list[str]:
    """A tab naming the state readers see; on a node it sits on the top edge, which covers its foot."""
    return [
        f'<rect class="tab {state}" x="{x}" y="{y - 13}" width="{tab_width(state)}" height="19" rx="3"/>',
        f'<text class="tabtext {state}" x="{x + 5}" y="{y - 3.5}">{state}</text>',
    ]


def window_pill(text: str, width_of_panel: float) -> list[str]:
    """A pill at a panel's top right naming the window the panel is in."""
    width: float = 16 + 5.6 * len(text)
    return [
        f'<rect class="window" x="{width_of_panel - 18 - width}" y="20" width="{width}" height="20" rx="10"/>',
        f'<text class="windowtext" x="{width_of_panel - 18 - width / 2}" y="33.5" text-anchor="middle">'
        f'{esc(text)}</text>',
    ]


def entry_pill(cx: float, top: float, dots: list[Dot]) -> list[str]:
    """An entry: one dot per release it waits for, filled once the release is in."""
    width: float = 44 + 13 * len(dots) if dots else 40
    ex: float = cx - width / 2
    out: list[str] = [
        f'<rect class="entry" x="{ex}" y="{top}" width="{width}" height="17" rx="8.5"/>',
        f'<text class="entrytext" x="{ex + 8}" y="{top + 12}">entry</text>',
    ]
    for i, dot in enumerate(dots):
        out.append(f'<circle class="dot-{dot}" cx="{ex + 46 + 13 * i}" cy="{top + 8.5}" r="4.2"/>')
    return out


def draw_graph(panel: Panel) -> list[str]:
    """The four nodes, their edges, releases in flight and speech bubbles."""
    out: list[str] = []
    for edge, points in EDGES.items():
        (x0, y0), (x1, y1), (x2, y2), (x3, y3) = points
        cls: str = "edge hot" if edge in panel.hot else "edge"
        out.append(f'<path class="{cls}" d="M{x0},{y0} C{x1},{y1} {x2},{y2} {x3},{y3}" marker-end="url(#arrow)"/>')
    for packet in panel.packets:
        px, py = bezier(EDGES[packet.edge], 0.5)
        label: str = packet.stamp if packet.stamp is not None else "no change"
        # A release with no change gets a narrower label, so it fits between two boxes on a short edge.
        width: float = 12 + 6.4 * len(label) if packet.stamp is not None else 10 + 4.9 * len(label)
        cls = "packet" if packet.stamp is not None else "packet none"
        text_cls: str = "packettext" if packet.stamp is not None else "packettext small"
        out.append(f'<rect class="{cls}" x="{px - width / 2}" y="{py - 9}" width="{width}" height="18" rx="9"/>')
        out.append(f'<text class="{text_cls}" x="{px}" y="{py + 3.5}" text-anchor="middle">{esc(label)}</text>')
    for name, box in BOXES.items():
        look: Look = panel.looks.get(name, "idle")
        left: float = box.x - box.width / 2
        top: float = box.y - box.height / 2
        out.extend(state_tab(left + 6, top, panel.states[name]))
        out.append(f'<rect class="node {look}" x="{left}" y="{top}" width="{box.width}" height="{box.height}" '
                   f'rx="10"/>')
        out.append(f'<text class="id" x="{left + 8}" y="{top + 16}">#{IDS[name]}</text>')
        # An async node's name moves left to leave its mark room.
        name_x: float = box.x - 6 if name in ASYNC else box.x + 6
        out.append(f'<text class="name" x="{name_x}" y="{top + 16}" text-anchor="middle">{name}</text>')
        lines: list[str] = panel.values[name].split("\n")
        if lines == [""]:
            out.append(f'<text class="value empty" x="{box.x}" y="{top + 37}" text-anchor="middle">""</text>')
        elif len(lines) == 1:
            out.append(f'<text class="value" x="{box.x}" y="{top + 37}" text-anchor="middle">{esc(lines[0])}</text>')
        else:
            out.append(f'<text class="value small" x="{box.x}" y="{top + 34}" text-anchor="middle">'
                       f'{esc(lines[0])}</text>')
            out.append(f'<text class="value2" x="{box.x}" y="{top + 49}" text-anchor="middle">{esc(lines[1])}</text>')
        if name in ASYNC:
            out.append(f'<text class="asyncmark" x="{left + box.width - 7}" y="{top + 16}" '
                       f'text-anchor="end">async</text>')
        if name in panel.stamps:
            out.append(f'<text class="stamp" x="{left + box.width - 6}" y="{top - 4}" text-anchor="end">'
                       f'v {esc(panel.stamps[name])}</text>')
        pills: list[list[Dot]] = panel.entries.get(name, [])
        for i, dots in enumerate(pills):
            # Two entries of one node, in two windows, sit side by side.
            offset: float = (i - (len(pills) - 1) / 2) * 62
            out.extend(entry_pill(box.x + offset, top + box.height + 4, dots))
    for bubble in panel.bubbles:
        bx, by = bubble.at
        width = 18 + 6.6 * len(bubble.text)
        tx, ty = bubble.tail
        base: float = by + 2 if ty < by else by + 26
        out.append(f'<path class="bubble" d="M{bx + 14},{base} L{tx},{ty} L{bx + 30},{base} Z"/>')
        out.append(f'<rect class="bubble" x="{bx}" y="{by}" width="{width}" height="28" rx="14"/>')
        mask_y: float = by + 1.5 if ty < by else by + 22.5
        out.append(f'<rect x="{bx + 11}" y="{mask_y}" width="22" height="4" class="mask"/>')
        out.append(f'<text class="say" x="{bx + 9}" y="{by + 18.5}">{esc(bubble.text)}</text>')
    return out


def draw(panel: Panel, ox: float = 0, oy: float = 0) -> str:
    """One beat's SVG, offset by `ox`, `oy`."""
    check_caption(panel.number, panel.caption)
    out: list[str] = [f'<g transform="translate({ox},{oy})">']
    out.extend(frame(panel.number, panel.title, W, H))
    if panel.window:
        out.extend(window_pill(panel.window, W))
    out.extend(draw_graph(panel))
    out.extend(narration(panel.caption, H - 100, W))
    out.append("</g>")
    return "\n".join(out)


# The app, as written. spec §3.1: a plain source; an async function named bare, called and its future awaited, which
# makes an async source node taking init; a derived node whose body's value is a future, which makes it async, reading
# what it needs into owned values for the future, as `fetch_user(*id.get())` does; §3.4: a state reader as a
# dependency; §4.4: profile starts at Profile::default().
CODE: list[str] = [
    "async fn current_user() -> User { /* local db */ }",
    "async fn fetch_profile(id: UserId, at: Region)",
    "    -> Profile { /* remote api */ }",
    "",
    "let region = node!(Region::Eu);",
    "let user = node!(current_user, { init: User::guest() });",
    "let profile = node!(|user, region|",
    "    fetch_profile(user.get().id, *region.get()));",
    "let screen = node!(|user, profile,",
    "        profile.node.state() as loading|",
    "    greet(&user.get(), &profile.get(), *loading.get()));",
    "lithia::flush().await;",
]


def draw_code_card(ox: float, oy: float) -> str:
    """The app's code and the key to the marks."""
    out: list[str] = [f'<g transform="translate({ox},{oy})">']
    out.extend(frame("", "The app", HEAD_W, H))
    for i, line in enumerate(CODE):
        cls: str = "codekey" if line.startswith(("let", "lithia", "async fn")) else "codeline"
        out.append(f'<text class="{cls}" x="20" y="{62 + 14 * i}" xml:space="preserve">{esc(line)}</text>')
    top: float = 62 + 14 * len(CODE) + 12
    out.extend(state_tab(20, top + 4, "Pending"))
    out.append(f'<text class="legendtext" x="72" y="{top}">the state its readers see</text>')
    out.append(f'<text class="stamp" x="214" y="{top}">v t1</text>')
    out.append(f'<text class="legendtext" x="244" y="{top}">version</text>')
    top += 22
    out.extend(entry_pill(56, top - 12, ["released", "waiting"]))
    out.append(f'<text class="legendtext" x="100" y="{top}">an entry: releases in, and due</text>')
    top += 22
    out.append(f'<rect class="packet" x="20" y="{top - 12}" width="30" height="18" rx="9"/>')
    out.append(f'<text class="packettext" x="35" y="{top + 0.5}" text-anchor="middle">t2</text>')
    out.append(f'<rect class="packet none" x="54" y="{top - 12}" width="54" height="18" rx="9"/>')
    out.append(f'<text class="packettext small" x="81" y="{top}" text-anchor="middle">no change</text>')
    out.append(f'<text class="legendtext" x="116" y="{top}">a release, with its change</text>')
    top += 22
    out.append(f'<rect class="chip" x="20" y="{top - 11}" width="40" height="15" rx="7.5"/>')
    out.append(f'<text class="chiptext" x="26" y="{top}">poll 1</text>')
    out.append(f'<path class="wait" d="M64,{top - 3.5} L104,{top - 3.5}"/>')
    out.append(f'<text class="legendtext" x="112" y="{top}">a task polls, then waits for its future</text>')
    out.append("</g>")
    return "\n".join(out)


def draw_meanwhile(ox: float, oy: float, title: str, screen: tuple[str, str], states: list[tuple[str, StateName, str]],
                   what_if: list[str]) -> str:
    """A row's opening card: time has passed, and what the app shows while its tasks wait."""
    out: list[str] = [f'<g transform="translate({ox},{oy})">']
    out.extend(frame("", title, HEAD_W, H))
    out.append('<text class="cardmuted" x="20" y="62">Meanwhile, the app shows:</text>')
    out.append(f'<rect class="window" x="20" y="74" width="{HEAD_W - 40}" height="78" rx="8"/>')
    out.append(f'<rect class="windowbar" x="20" y="74" width="{HEAD_W - 40}" height="16" rx="8"/>')
    out.append(f'<text class="windowtext" x="{HEAD_W / 2}" y="117" text-anchor="middle">{esc(screen[0])}</text>')
    out.append(f'<text class="windowsub" x="{HEAD_W / 2}" y="138" text-anchor="middle">{esc(screen[1])}</text>')
    out.append('<text class="cardmuted" x="20" y="176">and its readers see:</text>')
    for i, (name, state, value) in enumerate(states):
        y: float = 200 + 24 * i
        out.append(f'<text class="name" x="20" y="{y}">{esc(name)}</text>')
        out.extend(state_tab(80, y + 4, state))
        out.append(f'<text class="cardtext" x="{90 + tab_width(state)}" y="{y}">{esc(value)}</text>')
    for i, line in enumerate(what_if):
        out.append(f'<text class="cardmuted" x="20" y="{268 + 17 * i}">{esc(line)}</text>')
    out.append("</g>")
    return "\n".join(out)


# The values and states readers see at each beat.
CREATED: dict[NodeName, str] = {"region": "Eu", "user": "Guest", "profile": "\u2014", "screen": ""}
GUEST_SCREEN: dict[NodeName, str] = {**CREATED, "screen": "Hello, Guest\nloading\u2026"}
LOGGED_IN: dict[NodeName, str] = {**GUEST_SCREEN, "user": "Lily"}
LILY_LOADING: dict[NodeName, str] = {**LOGGED_IN, "screen": "Hello, Lily\nloading\u2026"}
FETCHED: dict[NodeName, str] = {**LILY_LOADING, "profile": "3 orders"}
DONE: dict[NodeName, str] = {**FETCHED, "screen": "Hello, Lily\n3 orders"}
ALL_PENDING: dict[NodeName, StateName] = {"region": "Ready", "user": "Pending", "profile": "Pending",
                                          "screen": "Pending"}
SCREEN_READY: dict[NodeName, StateName] = {**ALL_PENDING, "screen": "Ready"}
USER_READY: dict[NodeName, StateName] = {**SCREEN_READY, "user": "Ready"}
ALL_READY: dict[NodeName, StateName] = {**USER_READY, "profile": "Ready"}


def act_startup() -> Row:
    """Act 1: the startup batch, both async runs' first polls, and screen on what is known."""
    beats: list[Panel] = [
        # spec §3.1 and §4.4 (an async source starts with init; a derived node with init or K::default()), §7.1 (a
        # new node does not run until the batch recording its creation is delivered), §5.3 and §7.6 (derived and
        # async source nodes are Pending, and stabilized so, from creation until their first item).
        Panel("1", "Created in one poll", CREATED, ALL_PENDING, [
            "The nodes are created in one poll and linked at once, but none runs",
            "until the batch is delivered. user and profile hold initial values,",
            "and every node with a body reads Pending until its first item.",
        ]),
        # spec §6.2 item 3 (flush delivers the batch), §7.1 (it seeds new nodes' first runs), §7.2 Framing ("A seed
        # opens its node's entry, then frames the node's children"), §11.4 step 2.
        Panel("2", "flush() seeds and frames", CREATED, ALL_PENDING, [
            "flush() delivers the batch. It seeds a propagation window with three",
            "first runs: a seed opens its node's entry, then frames its children:",
            "profile waits on user, screen on both. region has no body, no run.",
        ], entries={"user": [[]], "profile": [["waiting"]], "screen": [["waiting", "waiting"]]},
            window="startup window"),
        # spec §11.4 step 4 (async runs get tasks of their own), §7.3 item 2 (at the first suspension a run releases its
        # children; no item, no change), §7.2 Running (a first run is runnable whatever the stamps), §7.6.
        Panel("3", "Two tasks, two waits", CREATED, ALL_PENDING, [
            "user's run, the future of current_user(), has a task of its own; it",
            "suspends on the db and releases its children with no change. profile's",
            "first run, its own task too, fetches for Guest and suspends likewise.",
        ], looks={"user": "running", "profile": "running"},
            entries={"screen": [["released", "released"]]},
            packets=[Packet(("user", "profile"), None), Packet(("user", "screen"), None),
                     Packet(("profile", "screen"), None)],
            window="startup window"),
        # spec §7.2 Running, §11.4 step 4 (a run task keeps the runs its step readies and runs them after its poll),
        # §8 (a pending node never blocks the graph), §7.1 and §11.3 (suspended runs hold no entry; the window settles;
        # flush returns, never waiting for async results).
        Panel("4", "screen shows what is known", GUEST_SCREEN, SCREEN_READY, [
            "screen's first run is due and its entry is full, so profile's task",
            "runs it right after its poll: Hello, Guest, loading. Suspended runs",
            "hold no entry, so the startup window settles and flush() returns.",
        ], looks={"user": "running", "profile": "running", "screen": "changed"}, stamps={"screen": "t1"},
            window="startup window"),
    ]
    lanes: list[Lane] = [
        Lane("main task", "the main thread", [
            LaneItem("flush(): deliver, frame", "event", 1, 0.06),
            LaneItem("waits for the window", "note", 1, 0.5),
            LaneItem("flush() returns", "newest", 3, 0.6),
        ]),
        Lane("user's run", "current_user(), a task of its own", [
            LaneItem("poll 1", "done", 2, 0.06),
            LaneItem("awaits the local db", "wait", 2, 0.2, until=(4, 0.0)),
        ]),
        Lane("profile, run 1", "a task of its own", [
            LaneItem("poll 1", "done", 2, 0.55),
            LaneItem("#4 screen", "done", 3, 0.04),
            LaneItem("awaits fetch_profile(Guest)", "wait", 3, 0.22, until=(4, 0.0)),
        ]),
    ]
    return Row(beats, lanes)


def act_logged_in() -> Row:
    """Act 2: the db answers, the Guest fetch is superseded, and screen reruns for Lily."""
    beats: list[Panel] = [
        # spec §7.1 and §7.3 item 3 (a later poll's delivery opens a child window, where the item is framed and released
        # like a write), §11.4 step 5 (its stamp), §8 and §7.6 (an async source is Pending until its item; stabilized Ready).
        Panel("5", "The db answers: Lily", LOGGED_IN, USER_READY, [
            "The db answers: Lily. user's task is woken, and its second poll",
            "completes current_user(), publishing Lily as t2: user reads Ready.",
            "A later poll delivers into a child window, user's, like a write.",
        ], looks={"user": "changed", "profile": "running"}, stamps={"user": "t2", "screen": "t1"},
            entries={"profile": [["released"]], "screen": [["released", "waiting"]]},
            packets=[Packet(("user", "profile"), "t2"), Packet(("user", "screen"), "t2")],
            hot={("user", "profile"), ("user", "screen")}, window="user's window"),
        # spec §7.2 During a run (an entry runnable with a change supersedes the run in flight), §7.3 item 4 (cancel flag
        # and wake; an async run is aborted when its poll returns; its windows pass to the new run, which starts once the
        # old one has stopped).
        Panel("6", "The Guest fetch is superseded", LOGGED_IN, USER_READY, [
            "profile's entry is runnable with a change while its Guest fetch is in",
            "flight, so that run is superseded: woken, and dropped before its body",
            "polls again. A new run takes over its windows and fetches for Lily.",
        ], looks={"user": "changed", "profile": "running"}, stamps={"user": "t2", "screen": "t1"},
            entries={"screen": [["released", "waiting"]]},
            bubbles=[Bubble("now for Lily", (214, 56), (278, 125))], window="user's window"),
        # spec §7.3 item 2 (the new run's first suspension releases its children), §7.2 Running (screen runnable for
        # user's change), §11.4 step 4 (kept by the run task), §11.3 (nothing waits for the child window).
        Panel("7", "screen: Hello, Lily", LILY_LOADING, USER_READY, [
            "The new run suspends, releasing screen with no change. screen holds",
            "both releases, user's with a change, so it reruns: Hello, Lily,",
            "loading. user's window settles, though nothing was waiting for it.",
        ], looks={"user": "changed", "profile": "running", "screen": "changed"},
            stamps={"user": "t2", "screen": "t3"}, packets=[Packet(("profile", "screen"), None)],
            window="user's window"),
    ]
    lanes: list[Lane] = [
        Lane("user's run", "woken on any worker", [
            LaneItem("", "wait", 0, 0.0, until=(0, 0.1)),
            LaneItem("poll 2: Lily", "done", 0, 0.1),
            LaneItem("ends", "note", 0, 0.32),
        ]),
        Lane("profile, run 1", "the Guest fetch", [
            LaneItem("", "wait", 0, 0.0, until=(1, 0.06)),
            LaneItem("woken, dropped", "dropped", 1, 0.06),
            LaneItem("its future is never polled again", "note", 1, 0.3),
        ]),
        Lane("profile, run 2", "a new task", [
            LaneItem("poll 1", "done", 1, 0.84),
            LaneItem("#4 screen", "done", 2, 0.04),
            LaneItem("awaits fetch_profile(Lily)", "wait", 2, 0.22, until=(3, 0.0)),
        ]),
    ]
    return Row(beats, lanes)


def act_fetched() -> Row:
    """Act 3: the fetch answers in two child windows, and screen runs once on both."""
    beats: list[Panel] = [
        # spec §7.3 item 4 (the new run took over the old run's windows), §7.1 (a later delivery opens one child window per
        # window the run serves), §7.3 item 3, §11.4 step 5, §7.6 (the run's end tells Ready).
        Panel("8", "The fetch completes", FETCHED, ALL_READY, [
            "The fetch completes: profile publishes Lily's data as t4, and reads",
            "Ready. Its run serves both earlier windows, so the answer opens a",
            "child window under each, and screen gets an entry in both.",
        ], looks={"profile": "changed"}, stamps={"profile": "t4", "screen": "t3"},
            entries={"screen": [["released"], ["released"]]}, packets=[Packet(("profile", "screen"), "t4 \u00d72")],
            hot={("profile", "screen")}, window="two child windows"),
        # spec §7.2 Running ("All entries runnable at once coalesce into one run"), §11.4 step 4, §11.3 (flush never
        # waits for async results; lithia::testing::settled waits until a node's descendants hold no entry or run).
        Panel("9", "screen runs once", DONE, ALL_READY, [
            "Both of screen's entries are runnable at once, so they coalesce into",
            "one run, on settled inputs: Hello, Lily, 3 orders. Every window",
            "settles: testing::settled(&user) returns. flush() did long ago.",
        ], looks={"profile": "changed", "screen": "changed"}, stamps={"profile": "t4", "screen": "t5"},
            window="two child windows"),
    ]
    lanes: list[Lane] = [
        Lane("profile, run 2", "woken on any worker", [
            LaneItem("", "wait", 0, 0.0, until=(0, 0.08)),
            LaneItem("poll 2: Lily's data", "done", 0, 0.08),
            LaneItem("#4 screen", "done", 1, 0.04),
            LaneItem("ends", "note", 1, 0.22),
        ]),
    ]
    return Row(beats, lanes)


def beat_x(beat: int, at: float) -> float:
    """The x, within a row, of a point `at` across a beat column."""
    return HEAD_W + GAP_X + beat * (W + GAP_X) + at * W


def draw_lanes(row: Row, top: float) -> list[str]:
    """A row's task lanes under its beats: polls and runs as chips, waits as dashed lines."""
    out: list[str] = []
    right: float = beat_x(len(row.beats), 0) - GAP_X
    out.append(f'<line class="lanesep" x1="10" y1="{top - 10}" x2="{right}" y2="{top - 10}"/>')
    for index, lane in enumerate(row.lanes):
        cy: float = top + 8 + LANE_STEP * index
        out.append(f'<text class="lanename" x="20" y="{cy + 3.5}">{esc(lane.task)}</text>')
        out.append(f'<text class="lanesub" x="{20 + 6.2 * len(lane.task) + 6}" y="{cy + 3.5}">{esc(lane.sub)}</text>')
        for item in lane.items:
            x: float = beat_x(item.beat, item.at)
            if item.look == "wait":
                end_beat, end_at = item.until if item.until is not None else (item.beat, item.at)
                x2: float = beat_x(end_beat, end_at) - (GAP_X if end_at == 0.0 else 0) - 4
                if end_beat >= len(row.beats):
                    x2 = right + 6
                out.append(f'<path class="wait" d="M{x},{cy} L{x2},{cy}"/>')
                if item.text:
                    out.append(f'<rect class="mask" x="{x + 10}" y="{cy - 8}" width="{5.1 * len(item.text) + 8}" '
                               f'height="15"/>')
                    out.append(f'<text class="waittext" x="{x + 14}" y="{cy + 3.5}">{esc(item.text)}</text>')
            elif item.look in ("event", "newest"):
                cls: str = "event newest" if item.look == "newest" else "event"
                out.append(f'<text class="{cls}" x="{x}" y="{cy + 3.5}">{esc(item.text)}</text>')
            elif item.look == "note":
                out.append(f'<text class="note" x="{x}" y="{cy + 3.5}">{esc(item.text)}</text>')
            else:
                width: float = 12 + 5.5 * len(item.text)
                chip: str = "chip dropped" if item.look == "dropped" else "chip"
                text: str = "chiptext dropped" if item.look == "dropped" else "chiptext"
                out.append(f'<rect class="{chip}" x="{x}" y="{cy - 7.5}" width="{width}" height="15" rx="7.5"/>')
                out.append(f'<text class="{text}" x="{x + 6}" y="{cy + 3.5}">{esc(item.text)}</text>')
    return out


def lanes_height(row: Row) -> float:
    """How tall a row's lanes are."""
    return 20 + LANE_STEP * len(row.lanes)


# spec §3.4 (values read as written, states as stabilized), §7.6 (stabilized Pending from creation until the first item, and while
# a poll leaves a run suspended; a synchronous run's passing Pending never), §8 (a pending node keeps its last item).
SUMMARY_CAPTION: list[str] = [
    "Values are read as written, states as stabilized. user and profile read Pending for their whole waits, holding their",
    "last values; screen, synchronous, shows what is known at each step, and never its own passing Pending.",
]
SUMMARY_COLUMNS: list[tuple[str, str]] = [
    ("created", ""),
    ("startup window settled", "\u2191 flush() returns"),
    ("user's window settled", ""),
    ("child windows settled", "\u2191 testing::settled(&user) returns"),
]
SUMMARY_ROWS: list[tuple[str, list[tuple[StateName, str]]]] = [
    ("user", [("Pending", "Guest"), ("Pending", "Guest"), ("Ready", "Lily"), ("Ready", "Lily")]),
    ("profile", [("Pending", "\u2014"), ("Pending", "\u2014"), ("Pending", "\u2014"), ("Ready", "3 orders")]),
    ("screen", [("Pending", '""'), ("Ready", "Hello, Guest \u00b7 loading\u2026"),
                ("Ready", "Hello, Lily \u00b7 loading\u2026"), ("Ready", "Hello, Lily \u00b7 3 orders")]),
]
# The waits between the columns.
SUMMARY_WAITS: list[str] = ["", "the db answers", "the fetch completes"]


def draw_summary(ox: float, oy: float, width: float, height: float) -> str:
    """What every reader saw, from creation to the last window settling."""
    check_caption("10", SUMMARY_CAPTION, width)
    out: list[str] = [f'<g transform="translate({ox},{oy})">']
    out.extend(frame("10", "What readers saw", width, height))
    label_w: float = 90
    column_w: float = (width - 40 - label_w) / len(SUMMARY_COLUMNS)
    for c, (head, marker) in enumerate(SUMMARY_COLUMNS):
        cx: float = 20 + label_w + column_w * (c + 0.5)
        out.append(f'<text class="colhead" x="{cx}" y="72" text-anchor="middle">{esc(head)}</text>')
        if marker:
            out.append(f'<text class="mark" x="{cx}" y="{90 + 56 * len(SUMMARY_ROWS) + 8}" text-anchor="middle">'
                       f'{esc(marker)}</text>')
        if c > 0 and SUMMARY_WAITS[c - 1]:
            wx: float = 20 + label_w + column_w * c
            out.append(f'<text class="waittext" x="{wx}" y="56" text-anchor="middle">{esc(SUMMARY_WAITS[c - 1])}'
                       f' \u2192</text>')
    for r, (name, cells) in enumerate(SUMMARY_ROWS):
        y: float = 86 + 56 * r
        out.append(f'<text class="name" x="20" y="{y + 30}">{esc(name)}</text>')
        for c, (state, value) in enumerate(cells):
            x: float = 20 + label_w + column_w * c + 6
            changed: bool = c > 0 and (state, value) != cells[c - 1]
            cls: str = "cell changed" if changed else "cell"
            out.append(f'<rect class="{cls}" x="{x}" y="{y}" width="{column_w - 12}" height="48" rx="7"/>')
            out.extend(state_tab(x + 8, y + 19, state))
            out.append(f'<text class="cellvalue" x="{x + 10}" y="{y + 39}">{esc(value)}</text>')
    out.extend(narration(SUMMARY_CAPTION, height - 100, width))
    out.append("</g>")
    return "\n".join(out)


POLICY_CARDS: list[PolicyCard] = [
    # spec §11.4 step 4 (an async run gets a task of its own; a host keeps the synchronous runs its steps
    # ready and runs them after its own run; a closed fast path packs runs into a runner task; a slow step spreads).
    PolicyCard("where runs go", "\u00a711.4", "Each time a step readies runs: 3, 4, 6, 7, 9", [
        "user's and profile's runs, being async, get tokio tasks of their own,",
        "polled on any free worker. screen is synchronous: the task",
        "whose step readied it keeps it, and runs it right after its poll.",
        "Closed, the fast path packs runs into a runner task; slow steps spread.",
    ]),
    # spec §6.4 (an equal value changes nothing), §7.2 During a run (only a change supersedes), §7.6 (screen reads
    # user's value, not its state, so user's state change alone reruns nothing).
    PolicyCard("equals", "\u00a76.4", "Acts on every new value: user's in 5, profile's in 8", [
        "A value equal to the current one changes nothing. Had the db found no",
        "one, user's Guest would equal its init: no new version, so the Guest",
        "fetch would go on, and screen would not rerun.",
    ]),
    # spec §7.2 batches: WHOLE, §8 (no run while a window that has reached the node is still on its way), §3.2.
    PolicyCard("batches", "\u00a77.2, \u00a78", "Acts as an entry becomes ready: screen in 4, 7, 9", [
        "PARTIAL, the default, runs screen on each window as it becomes ready.",
        "WHOLE would start no run while a window that has reached it still waits;",
        "in 9 its two entries are ready at once and coalesce either way.",
    ]),
    # spec §9.1 (a panic fails the node, which keeps its last value), §9.2 (COMPLETE, PARTIAL, NONE; a pending parent
    # does not count as failed; a child failed through its parents does not run), §3.4 (the error reader), §7.6.
    PolicyCard("resilience", "\u00a79.2", "Checked as an entry becomes ready and as a run starts", [
        "If the fetch fails, profile reads Failed and keeps its last value.",
        "screen, COMPLETE by default, runs on and may read profile.node.error();",
        "under NONE it fails too, without running. Pending is never failed.",
    ], tabs=[("Failed", "")]),
    # spec §10.4 (survivors rerun at once; a framing walk opens no entry below a ghost), §10.5 (FAIL: a failed parent;
    # MASK: a ready parent, frozen; PEND: a parent pending forever, its last value kept), §3.2 (FAIL is the default).
    PolicyCard("disposed", "\u00a710.4\u20135", "Acts on disposal, and in framing", [
        "Had profile been disposed at logout, screen, alive through user, would",
        "rerun at once: FAIL, the default, shows it a failed parent, MASK a Ready",
        "one, frozen, and PEND one Pending for good, whose last value it keeps.",
    ], tabs=[("Ghost", "FAIL"), ("Ready", "MASK"), ("Pending", "PEND")]),
]


def draw_policies(ox: float, oy: float, width: float) -> str:
    """The band: where runs go, and where each policy acts in this story."""
    out: list[str] = [f'<g transform="translate({ox},{oy})">']
    out.extend(frame("11", "Where runs go, and where the policies act", width, BAND_H))
    gap: float = 14
    card_w: float = (width - 36 - (len(POLICY_CARDS) - 1) * gap) / len(POLICY_CARDS)
    for i, card in enumerate(POLICY_CARDS):
        if len(card.body) > 4:
            raise ValueError(f"card {card.option}: more than four lines")
        x: float = 18 + i * (card_w + gap)
        top: float = 54
        out.append(f'<rect class="card" x="{x}" y="{top}" width="{card_w}" height="{BAND_H - top - 18}" rx="8"/>')
        out.append(f'<text class="option" x="{x + 12}" y="{top + 23}">{esc(card.option)}</text>')
        out.append(f'<text class="cardmuted" x="{x + 16 + 7.9 * len(card.option)}" y="{top + 23}">'
                   f'{esc(card.sections)}</text>')
        out.append(f'<text class="cardmuted" x="{x + 12}" y="{top + 43}">{esc(card.acts)}</text>')
        # The states the policy can leave a node showing, right-aligned in the card's head.
        tx: float = x + card_w - 12
        for state, under in reversed(card.tabs):
            if under:
                tx -= 5.4 * len(under)
                out.append(f'<text class="note" x="{tx}" y="{top + 23}">{esc(under)}</text>')
                tx -= 4
            tx -= tab_width(state)
            out.extend(state_tab(tx, top + 27, state))
            tx -= 8
        for j, line in enumerate(card.body):
            out.append(f'<text class="cardtext" x="{x + 12}" y="{top + 68 + 18 * j}">{esc(line)}</text>')
    out.append("</g>")
    return "\n".join(out)


DEFS: str = (
    '<defs><marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" '
    'orient="auto-start-reverse"><path d="M0,1 L9,5 L0,9 Z" class="arrowhead"/></marker>'
    '<marker id="arrowhot" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="5" markerHeight="5" '
    'orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 Z" class="arrowhot"/></marker></defs>'
)


def svg(width: float, height: float, body: str, title: str) -> str:
    """A whole SVG document."""
    return (
        '<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->\n<!-- SPDX-License-Identifier: MPL-2.0 -->\n'
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" '
        f'role="img" aria-label="{esc(title)}">\n<title>{esc(title)}</title>\n{STYLE}\n{DEFS}\n{body}\n</svg>\n'
    )


def draw_opener(act: int, ox: float, oy: float) -> str:
    """The card that opens an act: the app's code, then what the app shows while its tasks wait."""
    if act == 0:
        return draw_code_card(ox, oy)
    # spec §11.3 (flush has returned; the app shows what is known while its tasks wait), §7.2 During a run and §7.3
    # item 4 (a first run is superseded at once; a replacement is protected until its item, then superseded or rerun).
    if act == 1:
        return draw_meanwhile(ox, oy, "Later: the db answers", ("Hello, Guest", "loading\u2026"),
                              [("user", "Pending", "Guest"), ("profile", "Pending", "\u2014")],
                              ["Had region changed meanwhile, the Guest fetch,",
                               "a first run, would have been superseded at once."])
    return draw_meanwhile(ox, oy, "Later: the fetch completes", ("Hello, Lily", "loading\u2026"),
                          [("user", "Ready", "Lily"), ("profile", "Pending", "\u2014")],
                          ["Had region changed now, Lily's fetch would go on:",
                           "a replacement is protected until its item, and",
                           "profile would rerun after it."])


def main() -> None:
    """Writes each panel and the whole strip, three acts of uneven length, into the folder given."""
    out: Path = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    for stale in out.glob("panel-*.svg"):
        stale.unlink()
    acts: list[Row] = [act_startup(), act_logged_in(), act_fetched()]
    strip_w: float = beat_x(len(acts[0].beats), 0) - GAP_X
    body: list[str] = []
    y: float = 0
    for index, act in enumerate(acts):
        for panel in act.beats:
            name: str = f"panel-{int(panel.number):02d}.svg"
            (out / name).write_text(svg(W, H, draw(panel), f"{panel.number}. {panel.title}"))
        body.append(draw_opener(index, 0, y))
        for b, panel in enumerate(act.beats):
            body.append(draw(panel, beat_x(b, 0), y))
        body.append(f'<g transform="translate(0,{y + H + 18})">' + "\n".join(draw_lanes(act, 0)) + "</g>")
        if index == len(acts) - 1:
            left: float = beat_x(len(act.beats), 0)
            height: float = H + lanes_height(act)
            body.append(draw_summary(left, y, strip_w - left, height))
            (out / "panel-10.svg").write_text(svg(strip_w - left, height, draw_summary(0, 0, strip_w - left, height),
                                                  "10. What readers saw"))
        y += H + 18 + lanes_height(act) + GAP_Y
    for index, title in enumerate(["The app", "Later: the db answers", "Later: the fetch completes"]):
        (out / f"card-{index + 1}.svg").write_text(svg(HEAD_W, H, draw_opener(index, 0, 0), title))
    body.append(draw_policies(0, y, strip_w))
    (out / "panel-11.svg").write_text(svg(strip_w, BAND_H, draw_policies(0, 0, strip_w), "11. Where runs go"))
    height = y + BAND_H
    page: str = f'<rect class="page" x="0" y="0" width="{strip_w}" height="{height}"/>'
    (out / "strip.svg").write_text(svg(strip_w, height, page + "\n" + "\n".join(body),
                                       "An app's async fetch through lithia"))


if __name__ == "__main__":
    main()
