<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

lithia is a thread-safe, fine-grained reactive engine for Rust on tokio, after Solid 2.0's signals.
A node holds a value, a node with dependencies computes its value from them, and a write to a
node reruns exactly the nodes that depend on it, on tokio's worker threads. The package is `lithia-core`;
code names it `lithia`, or whatever name a crate's `Cargo.toml` gives it, which the macros' expansions follow.

```rust
use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::main]
async fn main() {
    let count: SourceHandle<u32> = node!(0);
    let doubled: DerivedHandle<u32> = node!(|count| count.get() * 2);

    count.set(4);
    lithia::flush().await;
    assert_eq!(*doubled.get(), 8);
}
```

# Making nodes

[`node!`] makes every node. A closure with parameters makes a derived node that reruns when a
parameter changes; anything else makes a source node you write to. A closure that returns `()` is an
effect, and one that `.await`s is async, with or without `async`. A body writes its node with
`emit { node: value }`, as often as it likes or not at all, and a returned value is short for one at its end. A future
given as a value is awaited by the node it is for. Options follow in braces, `node!(|a, b| a.get() + b.get(), { init: 0 })`.
A body may feed further nodes, its outputs, `|x| (a, b) { emit { a: …, b: … } }`, and the store form declares a node for each field,
`node!(w: 2, h: 3)`. Either comes as a sub-graph, a struct whose fields are those nodes, and [`types!`] gives it a name
to write in a signature. Every form and option is on the page of [`node!`]. A derived node needs a tokio runtime
to exist in, as [`tokio::spawn`](https://docs.rs/tokio/latest/tokio/fn.spawn.html) does; start with
`#[lithia::main]` or `#[lithia::test]`, which take tokio's own attribute with any of its settings, or
use lithia from inside any tokio runtime that has its timers enabled (`enable_time` or `enable_all`).

# Handles and views

- [`SourceHandle`] and [`DerivedHandle`] are handles to the two kinds of node, source and derived, cheap to
  clone and `Send + Sync`.
- [`Accessor`] is a read-only view of a node and [`Setter`] a write-only view of a source node, made by
  `accessor()` and `setter()`. A named sub-graph has views of its own, `PosAccessor` and `PosSetter`.
- [`Readable`], [`Writable`], [`Reflow`] and [`Dispose`] are the sealed traits that say what a handle may
  do, and [`Identified`] and [`Metadata`] those that reach its node's identity, state, error and site;
  generic code takes them, as in `fn show(n: &impl Readable<Value = u32>)`.
- `get()` gives a [`Ref`], which shares the value without copying it, so values need no `Clone`.
- `set(value)` writes a source node now, and `load(future)` once the future gives the value; the latest of them stands.
- Each handle's `node` field is the node itself: its [`State`], its [`Failure`], its [`Site`], its
  [`NodeId`] and its [`Changes`] stream, with [`StateReader`] and [`ErrorReader`] to depend on the first two.
- [`NodeOf`] is the type of that field, whose page tabulates what each handle's `node` offers, and
  [`SubGraph`], with [`Unsettable`] and [`SubGraphType`], those of a node with outputs or fields.

# Options

The options are `init`, `equals`, `no_equals`, `key`, `batches`, `resilience` and `disposed`. The constants of
the last three live in the modules [`batches`], [`resilience`] and [`disposed`]: `{ batches: WHOLE }`,
`{ resilience: NONE }`, `{ disposed: MASK }`. [`eq`] is the comparator of `equals` that uses `PartialEq`.
[`options`] holds the four together.

# Free functions

- [`flush`] delivers the pending batch and waits until every run of the caller's scope has ended or
  suspended; it never waits for async results.
- [`reflow`] and [`try_reflow`] rerun a node and its children even on an equal value.
- [`dispose`] stops one node for good. No child reruns for it, and each still runs on the last change before
  it. The node's handles become ghosts: [`DisposedError`] is what a read of one says, [`SetError`] a write's.
- [`defer`] runs a closure once the current batch has settled.
- [`spawn`] and [`spawn_blocking`] start tasks whose writes form batches, and return a [`JoinHandle`] that
  gives the task's output; [`JoinError`] is its error. [`task::scope`] runs a future in place as such a task.

# Modules

Everything is at the crate root, and grouped too: [`node`](mod@node) for what a handle's `node` gives, [`graph`] for
sub-graphs, [`traits`], [`error`], [`task`], [`options`], and [`prelude`] for `use lithia::prelude::*;`.
With the `test-util` feature, `lithia::testing` has `settled` and `live_nodes` for tests, and may change in
any release.

# Where to read more

The [design spec](https://lilybw.com/lithia/spec/) says how lithia behaves and why: the
[public API](https://lilybw.com/lithia/spec/#3-public-api), the
[node types and views](https://lilybw.com/lithia/spec/#33-nodes-and-views),
[state and error](https://lilybw.com/lithia/spec/#34-state-and-error),
[batching](https://lilybw.com/lithia/spec/#6-writes-and-batching),
[propagation](https://lilybw.com/lithia/spec/#7-propagation),
[lifetime and disposal](https://lilybw.com/lithia/spec/#10-lifetime-and-disposal) and
[concurrency](https://lilybw.com/lithia/spec/#11-concurrency-and-runtime).
