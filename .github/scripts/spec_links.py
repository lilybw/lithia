#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Links the spec citations of the docs rustdoc shows to the spec's sections on the site.

  spec_links.py --check   exits 1 if a link to the spec names an anchor its headings do not give, a link names
                          one section but another's anchor, or a doc comment rustdoc shows cites plain text
  spec_links.py --write   links each plain citation of a doc comment rustdoc shows, and points each link at the
                          anchor its section has now; names each comment left too long, to shorten
  spec_links.py --list    every citation in the published crates' Rust files: linked, plain, or to link

Shown: the `///` and `//!` comments of what rustdoc documents of lithia-core, lithia-macro and lithia-ecosystem
with the features docs.rs gives them. A citation anywhere else, in a `//` comment or a private item's docs,
stays plain: `spec §7.4`. `--write` writes `[spec §7.4](https://lilybw.com/lithia/spec/#74-...)` where the
comment still fits in two lines of 120 columns (or as many as it had), refilling its paragraph, and else
`[spec §7.4]` with its definition below the text, after a blank line. Anchors are pandoc's gfm identifiers of
the spec's headings, as site.py renders it.
"""

from __future__ import annotations

import io
import re
import subprocess
import sys
import tomllib
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / ".github/scripts"))
from outline import Token, lex_rust  # noqa: E402
from spec_refs import HEADING, spec_file  # noqa: E402

SITE: str = "https://lilybw.com/lithia/spec/"
CRATES: tuple[str, ...] = ("crates/lithia", "crates/macro", "crates/ecosystem", "crates/parsing")
WIDTH: int = 120
OPEN: dict[str, str] = {"(": ")", "[": "]", "{": "}"}
# A citation, with the `spec ` before it that goes into its link's text.
PLAIN: re.Pattern[str] = re.compile(r"(spec )?§ ?(\d+(?:\.\d+)*)")
SECTION: re.Pattern[str] = re.compile(r"§ ?(\d+(?:\.\d+)*)")
LINK: re.Pattern[str] = re.compile(r"\[([^\]]*)\]\(" + re.escape(SITE) + r"(?:#([^)\s]*))?\)")
DEFINITION: re.Pattern[str] = re.compile(r"^(\s*(?://[/!])?\s{0,3})\[([^\]]+)\]:\s*" + re.escape(SITE) + r"(?:#(\S*))?")
DOC: re.Pattern[str] = re.compile(r"^(\s*//[/!])( ?)(.*)$")


# ------------------------------------------------------------------------------------------------ anchors


def identifier(title: str) -> str:
    """Pandoc's gfm identifier of a heading: lower case, spaces as dashes, other punctuation dropped."""
    text: str = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", title).replace("`", "")
    text = re.sub(r"(\*\*|__|\*|_)(?=\S)(.+?)(?<=\S)\1", r"\2", text)
    marks: tuple[str, ...] = ("Mn", "Mc", "Me", "Pc")
    return "".join("-" if c.isspace() else c for c in text.lower()
                   if c.isspace() or c.isalnum() or c in "-_" or unicodedata.category(c) in marks)


def anchors() -> tuple[dict[str, str], set[str]]:
    """Each numbered section's anchor, and every anchor of the spec's headings, a repeat numbered as pandoc does."""
    numbered: dict[str, str] = {}
    used: set[str] = set()
    fenced: bool = False
    for line in spec_file().read_text(encoding="utf-8").splitlines():
        if re.match(r"^\s{0,3}(```|~~~)", line):
            fenced = not fenced
            continue
        heading: re.Match[str] | None = re.match(r"^\s{0,3}#{1,6}\s+(.*?)(\s+#+)?\s*$", line)
        if fenced or not heading:
            continue
        base: str = identifier(heading.group(1))
        anchor: str = base
        repeat: int = 0
        while anchor in used:
            repeat += 1
            anchor = f"{base}-{repeat}"
        used.add(anchor)
        section: re.Match[str] | None = HEADING.match(line)
        if section:
            numbered[section.group(2)] = anchor
    return numbered, used


# ------------------------------------------------------------------------------------- what rustdoc shows


@dataclass(eq=False)
class Item:
    kind: str  # mod, fn, struct, enum, union, trait, type, const, static, macro, use, impl, field, variant
    name: str
    public: bool  # bare `pub`
    hidden: bool  # `#[doc(hidden)]`
    docs: list[tuple[str, int]] = field(default_factory=list)  # (file, line) of its doc comment's lines
    children: list[Item] = field(default_factory=list)
    uses: list[tuple[list[str], str]] = field(default_factory=list)  # a `use`'s paths and the names they bind
    self_type: str = ""  # an impl's type, by its last segment; `$name` for a macro's metavariable
    of_trait: bool = False
    via: str = ""  # the local macro whose body or call holds it
    exported: bool = False  # a `#[macro_export]` macro
    makes_public: set[str] = field(default_factory=set)  # a local macro's: kinds it declares `pub` from its input


