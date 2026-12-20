# lithia

[![nightly](https://github.com/lilybw/lithia/actions/workflows/nightly.yml/badge.svg?branch=nightly)](https://github.com/lilybw/lithia/actions/workflows/nightly.yml)
[![extended checks](https://github.com/lilybw/lithia/actions/workflows/extended.yml/badge.svg?branch=nightly)](https://github.com/lilybw/lithia/actions/workflows/extended.yml)
[![crates.io](https://img.shields.io/crates/v/lithia-core)](https://crates.io/crates/lithia-core)
[![docs.rs](https://img.shields.io/docsrs/lithia-core)](https://docs.rs/lithia-core)
[![minimum Rust](https://img.shields.io/crates/msrv/lithia-core)](https://crates.io/crates/lithia-core)
[![license](https://img.shields.io/crates/l/lithia-core)](https://github.com/lilybw/lithia/blob/nightly/LICENSE)
[![TLA+ models](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/lilybw/lithia/stats/docs/badges/tla.json)](https://github.com/lilybw/lithia/tree/nightly/docs/tla)
[![loom models](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/lilybw/lithia/stats/docs/badges/loom.json)](https://github.com/lilybw/lithia/blob/nightly/docs/VERIFICATION.md)
[![tests](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/lilybw/lithia/stats/docs/badges/tests.json)](https://github.com/lilybw/lithia/blob/nightly/docs/VERIFICATION.md)
[![coverage](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/lilybw/lithia/stats/docs/badges/coverage.json)](https://github.com/lilybw/lithia/blob/nightly/docs/VERIFICATION.md#coverage)

Parallel and concurrent signal engine for Rust. Minimal yet flexible. General-purpose yet performant. First of its class.
A passion project that had a bit of scope creep. 

**[Documentation](https://lilybw.com/lithia/)** · [API reference](https://lilybw.com/lithia/api/lithia/) ·
[Design spec](https://lilybw.com/lithia/spec/) · [Releases](https://github.com/lilybw/lithia/releases)

## Mental model
The least incorrect way to imagine the reactive graph lithia allows you to build, is like a tangled up fishing net. Messy - like reality. 

A reactive graph is a way to structure computations in a way that allows a program (in some places known as a "signal engine") to manage scheduling and tracking dependencies between these.
From a certain perspective, its the computational sibling to injection and procedural discovery of capabilities - also known as DI containers (spring, dagger, bevy, boost.di, ... etc). 

In lithia, everything is but a node, but that would get hard to reason about, so in a rare moment of ordering chaos, here are some established terms that are subject to change, but good to know:

| Term         | Representing type  | Explanation                              | Example |
| ------------ | ------------------ | --------------------------------------- | ------- |
| source  | `SourceNode<...>`  | node with no parents                    | `let parent = node!(5); node!(SomeStruct {...})` |
| derived | `DerivedNode<...>` | node with parents                       | `let child = node!(\|parent\| println!("{}", parent))` |
| sub-node     | `either`    | node made in a sub-node slot            | `let hostA = node!(sub1: 45, sub2: 57); let hostB = node!(\|...ins\| (sub1, sub2, sub3) { body });` |
| host-node    | `SubGraph<...?!?>`    | node with sub-nodes                     | `/* see above */` |
<details>
<summary>More</summary>

| Term         | Representing type  | Explanation                              | Example |
| ------------ | ------------------ | --------------------------------------- | ------- |
| subtle      | `either` | a sub-node amongst sub-nodes of same host | `let hostA = node!(subtleA: 45, subtleB: 57);` |
| child        | `DerivedNode`    | any derived node that is not a sub-node | `let parent = node!(5); let child = node!(\|parent\| println!("{}", parent))` |
| sibling      | `either`    | A child amongst children of same parent | ` let brother = node!(\|parent\|...); let sister = node!(\|parent\|...); let spawn = node!(\|parent\|...);` |
| parent       | `either`    | any node handle              | `/* see above */` |
<i>Why is there a difference between siblings and subtles? Mental model and batch processing. </i>
</details>
<br/>
The way to make these is the "node!" macro, which has two overall forms:

<br/>
<details> 
<summary>Shared EBNF Definitions</summary>

```ebnf
visibility = ? Rust Visibility ? ;
identifier = ? Rust IDENTIFIER ? ;
expression = ? Rust Expression; a struct literal goes in parentheses ? ;
body       = ? Rust block contents, with emit ? ;

option  = identifier, ":", expression ;
options = "{", [, option, { ",", option }, [ "," ], ], "}" ;

call shape = "node!(", (source | derived), ["," options ], ")" ;
```
<i>ICO/IEC 14977 EBNF</i> 
</details>

### Source 
The generalized approach to SourceNodes. Each field is concidered a sub-node.
```rs
let user = node!( name: "Gertrude", age: "how dare you...", favorite_animal: "definetly not cats");
println!("{}", user.age); // => "how dare you..."
``` 
<i>To those that know of Stores, lithia aims to make it so convinient to make multiple related SourceNodes that hopefully a dedicated Store implementation never becomes needed. </i>

<details>
<summary>EBNF Syntax Definition</summary>

```ebnf
field value = ? any Rust value literal ? | source | derived ;
field       = [ visibility ], identifier, ":", field value, [ options ] ;

source = field, { ",", field } ;
```
</details>

### Derived
The generalized approach to derived/reactive computations, aka DerivedNodes. 
```rs
let color = node!(RGB { 255, 255, 255 });
let upon_color_change = node!( |color| ( r_chan, g_chan, b_chan ) {
  emit{ r_chan: color.0, g_chan: color.1, b_chan: color.2 };
});
```

<details>
<summary>ENBF Syntax Definition</summary>

```ebnf
input   = identifier, { ".", identifier }, [ "as", identifier ], [ options ] ;
inputs  = "|", [ input, { ",", input }, [ "," ] ], "|" ;
output  = identifier, [ options ] ;
outputs = "(", [ output, { ",", output }, [ "," ] ], ")" ;
host output type = ? any Rust type ? ;
derived = inputs, [":", host output type], outputs, "{", body, "}" ;
```

</details>

<br/>

# Usage Overview

```rust
use lithia::{DerivedNode, SourceNode, node};

#[lithia::main]
async fn main() {
    let count: SourceNode<u32> = node!(0);                           // source node
    let doubled: DerivedNode<u32> = node!(|count| count.get() * 2); // derived node
    let log: DerivedNode<()> = node!(|doubled| println!("{}", doubled.get())); // effect

    // Fields: a host-node extending a shorthand for any amount of sub-nodes. Reached as if fields on a struct. 
    let user = node!(x: 4u32, y: 1u32, name: "hiiii", sum: node!(|x, y| x.get() + y.get()));

    // Named outputs, each yet but a node! shorthand. Together with the above allows for sub-graph definition of arbitrary size and complexity anyway.
    let mediator = node!(|user.x as stored, doubled| (equal { init: false }, value, note { init: "always valid" }) {
        emit { equal: stored.get() == doubled.get() };                // one output
        emit { value: *stored.get(), note: "just for showcase purposes" }; // or several
    });
    let _npm_hint: DerivedNode<()> = node!(|mediator.equal| if mediator.equal.get() {
        println!("there is an npm package for that, you know");
    });

    #[derive(Default)]
    struct Greeting { text: &'static str }
    // Parentheses escapes what would otherwise be read as named outputs. Same works for functions and closures.
    let greeting = node!(|log, user.name| (Greeting { text: *user.name.get() }));
    let _spaghetti = node!(|greeting| println!("spaghetti says: {}", greeting.get().text));

    count.set(2);
    lithia::flush().await;
    assert!(*mediator.equal.get());
    assert_eq!(*user.sum.get(), 5);
}
```

## Using it

```toml
[dependencies]
lithia-core = "1.0.0-rc.3"
```

On crates.io the package is `lithia-core`; code names it `lithia`. To follow development instead, pin a
`nightly` commit: `lithia-core = { git = "https://github.com/lilybw/lithia", rev = "<commit>" }`.

It needs Rust 1.95 or newer and runs on tokio 1.47 or newer: start with `#[lithia::main]` and
`#[lithia::test]`, which take tokio's own attribute with any of its settings,
`#[lithia::main(tokio::main(flavor = "current_thread"))]`, or use it from inside any tokio runtime.

<details>
<summary>Versioning</summary>
lithia follows semantic versioning, except for `lithia::__private`, which only the macros' expansions
use, `lithia::test`, test utilities that may change in any release, and the access modules of crates
built on lithia, behind their own Cargo features (`lita-access`), which are renamed whenever their
surface changes (spec 7.6). `lithia-macro` is pinned to the
exact version of `lithia-core` it belongs to: depend on `lithia-core` alone. Raising the minimum Rust
version is a minor release, never a patch. One rise is expected: once Rust stabilizes `async gen` blocks
and `yield`, `node!` will lower its generator bodies to them instead of by hand.
</details>

### Rust Analyser
Rust Analyzer's current default macro protocol is in compatible with rc4 type generation, and will leave types unresolved in the editor, however `cargo build` is unaffected.

rust-analyzer's newer, bidirectional protocol does work yet is not the default, so until then, opt in with a recent rust-analyzer and toolchain, e.g. in VS Code: "rust-analyzer.server.extraEnv": { "RUST_ANALYZER_USE_POSTCARD": "1" }, and make sure your toolchain version is >= 1.93.0

For more information on this, see: https://github.com/rust-lang/rust-analyzer/discussions/23855

Or https://github.com/rust-lang/rust-analyzer/pull/23857


## Engine Approach
lithia is loosily based on MV-RP, however with a completely differnet design philosphy around accommodating chaos rather than ensuring glitch freedom and correctness.
Thus lithia only guarantees glitch-freedom within the same epoc, and requires users to manually specify if they dont want to allow partial reads though an option. 
Of other notable design decisions are:

1. Optimistic pending: All nodes must always have a valid value, and all propegating changes reads the latest regardless of what batch its from (outside of aforementioned setting)
2. Supersession: No nodes are guaranteed to recieve all updates, a more recent write may propegate and superseed one that is currently being resolved. 
3. Async first: All node bodies are concidered async iterables and is expected to emit any amount of values at any time. 
4. Immediate visibility: A write to a node from within a node body is immediatly visible to the writing body itself. Other engines require the epoch to conclude before the change becomes visible. 
5. New nodes everywhere: A node body may create any amount of new nodes at any time. It could even emit generated nodes to subtles or siblings keyed on itself. 


## Validation

- `node!(value)` makes a source node you write to. `node!(|a, b| …)` makes a derived node that reruns
  when `a` or `b` changes; one that returns `()` is an effect.
- Handles are `Send + Sync`, and bodies run on tokio's worker threads. Within one batch of writes,
  propagation is glitch-free: a node reached along two paths runs once, with both inputs updated.
  Batches written concurrently can still meet at such a node; `batches = WHOLE` makes it wait for both.
- Bodies can `.await` and can `yield` several values in turn. Pending and failed are states of a node,
  and a panic fails its node, not the program: `foo.node.state()` and `foo.node.error()` read its state
  and its last failure apart, and a body that depends on one reruns only when it changes.
- No owners: a node lives while something outside lithia can still make it run. Nodes created inside
  a body are rebuilt on each run, or kept with `key = …`, which reruns only those whose inputs changed.
- Every release passes the tests on Linux, macOS and Windows, the loom models, and TLC on
  [TLA+ models](docs/tla) of scheduling and lifetimes. [`docs/VERIFICATION.md`](docs/VERIFICATION.md)
  lists every check.

## How it compares

lithia's scheduler is derived from MV-RP\*, and as far as we know lithia is the first signal engine for
Rust built on it. It leads in parallel work: when node bodies do real work, it runs them on every core.
In synchronous work it pays for scheduling and thread safety at every node. Among the Rust libraries,
Sycamore, which runs on one thread, is fastest in most of those cases, and lithia ranges from first, on a
broad fan-out, to last, at creating nodes. It is fast enough for most synchronous work, native GUIs included.
Solid 2.0 runs the same cases under Node, as a reference from outside Rust, on one thread as JavaScript does.

\* MV-RP (Multi-Version RP) is the thread-safe propagation algorithm REScala introduced for Scala:
[Drechsler, Mogk, Salvaneschi and Mezini, *Thread-Safe Reactive Programming*, OOPSLA 2018](https://doi.org/10.1145/3276477).
"First" is as of November 2026, among the crates that were found.

<!-- comparison charts: written by .github/scripts/compare_plot.py --readme; edits here are replaced -->

### On GitHub's runners

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-width-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-width-dark.svg">
  <img alt="Time per write as more nodes do work, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-width-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-throughput-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-throughput-dark.svg">
  <img alt="Nodes computed per second as more nodes do work, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-throughput-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-work-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-work-dark.svg">
  <img alt="Time per write as each node&#x27;s work grows, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-work-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-cases-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-cases-dark.svg">
  <img alt="Time per write in each case, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-cases-light.svg" width="100%">
</picture>
</a>

<details>
<summary>macOS</summary>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-width-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-width-dark.svg">
  <img alt="Time per write as more nodes do work, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-width-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-throughput-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-throughput-dark.svg">
  <img alt="Nodes computed per second as more nodes do work, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-throughput-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-work-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-work-dark.svg">
  <img alt="Time per write as each node&#x27;s work grows, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-work-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-cases-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-cases-dark.svg">
  <img alt="Time per write in each case, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-cases-light.svg" width="100%">
</picture>
</a>

</details>

<details>
<summary>Windows</summary>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-width-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-width-dark.svg">
  <img alt="Time per write as more nodes do work, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-width-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-throughput-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-throughput-dark.svg">
  <img alt="Nodes computed per second as more nodes do work, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-throughput-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-work-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-work-dark.svg">
  <img alt="Time per write as each node&#x27;s work grows, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-work-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-cases-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-cases-dark.svg">
  <img alt="Time per write in each case, lithia, Leptos, Dioxus, Sycamore and Solid 2.0, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-cases-light.svg" width="100%">
</picture>
</a>

</details>

## Releases and docs

`research-and-development` is the development branch, and it goes to `nightly`, the default branch,
when the maintainer asks; every push to `nightly` runs the full test matrix. Versions go to crates.io
by hand, from a `nightly` commit that has also passed the slower, stricter checks, and each
becomes a GitHub release with the crate packages, the docs and the spec. Each release's docs stay online:
add `?v=<version>` to any page under `api/` or `spec/` of the [docs site](https://lilybw.com/lithia/).
The next version's docs, as they stand on `research-and-development`, are at
[`versions/dev/`](https://lilybw.com/lithia/versions/dev/) (`?v=dev`).

The [design spec](https://lilybw.com/lithia/spec/) is the full reference for how lithia behaves and why.
Also in the repository: [`CHANGELOG.md`](CHANGELOG.md), [`docs/known_bugs.md`](docs/known_bugs.md), [`docs/to_be_profiled.md`](docs/to_be_profiled.md),
[`docs/VERIFICATION.md`](docs/VERIFICATION.md) and [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

## Contributing

Pull requests go to `research-and-development`; [CONTRIBUTING.md](CONTRIBUTING.md) explains the layout,
the checks and the conventions.

## License

lithia is under the [Mozilla Public License 2.0](LICENSE). You can build on it in any project, open or
proprietary; a modified lithia you distribute keeps its own files under the same license. "lithia
Authors" in the files' SPDX headers means the people in [AUTHORS](AUTHORS). Releases up to v0.4.0 were
under GPL-2.0-or-later. The Lora font files in `docs/site/fonts` are under the SIL Open Font License 1.1.

This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL
was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
