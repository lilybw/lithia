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

Parallel and concurrent signal engine for Rust. Minimal yet flexible. General-purpose yet performant. 

**[Documentation](https://lilybw.com/lithia/)** · [API reference](https://lilybw.com/lithia/api/lithia/) ·
[Design spec](https://lilybw.com/lithia/spec/) · [Releases](https://github.com/lilybw/lithia/releases)
[Development spec]

```rust
use lithia::{DerivedNode, SourceNode, node};

#[lithia::main]
async fn main() {
    let count: SourceNode<u32> = node!(0);                           // source node
    let doubled: DerivedNode<u32> = node!(|count| *count.get() * 2); // derived node
    let log: DerivedNode<()> = node!(|doubled| println!("{}", doubled.get())); // effect

    // Fields: a host-node extending a shorthand for any amount of sub-nodes. Reached as if fields on a struct. 
    let user = node!(x: 4u32, y: 1u32, name: "hiiii", sum: node!(|x, y| *x.get() + *y.get()));

    // Named outputs, each yet but a node! shorthand. Together with the above allows for sub-graph definition of arbitrary size and complexity anyway.
    let mediator = node!(|user.x as stored, doubled| (equal { init: false }, value, note { init: "always valid" }) {
        emit { equal: *stored.get() == *doubled.get() };                // one output
        emit { value: *stored.get(), note: "just for showcase purposes" }; // or several
    });
    let _npm_hint: DerivedNode<()> = node!(|mediator.equal| if *mediator.equal.get() {
        println!("there is an npm package for that, you know");
    });

    #[derive(Default)]
    struct Greeting { text: &'static str }
    // Parentheses escapes what would otherwise be read as named outputs. Same works for functions and closures.
    let greeting: DerivedNode<Greeting> = node!(|log, user.name| (Greeting { text: *user.name.get() }));
    let _spaghetti: DerivedNode<()> = node!(|greeting| println!("spaghetti says: {}", greeting.get().text));

    count.set(2);
    lithia::flush().await;
    assert!(*mediator.equal.get());
    assert_eq!(*user.sum.get(), 5);
}
```


## Using it

```toml
[dependencies]
lithia-core = "1"
```

On crates.io the package is `lithia-core`; code names it `lithia`. To follow development instead, pin a
`nightly` commit: `lithia-core = { git = "https://github.com/lilybw/lithia", rev = "<commit>" }`.

It needs Rust 1.95 or newer and runs on tokio 1.47 or newer: start with `#[lithia::main]` and
`#[lithia::test]`, or use it from inside any tokio runtime.

<details>
<summary>Versioning</summary>
lithia follows semantic versioning, except for `lithia::__private`, which only the macros' expansions
use, `lithia::test`, test utilities that may change in any release, and the access modules of crates
built on lithia, behind their own Cargo features (`lithion-access`), which are renamed whenever their
surface changes (spec 7.6). `lithia-macro` is pinned to the
exact version of `lithia-core` it belongs to: depend on `lithia-core` alone. Raising the minimum Rust
version is a minor release, never a patch. One rise is expected: once Rust stabilizes `async gen` blocks
and `yield`, `node!` will lower its generator bodies to them instead of by hand.
</details>

## Validation

- `node!(value)` makes a source node you write to. `node!(|a, b| …)` makes a derived node that reruns
  when `a` or `b` changes; one that returns `()` is an effect.
- Handles are `Send + Sync`, and bodies run on tokio's worker threads. Within one batch of writes,
  propagation is glitch-free: a node reached along two paths runs once, with both inputs updated.
  Batches written concurrently can still meet at such a node; `batches = WHOLE` makes it wait for both.
- Bodies can `.await` and can `yield` several values in turn. Pending and failed are states of a node,
  and a panic fails its node, not the program.
- No owners: a node lives while something outside lithia can still make it run. Nodes created inside
  a body are rebuilt on each run, or kept with `key = …`, which reruns only those whose inputs changed.
- Every release passes the tests on Linux, macOS and Windows, the loom models, and TLC on
  [TLA+ models](docs/tla) of scheduling and lifetimes. [`docs/VERIFICATION.md`](docs/VERIFICATION.md)
  lists every check.

## How it compares

lithia's scheduler is derived from MV-RP,\* and as far as we know lithia is the first signal engine for
Rust built on it. It leads in parallel work: when node bodies do real work, it runs them on every core.
In synchronous work it pays for scheduling and thread safety at every node. Sycamore, which runs on one
thread, is fastest in most of those cases, and lithia ranges from first, on a broad fan-out, to last, at
creating nodes. It is fast enough for most synchronous work, native GUIs included.

\* MV-RP (Multi-Version RP) is the thread-safe propagation algorithm REScala introduced for Scala:
[Drechsler, Mogk, Salvaneschi and Mezini, *Thread-Safe Reactive Programming*, OOPSLA 2018](https://doi.org/10.1145/3276477).
"First" is as of November 2026, among the crates that were found.

<!-- comparison charts: written by .github/scripts/compare_plot.py --readme; edits here are replaced -->

### On GitHub's runners

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-width-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-width-dark.svg">
  <img alt="Time per write as more nodes do work, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-width-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-throughput-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-throughput-dark.svg">
  <img alt="Nodes computed per second as more nodes do work, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-throughput-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-work-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-work-dark.svg">
  <img alt="Time per write as each node&#x27;s work grows, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-work-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-cases-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-cases-dark.svg">
  <img alt="Time per write in each case, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Linux runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/linux-cases-light.svg" width="100%">
</picture>
</a>

<details>
<summary>macOS</summary>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-width-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-width-dark.svg">
  <img alt="Time per write as more nodes do work, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-width-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-throughput-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-throughput-dark.svg">
  <img alt="Nodes computed per second as more nodes do work, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-throughput-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-work-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-work-dark.svg">
  <img alt="Time per write as each node&#x27;s work grows, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-work-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-cases-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-cases-dark.svg">
  <img alt="Time per write in each case, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted macOS runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/macos-cases-light.svg" width="100%">
</picture>
</a>

</details>

<details>
<summary>Windows</summary>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-width-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-width-dark.svg">
  <img alt="Time per write as more nodes do work, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-width-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-throughput-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-throughput-dark.svg">
  <img alt="Nodes computed per second as more nodes do work, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-throughput-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-work-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-work-dark.svg">
  <img alt="Time per write as each node&#x27;s work grows, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-work-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-cases-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-cases-dark.svg">
  <img alt="Time per write in each case, lithia, Leptos, Dioxus and Sycamore, on a GitHub-hosted Windows runner" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/github-runner/charts/windows-cases-light.svg" width="100%">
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
Also in the repository: [`CHANGELOG.md`](CHANGELOG.md), [`docs/known_bugs.md`](docs/known_bugs.md),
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