def hidden_by(attrs: list[list[Token]]) -> bool:
    return any([t.text for t in a] == ["doc", "(", "hidden", ")"] for a in attrs)


class Parser:
    """Reads a crate's items from its root file, following `mod` declarations, `include!` and local macros."""

    def __init__(self, features: set[str]) -> None:
        self.features: set[str] = features
        self.toks: list[Token] = []
        self.i: int = 0
        self.end: int = 0
        self.file: str = ""
        self.calls: dict[str, set[str]] = {}  # each macro's calls: the identifiers they pass

    def crate(self, root: Path) -> Item:
        module: Item = Item("mod", "crate", True, False)
        self.parse_file(root, module, root.parent)
        return module

    def parse_file(self, path: Path, owner: Item, folder: Path) -> None:
        saved: tuple[list[Token], int, int, str] = (self.toks, self.i, self.end, self.file)
        self.toks = [t for t in lex_rust(path.read_text(encoding="utf-8")) if t.kind != "comment"]
        self.i, self.end, self.file = 0, len(self.toks), path.relative_to(ROOT).as_posix()
        self.items(owner, folder, "")
        self.toks, self.i, self.end, self.file = saved

    def text(self, k: int = 0) -> str:
        return self.toks[self.i + k].text if self.i + k < self.end else ""

    def group_end(self, i: int) -> int:
        """Index past the group whose opening bracket is at `i`."""
        stack: list[str] = []
        while i < self.end:
            t: Token = self.toks[i]
            if t.kind == "punct":
                if t.text in OPEN:
                    stack.append(OPEN[t.text])
                elif stack and t.text == stack[-1]:
                    stack.pop()
                    if not stack:
                        return i + 1
            i += 1
        return i

    def scan(self, stops: str, angles: bool) -> int:
        """Index of the next token in `stops` outside brackets, and outside generics when `angles`."""
        i: int = self.i
        angle: int = 0
        while i < self.end:
            t: Token = self.toks[i]
            p: str = t.text if t.kind == "punct" else ""
            if p and p in stops and not angle:
                return i
            if p in OPEN:
                i = self.group_end(i)
                continue
            if angles and p == "<":
                angle += 1
            elif angles and p == ">" and angle and self.toks[i - 1].text not in ("-", "="):
                angle -= 1
            i += 1
        return i

    def inside(self, owner: Item, folder: Path, via: str) -> None:
        """Reads the items of the group that opens at the current token, and steps past it."""
        close: int = self.group_end(self.i)
        saved: int = self.end
        self.i, self.end = self.i + 1, close - 1
        self.items(owner, folder, via)
        self.i, self.end = close, saved

    def attribute(self) -> tuple[bool, list[Token]]:
        """Reads `#[...]` or `#![...]`: whether it is inner, and the tokens inside its brackets."""
        inner: bool = self.text(1) == "!"
        start: int = self.i + (2 if inner else 1)
        self.i = self.group_end(start)
        return inner, self.toks[start + 1:self.i - 1]

    def enabled(self, toks: list[Token]) -> bool:
        """Whether a `cfg` predicate holds for docs.rs: its features on; `test`, `doctest`, loom and miri off."""
        def predicate(i: int) -> tuple[bool, int]:
            name: str = toks[i].text
            if i + 1 < len(toks) and toks[i + 1].text == "=":
                return (toks[i + 2].text.strip('"') in self.features if name == "feature" else True), i + 3
            if i + 1 < len(toks) and toks[i + 1].text == "(":
                results: list[bool] = []
                k: int = i + 2
                while k < len(toks) and toks[k].text != ")":
                    if toks[k].text == ",":
                        k += 1
                        continue
                    held: bool
                    held, k = predicate(k)
                    results.append(held)
                if name == "not":
                    return not results[0], k + 1
                return (all(results) if name == "all" else any(results)), k + 1
            return name not in ("test", "doctest", "lithia_loom", "miri"), i + 1
        return predicate(0)[0] if toks else True

    def items(self, owner: Item, folder: Path, via: str) -> None:
        """Reads items up to `self.end`; `via` names the local macro whose body or call holds them."""
        docs: list[tuple[str, int]] = []
        attrs: list[list[Token]] = []
        while self.i < self.end:
            t: Token = self.toks[self.i]
            if t.kind == "doc":
                docs.append((self.file, t.line))
                self.i += 1
            elif t.kind == "idoc":
                owner.docs.append((self.file, t.line))
                self.i += 1
            elif t.text == "#" and t.kind == "punct" and self.text(1) in ("[", "!"):
                inner: bool
                body: list[Token]
                inner, body = self.attribute()
                if not inner:
                    attrs.append(body)
            else:
                before: int = self.i
                off: bool = any(a and a[0].text == "cfg" and not self.enabled(a[2:-1]) for a in attrs)
                exported: bool = any(a and a[0].text == "macro_export" for a in attrs)
                item: Item | None = self.item(docs, folder, owner, hidden_by(attrs), via, exported)
                if item is not None and not off:
                    item.via, item.exported = via, exported
                    owner.children.append(item)
                self.i = max(self.i, before + 1)
                docs, attrs = [], []

    def visibility(self) -> str:
        if self.text() != "pub":
            return ""
        self.i += 1
        if self.text() == "(":
            self.i = self.group_end(self.i)
            return "restricted"
        return "pub"

    def item(self, docs: list[tuple[str, int]], folder: Path, owner: Item, hidden: bool, via: str,
             exported: bool) -> Item | None:
        public: bool = self.visibility() == "pub"
        while self.text() in ("default", "async", "unsafe", "safe", "auto") or (
                self.text() == "const" and self.text(1) in ("fn", "async", "unsafe", "extern")):
            self.i += 1
        if self.text() == "extern" and self.text(1) != "crate":
            self.i += 2 if self.i + 1 < self.end and self.toks[self.i + 1].kind == "lit" else 1
            if self.text() == "{":
                self.i = self.group_end(self.i)
                return None
        kw: str = self.text()
        made: Item = Item(kw, self.text(1), public, hidden, docs)
        if kw == "fn":
            self.i = self.scan("{;", angles=False)
            self.i = self.group_end(self.i) if self.text() == "{" else self.i + 1
        elif kw in ("struct", "union"):
            self.i += 2
            self.i = self.scan("({;", angles=True)
            opened: str = self.text()
            if opened in ("(", "{"):
                made.children = self.fields(named=opened == "{", always=False)
            if opened != "{":  # a tuple struct's `where` clause and `;`, or a unit struct's `;`
                self.i = self.scan(";", angles=True) + 1
        elif kw == "enum":
            self.i += 2
            self.i = self.scan("{", angles=True)
            made.children = self.variants()
        elif kw == "trait":
            self.i += 2
            self.i = self.scan("{;", angles=True)
            if self.text() == "{":
                self.inside(made, folder, via)
            else:
                self.i += 1
        elif kw == "impl":
            self.impl(made, folder, via)
        elif kw == "mod":
            self.i += 2
            if self.text() == "{":
                self.inside(made, folder / made.name, via)
            else:
                self.i += 1
                if not via:  # a `mod name;` a macro's call passes declares a module it defines
                    file: Path = folder / f"{made.name}.rs"
                    if not file.is_file():
                        file = folder / made.name / "mod.rs"
                    self.parse_file(file, made, file.parent if file.name == "mod.rs" else folder / made.name)
        elif kw == "use":
            self.i += 1
            self.use_tree([], made.uses)
            self.i = self.scan(";", angles=False) + 1
        elif kw == "macro_rules":
            made = Item("macro", self.text(2), public, hidden, docs)
            self.i += 3
            self.macro_body(made, folder, expand=not exported)
        elif kw in ("type", "const", "static", "extern"):
            self.i = self.scan(";", angles=False) + 1
        elif kw == "include" and self.text(1) == "!" and not via:
            argument: str = self.toks[self.i + 3].text.strip('"')
            self.i = self.group_end(self.i + 2)
            self.i += 1 if self.text() == ";" else 0
            self.parse_file((ROOT / self.file).parent / argument, owner, folder)
            return None
        elif self.toks[self.i].kind == "ident":
            self.call(owner, folder)
            return None
        else:
            self.i += 1
            return None
        return made

    def call(self, owner: Item, folder: Path) -> None:
        """Reads a macro's call, `name! { .. }` or `path::name!(..);`, and the items it passes."""
        name: str = ""
        while self.i < self.end and (self.toks[self.i].kind == "ident" or self.text() == ":"):
            name = self.text() if self.toks[self.i].kind == "ident" else name
            self.i += 1
        if self.text() != "!" or self.text(1) not in OPEN:
            return
        self.i += 1
        group: int = self.group_end(self.i)
        self.calls.setdefault(name, set()).update(
            t.text for t in self.toks[self.i:group] if t.kind == "ident")
        self.inside(owner, folder, name)
        if self.text() == ";":
            self.i += 1

    def macro_body(self, made: Item, folder: Path, expand: bool) -> None:
        """Steps past a `macro_rules!` body, reading its arms as the items they expand to when `expand`."""
        if self.text() not in OPEN:
            return
        close: int = self.group_end(self.i)
        k: int = self.i + 1
        while expand and k < close - 1:
            pattern_end: int = self.group_end(k) if self.toks[k].text in OPEN else k + 1
            arm: int = pattern_end + 2  # past `=>`
            if arm >= close - 1 or self.toks[arm].text not in OPEN:
                break
            arm_end: int = self.group_end(arm)
            body: list[str] = [t.text for t in self.toks[arm:arm_end]]
            for n in range(len(body) - 2):
                if body[n] == "pub" and body[n + 2] == "$":
                    made.makes_public.add(body[n + 1])
            saved: int = self.i
            self.i = arm
            self.inside(made, folder, made.name)
            self.i = saved
            k = arm_end + (1 if arm_end < close - 1 and self.toks[arm_end].text == ";" else 0)
        self.i = close
        if self.text() == ";":
            self.i += 1

    def fields(self, named: bool, always: bool) -> list[Item]:
        """Reads the fields of the group that opens at the current token; `always`: every one is public."""
        close: int = self.group_end(self.i) - 1
        saved: int = self.end
        self.i, self.end = self.i + 1, close
        found: list[Item] = []
        docs: list[tuple[str, int]] = []
        attrs: list[list[Token]] = []
        while self.i < self.end:
            t: Token = self.toks[self.i]
            if t.kind == "doc":
                docs.append((self.file, t.line))
                self.i += 1
            elif t.text == "#":
                attrs.append(self.attribute()[1])
            else:
                public: bool = self.visibility() == "pub" or always
                name: str = self.text() if named else str(len(found))
                self.i = self.scan(",", angles=True) + 1
                found.append(Item("field", name, public, hidden_by(attrs), docs))
                docs, attrs = [], []
        self.i, self.end = close + 1, saved
        return found

    def variants(self) -> list[Item]:
        close: int = self.group_end(self.i) - 1
        saved: int = self.end
        self.i, self.end = self.i + 1, close
        found: list[Item] = []
        docs: list[tuple[str, int]] = []
        attrs: list[list[Token]] = []
        while self.i < self.end:
            t: Token = self.toks[self.i]
            if t.kind == "doc":
                docs.append((self.file, t.line))
                self.i += 1
            elif t.text == "#":
                attrs.append(self.attribute()[1])
            else:
                variant: Item = Item("variant", t.text, True, hidden_by(attrs), docs)
                self.i += 1
                if self.text() in ("(", "{"):
                    variant.children = self.fields(named=self.text() == "{", always=True)
                self.i = self.scan(",", angles=False) + 1
                found.append(variant)
                docs, attrs = [], []
        self.i, self.end = close + 1, saved
        return found

    def impl(self, made: Item, folder: Path, via: str) -> None:
        """Reads `impl<..> Trait for Type where .. { items }`, naming the type by its last segment."""
        self.i += 1
        if self.text() == "<":
            self.i = self.scan_generics()
        body: int = self.scan("{;", angles=True)
        head: list[Token] = self.toks[self.i:body]
        angle: int = 0
        part: list[str] = []
        for k, t in enumerate(head):
            if t.text == "<":
                angle += 1
            elif t.text == ">" and angle and (k == 0 or head[k - 1].text not in ("-", "=")):
                angle -= 1
            elif not angle and t.text == "for" and (k + 1 >= len(head) or head[k + 1].text != "<"):
                made.of_trait, part = True, []
            elif not angle and t.text == "where":
                break
            elif not angle and t.kind == "ident" and t.text not in ("dyn", "mut", "const", "impl"):
                part.append(("$" if k and head[k - 1].text == "$" else "") + t.text)
        made.self_type = made.name = part[-1] if part else ""
        self.i = body
        if self.text() == "{":
            self.inside(made, folder, via)
        else:
            self.i += 1

    def scan_generics(self) -> int:
        """Index past the `<...>` that opens at the current token."""
        i: int = self.i
        angle: int = 0
        while i < self.end:
            t: Token = self.toks[i]
            if t.text in OPEN:
                i = self.group_end(i)
                continue
            if t.text == "<":
                angle += 1
            elif t.text == ">" and self.toks[i - 1].text not in ("-", "="):
                angle -= 1
                if not angle:
                    return i + 1
            i += 1
        return i

    def use_tree(self, prefix: list[str], out: list[tuple[list[str], str]]) -> None:
        """Reads one tree of a `use`, adding each path with the name it binds; `*` binds every name."""
        path: list[str] = list(prefix)
        while self.i < self.end:
            t: Token = self.toks[self.i]
            if t.text == ":":
                self.i += 1
            elif t.text == "{":
                close: int = self.group_end(self.i) - 1
                self.i += 1
                while self.i < close:
                    self.use_tree(path, out)
                    if self.text() == ",":
                        self.i += 1
                    elif self.i < close and self.toks[self.i].kind != "ident" and self.text() not in ("{", "*"):
                        self.i += 1
                self.i = close + 1
                return
            elif t.text == "*":
                out.append((path, "*"))
                self.i += 1
                return
            elif t.kind == "ident":
                path = [*path, t.text]
                self.i += 1
                if self.text() == ":":
                    continue
                bound: str = t.text
                if self.text() == "as":
                    bound = self.text(1)
                    self.i += 2
                if path[-1] == "self":
                    path = path[:-1]
                    bound = path[-1] if bound == "self" and path else bound
                out.append((path, bound))
                return
            else:
                return


