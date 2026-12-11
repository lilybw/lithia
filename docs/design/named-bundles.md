<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Naming the types `node!` generates

For 1.0.0-rc.4. What `node!` returns for a node with outputs or fields is a `Bundle<N, F>`, where `F` is
a struct the macro defines at the call site, generic over the outputs' value types and filled in by
inference (spec §3.7). It cannot be named, so a bundle passed to another function or kept in a struct
needs a generic or `impl` type. The aim: a name for it, written only at the `node!` statement, that any
function or struct can use. Prototypes below ran on rustc 1.97.

## What stands in the way

- **Where a definition lives.** A type in `let pos: Pos = node!(…)` is looked up in the surrounding
  scope. Whatever `node!` defines stays inside the expression it expands to, so `Pos` is not found
  (E0425), even though `node!` expands first. From a function body only trait impls reach outside,
  and the orphan rule needs a crate-local type or trait at module level for them.
- **What the macro can see.** A macro gets the tokens of its call; it can also read its own source
  line (`Span::local_file`, `line`, `column`, stable since 1.88), so it can learn the name `Pos` from
  the `let`. Name resolution, types and vtables come later and are out of its reach. State shared
  between macro calls is unreliable: expansion order is unspecified, and rust-analyzer expands calls
  one at a time and caches them.
- **Value types.** The shape of a bundle is in the syntax: outputs of a derived node are
  `DerivedNode<_>`, a field with a value is `SourceNode<_>`, a field with a `node!` is a bundle of its
  own, to any depth. The `_` is not: `emit x <- *a.get() + 1` has a type only after type checking, which
  runs after macros and build scripts. A struct at module level must spell every field's type.

## The route taken: a generated module

A build script reads the crate's sources, finds `let pos: Pos = node!(…)`, and writes `pub struct Pos`
(and, for nested bundles, types named from their path, such as `pos::X`) to `OUT_DIR`. The crate pulls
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

The maintainer prefers types read back automatically, since they cannot drift, if the compile time it
costs is acceptable; otherwise output types become mandatory at named sites.

A prototype of the read-back (2026-12-11, a binary with 20 named sites of two outputs each, on lithia
at 5e33f4c, 2-core cloud machine): the build script runs `cargo check` with a cfg that turns on one
probe per output (`let _: () = pos.low;`) in a target directory of its own, and reads `found
`DerivedNode<u32>`` from the JSON diagnostics. It found every type. After an edit to one site, `cargo
build` took 0.67 s without it and 1.17 s with it, and `cargo check` 0.35 s and 0.69 s: the read-back
costs one more check of the crate per change, so it doubles check times. The first run also checks
every dependency again under the probe's cfg, once (7–9 s here).

## How `impl Trait` in type aliases would simplify it

Type-alias `impl Trait` (TAIT, unstable, `type_alias_impl_trait`; its stabilization waits on the
next-generation trait solver) lets a module-level alias stand for a type that a function's body
defines by inference:

```rust
// What the generated module could hold, for every named site:
pub type Pos = impl lithia::Bundled;     // defined by the one `node!` that claims `Pos`
```

The build script would then write only names, never value types: no read-back pass, no types at the
site, no generic parameters. Nested bundles would need no generated structs either, since the alias
covers the whole value `node!` builds. The catch is opacity: outside its defining scope, which is
around the module that declares it, such an alias is opaque, so code there sees only its bounds, and
`pos.x` works only if the bound offers it. What to check when it stabilizes: how far the defining
scope reaches (a `node!` in another module than the generated alias), whether a bound can expose the
fields without spelling their types, and how the hidden type shows in errors and documentation.
