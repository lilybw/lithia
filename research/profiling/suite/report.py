# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""A profile's report: one page of HTML to read, Markdown and SVG charts for a repository."""

from html import escape
from pathlib import Path

from . import svg
from .layout import short
from .summary import Summary, display

PHASE_ORDER_LAST: list[str] = ["harness", "tokio", "unattributed"]
PAGE: str = (
    ":root{--plane:#f9f9f9;--ink:#191919;--ink2:#666666;--rule:#e7e7e7;color-scheme:light}"
    "@media (prefers-color-scheme: dark){:root:not([data-theme=\"light\"]){--plane:#0b0b0b;--ink:#efefef;"
    "--ink2:#9c9c9c;--rule:#303030;color-scheme:dark}}"
    ":root[data-theme=\"dark\"]{--plane:#0b0b0b;--ink:#efefef;--ink2:#9c9c9c;--rule:#303030;color-scheme:dark}"
    "body{margin:0;background:var(--plane);color:var(--ink);font:15px/1.5 system-ui,-apple-system,\"Segoe UI\",sans-serif}"
    "main{max-width:1180px;margin:0 auto;padding:24px 16px 64px}"
    "h1{font-size:26px;margin:0 0 4px}h2{font-size:19px;margin:40px 0 6px;padding-top:16px;border-top:1px solid var(--rule)}"
    "h3{font-size:15px;margin:20px 0 6px}p,li{max-width:76ch}.meta{color:var(--ink2);margin:0 0 16px}"
    ".note{color:var(--ink2);font-size:13px}.scroll{overflow-x:auto;margin:8px 0}"
    "table{border-collapse:collapse;font-size:13px;font-variant-numeric:tabular-nums}"
    "th,td{padding:4px 10px;border-bottom:1px solid var(--rule);text-align:right;white-space:nowrap}"
    "th:first-child,td:first-child{text-align:left}th{color:var(--ink2);font-weight:600}"
    "details{margin:6px 0}summary{cursor:pointer;font-weight:600}ul.look li{margin:4px 0}"
    "td.name{text-align:left;max-width:520px;overflow:hidden;text-overflow:ellipsis}"
)


def ns(value: float) -> str:
    if value >= 1e6:
        return f"{value / 1e6:,.2f} ms"
    if value >= 1e3:
        return f"{value / 1e3:,.1f} µs"
    return f"{value:,.0f} ns"


def whole(value: float) -> str:
    """Bytes or blocks, whole where they are within a hundredth of a whole number."""
    return f"{round(value):,}".replace(",", " ") if abs(value - round(value)) < 0.01 else count(value)


def count(value: float) -> str:
    return f"{value:,.0f}".replace(",", " ") if abs(value) >= 100 else f"{value:,.1f}"


def share(value: float) -> str:
    return f"{value:.0%}" if abs(value) >= 0.095 else f"{value:.1%}"


def ordered_phases(phases: dict[str, dict[str, float]], event: str) -> list[str]:
    head: list[str] = sorted((p for p in phases if p not in PHASE_ORDER_LAST), key=lambda p: -phases[p][event])
    return head + [p for p in PHASE_ORDER_LAST if p in phases]


def phase_matrix(summary: Summary, event: str) -> tuple[list[str], list[str], list[list[float | None]], list[list[str]]]:
    """Each phase's share of each traced case's `event`, the mean across cases first."""
    derived: dict[str, object] = summary["derived"]  # type: ignore[assignment]
    phases: dict[str, dict[str, float]] = derived["phases"]  # type: ignore[assignment]
    cases: dict[str, dict[str, object]] = summary["cases"]  # type: ignore[assignment]
    names: list[str] = [n for n, c in cases.items() if "trace" in c]
    rows: list[str] = [p for p in ordered_phases(phases, event) if abs(phases[p][event]) >= 0.0005]
    values: list[list[float | None]] = []
    tips: list[list[str]] = []
    for phase in rows:
        row: list[float | None] = [phases[phase][event]]
        tip: list[str] = [f"{phase}: {share(phases[phase][event])} of {event.replace('_', ' ')}, mean over the cases"]
        for name in names:
            trace: dict[str, object] = cases[name]["trace"]  # type: ignore[assignment]
            total: float = trace["totals"][event]  # type: ignore[index]
            part: dict[str, float] | None = trace["phases"].get(phase)  # type: ignore[attr-defined]
            value: float | None = (part[event] / total) if part is not None and total else None
            row.append(value)
            tip.append(f"{name}, {phase}: {share(value or 0.0)} of {event.replace('_', ' ')}"
                       f" ({count(part[event]) if part else 0} an iteration)")
        values.append(row)
        tips.append(tip)
    return rows, ["mean"] + names, values, tips