class Crate:
    """A crate's items, and which of their doc comments rustdoc shows."""

    def __init__(self, folder: str) -> None:
        manifest: dict[str, object] = tomllib.loads((ROOT / folder / "Cargo.toml").read_text(encoding="utf-8"))
        features: set[str] = set()
        package: object = manifest.get("package", {})
        meta: object = package.get("metadata", {}) if isinstance(package, dict) else {}
        docs_rs: object = meta.get("docs", {}).get("rs", {}) if isinstance(meta, dict) else {}
        if isinstance(docs_rs, dict):
            features = {str(f) for f in docs_rs.get("features", [])}
        parser: Parser = Parser(features)
        self.root: Item = parser.crate(ROOT / folder / "src/lib.rs")
        self.calls: dict[str, set[str]] = parser.calls
        self.every: list[Item] = []
        self.parent: dict[int, Item] = {}
        self.walk(self.root)
        self.macros: dict[str, Item] = {m.name: m for m in self.every if m.kind == "macro" and not m.exported}
        for item in self.every:
            if item.via in self.macros and item.kind in self.macros[item.via].makes_public:
                item.public = True
        self.exposed: set[int] = set()
        self.expose(self.root)
        for item in self.every:
            if item.kind == "macro" and item.exported:
                self.mark(item)

    def walk(self, item: Item) -> None:
        """Lists every item outside function bodies, and each module's parent."""
        self.every.append(item)
        for child in item.children:
            if child.kind == "mod":
                self.parent[id(child)] = item
            self.walk(child)

    def named(self, module: Item, name: str, depth: int) -> list[Item]:
        """The items `name` names in `module`: its own, and those its `use`s bind to it."""
        found: list[Item] = [c for c in module.children if c.name == name and c.kind not in ("use", "impl")]
        for c in module.children:
            if c.kind == "use" and depth < 16:
                for path, bound in c.uses:
                    if bound == name:
                        found += self.resolve(module, path, depth + 1)
        return found

    def resolve(self, module: Item, path: list[str], depth: int = 0) -> list[Item]:
        """The items a path names from `module`; none for another crate's."""
        current: Item = module
        rest: list[str] = list(path)
        if rest and rest[0] == "crate":
            current, rest = self.root, rest[1:]
        elif rest and rest[0] == "self":
            rest = rest[1:]
        while rest and rest[0] == "super":
            current, rest = self.parent[id(current)], rest[1:]
        for k, segment in enumerate(rest):
            found: list[Item] = self.named(current, segment, depth)
            if k == len(rest) - 1:
                return found
            modules: list[Item] = [f for f in found if f.kind == "mod"]
            if not modules:
                return []
            current = modules[0]
        return [current]

    def expose(self, module: Item) -> None:
        """Marks a module rustdoc documents, with its public items and what it re-exports."""
        if id(module) in self.exposed:
            return
        self.exposed.add(id(module))
        for child in module.children:
            if child.hidden or not child.public or child.kind == "impl":
                continue
            if child.kind != "use":
                self.mark(child)
                continue
            for path, bound in child.uses:
                for target in self.resolve(module, path):
                    if bound != "*":
                        self.mark(target)
                    elif target.kind == "mod":
                        for item in target.children:
                            if item.public and item.kind not in ("use", "impl"):
                                self.mark(item)

    def mark(self, item: Item) -> None:
        if item.hidden:
            return
        if item.kind == "mod":
            self.expose(item)
        else:
            self.exposed.add(id(item))

    def shown(self) -> set[tuple[str, int]]:
        """The (file, line) of every doc comment line rustdoc shows."""
        lines: set[tuple[str, int]] = set()
        types: set[str] = set()
        for item in self.every:
            if id(item) not in self.exposed:
                continue
            lines.update(item.docs)
            if item.kind in ("struct", "enum", "union", "trait", "type"):
                types.add(item.name)
            for child in item.children:
                if child.hidden or child.kind in ("use", "impl", "mod"):
                    continue
                if item.kind in ("trait", "enum") or (item.kind in ("struct", "union") and child.public):
                    lines.update(child.docs)
                    lines.update(d for grand in child.children if grand.public and not grand.hidden for d in grand.docs)
        for item in self.every:
            if item.kind != "impl" or item.hidden:
                continue
            if item.self_type.startswith("$"):  # a local macro's impl, shown if a call names a shown type
                if not self.calls.get(item.via, set()) & types:
                    continue
            elif item.self_type not in types:
                continue
            lines.update(item.docs)
            for child in item.children:
                if not child.hidden and (item.of_trait or child.public) and child.kind not in ("use", "impl", "mod"):
                    lines.update(child.docs)
        return lines


