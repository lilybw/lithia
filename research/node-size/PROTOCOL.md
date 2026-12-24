<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Protocol

How this round applies the [optimization protocol](../OPTIMIZATION_PROTOCOL.md). Set in step 1, before any
experiment's result exists.

## Instrument

The [profiling suite](../profiling/README.md) as it stands on the hub at `39a09f5`, frozen from there on. Three
commits on the hub changed it: `ab8d61f` has the layout stage's list of reported types find the sub-node box by
its current name, `SubNodeRecord`, which it had missed since the box was renamed, and `Lifetime` as `Sustainers`
too; `24c1392` adds four kinds to the stage's `hold` program (a keyed source and a derived node created in a
run, a finished async source block, an effect that writes a source), the kinds a record per kind gives parts of
their own. Both reached `research-and-development` (`7b5cb03`, `37f62fe`). `39a09f5`, after parts-per-kind
reported and before anything is judged by it, lets the type table follow a record composed per kind: a pattern
may report every type it matches, so each kind's `ArcInner<Node<u64, …>>`, `Node<u64, …>`, `Typed<u64, …>`,
`HeaderRecord<…>`, `KindTail<…>` and `SchedRecord<…>` appears under its own name, and the parts by theirs
(`ParentEdges`, `RunSchedule`, `BodyState`, `AsyncBlock`, `CreatedInRun`, `KeyedIdentity`, `CreatorState`); the
probe instantiates a keyed source, an async block and a writer too, so their records are laid out; the diff lists
types only one engine has; the findings name each kind's record. It also leaves out types of crates lithia
re-exports for its macro: the probe reaches tokio through `lithia::__private`, and tokio's task `Header` had
stood in the `Header` row for parts-per-kind's engine, which has no type of that name. It belongs on
`research-and-development` too. Heap figures do not depend on it.

| stage | measures | used for |
|---|---|---|
| `layout` | every reported type's size, alignment and padding (rustc's `-Z print-type-sizes`); the bytes and allocations one node of each of ten kinds keeps while it lives, by the line that asked (DHAT, `hold` at 128 and 1 024 nodes) | the goal variable |
| `allocations` | DHAT on the creation and letting-go cases: allocations and bytes by site, one iteration | where a creation's allocations go, kept and transient |
| `compile` | `node!`'s time to check and build one invocation, and what it expands to | guard: compile time |
| `times` | each case natively at 1 and 2 CPUs, repeats interleaved with the base's | guard, incidental: time |
| `trace` | callgrind on one CPU: instructions, L1 misses and locked instructions by phase | guard, incidental: instructions |

- The survey (step 1), on `2571147`: `run.py --label base --stages layout,allocations,times --cases
  create,store-create,create-writer,mesh-create,hub-drop,store --cpus 1,2 --repeats 3`, published in
  [survey/profile/cloud](survey/profile/cloud/report.md); and the base against itself,
  `run.py --label base-self --against 6a232b3 --stages times,layout --cases
  create,store-create,mesh-create,hub-drop --cpus 1,2 --repeats 5`, in
  [survey/profile/cloud-self](survey/profile/cloud-self/diff.md). The first ran on the suite before
  `ab8d61f`, so its report lacks the sub-node box's row; the second has it.
- The baseline (step 5.1), on `d9373ff` with the frozen suite: `run.py --label base-renamed --stages
  layout,allocations --cases create,store-create,create-writer,hub-drop,mesh-create --publish
  research/node-size/survey/profile/cloud-renamed`, in [survey/profile/cloud-renamed](survey/profile/cloud-renamed/report.md):
  every type and every kind the survey measured as on `2571147`, and the four kinds added at `24c1392`
  measured for the first time.
- The base moved to `6143495`: `run.py --label base-async --stages layout --cases create --publish
  research/node-size/survey/profile/cloud-async`, in [survey/profile/cloud-async](survey/profile/cloud-async/report.md):
  every type and nine kinds as on `d9373ff`, and the keyed kind 2.7 bytes apart (below). It is
  compile-time-parts' baseline.
- An experiment (step 6) runs the hub's suite from a checkout of the hub on its branch's engine:
  `run.py --engine <branch> --against <BASE> --stages layout,allocations,compile --cases
  create,store-create,create-writer,hub-drop,mesh-create`, publishing into its folder; the trace and times
  stages are optional, their figures incidental. Each experiment's bundle gives its exact commands.
- The machine, `cloud`: an Intel Xeon at 2.30 GHz with two cores that other work shares, Ubuntu 24.04.5,
  glibc 2.39, rustc 1.97.0, the system allocator. glibc 2.39 keeps requests up to 1 032 bytes in a
  per-thread cache of 7 blocks for each size (`glibc.malloc.tcache_max`, `tcache_count`).