def phase_chart(summary: Summary, event: str, label: str) -> str:
    rows, columns, values, tips = phase_matrix(summary, event)
    largest: float = max((v for row in values for v in row if v is not None), default=0.0)
    return svg.heatmap(rows, columns, values, min(largest, 0.5), share, tips, label=label)


def function_chart(summary: Summary, top: int = 15) -> str:
    functions: list[dict[str, object]] = summary["derived"]["functions"][:top]  # type: ignore[index]
    items: list[tuple[str, float, str]] = [
        (str(f["name"]), float(f["instructions"]),  # type: ignore[arg-type]
         f"{f['function']}\n{share(float(f['instructions']))} of instructions on average, "  # type: ignore[arg-type]
         f"{share(float(f['locked']))} of locked instructions; largest in {f['in']} ({share(float(f['largest']))})")  # type: ignore[arg-type]
        for f in functions]
    return svg.bars(items, share, label="Functions by mean share of instructions")


def case_rows(summary: Summary) -> list[list[str]]:
    """The overview table: one row a case."""
    cases: dict[str, dict[str, object]] = summary["cases"]  # type: ignore[assignment]
    per_case: dict[str, dict[str, float]] = summary["derived"]["per_case"]  # type: ignore[index]
    cpus: list[str] = sorted({n for c in cases.values() for n in c.get("times", {})}, key=int)  # type: ignore[attr-defined]
    rows: list[list[str]] = [["case"] + [f"time, {n} CPU{'s' if n != '1' else ''}" for n in cpus]
                             + ["instructions", "instructions a ns", "locked", "L1 misses", "allocations", "kernel",
                                "switches"]]
    for name, case in cases.items():
        times: dict[str, dict[str, float]] = case.get("times", {})  # type: ignore[assignment]
        row: dict[str, float] = per_case.get(name, {})
        rows.append([name] + [ns(times[n]["median_ns"]) if n in times else "" for n in cpus] + [
            count(row["traced_instructions"]) if "traced_instructions" in row else "",
            f"{row['instructions_per_ns']:.1f}" if "instructions_per_ns" in row else "",
            count(row["traced_locked"]) if "traced_locked" in row else "",
            count(row["traced_l1_misses"]) if "traced_l1_misses" in row else "",
            count(row["allocations"]) if "allocations" in row else "",
            share(row["kernel_share"]) if "kernel_share" in row else "",
            count(row["switches"]) if "switches" in row else "",
        ])
    return rows


def allocation_rows(summary: Summary, case: str, top: int = 8) -> list[list[str]]:
    sites: dict[str, dict[str, float]] = summary["cases"][case].get("allocations", {})  # type: ignore[index]
    rows: list[list[str]] = [["where", "allocations", "bytes"]]
    for site, figures in sorted(sites.items(), key=lambda kv: -kv[1]["allocations"])[:top]:
        name, _, place = site.partition(" (")
        rows.append([f"{display(name)} ({place}" if place else display(name), count(figures["allocations"]),
                     count(figures["bytes"])])
    return rows


