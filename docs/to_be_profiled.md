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

## Contexts

- A write or read from a plain `tokio::spawn`ed task finds its scope by task id in `TASK_SCOPES`, one
  process-wide mutex (`engine/graph/scope.rs`, `task_scope`), which also prunes the map. A thread skips it while it keeps
  working for the task it looked up last, so the `clock` row of `benches/scaling.rs`, one long task per thread,
  takes it once per task. Many short tasks, or tasks that alternate on one worker, take it on every switch,
  and no row measures them. Open: what the lock costs at 8 to 32 threads with such tasks, and whether a
  sharded map would spare it.
