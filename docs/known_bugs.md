<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Known bugs and limitations

Everything known to be wrong or missing in lithia, most frequent first. A frequency is what has been
seen, or what follows from the design where nothing has been seen. Fixed bugs are in
[`CHANGELOG.md`](../CHANGELOG.md). What the design chooses is in the spec instead: the 64-window bound
on a `batches: WHOLE` node's wait (§7.2), and the nodes that self-support, a value cycle or overlapping
generations keep alive until they are scoped, disposed or dropped (§10.1, §10.2).

## Reproduced, not yet fixed

- A parent's failure can let `flush` return while a run it stopped is still in its first poll. `h`, an async node with
  `resilience: NONE`, reads `p` and `j`, and its first run is suspended. `p.set(2)` starts a successor, and in the same
  propagation window a node that reads `p` writes to what `j` reads. If `j` panics while the successor is in its first
  poll, `flush` returns with `h` `Failed` and its body still running, and what that poll writes lands after `flush`
  (38 of 40 rounds of a probe with a 6 ms poll). In `decide`, a failure supersedes the run and settles the entry without
  asking whether the run owes a release, and here it serves only propagation windows released before. The spec's rule
  stands (§7.2, During a run: a run has released once its first poll has). The likely fix is for the entry to join the
  superseded run when that run owes a release. In the TLA+ models only `MCWaitingFramed` checks
  `FlushWaitsForFirstPolls`, and none of its nodes fails.
- An emission's change can reach a child in another propagation window first. A body publishes the value at the emit, and
  its poll's batch delivers it when the poll ends. Until then, for as long as the body goes on working in that poll,
  another thread can settle the node unchanged in a propagation window `w` whose change is older than the emission. The
  children of `w` are handed the node's newest version (spec §7.2, Settling unchanged), here the one not delivered yet.
  They run in `w` on the new value, and the delivery then finds it read. No change is lost, but those runs carry the
  writers of `w` and not the emission's, so a writer that the emission's chain would have cut can run once more, and a
  child that two paths of the emission reach can run twice; neither of these two has been seen. The early run has, in 20
  of 20 rounds of a probe whose body works on for 15 ms, by either route: a change the run absorbed, as in every release
  candidate since rc.2, and input that waits for the run, new with 1.0.0-rc.4.
- clippy's `zero_prefixed_literal` warns "this is a decimal constant" at a field given the literal `0`
  under a written type, `node!(w: u32 = 0)`, where the field's value is `0` alone. Under
  `#![deny(warnings)]` that fails the build. Written `0u32`, or as any other number, the value passes.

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
- Each `node!` form makes a record of its own, whose parts (spec §5) the engine reaches through a vtable, so
  every read of a node's inputs, outputs or write targets is an indirect call, 11 to 15 a run. Counted under
  callgrind, which no load on the machine moves, the record cost 12.5% more instructions a node run on
  lithia-bench's protocol row than the one record it replaced, 9.7% on a spawned run, 11.5% on a last-handle
  drop and 24.3% on a handle's clone, drop and read, most of it for what every node shares, which was reached
  the same way. That is read in place since: what every node shares, the scheduling lock included, and the value
  stand at the same place in every record. Against the one record, sub-nodes' edges included, the rows stood
  14.7%, 13.2%, 6.3% and 19.8% higher once the shared state was read in place, and handles 4.6% in the final engine, which reads the value in place too.
  What is left of the indirect calls mostly asks which parts a node has, and is about 1% of a run.

## Gaps in verification

- The TLA+ models (`docs/tla`) check small graphs only, one feature or two per model, and leave out
  the rerun rate, a diagnostic. The loom models (`crates/test/tests/loom/`) run with at most three
  preemptions on each push and four on nightly.
