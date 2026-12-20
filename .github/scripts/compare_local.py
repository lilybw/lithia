#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs crates/compare and its Solid runner on this machine and draws their charts, as compare.yml does on
GitHub's runners.

  compare_local.py [--machine NAME | --out DIR] [--only LIBRARY] [--case NAME] [--mimalloc] [--update] [--no-open]

The results replace this machine's set, docs/comparative/<machine>/<library>/<os>.json, where the
machine is named by its host name or --machine; the charts go to its charts folder, and its index.html
shows them all. docs/comparative/README.md is then rewritten to list every machine's set; commit it
with them. --out writes elsewhere and leaves it alone. --only runs one library and keeps the others'
earlier results; --case runs one case or series, and the results then hold only it. --mimalloc runs every Rust library on mimalloc, which the charts then name.
--update first moves the compared libraries to their newest compatible releases, as the workflow
does; that changes crates/compare/Cargo.lock and crates/compare/solid/package-lock.json.
Solid runs when Node 22.18 or later is installed, which runs its TypeScript as it is; npm installs
its packages from the lock file when they are missing or older than it. Without Node, Solid's
earlier results stay.
"""

import html
import io
import platform
import re
import shutil
import subprocess
import sys
import webbrowser
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
MANIFEST: Path = ROOT / "crates/compare/Cargo.toml"
SOLID: Path = ROOT / "crates/compare/solid"
# Node runs TypeScript without flags from 22.18.
NODE: tuple[int, int] = (22, 18)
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


def value(argv: list[str], name: str) -> str | None:
    """The argument after `name`, if it is given."""
    return argv[argv.index(name) + 1] if name in argv[:-1] else None


def node() -> tuple[str, str] | None:
    """Node and npm, if Node is recent enough to run the Solid runner; says why not otherwise."""
    found: str | None = shutil.which("node")
    npm: str | None = shutil.which("npm")
    if found is None or npm is None:
        print("Node or npm is not installed: Solid does not run, and its earlier results stay", flush=True)
        return None
    said: str = subprocess.run([found, "--version"], capture_output=True, text=True).stdout.strip()
    parts: list[str] = re.findall(r"\d+", said)[:2]
    if len(parts) < 2 or (int(parts[0]), int(parts[1])) < NODE:
        print(f"Node {said} is older than {NODE[0]}.{NODE[1]}: Solid does not run, and its earlier results stay",
              flush=True)
        return None
    return found, npm


def solid(out: Path, argv: list[str], tools: tuple[str, str]) -> None:
    """Installs the Solid runner's packages as needed and runs it into `out`."""
    found, npm = tools
    installed: Path = SOLID / "node_modules/.package-lock.json"
    if "--update" in argv:
        run([npm, "update", "--prefix", str(SOLID)])
    elif not installed.exists() or installed.stat().st_mtime < (SOLID / "package-lock.json").stat().st_mtime:
        run([npm, "ci", "--prefix", str(SOLID)])
    command: list[str] = [found, str(SOLID / "src/main.ts"), "--out", str(out)]
    if (case := value(argv, "--case")) is not None:
        command += ["--case", case]
    run(command)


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
    known: set[str] = {"--machine", "--out", "--only", "--case", "--mimalloc", "--update", "--no-open"}
    for arg in argv:
        if arg.startswith("--") and arg not in known:
            print(__doc__, file=sys.stderr)
            return 2
    own: bool = "--out" not in argv[:-1]
    out: Path = (COMPARATIVE / machine_name(argv) if own else Path(argv[argv.index("--out") + 1])).resolve()
    only: str | None = value(argv, "--only")
    tools: tuple[str, str] | None = node() if only in (None, "solid") else None
    if only == "solid" and tools is None:
        return 1
    if only != "solid":
        if "--update" in argv:
            run(["cargo", "update", "--manifest-path", str(MANIFEST)])
        command: list[str] = ["cargo", "run", "--release", "--manifest-path", str(MANIFEST)]
        if "--mimalloc" in argv:
            command += ["--features", "mimalloc"]
        command += ["--", "--out", str(out)]
        for name in ("--only", "--case"):
            if (given := value(argv, name)) is not None:
                command += [name, given]
        run(command)
    if tools is not None:
        solid(out, argv, tools)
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
