<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `erased-bodies`: a node's body type-erased early, so the engine's generic code is compiled once (O22)

Branch `research/rc3-optimizations/erased-bodies`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

Each `node!` body is a closure of its own type, so the engine's generic code is compiled again for every
node. Put the body behind a `dyn` call at the boundary, so that code is compiled once per value type.
The suite's compile stage on BASE ([`survey/profile/cloud`](../survey/profile/cloud/report.md)) puts a
release build at 6.3 ms an invocation for a source node, 10.2 ms for a derived node of one parent and
up to 24.8 ms for a node with two outputs; checking takes 0.9–7.0 ms of it.

- **Moves:** the release build per invocation, halved; checking hardly, as type and borrow checking of
  the expansion stay. Run time unchanged within 1%: one indirect call a run, which there is already.
- **Disproved if** the release build per invocation falls by less than 25%.

**Known before implementing.** The body is already behind `dyn` once it reaches the engine: `derived`
puts it in an `Arc<dyn Fn() -> K>` before `new_node`, and the run futures, nodes and commits are generic
over the value type only. What a release build compiles again per invocation, by `-Z print-mono-items`
on a probe like the suite's, is the creation entry points themselves and what they call with the
closures' types:

| form | engine instances per invocation |
|---|---|
| source | `Made::__lithia_source`, `source_made`, `source`, `source_async`, `Options::or_implicit` |
| derived | `derived`, `Options::or_implicit` |
| outputs | `derived_host`, `output_decl` twice, `Options::or_implicit` three times |
| keyed | `derived` twice, `Reclaimed::derived`, `Options::or_implicit` three times |

Most are made distinct by the default comparator's chooser alone: the closure `node!` passes so that the
value type's `PartialEq` is found once the type is known (`|p: Implicit<_>| (&&p).__lithia_implicit()`).
A plain source node of a value has no body, yet compiles five engine functions for that closure, among
them `source_async`, for the future it does not have. For a derived node of one parent, `derived`'s
instance is 463 bytes of the 1 970 bytes of machine code an invocation adds, and `or_implicit`'s 107;
monomorphization, code generation and LLVM are about 70% of its release build (`-Z time-passes`), type
and borrow checking and expansion the rest. So what erasing can remove is smaller than the hypothesis assumed; the
measurement decides by the threshold above.

## Design

- The comparator's chooser becomes a function pointer, `fn(Implicit<K>) -> Option<Equals<K>>`, in every
  entry point, in `Options::or_implicit`, `output_decl` and `Reclaimed::{derived, source}`. The
  closure `node!` passes captures nothing, so it coerces as it is, and `no_implicit` is a function
  already: `node!` does not change.
- Each entry point that takes a body (`derived`, `derived_async`, `derived_gen`, `derived_host`,
  `derived_host_async`, `source_async`, `source_gen`, `source_host_async`) is split: a shim generic over
  the body erases it, as each does now (`Body::Sync(Arc::new(body))`, the boxed future, the outputs'
  declarations collected), and calls a function generic over the value type only, which does the rest:
  the comparator, `new_node`, the handle. `source_host`, whose body runs during creation, keeps its body
  generic and hands the rest on the same way.
- `Made::__lithia_source` and `source_made` lose the closure's type with the chooser, so a plain source
  node compiles none of them again.
- Per run nothing changes: the body is the same `Arc<dyn Fn>` in the same `Body`, called the same way.
  Per creation, the chooser is called through a pointer rather than inlined.
- The public API does not change, nor does `node!`'s expansion. `lithia::__private`, which only
  `node!`'s expansion names, loses type parameters. The access module's surface is untouched.

## Guarantees

- None at risk: what a creation does, in what order, and what a run does are unchanged; only which
  generic functions the creation calls through, and their type parameters, change.
- §6.4 (the default comparator): kept; the same chooser picks it, called once per creation, as now.
- TLA+: no scheduling or lifetime step changes, so the specs and their counts are unchanged and TLC is
  not run.