def case_functions(summary: Summary, case: str, top: int = 12) -> str:
    trace: dict[str, object] = summary["cases"][case]["trace"]  # type: ignore[index]
    total: float = trace["totals"]["instructions"]  # type: ignore[index]
    functions: dict[str, dict[str, float]] = trace["functions"]  # type: ignore[assignment]
    ranked: list[tuple[str, dict[str, float]]] = sorted(functions.items(), key=lambda kv: -kv[1]["instructions"])[:top]
    items: list[tuple[str, float, str]] = [
        (display(f), v["instructions"] / total, f"{f}\n{count(v['instructions'])} instructions, {count(v['locked'])} locked,"
         f" {count(v['l1_misses'])} L1 misses an iteration") for f, v in ranked]
    return svg.bars(items, share, label=f"{case}: functions by share of instructions")


def compile_forms(summary: Summary) -> dict[str, dict[str, object]]:
    compiled: dict[str, object] = summary.get("compile") or {}  # type: ignore[assignment]
    return compiled.get("forms", {})  # type: ignore[return-value]


def per_use(row: dict[str, object], key: str) -> float:
    return float(str(row[key])) / int(str(row["invocations"]))


def compile_rows(summary: Summary) -> list[list[str]]:
    """One row a form of node!: what checking and building one invocation costs, and what it expands to."""
    rows: list[list[str]] = [["form", "check, ms", "expand", "type check", "borrow check", "release build, ms",
                              "expands to, lines", "bytes"]]
    for form, row in compile_forms(summary).items():
        passes: dict[str, float] = row["check_passes_ms"]  # type: ignore[assignment]
        uses: int = int(str(row["invocations"]))
        rows.append([f"{form}: {row['what']}", f"{per_use(row, 'check_ms'):.2f}",
                     *(f"{passes.get(p, 0.0) / uses:.2f}" for p in ("expand", "type check", "borrow check")),
                     f"{per_use(row, 'release_ms'):.2f}", f"{float(str(row['expansion_lines'])):,.0f}",
                     count(float(str(row["expansion_bytes"])))])
    return rows


def compile_chart(summary: Summary) -> str:
    forms: dict[str, dict[str, object]] = compile_forms(summary)
    items: list[tuple[str, float, str]] = sorted(
        ((form, per_use(row, "check_ms"), f"{form}: {row['what']}\n{per_use(row, 'check_ms'):.2f} ms to check,"
          f" {per_use(row, 'release_ms'):.2f} ms to build in release, an invocation")
         for form, row in forms.items()), key=lambda item: -item[1])
    return svg.bars(items, lambda v: f"{v:.2f} ms", label="Milliseconds to check one node! invocation, by form")


def layout_of(summary: Summary) -> dict[str, dict[str, dict[str, object]]]:
    return summary.get("layout") or {}  # type: ignore[return-value]


def site_name(site: str) -> str:
    """An allocation site without module paths: `new<Node<u64>> (sync.rs:427)`."""
    name, _, place = site.partition(" (")
    return short(name.replace("::<", "<")) + (f" ({place.rsplit('/', 1)[-1]}" if place else "")


def type_rows(summary: Summary) -> list[list[str]]:
    """One row a record or handle: its size, alignment and padding, and its largest fields."""
    rows: list[list[str]] = [["type", "what", "bytes", "alignment", "padding", "largest fields"]]
    for label, t in layout_of(summary).get("types", {}).items():
        listed: list[list[object]] = t["fields"]  # type: ignore[assignment]
        fields: list[list[object]] = sorted(listed, key=lambda f: -int(str(f[1])))[:4]
        rows.append([label if label == t["name"] else f"{label}: {t['name']}", str(t["what"]), whole(float(str(t["size"]))),
                     str(t["align"]), str(t["padding"]), ", ".join(f"{f[0]} {f[1]}" for f in fields)])
    return rows


def held_rows(summary: Summary) -> list[list[str]]:
    """One row a kind of node: the bytes and allocations it keeps while it lives, and where the most are."""
    rows: list[list[str]] = [["kind", "what", "bytes", "allocations", "largest allocations"]]
    for kind, v in layout_of(summary).get("held", {}).items():
        sites: dict[str, dict[str, float]] = v["sites"]  # type: ignore[assignment]
        largest: list[tuple[str, dict[str, float]]] = sorted(sites.items(), key=lambda kv: -kv[1]["bytes"])[:4]
        rows.append([kind, str(v["what"]), whole(float(str(v["bytes"]))), whole(float(str(v["allocations"]))),
                     "; ".join(f"{site_name(site)} {whole(f['bytes'])}" for site, f in largest)])
    return rows