# ------------------------------------------------------------------------------------------- citations


@dataclass(frozen=True)
class Citation:
    path: str
    line: int
    section: str
    form: str  # linked; plain; unlinked, plain in a doc comment rustdoc shows


def tracked(*folders: str) -> list[str]:
    listed: str = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "--", *folders],
        cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace", check=True,
    ).stdout
    return sorted(p for p in listed.splitlines() if (ROOT / p).is_file())


def blocks(lines: list[str]) -> list[list[int]]:
    """The doc comments of a file, as runs of `///` or of `//!` lines, by index."""
    found: list[list[int]] = []
    previous: str = ""
    for k, line in enumerate(lines):
        doc: re.Match[str] | None = DOC.match(line)
        prefix: str = doc.group(1) if doc and not line.lstrip().startswith("////") else ""
        if prefix and prefix == previous:
            found[-1].append(k)
        elif prefix:
            found.append([k])
        previous = prefix
    return found


def labels_of(lines: list[str]) -> dict[int, set[str]]:
    """For each doc comment line, the labels its comment defines as links to the spec."""
    labels: dict[int, set[str]] = {}
    for block in blocks(lines):
        defined: set[str] = set()
        for k in block:
            definition: re.Match[str] | None = DEFINITION.match(lines[k])
            if definition:
                defined.add(definition.group(2))
        labels.update((k, defined) for k in block)
    return labels


