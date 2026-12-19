<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Known bugs and limitations

Everything known to be wrong or missing in lithia, most frequent first. A frequency is what has been
seen, or what follows from the design where nothing has been seen. Fixed bugs are in
[`CHANGELOG.md`](../CHANGELOG.md). What the design chooses is stated in the spec instead: the
64-epoch bound on a `batches: WHOLE` node's wait (§7.2), and the nodes that self-support, a value
cycle or overlapping generations keep alive until they are scoped, disposed or dropped (§10.1, §10.2).

## Reproduced, not yet fixed

- clippy's `zero_prefixed_literal` warns at a field given the literal `0` under a written type,
  `node!(w: u32 = 0)`, "this is a decimal constant", where the field's value is `0` alone; under
  `#![deny(warnings)]` it fails the build. Its value written `0u32` or another number is passed by.

## Seen in testing

None.

## Follows from the design, not seen

- A cut writer's rerun and a host-node's outputs: design spec §14.

## Performance

- Creating children on one hub that many threads share grows 40 times by 32 threads (a 16-core desktop,
  2026-11-28, not measured since): each takes the hub's scheduling lock to subscribe.
- A creation costs seven to ten times as much on each of 32 threads as on one (3.3 µs against 0.47 µs
  with the system allocator, 4.5 against 0.45 with mimalloc, on a 16-core desktop), though it takes no
  lithia lock; not profiled yet (`docs/BENCHMARKS.md`).
- A node's record is 1 048 bytes with its `Arc` counts on a 64-bit target, past the 1 000 that glibc's
  allocator serves as a small request. The test that holds it to that
  (`a_node_record_stays_below_the_allocators_large_requests`, in `graph/node.rs`) is ignored.
- Letting go of nodes that write each other through a container takes one trial deletion per node let go:
  `mesh-create`, 16 sources bound by effects that write all the others through a captured `Vec`, runs 32
  trials an iteration, each claiming about 17 nodes, about 2n trials of n + 1 claims, quadratic in the mesh;
  +49.7% instructions and ≈1.49× the time at one CPU against the engine with sweeps (`8ecc78c`). Open:
  whether one operation's falls can share a trial, why each trial lets go of one node of those it claims,
  and option C, a count per strongly connected group (`research/ownership/experiments/counted-support.md`,
  `research/rc3-optimizations/experiments/baseline-adopted.md`).
- A looped node whose own handle drops starts a trial even when a looped node that counts it is anchored,
  and the trial then keeps everything: half of `write-loop`'s trials, those of the stores whose
  synchronizer writes back, find nothing to let go (+5.7% instructions against `8ecc78c`). Counting an
  anchored in-neighbour as support from outside every loop would spare them
  (`research/ownership/experiments/counted-support.md`).
- Each node support lets go of costs one allocation more than it needs: `Change::finish` in
  `lifetime/support.rs` hands `keep_to_end` a one-element `Vec`, `vec![me]`, +10 000 allocations (+6.3%)
  when `hub-drop`'s 10 000 watchers go (`research/ownership/README.md`, Handed on).
- A `move` body's dependency used only through field paths is still captured whole, as if the body might
  write every field: `node!(move |user.id| user.name.set(…))` gets a writer edge to `id` too, so `id` and
  the node form a support loop and letting them go takes a trial. Without `move`, the dependency is
  classified by its paths (spec §4.2) (`research/ownership/experiments/counted-support.md`).
- Letting go on many threads is not measured since counted support replaced the sweeps: the `let-go` rows
  at 32 threads, where a hub's drop should wait less than a tenth of its time (the ownership round's
  threshold 4), need a 16-core machine; rc.3's run on one timed `last-handle`, `create-source` and `clock`
  (`docs/BENCHMARKS.md`; the command in `research/ownership/experiments/counted-support.md`).

## Gaps in verification

- The TLA+ models (`docs/tla`) check small graphs only, one feature or two per model, and leave out
  the rerun rate, a diagnostic. The loom models (`crates/test/tests/loom/`) run with at most three
  preemptions on each push and four on nightly.
