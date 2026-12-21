#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Names each crate's access module for a hash of its surface's outline (spec §7.6, Access).

  access.py           rewrites crates/lithia/src/access/generated.rs, and the old hash where crates name it
  access.py --check   fails if generated.rs does not name the current hashes
  access.py --hash    prints each surface's hash

A surface's hash covers its public items, their doc comments and the values of its constants, in the
outline outline.py makes of them; line numbers, bodies and private items leave it unchanged.
"""

from __future__ import annotations

import hashlib
import re
import sys
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from outline import outline_rust  # noqa: E402

ACCESS: Path = ROOT / "crates/lithia/src/access"
GENERATED: Path = ACCESS / "generated.rs"
# Each crate built on lithia, with the files that make up its surface; `access/<crate>.rs` comes first.
SURFACES: dict[str, list[str]] = {"linbo": ["linbo.rs"], "lita": ["lita.rs", "sub_nodes.rs"]}
NAMED: re.Pattern[str] = re.compile(r"pub mod __(\w+)_access_([0-9a-f]{8})")


def outline(name: str) -> str:
    """The surface's outline as hashed: public items with doc comments and constant values, unnumbered."""
    lines: list[str] = []
    for file in SURFACES[name]:
        src: str = (ACCESS / file).read_text(encoding="utf-8")
        lines += [line[6:] for line in outline_rust(src, public=True, values=True)]
    return "\n".join(lines) + "\n"


def surface_hash(name: str) -> str:
    return hashlib.sha256(outline(name).encode("utf-8")).hexdigest()[:8]


def render(hashes: dict[str, str]) -> str:
    parts: list[str] = [
        "// SPDX-FileCopyrightText: 2026 lithia Authors\n"
        "// SPDX-License-Identifier: MPL-2.0\n"
        "\n"
        "// Written by .github/scripts/access.py from the outlines of the surfaces in this folder; do not edit.\n"
        "// Included at the crate root, so that `$crate::__<crate>_access_<hash>` names each module.\n"
    ]
    for name, digest in hashes.items():
        module: str = f"__{name}_access_{digest}"
        parts.append(f'''
/// What {name} reaches of lithia, named for a hash of its surface (spec §7.6, Access).
#[cfg(feature = "{name}-access")]
#[doc(hidden)]
pub mod {module} {{
    pub use crate::access::{name}::*;
}}

/// Imports {name}'s access module as `lithia_access` if `$hash` names its current surface; else fails to compile.
/// `lithia::__{name}_access!("{digest}");`
#[cfg(feature = "{name}-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __{name}_access {{
    ("{digest}") => {{
        use $crate::{module} as lithia_access;
    }};
    ($other:literal) => {{
        compile_error!(concat!(
            "lithia's {name} access is now \\"{digest}\\", not ",
            stringify!($other),
            ": review what changed in lithia's src/access, then name the new hash"
        ));
    }};
}}
''')
    return "".join(parts)


def named() -> dict[str, str]:
    """The hashes generated.rs names."""
    if not GENERATED.exists():
        return {}
    return dict(NAMED.findall(GENERATED.read_text(encoding="utf-8")))


def rename(old: str, new: str) -> list[Path]:
    """Replaces `old` with `new` in the crates' sources and expected compiler output; returns the files changed."""
    changed: list[Path] = []
    for path in sorted((ROOT / "crates").rglob("*")):
        if path.suffix not in (".rs", ".stderr") or path == GENERATED or "target" in path.parts:
            continue
        text: str = path.read_text(encoding="utf-8")
        if old in text:
            path.write_text(text.replace(old, new), encoding="utf-8")
            changed.append(path)
    return changed


def main(argv: list[str]) -> int:
    hashes: dict[str, str] = {name: surface_hash(name) for name in SURFACES}
    if argv == ["--hash"]:
        for name, digest in hashes.items():
            print(f"{name} {digest}")
        return 0
    current: str = render(hashes)
    if argv == ["--check"]:
        if GENERATED.exists() and GENERATED.read_text(encoding="utf-8") == current:
            return 0
        stale: list[str] = [f"{n} {named().get(n, 'none')} -> {d}" for n, d in hashes.items() if named().get(n) != d]
        print(f"{GENERATED.relative_to(ROOT)} is stale ({', '.join(stale) or 'layout'}): run access.py", file=sys.stderr)
        return 1
    if argv:
        print(__doc__, file=sys.stderr)
        return 2
    old: dict[str, str] = named()
    GENERATED.write_text(current, encoding="utf-8")
    for name, digest in hashes.items():
        if old.get(name) not in (None, digest):
            files: list[Path] = rename(old[name], digest)
            print(f"{name}: {old[name]} -> {digest}; renamed in {len(files)} file(s)")
        else:
            print(f"{name}: {digest}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