def split(text: str, labels: set[str]) -> tuple[list[str], str]:
    """The sections `text` cites by links or linked reference labels, and `text` with those and code blanked."""
    linked: list[str] = []

    def blank(found: re.Match[str]) -> str:
        return " " * len(found.group(0))

    def label(found: re.Match[str]) -> str:
        if found.group(1) not in labels:
            return found.group(0)
        if not text[found.end():].startswith(":"):  # a use of the label, not its definition
            linked.extend(SECTION.findall(found.group(1)))
        return blank(found)

    def inline(found: re.Match[str]) -> str:
        linked.extend(SECTION.findall(found.group(1)))
        return blank(found)
    text = re.sub(r"`[^`]*`", blank, text)
    text = LINK.sub(inline, text)
    return linked, re.sub(r"\[([^\]]+)\](?!\()", label, text)


def link(text: str, labels: set[str], numbered: dict[str, str], defined: dict[str, str] | None = None) -> str:
    """`text` with each plain citation outside links and code written as a link to its section, or as a
    reference to one whose definition `defined` collects."""
    hide: str = split(text, labels)[1]
    out: str = ""
    last: int = 0
    for found in PLAIN.finditer(text):
        if hide[found.start():found.end()] == found.group(0) and found.group(2) in numbered:
            target: str = f"{SITE}#{numbered[found.group(2)]}"
            if defined is not None and found.group(0) not in labels:
                defined.setdefault(found.group(0), target)
            written: str = f"[{found.group(0)}]" if defined is not None else f"[{found.group(0)}]({target})"
            out += text[last:found.start()] + written
            last = found.end()
    return out + text[last:]