- cargo-mutants 27.1.0 makes 2 868 mutants of the engine. `.cargo/mutants.toml` leaves out 196 that are
  compiled only for loom or cannot change what lithia does (`VERIFICATION.md` names the groups). Of
  the rest, 160 survived the tests at the review of 2026-11-27, and the rc.3 reviews below list what
  they left. Most were protocol and lifetime paths that only particular interleavings reach:
  supersession with handovers, cut reruns, creator gating and its two resume paths, children linked while a parent runs or is disposed, settling deferred to an
  operation's end, `settled`'s quiet checks between steps. The TLA+ and loom models check those paths;
  cargo-mutants runs neither. Of 11 such mutants run against the loom models at two preemptions, 5
  fail a model. The others no test tells apart: `LITHIA_RERUN_RATE` and
  `LITHIA_TEST_TIMEOUT_MS` set to 0, a lineage's copy of a key or a keyed node's kept inputs dropped
  inline, place counts of unkeyed creations at one site, drops grouped by runtime, and parents released
  without the worklist (the 20 002-node chain frees without recursion either way).
- The rc.3 review of `lifetime/drops.rs` and `lifetime/op.rs` leaves 19 mutants alive. `release_parents`
  replaced by dropping the list at once: a chain of nodes a body made frees on a 256 KiB stack without it,
  because the nodes' other references go first. `Operation::drop` settling when a nested operation ends,
  `note_marked` (the walks that pass a mark lift it), `keep_to_end` (6: a support's reference dropped at once
  instead of at the operation's end) and `defer_resume` (4: the creator's start and its end resume the same
  nodes, and its run-now branch is reached only outside an operation, which both callers hold) change when a
  node is freed or started, which only an interleaving or a lock held shows. `note_candidate` (6) is reached
  only when a trial hands on a fall a claimed node owes. The TLA+ and loom models check those paths.
- The rc.3 review of `expand/create.rs`, `graph/node.rs`, `word.rs` and `sync.rs` leaves four mutants alive, all
  in `new_node` and `refresh`. A reclaimed keyed node keeps its lineage in its creator's record (`keep_lineage`),
  which only a third run of the creator finds, and which names no writer any test sees. A refreshed async node's old
  block also stops by another way, so skipping the kill (`==` to `!=` in `refresh`) changes no test's result. The
  initial told status of a node (`!=` to `==` beside `SubNodeStamps::new`) matters only to the first comparison of
  what the node tells its children. A derived or async node makes that comparison during its creation, before any
  reader of its status exists, so no reader sees the stamp it takes or skips. A source makes it at its disposal,
  which frees a reader that has no other parent and reruns any other for the reflow whatever the stamp says, so no
  count of runs shows it. The first-run warning of a node made in a body (`delete !` in `held`) changes only a
  diagnostic, on paths where a creator and its child interleave. Those from `sync.rs` that only the loom shim or a
  weak-memory interleaving shows are left out in `.cargo/mutants.toml`, or checked by the loom models.
- The rc.3 review of `run/future.rs` leaves two mutants alive, both in `publish_host`: the `&&` before and after
  `header.runs.load(..) == run.id()` in the check that a run still current publishes its emits. A write made inside
  a poll supersedes the run only once the poll has ended, so the run is still current when its emits publish;
  that a run another thread superseded or a disposal cancelled meanwhile loses its emits shows only in that
  interleaving, which the TLA+ models check (a superseded run's emits are never published).
  A third, `delete !` in `end_poll`, sends a first poll's end through `after_poll` and `finalize` instead of
  `end_first_poll`, which does both in one lock section and stands aside for any run they must treat otherwise; no
  test tells the two routes apart, and their equivalence rests on reading the code, so it stays listed here.
- The rc.3 review of `lifetime/support.rs` leaves three mutants alive in `attempt`: the test of `BLOCKS` that gives
  `apply` the blocking a trial's let-go keeps (`!=` to `==`, `&` to `|` and to `^`). A wrong value there changes
  the let-go member's mark and its children's blocked counts only until `release` settles every claimed node
  from its counts, which no test reads between the two.
- The rc.3 review of the first 250 lines of `lifetime/support.rs` leaves six mutants alive, which no test tells
  apart. A walk's memory of the nodes it visited (`Seen::insert`, `<` against `==`, `>` and `<=`) keeps them in an
  inline list or a set, and both find a node already visited. The count of anchors a rise from zero starts with
  (`count | RISING` against `count ^ RISING`) differs only for a count of the top bit. The two in `rise_walk`'s
  test of a node's flags (`&&` to `||`, and `|` to `&` in the mask `LIVE | CLAIMED`) differ only for a node a
  trial has claimed that lags its counts, which exists only while another thread's trial runs.
- `lifetime/support.rs`, `settle_later`: `delete !` in `if !candidates.is_empty()` (line 364) survives. The branch is the
  one for a thread whose operation state has already been destroyed (a thread shutting down), where the settling runs
  inline instead of in the operation; with the `!` gone it asks `trials` for nothing and leaves the candidates of a
  fall untried. The tests run no code at that point of a thread's teardown, so nothing exercises it.
