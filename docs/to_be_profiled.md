<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# To be profiled

Known costs not yet profiled or decided. Unlike a bug in [`known_bugs.md`](known_bugs.md), nothing here is
wrong, but each may cost more than it should. Each entry says where it was found and what is open, so that a
research round (`research/OPTIMIZATION_PROTOCOL.md`) can take it up.

## Lifetimes

- Letting go of nodes that write each other through a container takes one trial deletion per node let go.
  `mesh-create` binds 16 sources by effects that write all the others through a captured `Vec`, and runs 32
  trials an iteration, each claiming about 17 nodes: about 2n trials of n + 1 claims, quadratic in the mesh.
  That is +49.7% instructions and ≈1.49× the time at one CPU against the engine with sweeps (`8ecc78c`). Open:
  whether one operation's falls can share a trial, why each trial lets go of one node of those it claims,
  and option C, a count per strongly connected group (`research/ownership/experiments/counted-support.md`,
  `research/rc3-optimizations/experiments/baseline-adopted.md`).
- A looped node whose own handle drops starts a trial even when a looped node that counts it is anchored,
  and the trial then keeps everything. Half of `write-loop`'s trials, those of the stores whose
  synchronizer writes back, find nothing to let go (+5.7% instructions against `8ecc78c`). Counting an
  anchored in-neighbour as support from outside every loop would spare them
  (`research/ownership/experiments/counted-support.md`).
- Each node that support lets go of costs one allocation more than it needs. `Change::finish` in
  `engine/lifetime/support/counts.rs` hands `keep_to_end` a one-element `Vec`, `vec![me]`: +10 000 allocations (+6.3%)
  when `hub-drop`'s 10 000 watchers go (`research/ownership/README.md`, Handed on).
- A `move` body's dependency used only through field paths is still captured whole, as if the body might
  write every field: `node!(move |user.id| user.name.set(…))` gets a writer edge to `id` too, so `id` and
  the node form a support loop and letting them go takes a trial. Without `move`, the dependency is
  classified by its paths (spec §4.2) (`research/ownership/experiments/counted-support.md`).
- Letting go on many threads has not been measured since counted support replaced the sweeps. The `let-go`
  rows at 32 threads, where a hub's drop should wait less than a tenth of its time (the ownership round's
  threshold 4), need a 16-core machine; rc.3's run on one timed `last-handle`, `create-source` and `clock`
  (`docs/BENCHMARKS.md`; the command in `research/ownership/experiments/counted-support.md`).

## Steps

- A step's drain walks all ten parts of its work whether or not the step gathered anything, and most run
  starts gather nothing. A drain that returns at once then saves 3.3% of a spawned run's instructions, 4.3%
  of a write's and 2.7% of the protocol row's: under the 5% a special case must win, so it is left out
  (`docs/BENCHMARKS.md`, the performance pass of 2026-12-25). Open: a form of the record whose empty parts
  cost nothing to walk, such as one list for the parts few steps use.
- A run's tokens pass through three lists on their way to the host that closes them, the step's work, the
  run's own and the fast path's, each handed on by an append that merges by propagation window: adding,
  appending and dropping these lists is about 6% of a spawned run's instructions. An append into an empty
  list that takes the list as it is saves 1%. Open: whether a step can hand its tokens to its host as they
  come, so that a run keeps no list of its own.
- A run spawned as a task of its own allocates its control, where a run on the fast path is made in the
  allocation of the run before it: a detached write with one child makes 3 allocations where it made 2 while
  an ended run's control was kept by its thread. Open: whether the control can live in the run's task.

## Sub-nodes

- A change of some of a node's sub-nodes walks every edge of the node, twice: once to count the edges it
  reaches, so their list is sized once, and once to gather them (`Subscribers::reading`). On `store`, 32 fields
  of 4 readers each, a write of one field spends a fifth of its instructions there, 8 800 of 45 200, and
  against `526dc97` the suite's sub-node cases cost the most: `store` 30% more instructions an iteration and
  `cell-outputs` 46% more, where `deep` and `broad` cost 24% more. Testing each entry once and visiting the
  ones found saves 8.6% on `store` and 4.9% on `store-outputs` but costs a write into a wide fan-out of one
  sub-node 6%, and comparing a list of one or two changed sub-nodes instead of searching it saves 4.7% on
  `store`: neither is kept. Open: edges found by their sub-node, which the list's order by child, appended as
  children are created and walked in the order ties break in, stands against.
- A run of a host-node releases every edge of every output, each testing its output's stamp through two
  indirect calls: `release_children` is 16% of `cell-outputs`, 32 outputs of 4 readers of which one changes.

## Contexts

- A write or read from a plain `tokio::spawn`ed task finds its scope by task id in `TASK_SCOPES`, one
  process-wide mutex (`engine/graph/scope.rs`, `task_scope`), which also prunes the map. A thread skips it while it keeps
  working for the task it looked up last, so the `clock` row of `benches/scaling.rs`, one long task per thread,
  takes it once per task. Many short tasks, or tasks that alternate on one worker, take it on every switch,
  and no row measures them. Open: what the lock costs at 8 to 32 threads with such tasks, and whether a
  sharded map would spare it.