class Files:
    """The Rust files of the published crates, and which of their doc comment lines rustdoc shows."""

    def __init__(self) -> None:
        self.shown: set[tuple[str, int]] = set()
        for folder in CRATES:
            self.shown |= Crate(folder).shown()
        self.paths: list[str] = [p for p in tracked(*CRATES) if p.endswith(".rs")]

    def citations(self) -> list[Citation]:
        found: list[Citation] = []
        for path in self.paths:
            lines: list[str] = (ROOT / path).read_text(encoding="utf-8").splitlines()
            labels: dict[int, set[str]] = labels_of(lines)
            for k, line in enumerate(lines):
                if "§" not in line:
                    continue
                linked: list[str]
                hide: str
                linked, hide = split(line, labels.get(k, set()))
                found += [Citation(path, k + 1, s, "linked") for s in linked]
                shown: bool = bool(DOC.match(line)) and (path, k + 1) in self.shown
                found += [Citation(path, k + 1, cited.group(2), "unlinked" if shown else "plain")
                          for cited in PLAIN.finditer(line) if hide[cited.start():cited.end()] == cited.group(0)]
        return found


def links() -> list[tuple[str, int, str, str]]:
    """Every link to the spec in the repository's Rust and markdown files: (file, line, text, anchor)."""
    found: list[tuple[str, int, str, str]] = []
    for path in linking():
        for k, line in enumerate((ROOT / path).read_text(encoding="utf-8").splitlines()):
            found += [(path, k + 1, cited.group(1), cited.group(2) or "") for cited in LINK.finditer(line)]
            definition: re.Match[str] | None = DEFINITION.match(line)
            if definition:
                found.append((path, k + 1, definition.group(2), definition.group(3) or ""))
    return found


