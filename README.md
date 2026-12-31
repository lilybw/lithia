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
The least incorrect way to imagine the reactive graph lithia lets you build is a tangled-up fishing net. Messy - like reality.

A reactive graph structures computations so that a program (sometimes called a "signal engine") can schedule them and track the dependencies between them.
From one angle, it's the computational sibling of DI containers (Spring, Dagger, Bevy, Boost.DI, ...), which inject and discover capabilities procedurally.

In lithia, everything is but a node, but that gets hard to reason about, so in a rare moment of ordering chaos, here are some established terms, subject to change but good to know:

| Term         | Representing type    | Explanation                              | Example |
| ------------ | -------------------- | --------------------------------------- | ------- |
| source  | `SourceHandle<...>`  | node with no parents                    | `let parent = node!(5); node!(SomeStruct {...})` |
| derived | `DerivedHandle<...>` | node with parents                       | `let child = node!(\|parent\| println!("{}", parent))` |
| sub-node     | `either`    | node made in a sub-node slot            | `let hostA = node!(sub1: 45, sub2: 57); let hostB = node!(\|...ins\| (sub1, sub2, sub3) { body });` |
| host-node    | `SubGraph<...?!?>`    | node with sub-nodes                     | `/* see above */` |
<details>
<summary>More</summary>

