<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Known bugs and limitations

Everything known to be wrong or missing in lithia, most frequent first. A frequency is what has been
seen, or what follows from the design where nothing has been seen. Fixed bugs are in
[`CHANGELOG.md`](../CHANGELOG.md). What the design chooses is in the spec instead: that a
`batches: WHOLE` node waits for as long as input keeps reaching it (§7.2), and the nodes that self-support, a value cycle or overlapping
generations keep alive until they are scoped, disposed or dropped (§10.1, §10.2).

## Reproduced, not yet fixed

- An emission's change can reach a child in another propagation window first. A body publishes the value at the emit, and
  its poll's batch delivers it when the poll ends. Until then, for as long as the body goes on working in that poll,
  another thread can settle the node unchanged in a propagation window `w` whose change is older than the emission. The
  children of `w` are handed the node's newest version (spec §7.2, Settling unchanged), here the one not delivered yet.
  They run in `w` on the new value, and the delivery then finds it read. No change is lost, but those runs carry the
  writers of `w` and not the emission's, so a writer that the emission's chain would have cut can run once more, and a
  child that two paths of the emission reach can run twice; neither of these two has been seen. The early run has, in 20
  of 20 rounds of a probe whose body works on for 15 ms, by either route: a change the run absorbed, as in every release
  candidate since rc.2, and input that waits for the run, new with 1.0.0-rc.4.
- A value that loads can be read a moment before its node's state says `Ready`, so a `flush` right after seeing it may
  return before the node has settled: 1,490 of 40,000 rounds of a loop that reads without a pause.
- Disposing one output of a keyed host-node makes all of it anew at its maker's next run with the key. After
  `dispose(&s.b)` the maker's `node!((b, c) { emit { b: 1, c: 5 } }, { key: 0 })` gives another `c`, and what
  `s.c.set(9)` wrote is lost.
- A node that reads one output of a host-node and may write another holds the two of them after the last handle is
  gone, as in `let s = node!((x: u32, y: u32) {}); node!(|s.x| s.y.set(*s.x.get()))`. The outputs share a record, on
  which what may write them is counted, so to the engine this is a cycle. Two nodes of their own, or
  `node!(x: 1, y: 2)`, are let go of. Until it is fixed, `.scoped()` on the output it reads, or `dispose`, ends it.
- `node!(move |s.rate| *s.rate.get() * s.scale)`, where `s` is a struct of your own that holds a handle, does not compile:
  "`Settings` cannot be read: it is not `Readable`". Leave out `move`, or name the handle first: `let rate = s.rate.clone();`.
- A keyed node that names a value only after a key that is no string, among a macro's arguments that are no
  expressions, doesn't see it change: `node!((a) { emit { a: post(json!({ (name): id })) } }, { key: 0 })`, whose `id`
  is a number its maker read, posts the first `id` alone. Write the key as a string, or name `id` outside the macro.
  After a string the name has to be a value: `columns!("id": u32)`, a macro of yours that takes a type there, doesn't
  compile in a keyed node.
- A closure's typed parameter that a string key names, inside another macro whose arguments are no expressions, is
  taken for a name from outside in a keyed node, E0425:
  `hashmap! { "a" => users.iter().map(|u: &User| json!({ "id": u.id })).collect::<Vec<Value>>() }`. Bind the value by a
  `let` before that macro.
- A keyed block that names a value of a type that borrows, other than a `&str` or a slice, doesn't compile, E0521: an
  `Option<&str>`, a `Cow<'a, str>` or a `Card<'a>`, whose `card.title` doesn't either if `Card` is `PartialEq + Clone`.
  Take the text out of it before the `node!`, `let title: &str = card.title;`, or own it,
  `let title = title.map(str::to_owned);`.
- A returned `Request(id)` is not awaited in an async body or one of a written type (spec §3.6): its capital
  letter reads as a constructor's, and so does the name `new` beside a written type, an `async fn new` included.
  An async body without a written type keeps it; beside a written type it is a type error, expected `u32`, found
  `Request`. `emit { node: Request(id) }` awaits it, and so does `let request = Request(id); request`.
- Under a written type a body's ending that is a call, such as `shape()`, is read as a value or a future of one, and
  two things that a closure's `-> T` takes are then refused: a value that a macro of yours returns and that has to be
  coerced, as `Arc::new(Square)` to an `Arc<dyn Shape>`, and a `T` that is a boxed future given as `Box::pin(…)`,
  which is awaited. In parentheses, `(shape())` or `(Box::pin(…))`, the ending is a plain value.
- clippy's `zero_prefixed_literal` warns "this is a decimal constant" at a field given the literal `0`
  under a written type, `node!(w: u32 = 0)`, where the field's value is `0` alone. Under
  `#![deny(warnings)]` that fails the build. Written `0u32`, or as any other number, the value passes.

## Seen in testing

None.

## Follows from the design, not seen

- A cut writer's rerun and a host-node's outputs: design spec §14.
- A body that is held and reflows a node to be culled, whose work hangs, again and again gives that node ten more seconds
  each time (spec §10.1).