def linking() -> list[str]:
    """The repository's Rust and markdown files that link to the spec."""
    spec: str = spec_file().relative_to(ROOT).as_posix()
    return [p for p in tracked(".") if p.endswith((".rs", ".md")) and p != spec
            and SITE in (ROOT / p).read_text(encoding="utf-8", errors="replace")]


def intended(text: str, anchor: str, numbered: dict[str, str]) -> str | None:
    """The anchor a link should name: its one cited section's, else that of the section its anchor's number names."""
    cited: list[str] = SECTION.findall(text)
    if len(cited) == 1 and cited[0] in numbered:
        return numbered[cited[0]]
    number: re.Match[str] | None = re.match(r"(\d+)-", anchor)
    if number and anchor not in numbered.values():
        same: list[str] = [a for s, a in numbered.items() if s.replace(".", "") == number.group(1)]
        if len(same) == 1:
            return same[0]
    return None


def refreshed(line: str, numbered: dict[str, str]) -> str:
    """`line` with each link to the spec pointed at the anchor its text or old anchor names."""
    def fixed(found: re.Match[str]) -> str:
        wanted: str | None = intended(found.group(1), found.group(2) or "", numbered)
        return f"[{found.group(1)}]({SITE}#{wanted})" if wanted else found.group(0)
    line = LINK.sub(fixed, line)
    definition: re.Match[str] | None = DEFINITION.match(line)
    wanted: str | None = intended(definition.group(2), definition.group(3) or "", numbered) if definition else None
    if definition and wanted:
        line = f"{definition.group(1)}[{definition.group(2)}]: {SITE}#{wanted}" + line[definition.end():]
    return line


def refill(prefix: str, texts: list[str]) -> list[str]:
    """A paragraph's text in lines of at most `WIDTH` columns after `prefix`, links and code spans kept whole."""
    joined: str = " ".join(texts)
    words: list[str] = re.findall(r"(?:[^\s`\[]|\[[^\]]*\](?:\([^)]*\))?|`[^`]*`|[`\[])+", joined)
    assert re.sub(r"\s", "", "".join(words)) == re.sub(r"\s", "", joined), joined
    lines: list[str] = []
    for word in words:
        if lines and len(prefix) + 1 + len(lines[-1]) + 1 + len(word) <= WIDTH:
            lines[-1] += " " + word
        elif lines and re.fullmatch(r"[-+*>#|=]+|\d+[.)]", word):  # would start a list, quote or heading
            lines[-1] += " " + word
        else:
            lines.append(word)
    return [f"{prefix} {line}" for line in lines]


def rewritten(block: list[str]) -> list[str]:
    """A doc comment's lines, each paragraph with a line past `WIDTH` columns refilled."""
    out: list[str] = []
    paragraph: list[str] = []
    fenced: bool = False

    def flush() -> None:
        if any(len(line) > WIDTH for line in paragraph):
            prefix: str = DOC.sub(r"\1", paragraph[0])
            out.extend(refill(prefix, [DOC.sub(r"\3", line) for line in paragraph]))
        else:
            out.extend(paragraph)
        paragraph.clear()

    for line in block:
        body: str = DOC.sub(r"\3", line)
        fence: bool = bool(re.match(r"\s*(```|~~~)", body))
        fenced = fenced != fence
        if fence or fenced or not body.strip() or DEFINITION.match(line) or re.match(r"\s*([-*+>#|]|\d+[.)])\s", body):
            flush()
            out.append(line)
        else:
            paragraph.append(line)
    flush()
    return out


