<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Naming the sub-graphs `node!` declares

For 1.0.0-rc.4. What `node!` returns for a node with outputs or fields is a `SubGraph<N, F>`, where `F` is
a struct the macro defines at the call site, generic over its sub-nodes' handle types so that `accessor()`
and `setter()` can map them, and filled in by inference (spec §3.7). It cannot be named, so a sub-graph
passed to another function or kept in a struct
needs a generic or `impl` type. The aim is a name for it, written only at the `node!` statement, that any
function or struct can use. Prototypes below ran on rustc 1.97.

Status: implemented in 1.0.0-rc.4, and kept as the record of how the design was chosen. The scanning macro is
`lithia::types!()`, which the sections below call `nodes!()`, its first name, and nested sub-graphs are named in
a module of their outer type's name, `pos::Size`. Spec §4.3 states the result.

## What stands in the way

- Where a definition lives. A type in `let pos: Pos = node!(…)` is looked up in the surrounding
  scope. Whatever `node!` defines stays inside the expression it expands to, so `Pos` is not found
  (E0425), even though `node!` expands first. From a function body only trait impls reach outside,
  and the orphan rule needs a crate-local type or trait at module level for them.
- What the macro can see. A macro gets the tokens of its call; it can also read its own source
  line (`Span::local_file`, `line`, `column`, stable since 1.88), so it can learn the name `Pos` from
  the `let`. Name resolution, types and vtables come later and are out of its reach. State shared
  between macro calls is unreliable: expansion order is unspecified, and rust-analyzer expands calls
  one at a time and caches them.
- Value types. The shape of a sub-graph is in the syntax: outputs of a derived node are held by
  `DerivedHandle<_>`, a field with a value by `SourceHandle<_>`, a field with a `node!` is a sub-graph of
  its own, to any depth. The `_` is not: `emit x <- *a.get() + 1` has a type only after type checking, which
  runs after macros and build scripts. A struct at module level must spell every field's type.

## The route taken: a generated module

A build script reads the crate's sources, finds `let pos: Pos = node!(…)`, and writes `pub struct Pos`
(and, for nested sub-graphs, types named from their path, such as `pos::X`) to `OUT_DIR`. The crate pulls
it in with one line, `lithia::nodes!();`, which expands to
`mod nodes { include!(concat!(env!("OUT_DIR"), "/nodes.rs")); } use nodes::*;`. A prototype built and
ran, with `Pos` used as a struct field and in another function's signature. Cargo reruns the script
when sources change and rust-analyzer runs build scripts too, so the editor stays in step. Writing the
file from `node!` during expansion was rejected: nothing orders the `include!` after the calls that
write it, so each change would need a second build. `#[path = …]` takes only a literal path.

The build script cannot know the value types. Where they come from is open:

| source | cost |
|---|---|
| read back from rustc: the script checks the crate once with probes and reads the types from the diagnostics | an extra check pass when sources change; depends on rustc's wording |
| written at the site: `(x: u32, y: u32)`, `node!(w: 2u32, …)` | a type per output or field, kept in step by hand |
| a generic struct, `Pos<T0, T1>` | every leaf's type wherever `Pos` is named |

Decided (2026-12-11): reading types back is out, since it doubles check times (measured below); value
types are written at named sites, and only there, until `impl Trait` in type aliases is stable.

A prototype of the read-back (2026-12-11, a binary with 20 named sites of two outputs each, on lithia
at 5e33f4c, 2-core cloud machine): the build script runs `cargo check` with a cfg that turns on one
probe per output (`let _: () = pos.low;`) in a target directory of its own, and reads `found
`DerivedHandle<u32>`` from the JSON diagnostics. It found every type. After an edit to one site, `cargo
build` took 0.67 s without it and 1.17 s with it, and `cargo check` 0.35 s and 0.69 s: the read-back
costs one more check of the crate per change, so it doubles check times. The first run also checks
every dependency again under the probe's cfg, once (7–9 s here).

## How `impl Trait` in type aliases would simplify it

Type-alias `impl Trait` (TAIT, unstable, `type_alias_impl_trait`; its stabilization waits on the
next-generation trait solver) lets a module-level alias stand for a type that a function's body
defines by inference:

```rust
// What the generated module could hold, for every named site:
pub type Pos = impl lithia::Declared;     // defined by the one `node!` that claims `Pos`
```

The build script would then write only names, never value types: no read-back pass, no types at the
site, no generic parameters. Nested sub-graphs would need no generated structs either, since the alias
covers the whole value `node!` builds. The catch is opacity: outside its defining scope, which is
around the module that declares it, such an alias is opaque, so code there sees only its bounds, and
`pos.x` works only if the bound offers it. What to check when it stabilizes: how far the defining
scope reaches (a `node!` in another module than the generated alias), whether a bound can expose the
fields without spelling their types, and how the hidden type shows in errors and documentation.

## Decided for rc.4 (2026-12-11)

- Types at named sites only. A `node!` that is not named keeps inferring its value types. A named
  one writes them: outputs `(x: u32, y: u32)`, a derived field as a closure's return type
  (`area: node!(|w, h| -> u32 { … })`), and a value field in a form still to settle (`w: u32 = 2`, since
  `w: 2` already reads as name and expression). Naming a site without its types is an error that says
  which types are missing.
- One scanning macro, no build script, no crate of its own. `lithia::nodes!();`, a proc macro in
  lithia-macro re-exported by lithia like `node!`, reads the file it is called from (its call's
  `Span::local_file`) with the same parser `node!` uses, and defines the types of that file's named sites
  in place. A user adds nothing to `Cargo.toml` and writes no `build.rs`. `node!` learns that its own site
  is named the same way, by parsing its own file (cached per file within one compilation). Cargo builds
  are always current, since any edit recompiles the crate and every macro expands again; rust-analyzer
  caches a macro's expansion until its call changes, so it can show stale types until a reload. That is
  accepted, and to be documented.
- Types live in the site's module. One `lithia::nodes!();` in each module that names nodes; names
  only need to be unique within the module. Nested sub-graphs are named in a module `pos` with `X`, as `pos::X`.

Done in 1.0.0-rc.4: the grammar above, nested names, the scanner and `node!`'s named path, an end-to-end suite
(`crates/validation/tests/named_types`, a test binary of its own, since trybuild cannot express a crate of
several modules), and the spec (§3.7, §4.3, §4.6, §13), README, CONTRIBUTING and CHANGELOG.