- **Bytes as the allocator serves them.** DHAT and the layout stage count the bytes asked for. The class each
  allocation falls in is worked out from those sizes, as [the survey](survey/README.md#as-the-allocator-serves-them)
  does for the base: glibc serves a request of n bytes from a chunk of max(32, n + 8 rounded up to 16)
  bytes, through its per-thread cache when n ≤ 1 032; mimalloc rounds n up to words, exact up to 8 words
  and in four classes per doubling above (1 024, 1 280, 1 536, … bytes).

## Decision rule

- **The goal variable has no noise.** Two builds of the base, measured apart, gave every kind of node the
  same bytes and allocations and every type the same size ([cloud](survey/profile/cloud/report.md) against
  [cloud-self](survey/profile/cloud-self/diff.md), whose two engines are separate checkouts). A change in a
  kind's bytes counts at any size, once the experiment's layout stage gives the same figure twice.
  One kind varies between builds: a keyed source created in a run sits in its creator's keyed set, a
  `BTreeMap` of key hashes that include the call site's address, so the tree's shape, and a few bytes and
  hundredths of an allocation, change with each build's code layout (1 515.0 bytes on `d9373ff`, 1 517.7 on
  `6143495`, with no engine change between them; valgrind fixes the addresses, so one build gives one figure).
  Its record and its other sites are exact; its total is read to within ±5 bytes.
- **A result** lowers at least one kind's bytes and raises no kind's bytes or allocations, or names each
  rise and weighs it. The record's allocation is read against the allocators' classes: 1 032 bytes, the
  largest request glibc keeps in its per-thread cache, and mimalloc's classes (1 024, 768, 640, 512, 448,
  384 bytes, …). The record-size test is re-enabled with whatever limit the adopted structure holds each
  kind to.
- **Guard variables are measured against the significance threshold** (maintainer, 2026-12-23): runtime,
  build time and code size are each compared with the base, a difference beyond 5-10% is significant, and
  until the hardening and performance rounds before 1.0.0 none of them decides (maintainer, 2026-12-24):
  simplicity and consistency come first. Build time is a release build of each `node!` form and the checking of a `node!` call;
  code size is the `.text` of the bench runner and the hold program; runtime is lithia-bench, the median of
  at least three alternated runs per engine, naming the rows that swing as much within one engine. Instructions
  under callgrind (exact; a move beyond 1% is reported) and allocations and bytes per iteration (exact at 1 CPU
  but in `mesh-create`, which varies by about 0.3% with the order its trials run in) are reported beside them.
  Times on this machine spread 20-140% within one engine's repeats; a runtime move is read only where it
  exceeds what the same engine's repeats show.[^cores]

[^cores]: Effects expected only on many cores, such as the memory each creation touches (spec §15), would
    need a 16-core machine; they are not a priority of this round.

## Project boundaries and guard variables

The maintainer's rule for this round (2026-12-21): **behaviour and the public API are the hard guards.**

- **Behaviour:** the validation cases (A–CL, spec §13), the spec's stated behaviour, the compile-error tests
  of the misuses spec §4.6 lists, and that nothing leaks (`live_nodes`).
- **The public API:** the public outline of lithia and of lithia-macro (`tools/outline.py show … --pub`) is
  the base's, and `access.py --check` passes; handles keep their public fields' types and stay
  `Send + Sync`.
- **lithia's standing rules:** stable Rust on the pinned toolchain; no new global state, so no process-wide
  pool or arena of records; no constraints on `node!`; the same rule everywhere; unsafe code only by
  named exception, with its reason, checked by Miri at adoption.
- **Free to rewrite:** loom models, TLA+ models and their recorded counts, unit and edge tests that reach
  the engine's insides, kept mutations, mutants exclusions and internal tooling (not the instrument). An
  experiment may disable those that no longer compile against a new structure, listing each in its
  write-up; they are rewritten for adoption (step 9), where the full verification runs. Their rewriting
  counts against no design.
- **One role per field:** no field of the record serves two roles, such as two states that exclude each
  other.
- **Guard variables** (reported, weighed at step 8): no type grows unless the experiment names it and what
  it saves elsewhere; allocations per node created (13.0 in `create`, 12.0 in `hub-drop`); `node!`'s
  compile time per invocation; instructions on the cases that create nothing.

## Shared resources

- One build or measurement at a time on the machine: each `run.py` runs under the machine's build lock
  (`flock`), with the suite's `--lock` on its CPU lock, and with a target directory of the worker's own
  (the checkout's `target/profiling` may point at it).
- The layout stage cleans and rebuilds lithia in its own probe crate, a few minutes on two cores; the
  times stage needs the base's runner too, built once per checkout.

## Index

| experiment | status | verdict | hypothesis |
|---|---|---|---|
| [`parts-per-kind`](parts-per-kind/README.md) | done, 2026-12-21; the structure accepted, a derived node's 784 bytes too ([ADOPTION](ADOPTION.md)) | combine | 3, widened |
| [`compile-time-parts`](compile-time-parts/BUNDLE.md) | bundle approved (step 5); not started | | 3, as the maintainer directed |
| `record-under-1k` | dropped before it started: hypothesis 1 gives a field two roles; 2 waits for `compile-time-parts` | | 1, 2 |
| `fewer-allocations` | waits for `compile-time-parts` | | 6 |