- Three threads can wait for each other for good at one async source, `let v = node!(async { … })`: one clones or drops a
  handle on it inside `v.with(|value| …)`, another starts a run of it, and an item of it lands. The handle waits only
  where it may decide whether the node goes on, such as the last one. Take the value out first, `let value = v.get();`, and
  clone or drop the handle after (`docs/design/locks.md`).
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
- cargo-mutants 27.1.0 generates 3 282 faults in the engine. `.cargo/mutants.toml` leaves out 353 that are
  compiled only for loom or cannot change what lithia does (`VERIFICATION.md` names the groups). Of
  the rest, 160 survived the tests at the review of 2026-11-27, and the rc.3 reviews below list what
  they left. Most were protocol and lifetime paths that only particular interleavings reach:
  supersession with handovers, cut reruns, creator gating and its two resume paths, children linked
  while a parent runs or is disposed, settling deferred to an operation's end, and `settled`'s quiet
  checks between steps. The TLA+ and loom models check those paths; cargo-mutants runs neither. Of 11
  such faults run against the loom models at two preemptions, 5 fail a model. No test tells the others
  apart: `LITHIA_RERUN_RATE` and
  `LITHIA_TEST_TIMEOUT_MS` set to 0, a lineage's copy of a key or a keyed node's kept inputs dropped
  inline, place counts of unkeyed creations at one site, drops grouped by runtime, and parents released
  without the worklist (the 20 002-node chain frees without recursion either way).
- The cargo-mutants review of 2026-12-21 (the extended run of a07bcef, which missed 340 distinct generated faults of about
  2 960) caught 139 of them with new tests, left out 115 as unable to change what lithia does and leaves 85 alive;
  `refresh`'s fault, missed then, is caught by the test of a keyed block restarted while it runs.
  The alive ones need an interleaving, a state a test cannot make, or a code path that two routes share:
  `deliver_framed` and `served_by` (an unframed write under way beside a seed, Case N, and a run another thread
  superseded, which loom's `creation` model and the TLA+ models check), the carry of `release_children` to the
  children of a node that `decide` settles at once, and `settle`'s fold of a release into an owed entry's frames;
  `start_run`'s tests of a creator standing over its child and of an orphaned one (creator gating), `after_poll`'s
  and `end_run`'s and `abandon`'s tests of the run a slot still holds, `end_unsuperseded`'s release count, and
  `drain_end`'s `releasing` flag, which differ only while another thread's run ends;
  `SharedKey::drop` and `CapturedComparisonInputs::release`, which hand a key's copies to the drop gather, and `Detached::release`,
  whose chain frees without recursion at any depth a test builds; `link`'s `standing` for a child whose creator is
  let go of, `AfterUnlock::resume`, `keep_lineage` above, `publish` below, and the `open` of the
  fast path, whose guards a second thread's run reaches. A key a run creates twice at one site was reported twice,
  by the lookup that found the first and again as the second joined its creator; it is reported once now. The group
  of `op.rs` below is as the rc.3 review left it.
- The rc.3 review of `engine/lifetime/drops.rs` and `engine/lifetime/op.rs` misses 12 generated faults. `release_parents`
  replaced by dropping the list at once: a chain of nodes a body made frees on a 256 KiB stack without it,
  because the nodes' other references go first. `Operation::drop` settling when a nested operation ends,
  `keep_to_end` (6: a support's reference dropped at once
  instead of at the operation's end) and `defer_resume` (4: the creator's start and its end resume the same
  nodes, and its run-now branch is reached only outside an operation, which both callers hold) change when a
  node is freed or started, which only an interleaving or a lock held shows. The TLA+ and loom models check those paths.
- The rc.3 review of `expand/create.rs`, `engine/graph/node.rs`, `engine/value_cell.rs` and `engine/sync.rs` misses two generated faults, both
  in `new_node` and `refresh`. A reclaimed keyed node keeps its lineage in its creator's record (`keep_lineage`),
  which only a third run of the creator finds, and which names no writer any test sees. The
  initial stabilized state of a node (`!=` to `==` beside `SubNodeStamps::new`) matters only to the first comparison
  of what the node stabilizes for its children. A derived or async node makes that comparison during its creation, before any
  reader of its state exists, so no reader sees the stamp it takes or skips. A source makes it at its disposal,
  which frees a reader that has no other parent and reruns any other for the reflow whatever the stamp says, so no
  count of runs shows it. Those from `sync.rs` that only the loom shim or a weak-memory interleaving shows are left
  out in `.cargo/mutants.toml`, or checked by the loom models.
- The rc.3 review of `engine/run/future.rs` missed two generated faults in the check that a run still current publishes
  the value its body returned. That check is now the one every item makes, an emit too (`is_current` in
  `engine/graph/node.rs`), which the edge tests that supersede a run mid-poll cover (FI test E5).
  A third, `delete !` in `end_poll`, sends a first poll's end through `after_poll` and `finalize` instead of
  `end_first_poll`, which does both in one lock section and stands aside for any run they must treat otherwise; no
  test tells the two routes apart, and their equivalence rests on reading the code, so it stays listed here.
