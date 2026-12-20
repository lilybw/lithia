<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Known bugs and limitations

Everything known to be wrong or missing in lithia, most frequent first. A frequency is what has been
seen, or what follows from the design where nothing has been seen. Fixed bugs are in
[`CHANGELOG.md`](../CHANGELOG.md). What the design chooses is in the spec instead: the 64-epoch bound
on a `batches: WHOLE` node's wait (§7.2), and the nodes that self-support, a value cycle or overlapping
generations keep alive until they are scoped, disposed or dropped (§10.1, §10.2).

## Reproduced, not yet fixed

- clippy's `zero_prefixed_literal` warns "this is a decimal constant" at a field given the literal `0`
  under a written type, `node!(w: u32 = 0)`, where the field's value is `0` alone. Under
  `#![deny(warnings)]` that fails the build. Written `0u32`, or as any other number, the value passes.
- A keyed node whose dependency is one output of a host-node in one run and another output of it in
  the next is refreshed in place (spec §4.7). Its body then reads the second output, but a change of
  the second does not rerun it, because its parents are compared by host-node and a refresh keeps the
  sub-nodes the node read when it was created. A capture is compared by the output's own id and is not
  affected.

## Seen in testing

None.

## Follows from the design, not seen

- A cut writer's rerun and a host-node's outputs: design spec §14.
- rust-analyzer expands a macro again only when its call changes or the server reloads, and `types!()` has no
  input to change. A type a new `let pos: Pos = node!(…)` names stays unresolved in the editor, and the names
  and node paths a hover shows stay as they were, until the call itself is edited or the server restarts
  (the command "rust-analyzer: Restart server"). `cargo build` is not affected, since it expands every macro
  again (spec §4.3).

## Performance

- Creating children of one hub that many threads share takes 40 times as long at 32 threads as at one
  (a 16-core desktop, 2026-11-28, not measured since), because each creation takes the hub's scheduling
  lock to subscribe.
- A creation costs seven to ten times as much on each of 32 threads as on one (3.3 µs against 0.47 µs
  with the system allocator, 4.5 against 0.45 with mimalloc, on a 16-core desktop), though it takes no
  lithia lock. It is not profiled yet (`docs/BENCHMARKS.md`).
- A node's record is 1 048 bytes with its `Arc` counts on a 64-bit target, past the 1 000 that glibc's
  allocator serves as a small request. The test that holds it to that
  (`a_node_record_stays_below_the_allocators_large_requests`, in `graph/node.rs`) is ignored.

## Gaps in verification

- The TLA+ models (`docs/tla`) check small graphs only, one feature or two per model, and leave out
  the rerun rate, a diagnostic. The loom models (`crates/test/tests/loom/`) run with at most three
  preemptions on each push and four on nightly.
- cargo-mutants 27.1.0 makes 2 868 mutants of the engine. `.cargo/mutants.toml` leaves out 196 that are
  compiled only for loom or cannot change what lithia does (`VERIFICATION.md` names the groups). Of
  the rest, 160 survived the tests at the review of 2026-11-27, and the rc.3 reviews below list what
  they left. Most were protocol and lifetime paths that only particular interleavings reach:
  supersession with handovers, cut reruns, creator gating and its two resume paths, children linked
  while a parent runs or is disposed, settling deferred to an operation's end, and `settled`'s quiet
  checks between steps. The TLA+ and loom models check those paths; cargo-mutants runs neither. Of 11
  such mutants run against the loom models at two preemptions, 5 fail a model. No test tells the others
  apart: `LITHIA_RERUN_RATE` and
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
  initial told state of a node (`!=` to `==` beside `SubNodeStamps::new`) matters only to the first comparison of
  what the node tells its children. A derived or async node makes that comparison during its creation, before any
  reader of its state exists, so no reader sees the stamp it takes or skips. A source makes it at its disposal,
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
  inline instead of in the operation. With the `!` gone, it asks `trials` for nothing and leaves the candidates of a
  fall untried. No test runs code at that point of a thread's teardown.
