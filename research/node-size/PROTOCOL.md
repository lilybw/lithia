<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Protocol

How this round applies the [optimization protocol](../OPTIMIZATION_PROTOCOL.md). Set in step 1, before any
experiment's result exists.

## Instrument

The [profiling suite](../profiling/README.md) as it stands on the hub at `ab8d61f`, frozen from there on.
That commit changed one thing in it: the layout stage's list of reported types finds the sub-node box by
its current name, `SubNodeRecord`, which it had missed since the box was renamed, and finds `Lifetime` as
`Sustainers` too, so that it still reports it if the base moves to the renamed head (README). The same
change belongs on `research-and-development`.

| stage | measures | used for |
|---|---|---|
| `layout` | every reported type's size, alignment and padding (rustc's `-Z print-type-sizes`); the bytes and allocations one node of each of six kinds keeps while it lives (DHAT, `hold` at 128 and 1 024 nodes) | the goal variable |
| `allocations` | DHAT on the creation and letting-go cases: allocations and bytes by site, one iteration | where a creation's allocations go, kept and transient |
| `times` | each case natively at 1 and 2 CPUs, repeats interleaved with the base's | guard: time |
| `trace` | callgrind on one CPU: instructions, L1 misses and locked instructions by phase | guard: instructions and cache misses |

- The survey (step 1): `run.py --label base --stages layout,allocations,times --cases
  create,store-create,create-writer,mesh-create,hub-drop,store --cpus 1,2 --repeats 3`, published in
  [survey/profile/cloud](survey/profile/cloud/report.md); and the base against itself,
  `run.py --label base-self --against 6a232b3 --stages times,layout --cases
  create,store-create,mesh-create,hub-drop --cpus 1,2 --repeats 5`, in
  [survey/profile/cloud-self](survey/profile/cloud-self/diff.md). The first ran on the suite before
  `ab8d61f`, so its report lacks the sub-node box's row; the second has it.
- An experiment (step 6): `run.py --against <BASE> --stages layout,allocations,times --cases
  create,store-create,create-writer,mesh-create,hub-drop,store --cpus 1,2 --repeats 5 --publish
  research/node-size/<name>/profile/cloud`, and `run.py --against <BASE> --stages trace --cases
  deep,broad,avoidable,create,store,cell-outputs,hub-drop,mesh-create` for its instructions. An experiment
  that moves fields a run reads (hypotheses 1, 3, 4 and 7) runs the trace stage on every case.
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
- **A result** lowers at least one kind's bytes and raises no kind's bytes or allocations, or names each
  rise and weighs it. The record's allocation, `ArcInner<Node<u64>>`, is read against two thresholds:
  1 032 bytes, the largest request glibc keeps in its per-thread cache, and 1 024 bytes, the top of
  mimalloc's class below 1 280. The record-size test is re-enabled at 1 008 bytes for
  `Node<u64>` with `test-util`, which keeps the record's allocation within 1 024 bytes in every build.
- **Instructions** under callgrind count when a case moves by more than 1%; they don't depend on the
  machine's load, so they are the measure of what a change costs a run or a creation on one core.
- **Allocations and bytes per iteration** at 1 CPU are exact for `create`, `store-create`, `create-writer`,
  `hub-drop` and `store` (the same in every repeat and both builds); `mesh-create` varies by about 0.3%
  (5 436 to 5 453), with the order its trials run in.
- **Times** count only where the fastest-to-slowest ranges of the two engines don't overlap, the suite's
  rule. On this machine one engine's range spans 20-140% of its median, and two builds of the same engine
  gave medians up to 9% apart, with their fastest repeats within 2%. A time effect smaller than about 40%
  therefore can't be seen here; such effects are read from instructions, and an effect expected only on
  many cores (memory touched per creation, spec §15) is **awaiting** until a 16-core machine runs the
  `scaling` bench's `create-source` rows.

## Project boundaries and guard variables

lithia's, as the optimization protocol lists them, and these of the round's own:

- **Boundary: public types keep their shape.** Handles keep their public fields' types (`SourceNode<K>`'s
  `node: NodeOf<SourceNode<K>>` and the like), `Send + Sync`, and `Ref`'s size assertion. A handle's
  size is not API, so its inside may change.
- **Boundary: no global allocator or arena.** lithia doesn't choose the program's allocator, and a pool of
  node records shared by the process would be new global state.
- **Guard: no type in the layout table grows** unless the experiment names it and the bytes it saves
  elsewhere.
- **Guard: allocations per node created and freed**, 13.0 in `create` and 12.0 in `hub-drop`, and bytes
  allocated per node created, 1 793 in `create`: a split that saves bytes kept but adds an allocation to
  a common creation counts against itself.
- **Guard: a run's instructions** on the cases that create nothing (`deep`, `broad`, `avoidable`, `store`,
  `cell-outputs`): a field moved out of the record costs a pointer's load wherever it is read.

## Shared resources

- One build or measurement at a time on the machine: each `run.py` runs under the machine's build lock
  (`flock`), with the suite's `--lock` on its CPU lock, and with a target directory of the worker's own
  (the checkout's `target/profiling` may point at it).
- The layout stage cleans and rebuilds lithia in its own probe crate, a few minutes on two cores; the
  times stage needs the base's runner too, built once per checkout.

## Index

| experiment | status | verdict | hypothesis |
|---|---|---|---|
| `record-under-1k` | planned, wave 1; waits for the cull's approval | | 1, 2 |
| `fewer-allocations` | planned, wave 1; waits for the cull's approval | | 6 |
| `cold-parts` | planned, wave 2, after wave 1 reports | | 3 |