def layout_diff_rows(base: Summary, branch: Summary) -> tuple[list[list[str]], list[list[str]]]:
    """Each type's size, and each kind of node's heap, in the base and the branch."""
    sizes: list[list[str]] = [["type", "bytes", "padding", "change"]]
    a_types: dict[str, dict[str, object]] = layout_of(base).get("types", {})
    b_types: dict[str, dict[str, object]] = layout_of(branch).get("types", {})
    for label in [t for t in a_types if t in b_types]:
        a: int = int(str(a_types[label]["size"]))
        b: int = int(str(b_types[label]["size"]))
        sizes.append([label, f"{whole(a)} → {whole(b)}", f"{a_types[label]['padding']} → {b_types[label]['padding']}",
                      f"{b - a:+}" if b != a else ""])
    # Types only one engine has, such as the records of a structure the other lacks.
    for label in [t for t in a_types if t not in b_types]:
        sizes.append([label, f"{whole(int(str(a_types[label]['size'])))} → —", f"{a_types[label]['padding']} → —", ""])
    for label in [t for t in b_types if t not in a_types]:
        sizes.append([label, f"— → {whole(int(str(b_types[label]['size'])))}", f"— → {b_types[label]['padding']}", ""])
    heap: list[list[str]] = [["kind", "bytes", "allocations", "change"]]
    a_held: dict[str, dict[str, object]] = layout_of(base).get("held", {})
    b_held: dict[str, dict[str, object]] = layout_of(branch).get("held", {})
    for kind in [k for k in a_held if k in b_held]:
        bytes_a: float = float(str(a_held[kind]["bytes"]))
        bytes_b: float = float(str(b_held[kind]["bytes"]))
        heap.append([kind, f"{whole(bytes_a)} → {whole(bytes_b)}",
                     f"{whole(float(str(a_held[kind]['allocations'])))} → {whole(float(str(b_held[kind]['allocations'])))}",
                     f"{bytes_b - bytes_a:+.0f}" if round(bytes_b - bytes_a) else ""])
    return sizes, heap


def html_table(rows: list[list[str]], names: int = 1) -> str:
    head: str = "".join(f"<th>{escape(c)}</th>" for c in rows[0])
    body: str = "".join("<tr>" + "".join(f"<td{' class=name' if i < names else ''}>{escape(c)}</td>"
                                         for i, c in enumerate(row)) + "</tr>" for row in rows[1:])
    return f'<div class="scroll"><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>'


def md_table(rows: list[list[str]]) -> str:
    lines: list[str] = ["| " + " | ".join(rows[0]) + " |", "|" + "|".join(["---"] + ["---:"] * (len(rows[0]) - 1)) + "|"]
    lines += ["| " + " | ".join(c.replace("|", "\\|") for c in row) + " |" for row in rows[1:]]
    return "\n".join(lines)


def meta_lines(summary: Summary) -> list[str]:
    meta: dict[str, object] = summary["meta"]  # type: ignore[assignment]
    skipped: dict[str, str] = meta.get("skipped", {})  # type: ignore[assignment]
    lines: list[str] = [f"Engine {meta['engine']} at {meta['commit']}, on {meta['machine']} ({meta['cpu']}, "
                        f"{meta['os']}), {meta['allocator']} allocator, {meta['date']}."]
    lines += [f"Not measured: {stage}, {why}." for stage, why in skipped.items()]
    return lines


LAYOUT: str = ("Sizes as rustc lays the types out, padding included; the stamp record at its smallest size. The"
               " heap is what one node of each kind keeps allocated once settled, from DHAT, by the line that asked"
               " for it; a handle's own bytes are its type's size.")