def check() -> int:
    numbered: dict[str, str]
    every: set[str]
    numbered, every = anchors()
    problems: list[str] = []
    for path, line, text, anchor in links():
        wanted: str | None = intended(text, anchor, numbered)
        if anchor and anchor not in every:
            problems.append(f"{path}:{line}: links to #{anchor}, which no heading of {spec_file().name} gives"
                            + (f" (#{wanted}?)" if wanted else ""))
        elif wanted and anchor != wanted:
            problems.append(f"{path}:{line}: links {text} to #{anchor}, not #{wanted}")
    cited: list[Citation] = Files().citations()
    problems += [f"{c.path}:{c.line}: cites §{c.section} as plain text where rustdoc shows it"
                 for c in cited if c.form == "unlinked"]
    for problem in problems:
        print(problem)
    linked: int = sum(1 for c in cited if c.form == "linked")
    plain: int = sum(1 for c in cited if c.form == "plain")
    print(f"{linked} citations linked, {plain} plain where rustdoc shows none; {len(problems)} to fix"
          + (" (spec_links.py --write fixes most)" if problems else ""))
    return 1 if problems else 0


def linked(path: str, block: list[int], lines: list[str], labels: dict[int, set[str]],
           shown: set[tuple[str, int]], numbered: dict[str, str]) -> list[str]:
    """A doc comment with its citations linked: inline where it stays within two lines (or as many as it had), else
    by reference, its definitions below the text, which keeps its lines."""
    texts: list[str] = [link(lines[k], labels.get(k, set()), numbered) if (path, k + 1) in shown else lines[k]
                        for k in block]
    if texts == [lines[k] for k in block]:
        return texts
    new: list[str] = rewritten(texts)
    if len(new) <= max(2, len(block)):
        return new
    defined: dict[str, str] = {}
    new = rewritten([link(lines[k], labels.get(k, set()), numbered, defined) if (path, k + 1) in shown else lines[k]
                     for k in block])
    prefix: str = DOC.sub(r"\1", lines[block[0]])
    if not DEFINITION.match(new[-1]):
        new.append(prefix)
    return new + [f"{prefix} [{label}]: {target}" for label, target in defined.items()]


def prose(block: list[str]) -> int:
    """The lines of a doc comment rustdoc renders: all but its link definitions and the blank line above them."""
    kept: list[str] = [line for line in block if not DEFINITION.match(line)]
    return len(kept) - (1 if len(kept) < len(block) and not DOC.sub(r"\3", kept[-1]).strip() else 0)


def write() -> int:
    numbered: dict[str, str] = anchors()[0]
    files: Files = Files()
    grown: list[str] = []
    written: int = 0
    for path in sorted(set(files.paths) | set(linking())):
        old: str = (ROOT / path).read_text(encoding="utf-8")
        lines: list[str] = old.splitlines()
        labels: dict[int, set[str]] = labels_of(lines)
        replaced: dict[int, list[str]] = {}
        for block in blocks(lines) if path.endswith(".rs") else []:
            new: list[str] = linked(path, block, lines, labels, files.shown, numbered)
            if new == [lines[k] for k in block]:
                continue
            before: int = prose([lines[k] for k in block])
            if prose(new) > max(2, before):
                grown.append(f"{path}:{block[0] + 1}: {before} lines of text become {prose(new)}")
            replaced.update((k, []) for k in block)
            replaced[block[0]] = new
        out: list[str] = [refreshed(line, numbered) for k, line in enumerate(lines) for line in replaced.get(k, [line])]
        kept: set[str] = set(lines)
        grown += [f"{path}:{k + 1}: past {WIDTH} columns" for k, line in enumerate(out)
                  if len(line) > WIDTH and line not in kept and DOC.match(line)]
        text: str = "\n".join(out) + ("\n" if old.endswith("\n") else "")
        if text != old:
            (ROOT / path).write_text(text, encoding="utf-8", newline="\n")
            written += 1
    for note in grown:
        print(note)
    print(f"{written} files written" + (f"; {len(grown)} doc comments to shorten" if grown else ""))
    return 0


def listing() -> int:
    for c in Files().citations():
        print(f"{c.form:<9} §{c.section:<6} {c.path}:{c.line}")
    return 0


def main(argv: list[str]) -> int:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")  # Windows consoles default to a code page
    if argv == ["--check"]:
        return check()
    if argv == ["--write"]:
        return write()
    if argv == ["--list"]:
        return listing()
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