- cargo-mutants 27.1.0 makes 3 282 mutants of the engine. `.cargo/mutants.toml` leaves out 353 that are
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
- The cargo-mutants review of 2026-12-21 (the extended run of a07bcef, which left 340 distinct mutants alive of about 2 960
  tested) caught 139 of them with new tests, left out 115 as unable to change what lithia does and leaves 85 alive;
  `refresh`'s kill, alive then, is caught by the test of a keyed block restarted while it runs.
  The alive ones need an interleaving, a state a test cannot make, or a code path that two routes share:
  `deliver_framed` and `served_by` (an unframed write under way beside a seed, Case N, and a run another thread
  superseded, which loom's `creation` model and the TLA+ models check), the carry of `release_children` to the
  children of a node that `decide` settles at once, and `settle`'s fold of a release into an owed entry's frames;
  `start_run`'s tests of a creator standing over its child and of an orphaned one (creator gating), `after_poll`'s
  and `end_run`'s and `abandon`'s tests of the run a slot still holds, `end_unsuperseded`'s release count, and
  `drain_end`'s `releasing` flag, which differ only while another thread's run ends; `dispose_unchecked`'s
  partition of children linked while a parent is disposed, which they find the parent closed for anyway;
  `SharedKey::drop` and `CapturedComparisonInputs::release`, which hand a key's copies to the drop gather, and `Detached::release`,
  whose chain frees without recursion at any depth a test builds; `link`'s `standing` for a child whose creator is
  let go of, `AfterUnlock::resume`, `keep_lineage` above, `publish` below, and the `open` of the
  fast path, whose guards a second thread's run reaches. A key a run creates twice at one site was reported twice,
  by the lookup that found the first and again as the second joined its creator; it is reported once now. The groups
  of `op.rs`, `rise.rs`, `trial.rs` and `counts.rs` below are as the rc.3 reviews left them.
- The rc.3 review of `engine/lifetime/drops.rs` and `engine/lifetime/op.rs` leaves 19 mutants alive. `release_parents`
  replaced by dropping the list at once: a chain of nodes a body made frees on a 256 KiB stack without it,
  because the nodes' other references go first. `Operation::drop` settling when a nested operation ends,
  `note_marked` (the walks that pass a mark lift it), `keep_to_end` (6: a support's reference dropped at once
  instead of at the operation's end) and `defer_resume` (4: the creator's start and its end resume the same
  nodes, and its run-now branch is reached only outside an operation, which both callers hold) change when a
  node is freed or started, which only an interleaving or a lock held shows. `note_candidate` (6) is reached
  only when a trial hands on a fall a claimed node owes. The TLA+ and loom models check those paths.
- The rc.3 review of `expand/create.rs`, `engine/graph/node.rs`, `engine/value_cell.rs` and `engine/sync.rs` leaves three mutants alive, all
  in `new_node` and `refresh`. A reclaimed keyed node keeps its lineage in its creator's record (`keep_lineage`),
  which only a third run of the creator finds, and which names no writer any test sees. The
  initial stabilized state of a node (`!=` to `==` beside `SubNodeStamps::new`) matters only to the first comparison
  of what the node stabilizes for its children. A derived or async node makes that comparison during its creation, before any
  reader of its state exists, so no reader sees the stamp it takes or skips. A source makes it at its disposal,
  which frees a reader that has no other parent and reruns any other for the reflow whatever the stamp says, so no
  count of runs shows it. The first-run warning of a node made in a body (`delete !` in `held`) changes only a
  diagnostic, on paths where a creator and its child interleave. Those from `sync.rs` that only the loom shim or a
  weak-memory interleaving shows are left out in `.cargo/mutants.toml`, or checked by the loom models.
- The rc.3 review of `engine/run/future.rs` left two mutants alive in the check that a run still current publishes
  the value its body returned. That check is now the one every item makes, an emit too (`is_current` in
  `engine/graph/node.rs`), which the edge tests that supersede a run mid-poll cover (kept mutation E5).
  A third, `delete !` in `end_poll`, sends a first poll's end through `after_poll` and `finalize` instead of
  `end_first_poll`, which does both in one lock section and stands aside for any run they must treat otherwise; no
  test tells the two routes apart, and their equivalence rests on reading the code, so it stays listed here.
- The rc.3 review of support leaves three mutants alive in `attempt` (`engine/lifetime/support/trial.rs`): the test of `BLOCKS` that gives
  `apply` the blocking a trial's let-go keeps (`!=` to `==`, `&` to `|` and to `^`). A wrong value there changes
  the let-go member's mark and its children's blocked counts only until `release` settles every claimed node
  from its counts, which no test reads between the two.
- The rc.3 review of the first 250 lines of support leaves six mutants alive, now in `engine/lifetime/support/rise.rs`,
  which no test tells apart. A walk's memory of the nodes it visited (`Seen::insert`, `<` against `==`, `>` and `<=`) keeps them in an
  inline list or a set, and both find a node already visited. The count of anchors a rise from zero starts with
  (`count | RISING` against `count ^ RISING`) differs only for a count of the top bit. The two in `rise_walk`'s
  test of a node's flags (`&&` to `||`, and `|` to `&` in the mask `LIVE | CLAIMED`) differ only for a node a
  trial has claimed that lags its counts, which exists only while another thread's trial runs.
- `engine/lifetime/support/counts.rs`, `settle_later`: `delete !` in `if !candidates.is_empty()` survives. The branch is the
  one for a thread whose operation state has already been destroyed (a thread shutting down), where the settling runs
  inline instead of in the operation. With the `!` gone, it asks `trials` for nothing and leaves the candidates of a
  fall untried. No test runs code at that point of a thread's teardown.
