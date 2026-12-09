<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Counted support with local trial deletion

Option B of the ownership round (`research/ownership/design/options.md` §2, on `research/ownership/main`),
built and measured against BASE `af703d4` (`research-and-development`). Branch
`research/ownership/counted-support`. Written before any engine code; the sections after Guarantees are
added as the stages land.

## Hypothesis

Support decided by a count per node, with a local trial deletion for nodes that may lie on a support loop,
keeps every rule of spec §10 while removing the sweep lock and the process-wide modes, and makes letting go
cheaper where today's sweeps dominate. It is **disproved** (options.md §7, "What would disprove B") if:

1. **Soundness.** A race between a trial and an increment is found that only a process-wide lock closes.
   B then keeps today's structure over a smaller domain. Evidence: the loom models below, the validation
   cases and edge tests, and the argument under Design.
2. **`create`.** With one writer elsewhere in the process, `create` falls by less than `creation-sweeps`
   did without one: 61% of its instructions. Measured on `create` and `create-writer` by the trace stage.
3. **Trials.** In a graph with feedback loops and captures through containers, more than one fall in ten
   starts a trial, or trials walk more nodes than today's sweeps do; then option C. Measured by counters on
   `write-loop`, `mesh-create`, `hub-drop` and `rerun-children`: falls that become candidates, nodes walked
   per trial, trials stopped by another, against BASE's own sweep events (starting points, nodes walked).
4. **Scaling.** 32 threads letting go of independent hubs still wait for more than a tenth of their time.
   Needs a 16-core machine; the command is given under Results.
5. **Leaks.** Any validation case leaks under `lithia::test::live_nodes`.

Stage 2 (drops inline, options.md §3 placement 1) is judged by the same five, and by `store-create`'s kernel
time and thread switches, which the drop threads' wakes dominate today.

## Cases

New lithia-only cases in lithia-bench, run on both engines by this checkout's runner:

| case | one iteration |
| --- | --- |
| `write-loop` | 1 000 stores of three fields (`id`, `name`, `age`), each with a handle-less synchronizer reading `id`: even ones write `name` (the path), odd ones may write `id` back (the loop); flushed, read, and the stores dropped |
| `hub-drop` | a hub and 10 000 handle-less watchers made and flushed, then the hub dropped, which lets all of them go |
| `rerun-children` | a write to a node whose run creates 10 000 handle-less children, releasing the 10 000 of its last run |
| `create-writer` | `create`, with a store and its loop synchronizer alive elsewhere in the process |
| `mesh-create` | 16 sources bound to each other by effects that write all the others through a captured `Vec`, written once and dropped |

## Design

Every reference stays as it is; support alone changes.

- **Counts.** Each node keeps `edges`, the support edges into it from nodes that are supported: one per
  supported parent, one for its creator while the creator holds it and is supported (`by_creator`), one
  per supported writer. Anchors keep their count. A second count, `blocked`, is the number of parents that
  block it: scoped or blocked, with no outside handle. From these: *live* (supported) is "not a ghost, and an
  anchor, or not scoped, not blocked and `edges` above zero"; *blocks* is "not an anchor, and scoped or
  blocked". Counts are signed, so a decrement that lands before the increment it undoes is harmless.
- **Settling.** Both flags change only under the node's own scheduling lock, which reads the counts, sets the
  flags, takes or drops support's self-reference, and applies ±1 to `edges` (and `blocked`) of every node an
  edge reaches before it is released: children, creations, and, once registered, write targets. The targets
  are settled afterwards, one lock at a time, from a worklist in the thread's operation context, so freeing
  never recurses and no thread holds two such locks. Every count change that could change a flag queues the
  node; a change that cannot (the last handle of a node with a supported parent) costs its atomic and a few
  loads.
- **Edges.** A child reads its parent's flags under the parent's lock as it subscribes (§11.4 step 7 takes it
  already); a creation reads its creator's under the creator's lock as it joins the generation; a writer
  registers under its own lock, then counts on each target. A generation's release, a scope, a disposal and a
  creator's freeing take the creation edge back from `by_creator`.
- **Marks.** *Written above* is set on a writer's targets and spread down children and creations; *writes
  below* on the writer and spread up parents and creator. Both are set before the writer's edges count, set
  once and never cleared, inherited at creation, and each has a second bit saying its spread below a node is
  done, so a spread that meets another under way walks on instead of trusting it. A node with both is
  *looped*: only looped nodes can lie on a support loop (options.md §2).
- **Candidates.** A fall that leaves a looped node live and not an anchor makes it a candidate in the thread's
  operation context. At the operation's end a candidate with no in-edge from outside every loop (an anchor, a
  live parent, creator or writer that is not looped) starts a trial.
- **Trials.** A trial claims each live looped node it reaches along supported out-edges, under the node's lock,
  and reads its counts there. While claimed, a node's settling is left to the trial, which records it and
  carries it out as it releases the claim. Edges between claimed nodes are subtracted from their counts;
  nodes left above zero or anchored, and what they reach, are kept; after a fence the counts of the rest are
  read again (the Δ-test), and a release of a claimed creator's generation, which takes back an edge the
  trial counted, makes it walk again. The rest are let go as a fall would let go of them, the trial holding
  every reference it took until its claims are released and every claimed node settled, so a rise that
  came after the Δ-test holds again what it reaches. When two trials meet, the younger releases its claims
  and hands its candidates to the older; the older waits for the younger's claim to go.
- **Gone.** The sweep lock, `SWEEPING`, `LET_GO`, `ANY_SCOPED`, the rising bit, searches and walks, and the
  re-holding walk: an anchor's return or a new writer is an increment, and settling holds again what it
  reaches.
- **Counters** for the measurements are trace events, `lithia: falls` and `lithia: trial`, beside BASE's
  `lithia: sweep`, which lithia-bench's runner counts with `--counters`.

Stage 2 removes the drop threads and their watcher: a payload is dropped where the thread first holds no
lithia lock, at the end of its operation or step, under `catch_unwind`, in its node's runtime context and
outside any run's batch.

## Guarantees

- **Kept:** §10's rule, every holder, letting go as one reference, and support as the least fixpoint at the end
  of each operation, so a node is let go in the operation that drops its last support (§10.1); `.scoped()`
  with its rules (§10.2); generations, holdovers, keys and creator order; disposal and ghosts (§10.4, §10.5);
  freeing without recursion; the warnings (§12). The validation cases, edge tests and loom models are the check.
- **Changed, stage 1:** §10.1 "Sweeps" (counts, marks and trials in place of sweeps; no sweep lock; the start
  check and the anchored-parent skip are no longer needed) and §11.4 step 1 (no sweep lock in the lock order;
  writers register under their own scheduling lock). The trace event of §10.1's last paragraph but one becomes
  the two above.
- **Changed, stage 2:** §10.3 (no drop threads; a `Drop` that blocks blocks the thread that let the value go)
  and §10.1's consequence that a node held only by another body is freed "shortly after that body".
- **As today:** a node a trial lets go of may be held again at once by a rise the trial did not see, as a
  sweep's let-go is today; value cycles (Cases AF, W) and self-support (AW) are leaks `live_nodes` catches.