READING: str = ("Every figure is one iteration of a case: one write and the runs it causes, or one graph built and"
                " freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations"
                " from DHAT, kernel time and thread switches from the process's own accounting; times are native."
                " Shares weigh every case alike. On one core, time follows instructions closely; locked"
                " instructions and L1 misses cost more than their count, and more again at many cores.")


def write(summary: Summary, out: Path) -> None:
    """Writes OUT/report.html, OUT/report.md and OUT/charts/*.svg."""
    charts: Path = out / "charts"
    charts.mkdir(parents=True, exist_ok=True)
    meta: dict[str, object] = summary["meta"]  # type: ignore[assignment]
    look: list[str] = summary["derived"]["look_here"]  # type: ignore[index]
    cases: dict[str, dict[str, object]] = summary["cases"]  # type: ignore[assignment]
    traced: list[str] = [n for n, c in cases.items() if "trace" in c]
    figures: dict[str, str] = {}
    if traced:
        figures["phases"] = phase_chart(summary, "instructions", "Share of instructions by phase and case")
        figures["locked"] = phase_chart(summary, "locked", "Share of locked instructions by phase and case")
        figures["misses"] = phase_chart(summary, "l1_misses", "Share of L1 misses by phase and case")
        figures["functions"] = function_chart(summary)
    if compile_forms(summary):
        figures["compile"] = compile_chart(summary)
    for name, chart in figures.items():
        (charts / f"{name}.svg").write_text(svg.standalone(chart), encoding="utf-8", newline="\n")

    sections: list[str] = [f"<h1>Where lithia spends its time</h1><p class=meta>{escape(meta_lines(summary)[0])}</p>",
                           f"<p class=note>{escape(READING)}</p>"]
    sections += [f"<p class=note>{escape(line)}</p>" for line in meta_lines(summary)[1:]]
    if look:
        sections.append("<h2>Look here first</h2><ul class=look>" + "".join(f"<li>{escape(x)}</li>" for x in look) + "</ul>")
    sections.append("<h2>Cases</h2>" + html_table(case_rows(summary)))
    if traced:
        sections.append("<h2>Where the instructions go</h2><p class=note>Each phase's share of a case's instructions;"
                        " the first column is the mean over the cases. Hover a cell for its count.</p>"
                        f"<div class=scroll>{figures['phases'].replace('<!--style-->', '')}</div>")
        sections.append("<h2>Hottest functions</h2><p class=note>Mean share of instructions, inlined code included;"
                        " hover a bar for its full name, its share of locked instructions and the case it weighs"
                        f" most in.</p><div class=scroll>{figures['functions'].replace('<!--style-->', '')}</div>")
        sections.append("<h2>Locked instructions</h2><p class=note>Atomics and locks: cheap alone on one core, dear"
                        " where cores share a line.</p>"
                        f"<div class=scroll>{figures['locked'].replace('<!--style-->', '')}</div>")
        sections.append("<h2>L1 misses</h2><p class=note>Simulated by callgrind for this machine's caches.</p>"
                        f"<div class=scroll>{figures['misses'].replace('<!--style-->', '')}</div>")
    if compile_forms(summary):
        units: object = summary["compile"]["units"]  # type: ignore[index]
        sections.append("<h2>Compiling node!</h2><p class=note>Each form compiled in a crate of "
                        f"{escape(str(units))} copies against one without them, per invocation; check is `cargo check`,"
                        " split by rustc's own timings, and the release build adds code generation. Expansion is the"
                        " lines and bytes node! writes out for the compiler.</p>"
                        f"<div class=scroll>{figures['compile'].replace('<!--style-->', '')}</div>"
                        + html_table(compile_rows(summary)))
    if len(type_rows(summary)) > 1 or len(held_rows(summary)) > 1:
        sections.append("<h2>What a node is made of</h2><p class=note>" + escape(LAYOUT) + "</p>"
                        + (html_table(type_rows(summary), names=2) if len(type_rows(summary)) > 1 else "")
                        + (html_table(held_rows(summary), names=2) if len(held_rows(summary)) > 1 else ""))
    details: list[str] = []
    for name in cases:
        inner: list[str] = []
        if name in traced:
            inner.append(f"<div class=scroll>{case_functions(summary, name).replace('<!--style-->', '')}</div>")
        if cases[name].get("allocations"):
            inner.append("<h3>Allocations an iteration, by where they were asked for</h3>"
                         + html_table(allocation_rows(summary, name)))
        if inner:
            details.append(f"<details><summary>{escape(name)}</summary>{''.join(inner)}</details>")
    if details:
        sections.append("<h2>Each case</h2>" + "".join(details))
    html: str = (f"<!doctype html><html lang=en><head><meta charset=utf-8>"
                 f"<meta name=viewport content=\"width=device-width,initial-scale=1\">"
                 f"<title>lithia profile, {escape(str(meta['label']))}</title><style>{PAGE}{svg.style()}</style></head>"
                 f"<body><main>{''.join(sections)}</main></body></html>\n")
    (out / "report.html").write_text(html, encoding="utf-8", newline="\n")

    md: list[str] = ["<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->",
                     "<!-- SPDX-License-Identifier: MPL-2.0 -->", "", f"# Profile: {meta['label']}", "",
                     *meta_lines(summary), "", READING, "", "Open `report.html` for every chart and each case's detail.", ""]
    if look:
        md += ["## Look here first", "", *[f"- {x}" for x in look], ""]
    md += ["## Cases", "", md_table(case_rows(summary)), ""]
    if traced:
        md += ["## Where the instructions go", "", "![Share of instructions by phase and case](charts/phases.svg)", "",
               "## Hottest functions", "", "![Functions by mean share of instructions](charts/functions.svg)", "",
               "## Locked instructions", "", "![Share of locked instructions by phase and case](charts/locked.svg)", ""]
    if compile_forms(summary):
        md += ["## Compiling node!", "", "Per invocation, from a crate of many copies of each form against one without.",
               "", "![Milliseconds to check one node! invocation](charts/compile.svg)", "", md_table(compile_rows(summary)), ""]
    if len(type_rows(summary)) > 1 or len(held_rows(summary)) > 1:
        md += ["## What a node is made of", "", LAYOUT, ""]
        md += [md_table(rows) + "\n" for rows in (type_rows(summary), held_rows(summary)) if len(rows) > 1]
    (out / "report.md").write_text("\n".join(md), encoding="utf-8", newline="\n")