| Term         | Representing type    | Explanation                              | Example |
| ------------ | -------------------- | --------------------------------------- | ------- |
| subtle      | `either` | a sub-node amongst sub-nodes of same host | `let hostA = node!(subtleA: 45, subtleB: 57);` |
| child        | `DerivedHandle`      | any derived node that is not a sub-node | `let parent = node!(5); let child = node!(\|parent\| println!("{}", parent))` |
| sibling      | `either`    | A child amongst children of same parent | ` let brother = node!(\|parent\|...); let sister = node!(\|parent\|...); let spawn = node!(\|parent\|...);` |
| parent       | `either`    | any node handle              | `/* see above */` |
<i>Why is there a difference between siblings and subtles? Mental model and batch processing. </i>
</details>
<br/>
All of them are made with the `node!` macro. Its value or body writes nodes with `emit`: `node` is the node itself, any other
name one of its outputs. The rest is shorthand, `node!(5)` for `node!({ emit { node: 5 } })`. The design spec has every form and option:
[`node!`](https://lilybw.com/lithia/spec/#31-node), [options](https://lilybw.com/lithia/spec/#32-options)
and [outputs and fields](https://lilybw.com/lithia/spec/#37-outputs-and-fields).

<details>
<summary>Shared EBNF Definitions</summary>

```ebnf
visibility = ? Rust visibility ? ;
identifier = ? Rust identifier ? ;
type       = ? Rust type ? ;
expression = ? Rust expression; a struct literal goes in parentheses ? ;
statement  = ? Rust statement ? ;

option     = identifier, [ ":", expression ] ;
options    = "{", [ option, { ",", option }, [ "," ] ], "}" ;
call shape = "node!(", ( source | derived ), [ ",", options ], ")" ;

emit  = "emit", "{", identifier, ":", expression, { ",", identifier, ":", expression }, [ "," ], "}" ;
block = "{", { statement | emit }, [ expression ], "}" ;
body  = [ "async", [ "move" ] ], block ;

output  = [ visibility ], identifier, [ ":", type ], [ options ] ;
outputs = "(", [ output, { ",", output }, [ "," ] ], ")" ;
```
<i>ISO/IEC 14977 EBNF</i>
</details>

### Source 
The general form of a source node. Each field is a sub-node.
```rust
# use lithia::node;
let user = node!(name: "Gertrude", age: "how dare you...", favorite_animal: "definitely not cats");
println!("{}", user.age.get()); // => "how dare you..."
``` 
<i>For those who know Stores: lithia aims to make related source nodes so convenient that, hopefully, a dedicated Store is never needed.</i>

<details>
<summary>EBNF Syntax Definition</summary>

```ebnf
field value = expression | [ outputs ], body | derived ;
field       = [ visibility ], identifier, ":", [ type, "=" ], field value, [ options ] ;

source = expression | [ outputs ], body | field, { ",", field }, [ "," ] ;
```
</details>

### Derived
The general form of a derived (reactive) computation, a derived node. Its outputs are sub-nodes too.
```rust
# use lithia::node;
# #[lithia::main]
# async fn main() {
let color = node!((255u8, 255u8, 255u8));
let channels = node!(|color| (r_chan, g_chan, b_chan) {
  emit { r_chan: color.get().0, g_chan: color.get().1, b_chan: color.get().2 };
});
# lithia::flush().await;
# assert_eq!(*channels.g_chan.get(), 255);
# }
```

<details>
<summary>EBNF Syntax Definition</summary>

```ebnf
path    = identifier, { ".", identifier }, [ ".node.", ( "state()" | "error()" ) ] ;
input   = ( path, [ "as", identifier ] | identifier, ":", type ), [ options ] ;     (* options: later *)
inputs  = "|", input, { ",", input }, [ "," ], "|" ;
derived = [ "async" ], [ "move" ], inputs,
          ( expression | [ "->", type ], [ outputs | output ], body ) ;
```
</details>

<br/>

# Usage Overview

```rust
use lithia::{DerivedHandle, SourceHandle, node};

async fn halve(n: u32) -> u32 { n / 2 }

#[lithia::main]
async fn main() {
    let count: SourceHandle<u32> = node!(0);                           // source node
    let doubled: DerivedHandle<u32> = node!(|count| count.get() * 2); // derived node
    let log: DerivedHandle<()> = node!(|doubled| println!("{}", doubled.get())); // effect
    // A future a body gives is awaited by its node: pending with `init` until the value arrives.
    let _half: DerivedHandle<u32> = node!(|count| halve(*count.get()), { init: 0 });

    // Fields: a host-node with any number of sub-nodes, reached as the fields of a struct.
    let user = node!(x: 4u32, y: 1u32, name: "hiiii", sum: node!(|x, y| x.get() + y.get()));

    // Named outputs, each a node of its own. With fields, they define sub-graphs of any size and shape.
    let mediator = node!(|user.x as stored, doubled| (equal { init: false }, value, note { init: "always valid" }) {
        emit { equal: stored.get() == doubled.get() };                // one output
        emit { value: *stored.get(), note: "just for showcase purposes" }; // or several
    });
    let _npm_hint: DerivedHandle<()> = node!(|mediator.equal| if mediator.equal.get() {
        println!("there is an npm package for that, you know");
    });

    #[derive(Default)]
    struct Greeting { text: &'static str }
    // Parentheses escape what would otherwise read as named outputs, and do the same for functions and closures.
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
`#[lithia::main(tokio::main(flavor = "current_thread"))]`, or use it from inside any tokio runtime with timers, where
`lithia::task::scope(future).await` runs a future as `#[lithia::main]` runs its body. `use lithia::prelude::*;`
brings the macros, the handles and the traits generic code takes.

<details>
<summary>Versioning</summary>
lithia follows semantic versioning, with three exceptions: `lithia::__private`, which only the macros'
expansions use; `lithia::testing`, whose test utilities, built with the `test-util` feature
(`lithia-core = { version = "…", features = ["test-util"] }` under `[dev-dependencies]`), may change in any
release; and the access modules for crates built on lithia, each behind its own Cargo feature (`lita-access`,
`linbo-access`), which is renamed whenever its surface changes (spec 7.6). `lithia-macro` is pinned to the exact
version of `lithia-core` it belongs to, so depend on `lithia-core` alone, by any name: the macros' expansions
follow the name your `Cargo.toml` gives it, as `reactive = { package = "lithia-core" }`, or a facade's that
re-exports it (spec 4.5). Raising the minimum Rust version is a minor release, never a patch.
</details>

### rust-analyzer
rust-analyzer's default macro protocol does not support the type generation of rc4, so the editor leaves those types unresolved; `cargo build` is unaffected.

Its newer, bidirectional protocol works but is not yet the default. Until it is, opt in with a recent rust-analyzer and a toolchain of 1.93.0 or newer (lithia itself needs 1.95); in VS Code: `"rust-analyzer.server.extraEnv": { "RUST_ANALYZER_USE_POSTCARD": "1" }`. rust-analyzer's source checks only that the variable is set and the toolchain's version; that the editor then resolves the types has not been verified here.

rust-analyzer expands `types!()` again only when its call changes or the server reloads. After adding a `let pos: Pos = node!(…)`, `Pos` stays unresolved in the editor until you run "rust-analyzer: Restart server"; `cargo build` is not affected.

More in [rust-analyzer discussion #23855](https://github.com/rust-lang/rust-analyzer/discussions/23855) and [pull request #23857](https://github.com/rust-lang/rust-analyzer/pull/23857).


## Engine Approach
lithia is loosely based on MV-RP, with a completely different design philosophy: it accommodates chaos rather than ensuring glitch freedom and correctness.
So lithia guarantees glitch freedom only within one propagation window, and a node that must not read partial batches says so with an option, `{ batches: WHOLE }`.
[docs/design/scheduler.md](docs/design/scheduler.md) follows a write and two awaits through the scheduler, as a comic.

Other design decisions:

1. Optimistic pending: every node always has a valid value, and propagation reads the latest one, whatever batch it came from (unless that option says otherwise).
2. Supersession: no node is guaranteed to receive every update; a newer write may propagate and supersede one still being resolved.
3. Async first: every node body is an async iterable, which may produce any number of values at any time.
4. Immediate visibility: a write to a node from within a node body is visible at once to the writing body itself. Other engines make the change visible only once the propagation window concludes.
5. New nodes everywhere: a node body may create any number of new nodes at any time. It could even emit generated nodes to subtles, or to siblings keyed on itself.
6. Effectively monochrome: the public API is indifferent towards whether a provided node body is sync or async. A body that awaits is async without being marked, and a future a body gives is awaited by the node it is given to.


## What it does

- `node!(value)` makes a source node you write to. `node!(|a, b| …)` makes a derived node that reruns
  when `a` or `b` changes; one that returns `()` is an effect.
- Handles are `Send + Sync`, and bodies run on tokio's worker threads. Within one batch of writes,
  propagation is glitch-free: a node reached along two paths runs once, with both inputs updated.
  Batches written concurrently can still meet at such a node; `{ batches: WHOLE }` makes it wait for both.
- Bodies can `.await`, without being marked `async`, and a future a body gives a node is awaited by that node. Any body
  publishes values as it goes with `emit { node: value }`, or emits none, as a filter does. Pending and failed are states of a node, and a panic fails its node, not the
  program: `foo.node.state()` and `foo.node.error()` read its state and its last failure apart, and a body
  that depends on one reruns only when it changes.
- No owners: a node is culled unless it has potential to change. A node that is to be culled, but is still
  running, is culled after its next emission, or 10 seconds, whichever comes first. Nodes that hold each
  other live on. Nodes created inside a body are rebuilt on each run, or kept with `{ key: … }`, which reruns
  only those whose inputs changed.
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
