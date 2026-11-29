#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs crates/compare on this machine and draws its charts, as compare.yml does on GitHub's runners.

  compare_local.py [--machine NAME | --out DIR] [--only LIBRARY] [--mimalloc] [--update] [--no-open]

The results replace this machine's set, docs/comparative/<machine>/<library>/<os>.json, where the
machine is named by its host name or --machine; the charts go to its charts folder, and its index.html
shows them all. docs/comparative/README.md and the README's chart block are then rewritten to list
every machine's set; commit them with it. --out writes elsewhere and leaves those alone. --only runs
one library and keeps the others' earlier results. --mimalloc runs every library on mimalloc, which
the charts then name. --update first moves the compared libraries to their newest compatible
releases, as the workflow does; that changes crates/compare/Cargo.lock.
"""

import html
import io
import platform
import re
import subprocess
import sys
import webbrowser
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
MANIFEST: Path = ROOT / "crates/compare/Cargo.toml"
COMPARATIVE: Path = ROOT / "docs/comparative"
SYSTEMS: dict[str, str] = {"linux": "Linux", "macos": "macOS", "windows": "Windows"}
CHARTS: list[tuple[str, str]] = [
    ("width", "Time per write as more nodes do work"),
    ("throughput", "Nodes computed per second"),
    ("work", "Time per write as each node's work grows"),
    ("cases", "Each case"),
]


def run(command: list[str]) -> None:
    print("$ " + " ".join(command), flush=True)
    if subprocess.run(command, cwd=ROOT).returncode != 0:
        sys.exit(f"failed: {' '.join(command)}")


def machine_name(argv: list[str]) -> str:
    """--machine, or this machine's host name, as a folder name."""
    given: str = argv[argv.index("--machine") + 1] if "--machine" in argv[:-1] else platform.node()
    name: str = re.sub(r"[^a-z0-9-]+", "-", given.split(".")[0].lower()).strip("-")
    return name or "this-machine"


def page(out: Path) -> Path:
    """An HTML page showing every chart under out/charts."""
    sections: list[str] = []
    for system, name in SYSTEMS.items():
        figures: list[str] = []
        for chart, title in CHARTS:
            light: Path = out / "charts" / f"{system}-{chart}-light.svg"
            if light.exists():
                dark: str = f"charts/{system}-{chart}-dark.svg"
                figures.append(
                    f'<figure><picture><source media="(prefers-color-scheme: dark)" srcset="{dark}">'
                    f'<img src="charts/{light.name}" alt="{html.escape(title)} on {name}"></picture></figure>'
                )
        if figures:
            sections.append(f"<h2>{name}</h2>\n" + "\n".join(figures))
    document: str = f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>lithia comparison on {html.escape(out.name)}</title>
<style>
  :root {{ color-scheme: light dark; --bg: #f5f5f7; --fg: #1d1d1f; --muted: #6e6e73; }}
  @media (prefers-color-scheme: dark) {{ :root {{ --bg: #010409; --fg: #e6edf3; --muted: #8b949e; }} }}
  body {{ margin: 0; padding: 32px 16px 64px; background: var(--bg); color: var(--fg);
         font: 15px/1.5 -apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif; }}
  main {{ max-width: 960px; margin: 0 auto; }}
  h1 {{ font-size: 26px; margin: 0 0 4px; }} h2 {{ font-size: 19px; margin: 40px 0 12px; }}
  p {{ color: var(--muted); margin: 0; }}
  figure {{ margin: 0 0 24px; }} img {{ width: 100%; height: auto; border-radius: 12px; display: block; }}
</style></head>
<body><main>
<h1>lithia comparison on {html.escape(out.name)}</h1>
<p>Drawn from the results in this folder. Open a chart on its own and hover ⓘ for the machine and versions;
README.md beside it lists every number.</p>
{chr(10).join(sections) or "<p>No charts yet.</p>"}
</main></body></html>
"""
    path: Path = out / "index.html"
    path.write_text(document, encoding="utf-8", newline="\n")
    return path


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    known: set[str] = {"--machine", "--out", "--only", "--mimalloc", "--update", "--no-open"}
    for arg in argv:
        if arg.startswith("--") and arg not in known:
            print(__doc__, file=sys.stderr)
            return 2
    own: bool = "--out" not in argv[:-1]
    out: Path = (COMPARATIVE / machine_name(argv) if own else Path(argv[argv.index("--out") + 1])).resolve()
    if "--update" in argv:
        run(["cargo", "update", "--manifest-path", str(MANIFEST)])
    command: list[str] = ["cargo", "run", "--release", "--manifest-path", str(MANIFEST)]
    if "--mimalloc" in argv:
        command += ["--features", "mimalloc"]
    command += ["--", "--out", str(out)]
    if "--only" in argv[:-1]:
        command += ["--only", argv[argv.index("--only") + 1]]
    run(command)
    run([sys.executable, str(ROOT / ".github/scripts/compare_plot.py"), "--data", str(out)])
    index: Path = page(out)
    if own:
        run([sys.executable, str(ROOT / ".github/scripts/compare_plot.py"), "--readme"])
    print(f"charts: {index}")
    if "--no-open" not in argv:
        webbrowser.open(index.as_uri())
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
