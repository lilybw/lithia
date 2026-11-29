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

Thread-safe, fine-grained reactivity for Rust, after Solid 2.0's signals. One macro, `node!`, makes
every kind of node; tokio runs them across threads.

**[Documentation](https://lilybw.com/lithia/)** · [API reference](https://lilybw.com/lithia/api/lithia/) ·
[Design spec](https://lilybw.com/lithia/spec/) · [Releases](https://github.com/lilybw/lithia/releases)

```rust
use lithia::{DerivedNode, SourceNode, node};

#[lithia::main]
async fn main() {
    let count: SourceNode<u32> = node!(0);                           // source node
    let doubled: DerivedNode<u32> = node!(|count| *count.get() * 2); // derived node
    let _log: DerivedNode<()> = node!(|doubled| println!("{}", doubled.get())); // effect
    count.set(3);
    lithia::flush().await;
    assert_eq!(*doubled.get(), 6);
}
```

## What it does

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

As far as we know, lithia is the first engine of its class,\* and it shines in parallel work: when node
bodies do real work, it runs them on every core. In synchronous work the libraries we tested mostly
outperform it, Dioxus and Sycamore in every case and Leptos in some, because lithia pays for its
scheduling and thread safety at every node. It is still fast and reliable enough for most synchronous
work, native GUIs included.

\* As of November 2026: signal engines that are thread-safe throughout, run derived work in parallel,
and have their scheduler checked against a formal model.

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/linux-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/linux-dark.svg">
  <img alt="Time per write for lithia, Leptos, Dioxus and Sycamore in seven cases on Linux; every number is in docs/comparative on the stats branch" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/linux-light.svg" width="100%">
</picture>
</a>

<details>
<summary>macOS and Windows</summary>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/macos-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/macos-dark.svg">
  <img alt="Time per write for lithia, Leptos, Dioxus and Sycamore in seven cases on macOS; every number is in docs/comparative on the stats branch" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/macos-light.svg" width="100%">
</picture>
</a>

<a href="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/windows-light.svg" title="Open the chart; hover ⓘ for the machine and versions">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/windows-dark.svg">
  <img alt="Time per write for lithia, Leptos, Dioxus and Sycamore in seven cases on Windows; every number is in docs/comparative on the stats branch" src="https://raw.githubusercontent.com/lilybw/lithia/stats/docs/comparative/charts/windows-light.svg" width="100%">
</picture>
</a>

</details>

With every release, all four libraries run the same seven cases on GitHub-hosted Linux, macOS and
Windows runners, each at its newest compatible release, and every run is checked for the right values.
[Every number, machine and version](https://github.com/lilybw/lithia/blob/stats/docs/comparative/README.md)
is beside the charts; open a chart and hover ⓘ for the same.

The table sets lithia beside the reactive cores of three Rust UI frameworks. lithia is an engine, not a
framework, and it is new; "—" means we found no such feature in that project's code or documentation
(November 2026).

| | lithia | Leptos (`reactive_graph`) | Dioxus (`dioxus-signals`) | Sycamore (`sycamore-reactive`) |
|---|:-:|:-:|:-:|:-:|
| Nodes usable from any thread | ✓ | ✓ `Arc` types | signals only | — |
| Derived values computed on all cores | ✓ | — | — | — |
| Async derived values | ✓ | ✓ | ✓ in components | ✓ `sycamore` |
| Dependencies tracked as a body runs, conditional ones too | — declared per node | ✓ | ✓ | ✓ |
| `Copy` handles | — | ✓ | ✓ | ✓ |
| Owner scopes that free all they created | — freed when unreachable | ✓ | ✓ | ✓ |
| Freed when unreachable, without an owner | ✓ | ✓ `Arc` types | — | — |
| Stores for nested fields | — | ✓ `reactive_stores` | ✓ `dioxus-stores` | — |
| Runs in the browser (wasm32) | — | ✓ | ✓ | ✓ |
| A UI framework on top | — | ✓ | ✓ | ✓ |
| Scheduler checked against a TLA+ model | ✓ | — | — | — |
| Concurrency model-checked with loom | ✓ | — | — | — |
| Miri in CI | ✓ | — | — | ✓ |
| Minimum Rust | 1.95 | 1.88 | 1.79 | 1.94 |
| First release | 2026 | 2024 (Leptos 2022) | 2023 (Dioxus 2021) | 2021 |

## Using it

```toml
[dependencies]
lithia-core = "1"
```

On crates.io the package is `lithia-core`, since another project has the name `lithia` there; code names
it `lithia`. To follow development instead, pin a `nightly` commit:
`lithia-core = { git = "https://github.com/lilybw/lithia", rev = "<commit>" }`.

It needs Rust 1.95 or newer and runs on tokio: start with `#[lithia::main]` and `#[lithia::test]`, or use
it from inside any tokio runtime.

lithia follows semantic versioning, except for `lithia::__private`, which only the macros' expansions
use, and `lithia::test`, test utilities that may change in any release. `lithia-macro` is pinned to the
exact version of `lithia-core` it belongs to: depend on `lithia-core` alone. Raising the minimum Rust
version is a minor release, never a patch. One rise is expected: once Rust stabilizes `async gen` blocks
and `yield`, `node!` will lower its generator bodies to them instead of by hand.

## Releases and docs

`nightly` is the development branch; every push to it runs the full test matrix. Versions go to crates.io
from a `nightly` commit that has also passed the slower checks, by hand and after stricter ones, and each
becomes a GitHub release with the crate packages, the docs and the spec. Each release's docs stay online:
add `?v=<version>` to any page under `api/` or `spec/` of the [docs site](https://lilybw.com/lithia/).

The [design spec](https://lilybw.com/lithia/spec/) is the full reference for how lithia behaves and why.
Also in the repository: [`CHANGELOG.md`](CHANGELOG.md), [`docs/known_bugs.md`](docs/known_bugs.md),
[`docs/VERIFICATION.md`](docs/VERIFICATION.md) and [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

## Contributing

Pull requests go to `nightly`; [CONTRIBUTING.md](CONTRIBUTING.md) explains the layout, the checks and the
conventions.

## License

lithia is under the [Mozilla Public License 2.0](LICENSE). You can build on it in any project, open or
proprietary; a modified lithia you distribute keeps its own files under the same license. "lithia
Authors" in the files' SPDX headers means the people in [AUTHORS](AUTHORS). Releases up to v0.4.0 were
under GPL-2.0-or-later. The Lora font files in `docs/site/fonts` are under the SIL Open Font License 1.1.

This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL
was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