def interleaved(base: Summary, branch: Summary) -> bool:
    """Whether the two were timed in one run, each one's runs alternating with the other's."""
    a_meta: dict[str, object] = base["meta"]  # type: ignore[assignment]
    b_meta: dict[str, object] = branch["meta"]  # type: ignore[assignment]
    return a_meta.get("interleaved_with") == b_meta.get("commit") and b_meta.get("interleaved_with") == a_meta.get("commit")


def filled(rows: list[list[str]]) -> list[list[str]]:
    """The table without the columns, after the first, that are empty in every row below the header."""
    keep: list[int] = [i for i in range(len(rows[0])) if i == 0 or any(row[i] for row in rows[1:])]
    return [[row[i] for i in keep] for row in rows]


def write_diff(base: Summary, branch: Summary, out: Path) -> str:
    """Writes OUT/diff.html and OUT/diff.md: the branch against the base, case by case and phase by phase.
    Returns the cases' table in Markdown."""
    charts: Path = out / "charts"
    charts.mkdir(parents=True, exist_ok=True)
    a_cases: dict[str, dict[str, object]] = base["cases"]  # type: ignore[assignment]
    b_cases: dict[str, dict[str, object]] = branch["cases"]  # type: ignore[assignment]
    names: list[str] = [n for n in a_cases if n in b_cases]
    cpus: list[str] = sorted({n for c in a_cases.values() for n in c.get("times", {})}, key=int)  # type: ignore[attr-defined]
    rows: list[list[str]] = [["case"] + [f"time, {n} CPU{'s' if n != '1' else ''}" for n in cpus]
                             + ["instructions", "locked", "allocations"]]
    for name in names:
        row: list[str] = [name]
        for n in cpus:
            ta: dict[str, float] | None = a_cases[name].get("times", {}).get(n)  # type: ignore[attr-defined]
            tb: dict[str, float] | None = b_cases[name].get("times", {}).get(n)  # type: ignore[attr-defined]
            if ta is None or tb is None:
                row.append("")
                continue
            overlap: bool = tb["min_ns"] <= ta["max_ns"] and ta["min_ns"] <= tb["max_ns"]
            row.append(f"{'≈' if overlap else ''}{tb['median_ns'] / ta['median_ns']:.2f}×")
        for event in ("instructions", "locked"):
            ea: dict[str, float] | None = a_cases[name].get("trace", {}).get("totals")  # type: ignore[attr-defined]
            eb: dict[str, float] | None = b_cases[name].get("trace", {}).get("totals")  # type: ignore[attr-defined]
            row.append(f"{eb[event] / ea[event] - 1:+.1%}" if ea and eb and ea[event] else "")
        aa: dict[str, float] | None = a_cases[name].get("times", {}).get("1")  # type: ignore[attr-defined]
        ab: dict[str, float] | None = b_cases[name].get("times", {}).get("1")  # type: ignore[attr-defined]
        row.append(f"{count(aa['allocations'])} → {count(ab['allocations'])}" if aa and ab else "")
        rows.append(row)
    rows = filled(rows)
    traced: list[str] = [n for n in names if "trace" in a_cases[n] and "trace" in b_cases[n]]
    phases: list[str] = sorted({p for n in traced for c in (a_cases[n], b_cases[n])
                                for p in c["trace"]["phases"]})  # type: ignore[index]
    values: list[list[float | None]] = []
    tips: list[list[str]] = []
    for phase in phases:
        line: list[float | None] = []
        tip: list[str] = []
        for name in traced:
            ta2: dict[str, object] = a_cases[name]["trace"]  # type: ignore[assignment]
            tb2: dict[str, object] = b_cases[name]["trace"]  # type: ignore[assignment]
            total: float = ta2["totals"]["instructions"]  # type: ignore[index]
            before: float = ta2["phases"].get(phase, {}).get("instructions", 0.0)  # type: ignore[attr-defined]
            after: float = tb2["phases"].get(phase, {}).get("instructions", 0.0)  # type: ignore[attr-defined]
            line.append((after - before) / total if total else None)
            tip.append(f"{name}, {phase}: {count(before)} → {count(after)} instructions an iteration")
        values.append(line)
        tips.append(tip)
    keep: list[int] = [i for i, line in enumerate(values) if any(v is not None and abs(v) >= 0.002 for v in line)]
    chart: str = ""
    if keep:
        rows_kept: list[str] = [phases[i] for i in keep]
        chart = svg.heatmap(rows_kept, traced, [values[i] for i in keep], 0.10,
                            lambda v: f"{v:+.1%}" if abs(v) < 0.095 else f"{v:+.0%}", [tips[i] for i in keep],
                            diverging=True, label="Change in instructions by phase, as a share of the base's total")
        (charts / "diff-phases.svg").write_text(svg.standalone(chart), encoding="utf-8", newline="\n")
    moved: dict[str, list[float]] = {}
    for name in traced:
        ta3: dict[str, object] = a_cases[name]["trace"]  # type: ignore[assignment]
        tb3: dict[str, object] = b_cases[name]["trace"]  # type: ignore[assignment]
        total3: float = ta3["totals"]["instructions"]  # type: ignore[index]
        fa: dict[str, dict[str, float]] = ta3["functions"]  # type: ignore[assignment]
        fb: dict[str, dict[str, float]] = tb3["functions"]  # type: ignore[assignment]
        for function in set(fa) | set(fb):
            change: float = (fb.get(function, {}).get("instructions", 0.0)
                             - fa.get(function, {}).get("instructions", 0.0)) / total3 if total3 else 0.0
            moved.setdefault(function, []).append(change)
    movers: list[list[str]] = [["function", "mean change", "largest change", "in"]]
    for function, changes in sorted(moved.items(), key=lambda kv: -abs(sum(kv[1])))[:15]:
        at: int = max(range(len(changes)), key=lambda i: abs(changes[i]))
        movers.append([display(function), f"{sum(changes) / len(traced):+.1%}", f"{changes[at]:+.1%}", traced[at]])
    compiled: list[list[str]] = [["form", "check, ms", "release build, ms", "expands to, lines"]]
    a_forms: dict[str, dict[str, object]] = compile_forms(base)
    b_forms: dict[str, dict[str, object]] = compile_forms(branch)
    for form in a_forms:
        if form in b_forms:
            ra: dict[str, object] = a_forms[form]
            rb: dict[str, object] = b_forms[form]
            compiled.append([form] + [f"{per_use(ra, k):.2f} → {per_use(rb, k):.2f}" for k in ("check_ms", "release_ms")]
                            + [f"{float(str(ra['expansion_lines'])):,.0f} → {float(str(rb['expansion_lines'])):,.0f}"])
    sizes, heap = layout_diff_rows(base, branch)
    a_meta: dict[str, object] = base["meta"]  # type: ignore[assignment]
    b_meta: dict[str, object] = branch["meta"]  # type: ignore[assignment]
    title: str = f"{b_meta['label']} against {a_meta['label']}"
    timing: str = (" The two were timed together, each run of one followed by the same run of the other."
                   if interleaved(base, branch) else
                   " The two were timed separately, so a change in the machine's load between them falls on one alone.")
    note: str = ("Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within"
                 f" noise.{timing}" + (" Blue cells lost instructions, red gained them, as a share of the base's total"
                                       " for that case." if chart else ""))
    html: str = (f"<!doctype html><html lang=en><head><meta charset=utf-8>"
                 f"<meta name=viewport content=\"width=device-width,initial-scale=1\"><title>lithia profile, "
                 f"{escape(title)}</title><style>{PAGE}{svg.style()}</style></head><body><main>"
                 f"<h1>{escape(title)}</h1><p class=meta>{escape(str(b_meta['commit']))} against "
                 f"{escape(str(a_meta['commit']))}, on {escape(str(b_meta['machine']))}</p><p class=note>{escape(note)}</p>"
                 f"<h2>Cases</h2>{html_table(rows)}"
                 + (f"<h2>Where instructions moved</h2><div class=scroll>{chart.replace('<!--style-->', '')}</div>"
                    if chart else "")
                 + (f"<h2>Functions that moved most</h2><p class=note>Change in a function's instructions as a share of"
                    f" the base's total, the mean over cases and the largest.</p>{html_table(movers)}"
                    if len(movers) > 1 else "")
                 + (f"<h2>Compiling node!</h2><p class=note>Milliseconds an invocation, base → branch.</p>"
                    f"{html_table(compiled)}" if len(compiled) > 1 else "")
                 + (f"<h2>Bytes</h2><p class=note>Type sizes and the heap one node of each kind keeps, base → branch."
                    f"</p>{html_table(sizes) if len(sizes) > 1 else ''}{html_table(heap) if len(heap) > 1 else ''}"
                    if len(sizes) > 1 or len(heap) > 1 else "") + "</main></body></html>\n")
    (out / "diff.html").write_text(html, encoding="utf-8", newline="\n")
    md: list[str] = ["<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->", "<!-- SPDX-License-Identifier: MPL-2.0 -->",
                     "", f"# {title}", "", note, "", md_table(rows), ""]
    if chart:
        md += ["![Change in instructions by phase](charts/diff-phases.svg)", ""]
    if len(movers) > 1:
        md += ["## Functions that moved most", "", md_table(movers), ""]
    if len(compiled) > 1:
        md += ["## Compiling node!", "", md_table(compiled), ""]
    if len(sizes) > 1 or len(heap) > 1:
        md += ["## Bytes", ""] + [md_table(rows) + "\n" for rows in (sizes, heap) if len(rows) > 1]
    (out / "diff.md").write_text("\n".join(md), encoding="utf-8", newline="\n")
    return md_table(rows)
