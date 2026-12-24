<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Known bugs and limitations

Everything known to be wrong or missing in lithia, most frequent first. A frequency is what has been
seen, or what follows from the design where nothing has been seen. Fixed bugs are in
[`CHANGELOG.md`](../CHANGELOG.md). What the design chooses is in the spec instead: the 64-window bound
on a `batches: WHOLE` node's wait (§7.2), and the nodes that self-support, a value cycle or overlapping
generations keep alive until they are scoped, disposed or dropped (§10.1, §10.2).

## Reproduced, not yet fixed

- clippy's `zero_prefixed_literal` warns "this is a decimal constant" at a field given the literal `0`
  under a written type, `node!(w: u32 = 0)`, where the field's value is `0` alone. Under
  `#![deny(warnings)]` that fails the build. Written `0u32`, or as any other number, the value passes.

## Seen in testing

None.

## Follows from the design, not seen

- A cut writer's rerun and a host-node's outputs: design spec §14.
- An emit goes to the body running on the thread, not to the one it is written in. A closure of one body that emits,
  called inside another node's body, as a source host-node's made in the first is, emits into that node: an output of
  the same index, or the node's own value where that body emits its own, takes the value if the types agree. If they
  do not, the emit panics and fails the run, as it does for an own value where that body emits none; an output's
  emit is lost where that node has no output of its index.
- A block a keyed refresh replaces may land one more item after the refresh returned. The refresh moves the node's
  run id under the code's lock, and an item checks it under the write lock, so a block already past that check, in
  its value's `equals`, returned or emitted, still lands: the node is `Ready` with the old block's value until the
  new block starts, which spec §7.3 item 4 and §8 rule out. Taking the write lock for the swap would hang a refresh
  made inside the node's own `update`, which spec §6.1 allows.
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
- Each `node!` form makes a record of its own, whose tail (spec §5) the header reaches through a vtable, so
  every read of a node's scheduling lock, parents' ids or write targets is an indirect call: against the one
  record it replaced, lithia-bench's protocol overhead is 13.7% higher a node run, spawn overhead 9.1% and a
  last-handle drop 9.2% (medians of three runs on one machine, 2026-12-24). Left for the rounds before 1.0.0.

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
  `SharedKey::drop` and `Inputs::release`, which hand a key's copies to the drop gather, and `Detached::release`,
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
- The rc.3 review of `expand/create.rs`, `engine/graph/node.rs`, `engine/word.rs` and `engine/sync.rs` leaves three mutants alive, all
  in `new_node` and `refresh`. A reclaimed keyed node keeps its lineage in its creator's record (`keep_lineage`),
  which only a third run of the creator finds, and which names no writer any test sees. The
  initial stabilized state of a node (`!=` to `==` beside `SubNodeStamps::new`) matters only to the first comparison
  of what the node stabilizes for its children. A derived or async node makes that comparison during its creation, before any
  reader of its state exists, so no reader sees the stamp it takes or skips. A source makes it at its disposal,
  which frees a reader that has no other parent and reruns any other for the reflow whatever the stamp says, so no
  count of runs shows it. The first-run warning of a node made in a body (`delete !` in `held`) changes only a
  diagnostic, on paths where a creator and its child interleave. Those from `sync.rs` that only the loom shim or a
  weak-memory interleaving shows are left out in `.cargo/mutants.toml`, or checked by the loom models.
- The rc.3 review of `engine/run/future.rs` leaves two mutants alive, both in `publish`: the `&&` before and after
  `header.runs.load(..) == run.id()` in the check that a run still current publishes the value its body returned. A
  write made inside a poll supersedes the run only once the poll has ended, so the run is still current when that
  value publishes; that a run another thread superseded or a disposal cancelled meanwhile loses it shows only in
  that interleaving, which the TLA+ models check (a superseded run's items are never published). The same check of
  an emit, in `engine/run/emit.rs`, has edge tests that supersede the run mid-poll (kept mutation E5).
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
