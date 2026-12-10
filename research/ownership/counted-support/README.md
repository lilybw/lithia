<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Counted support with local trial deletion

Option B of the ownership round (`research/ownership/design/options.md` §2, on `research/ownership/main`),
built and measured against BASE `af703d4` (`research-and-development`). Branch
`research/ownership/counted-support`. Written before any engine code; the sections after Guarantees are
added as the stages land.

**Status: stage 3 builds the model's repair; no known race.** The TLA+ model of B
(`research/ownership/counted-model`, `MCReturnCounted`) found a race in the counting itself, not in the
trials: a rise absorbed by a crossing another thread made returns its handle while the crossings that
crossing's ±1s cause are still to come, and a fall elsewhere then frees an effect the risen node reaches.
Stages 1 and 2 have it and were measured as unsound. Stage 3 builds the repair the model keeps every property
with, and a loom model of the race that fails on stage 2 passes on stage 3 (Soundness). What follows measures
B's uncontended path against `af703d4`, and stage 3's walk against stage 2.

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

Stage 3 builds the model's repair (Soundness): every ±1 made under the lock of the node it comes from; a rise,
a lease's end and a writer's registration walking down through what they raised and crossing every lagging
node before the handle is the caller's; and trials flagged, not crossed, by increments that reach their
claims. The trial's second read of the counts goes.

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
- **Changed, stage 3:** nothing the rules promise. A rise from zero now returns once what its anchor reaches is
  in line, so §10.1's "supported when an anchor reaches it" holds from the moment the handle is the caller's.
- **As today:** a node a trial lets go of may be held again at once by a rise the trial did not see, as a
  sweep's let-go is today; value cycles (Cases AF, W) and self-support (AW) are leaks `live_nodes` catches.

## Soundness

**The race the model found was in stages 1 and 2.** `settle_one` applies a crossing's ±1s to the counts under
the node's own lock, so the model's pending ±1s (its `todo`) are never pending here; but the crossings those
±1s cause were queued on the worklist of the thread that made the first, and nothing made a rise wait for
them. `MCReturnCounted` in this engine's terms, with `a` and `y` sources, `e` an effect on `a` and `c` an
effect on `e` and `y`:

1. T1 drops `a`'s last handle inside an operation: `a.anchors` 1 → 0, and `a`'s settling is queued on T1.
2. T2 clones `a` out of `e`'s body: 0 → 1. `a`'s flags still say supported, so `add_anchors` settles nothing.
   T2 drops the clone: 1 → 0; T2 settles `a` down, takes 1 from `e.edges` and settles `e` down.
3. T2 clones `a` again: 0 → 1; `a`'s flags now lag, so T2 queues `a`'s settling.
4. T1's queued settling of `a` runs first: it reads the anchor, brings `a` up, adds 1 to `e.edges` under `a`'s
   lock and queues `e`'s settling on T1.
5. T2's settling finds `a` in line and returns; the clone is T2's.
6. T2 drops `y`: `c.edges` falls to zero, `c` is let go and, held by nothing else, freed.
7. T1 settles `e` up: `c` is gone, though an anchor on `a` reaches it.

A writer's registration, a generation's join and a scoped parent's blocked count give the same shape.

**The repair (stage 3)** is the model's (its README, "The repair: helping", and the rules in `Lifetimes.tla`):

- **H1.** Every ±1 is an atomic add made before the lock of the node it comes from is released. Crossings and
  a trial's let-go did so already; a generation's release, a run's release of everything it created, a
  holdover's drain, a creation removed and a key unclaimed now take the creation edge back under the
  creator's lock (`creation_lost`), and settle the member afterwards. A freed writer's targets were already
  counted down at once, the writer being past every lock.
- **The rise side.** A rise from zero (`add_anchors`), a lease's end and a writer's registration bring what
  they raised in line, then walk down from it through supported nodes, crossing every lagging node they meet
  (flags behind the count), until a walk crosses nothing; only then is the handle the caller's (`rise`,
  `rise_walk`). A rise sets a bit in the anchor count while it is under way, and an add onto it waits for it
  to clear, as an add onto a rise not done must.
- **Trials meet rises by flags.** A trial marks each node it claims (`CLAIMED`, and the trial in a leaf lock)
  before reading its counts. An increment that lands on a claimed node does not cross it: after a fence it
  flags the trial, which lets go of nothing more, brings every node it claimed in line as it releases them,
  and puts its candidates back; the rise waits for that carry-out before its walk, and walks again if its
  increments flagged another.
- **Left out, as the model found them redundant once these hold:** the fall side's help (H2) and the trial's
  second read of the counts after a fence (the Δ-test of stage 1).

**The race in loom.** `an_absorbed_rise_finishes_the_cascade_below_it` builds the trace above: a gate value's
`Drop` holds T1's operation open after it drops `a`'s last handle, and a second gate, freed between T1's
crossings of `a` and `e`, waits for T2's drop of `y`. The second is needed because loom does not see
reference counts, and whether `c` is freed turns on them: with the first gate alone loom never orders T2's fall
between the two crossings on stage 2 (21 362 interleavings at a preemption bound of 3), nor did an earlier form
without gates (2.4 million at a bound of 5). With both, the model fails on stage 2 (`ad56066`: 5 nodes live
where 7 belong) and on stage 3 without the walk (kept mutation R3), and passes on stage 3 (27 907
interleavings at the bound of 3).

**The two kept mutations `6854c05` dropped** come back with the tests they lacked. S4 (a scoped node still
counting its in-edges) shows only through a scoped writer's targets, which no test had:
`a_scoped_writer_without_handles_supports_none_of_its_targets` drops a scoped writer's handle while a body
keeps it in memory, and its target's watcher must go. R2 (a younger trial dropping its candidates) matters only
when the younger trial's loop lies beyond the older trial's walk, which no loom model built:
`a_younger_trial_hands_over_a_loop_beyond_the_older_one` has two loops lose their anchors on two threads,
`x ⇄ z` also writing into `a ⇄ b`.

**What the gate covers.** Everything else the design asks: counts exact under concurrent falls, rises,
creations and registrations (loom `a_parent_and_its_child_drop_their_last_handles_at_once`,
`a_last_handle_drop_races_a_creation` and the rest of `lifetime.rs`); trials against a rise, a new child and
another trial; and every validation case and edge test, whose `live_nodes` checks find no leak. Loom treats a
`SeqCst` access as acquire-release, so every count change is followed by a `SeqCst` fence before the reads
that decide whether to settle (`derive`, `stale`); without it loom finds both threads reading each other's
counts stale and a parent and its child both leaked (kept mutation R1).

## Results

Measured on this machine (2 vCPUs, shared with other jobs, every build and run under its CPU lock) with
`research/profiling/run.py`, both engines built with this branch's lithia-bench and timed in turn. Times are
the branch's median over the base's, `≈` where the two ranges overlap; instructions, locked instructions and
allocations are one iteration's, from callgrind and DHAT on one CPU.

### Stage 1: counted support (`6854c05`, engine `7f51f48`)

**Gate.** `check.py full` passes: fmt, clippy (workspace, scaling, runner, loom, the lock variants), rustdoc,
351 tests (every validation case and edge test, their `live_nodes` checks included), and 72 loom models with
and without the fast path, three of them new (`a_trial_races_an_anchor_s_return`, `a_trial_races_a_new_child`,
`two_trials_meet_in_one_loop`). The kept mutations of sweeps give way to four of counted support, each caught:
S1 (a rise that never settles), S2 (a writer spreading no mark up) and S3 (a looped fall making no candidate),
caught by Case AS and an edge test, and R1 (no fence after a count's change), caught by loom. Two more were
tried and dropped, as no test catches them: a scoped node still counting its in-edges shows only through a
scoped writer's targets, which no test has, and a younger trial dropping its candidates matters only when its
loop lies beyond the older trial's walk, which no loom model builds (`6854c05`). Both are back at stage 3, with
the tests they lacked.

**Times and work** (`profile/cloud/diff.md`, `summary.json`):

| case | time, 1 CPU | time, 2 CPUs | instructions | of them, lifetime and support | locked | allocations |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| create | 0.28× | 0.51× | −68.8% | 39.31 M → 5.43 M | −80.9% | 31 570 → 14 487 |
| create-writer | 0.29× | 0.48× | −68.7% | 39.23 M → 5.43 M | −80.9% | 30 570 → 15 087 |
| store-create | ≈1.09× | ≈0.92× | −2.9% | 0.77 M → 0.76 M | −9.6% | 2 148 → 2 255 |
| write-loop | ≈1.12× | ≈1.13× | +36.0% | 24.93 M → 42.47 M | +22.4% | 47 093 → 83 093 |
| hub-drop | ≈0.97× | ≈0.87× | −4.0% | 65.63 M → 58.73 M | −9.5% | 122 330 → 132 297 |
| rerun-children | ≈1.08× | ≈1.00× | +1.8% | 40.63 M → 42.53 M | +0.6% | 103 372 → 103 385 |
| mesh-create | 1.62× | ≈1.15× | +50.2% | 0.87 M → 2.87 M | +28.5% | 3 951 → 5 804 |
| deep (control) | ≈0.99× | ≈0.97× | −0.6% | | +0.0% | 16.3 → 16.3 |
| broad (control) | ≈0.96× | ≈0.82× | −0.4% | | +0.0% | 85.4 → 85.5 |
| store (control) | ≈1.01× | ≈1.03× | −0.5% | | −0.1% | 17.0 → 17.0 |

**Counters** (`lithia-bench --counters --fixed 10 --cpus 1`, 11 iterations each; BASE's sweep events against
this engine's falls and trials; stage 2 counts the same):

| case | BASE: sweeps, nodes their regions walked | B: falls | candidates (share of falls) | trials, nodes walked (each) | stopped by another |
| --- | --- | ---: | ---: | --- | ---: |
| create | 11 000, 21 318 | 22 011 | 0 | 0 | 0 |
| create-writer | 11 001, 21 321 | 22 021 | 2 (0.01%) | 2, 4 (2.0) | 0 |
| store-create | 11, 1 419 | 2 827 | 0 | 0 | 0 |
| write-loop | 11 000, 33 000 | 110 000 | 22 000 (20.0%) | 22 000, 44 000 (2.0) | 0 |
| hub-drop | 11, 110 011 | 220 011 | 0 | 0 | 0 |
| rerun-children | 2, 20 003 | 250 004 | 0 | 0 | 0 |
| mesh-create | 363 from 1 672 starting points, 539 | 3 168 | 352 (11.1%) | 352, 5 973 (17.0) | 0 |

BASE's figure leaves out the start check's backward search of each starting point (up to 64 nodes), which its
event does not count; B's is everything a trial claims.

What the counters show:

- **No loop, no trial.** Chains, stores, hubs and reruns let go by counts alone: `create`'s lifetime work falls
  from 39.3 M to 5.4 M instructions, and a writer elsewhere (`create-writer`) changes nothing, since no mode is
  process-wide.
- **Every write-loop store is a loop.** Even the path synchronizer, `node!(|user.id| user.name.set(…))`, has a
  writer edge to `id` as built, beside the one to `name` (its trials list `id` among its targets), so `id`
  and the synchronizer are both looped: the "marks too broad" risk of options.md §2, met in the round's own
  example. The edge was `node!`'s doing, and stage 3 removes it (Results, Stage 3). Each store then costs two
  trials:
  one when the handle-less synchronizer's own handle drops at its creation, whose walk ends at `id`'s anchor,
  and one when the bundle drops, which lets both go. That is one fall in five, and 4 nodes walked per store
  against the sweeps' 3. Counting an anchored in-neighbour as support from outside every loop (an anchor
  needs no loop to be supported) would spare the first trial, halving both; it is not measured here.
- **The mesh walks more than sweeps did.** Each of its 32 handles starts a trial as it drops, and a trial from a
  binding claims the 15 sources it writes: 17 nodes per trial, 11 times the sweeps' regions.
- **Trials never met** in these single-threaded cases; only the loom model has two meet.

### Rows that need many cores

Threshold 4 and the last-handle row need the 16-core machine of spec §15; two shared vCPUs say nothing about
them. The scaling benchmark is the same file at `af703d4` and on this branch, so each engine runs it from its
own checkout:

```
git worktree add ../lithia-base af703d4
git worktree add ../lithia-counted ad56066   # stage 2; 6854c05 for stage 1
for tree in ../lithia-base ../lithia-counted; do
  (cd $tree && LITHIA_BENCH=last-handle,sweeps,sweep-10,sweep-100,sweep-kept,sweep-turns,churn \
     LITHIA_BENCH_THREADS=1,2,4,8,16,32 LITHIA_BENCH_PIN=spread \
     cargo bench -p lithia-bench --bench scaling)
done
```

Read `sweeps` (each of 32 threads lets go of its own hub of 2 000 effects at once): a thread's drop at 32
threads against one at 1 thread, `1 − t(1) / t(32)`, is the share of its time spent waiting; B is disproved
if that share is above a tenth. `last-handle` is a last-handle drop on a supported node on every thread at
once: flat is no contention.

### Stage 2: drops inline (`ad56066`)

**Gate.** `check.py full` passes as for stage 1: 352 tests and the 72 loom models with and without the fast
path. Three edge tests change with §10.3's rule, as the stage means them to: a value drops on the thread that
let it go (`a_replaced_value_drops_on_the_thread_that_let_it_go`, `keys_drop_on_the_thread_that_runs_their_creator`),
and a `Drop` that blocks blocks that thread and no other (`a_drop_that_blocks_holds_up_no_drop_on_another_thread`).
A new one has a value let go inside an `update` closure write the node being updated once the closure's write
lock is gone (`a_drop_inside_an_update_closure_runs_once_its_write_lock_is_released`); kept mutation D1 now
runs those drops under the lock, and is caught, as is D2.

**Times and work** (`profile/cloud-inline/diff.md`; the base engine's traces are stage 1's, the same commit
built with the same lithia-bench; times and threads measured again, in turn with stage 2):

| case | time, 1 CPU | time, 2 CPUs | instructions | of them, lifetime and support | locked | allocations | kernel time, switches at 1 CPU (BASE → stage 2) |
| --- | ---: | ---: | ---: | --- | ---: | ---: | --- |
| create | 0.28× | 0.15× | −69.1% | 39.31 M → 5.30 M | −81.5% | 31 568 → 15 087 | 45 µs, 6 → none |
| create-writer | 0.28× | 0.15× | −69.0% | 39.23 M → 5.30 M | −81.5% | 31 569 → 15 086 | |
| store-create | ≈0.37× | 0.64× | −8.4% | 0.77 M → 0.64 M | −14.6% | 2 148 → 2 255 | 234 µs, 329 → none |
| write-loop | ≈0.83× | ≈0.56× | +33.6% | 24.93 M → 41.32 M | +20.4% | 47 093 → 83 092 | 2 078 µs, 3 070 → 27 µs, 0 |
| hub-drop | 0.50× | 0.43× | −9.7% | 65.63 M → 49.06 M | −15.0% | 122 330 → 132 296 | 10 478 µs, 13 982 → none |
| rerun-children | ≈1.01× | ≈0.88× | +1.1% | 40.63 M → 41.35 M | +0.5% | 103 372 → 102 303 | |
| mesh-create | ≈1.53× | ≈0.95× | +50.3% | 0.87 M → 2.88 M | +28.3% | 3 962 → 5 742 | |
| deep (control) | ≈1.01× | ≈1.01× | −0.4% | | +0.0% | 16.3 → 16.3 | |
| broad (control) | ≈1.02× | ≈0.99× | −0.3% | | −0.0% | 85.4 → 85.4 | |
| store (control) | ≈0.99× | ≈1.01× | −0.1% | | +0.0% | 17.0 → 17.0 | |

The drop threads' wakes were most of the time the lifetime cases spent beyond their instructions: with them
gone, `hub-drop` takes half the base's time and `write-loop` falls below it, though it still runs a third more
instructions. Allocations do not fall: a payload is still boxed to be gathered, which placement 1 could
spare for drops that run at once. The compile stage, which builds `node!`'s forms against each engine and which
neither stage changes, is `profile/cloud-compile`: every form checks and builds within the machine's noise of
the base (`fields` 13.2 against 14.3 ms to check a unit, the others within 0.4 ms).

### Stage 3: the model's repair (`4975979`, its tests `84d246a`, field paths `b3f27f6`)

**Gate.** `check.py full` passes: 354 tests and 74 loom models with and without the fast path. New are the
loom models `an_absorbed_rise_finishes_the_cascade_below_it` and
`a_younger_trial_hands_over_a_loop_beyond_the_older_one`, and the edge tests
`a_scoped_writer_without_handles_supports_none_of_its_targets` and
`a_dependency_on_a_field_path_writes_only_the_fields_the_body_writes`. `tlc.py --tier quick` passes its 63
models, which this branch leaves as BASE has them. The kept mutations of counted support are eight, each
caught: S1 (a rise from zero that does not rise), S2, S3, S4 and R2 (back, Soundness), R1, R3 (a rise that does
not walk below what it raised, which only the absorbed-rise model catches) and N2 (the field-path fix, below).

**The walk's cost** (`profile/cloud-repaired`: `4975979` against stage 2, timed together; before the field-path
fix, so the walk is all that differs; instructions, locked instructions and allocations one iteration's):

| case | time, 1 CPU | time, 2 CPUs | instructions | of them, lifetime and support | locked | allocations |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| create | ≈1.04× | ≈1.00× | +0.1% | | +0.0% | 15 087 → 15 086 |
| create-writer | ≈0.81× | ≈1.00× | +0.2% | | −0.0% | 15 086 → 15 087 |
| store-create | ≈0.94× | ≈1.00× | +0.4% | | −0.0% | 2 255 → 2 255 |
| write-loop | ≈1.07× | ≈1.28× | +5.4% | 41.32 M → 45.91 M | +10.0% | 83 092 → 85 092 |
| hub-drop | ≈1.05× | ≈0.97× | +0.2% | | +0.0% | 132 297 → 132 296 |
| rerun-children | ≈1.01× | ≈1.11× | −0.1% | | +1.9% | 102 303 → 102 303 |
| mesh-create | ≈1.08× | ≈0.99× | +9.6% | 2.88 M → 3.52 M | +21.4% | 5 769 → 5 625 |
| deep (control) | ≈1.04× | ≈1.00× | −0.1% | | +0.0% | 16.3 → 16.3 |
| broad (control) | ≈1.04× | ≈0.99× | −0.1% | | −0.0% | 85.6 → 85.3 |
| store (control) | ≈1.02× | ≈1.07× | +0.1% | | +0.0% | 17.0 → 17.0 |

**Rises** (`lithia-bench --counters --fixed 10 --cpus 1`, 11 iterations; falls, candidates and trials as at
stage 1): a rise here is a writer's registration, the only rise from zero these cases make.

| case | rises | nodes walked | each, mean | each, most |
| --- | ---: | ---: | ---: | ---: |
| create-writer | 1 | 5 | 5.0 | 5 |
| write-loop | 11 000 | 55 000 | 5.0 | 5 |
| mesh-create | 176 | 4 290 | 24.4 | 32 |
| every other case | 0 | | | |

What they show:

- **No time moved** beyond the machine's noise, and only the cases with writers moved in instructions: by 3.86 M
  per `write-loop` iteration (1 000 rises) and 0.60 M per `mesh-create` one (16).
- **The walk costs as much as the sweeps it replaced**, where writers register. In `write-loop` its functions
  take 3.9 M instructions an iteration: `rise` 1.52 M, its set of visited nodes 1.81 M (`HashSet` insertions
  and growth, two allocations a rise), the crossings it makes 0.29 M, about 780 for each node it visits. BASE's
  sweeps in the same case (`sweep`, `run_sweeps` and `Search`, traced on `af703d4` with this branch's
  lithia-bench) take 3.6 M. In `mesh-create` the walk takes 0.61 M against the sweeps' 0.30 M. Part of the walk
  is work moved, not added: a rise now crosses the nodes it raised on the spot, and `op::run` and the worklist
  do 0.99 M less.
- **What would narrow it.** Half the walk is its visited set, which a walk of five nodes does not need as a
  hashed set. Beyond that, a per-node "cascade in flight" bit, so a rise walks only below nodes whose cascade
  is under way, would spare the walk wherever no other thread is letting go, which is every case here.

**The field-path fix** (`profile/cloud-paths`: `b3f27f6` against `4975979`). Stage 1's counters found every
`write-loop` store a loop, even the path synchronizer `node!(|user.id| user.name.set(…))`, which only reads
`id`. The cause was `node!`: a dependency used only through field paths was captured whole, as if the body
might write every field, so the synchronizer had a writer edge to `id` and made `id` and itself a loop. A
dependency is now classified by its paths, as a captured value already was (spec §4.2, "Field paths classify;
they do not split"); the edge test fails without it (kept mutation N2). A `move` body's dependency is still
flagged whole. On `write-loop` (counters over 11 iterations; instructions and allocations one iteration's):

| | falls | candidates (share of falls) | trials, nodes walked (each) | rises, nodes walked (each, most) | instructions | of them, lifetime and support | allocations |
| --- | ---: | ---: | --- | --- | ---: | --- | ---: |
| before (`4975979`) | 110 000 | 22 000 (20.0%) | 22 000, 44 000 (2.0) | 11 000, 55 000 (5.0, 5) | 75.68 M | 45.91 M | 85 094 |
| after (`b3f27f6`) | 82 500 | 11 000 (13.3%) | 11 000, 22 000 (2.0) | 11 000, 22 000 (2.0, 3) | 60.34 M | 31.10 M | 64 593 |

That is −20.3% instructions and −26.1% locked against stage 3 without it, and +12.2% against BASE (53.78 M),
where stage 2 was +33.6%; its time is ≈0.78× stage 3's at one CPU and ≈0.85× at two, within noise. No other case
moves. The walk shrinks with the loops: two nodes a rise, at most three.

`change.diff` is `git diff af703d4 b3f27f6 -- crates/`: the three stages, the cases and the tests.

## Conclusion

| threshold (options.md §7) | verdict | evidence |
| --- | --- | --- |
| 1. A race between a trial and an increment that only a process-wide lock closes | not met, at stage 3 | The model's `MCReturnCounted` race was in the counts, not the trials, and stages 1 and 2 had it. Stage 3 builds the model's repair, per node and with no process-wide lock or state; the loom model of the race fails on stage 2 and without the walk, and passes on stage 3 (Soundness). The cost: a walk per rise that costs, where writers register, what the sweeps did |
| 2. `create` falls by less than 61% of its instructions with a writer elsewhere | not met | −68.8% (`create`) and −68.7% (`create-writer`) at stage 1, −69.1% and −69.0% at stage 2; 0.28× the time at one CPU |
| 3. With feedback loops and captures through containers, more than one fall in ten starts a trial, or trials walk more than sweeps | **met** | `write-loop`: 20% of falls started a trial at stages 1 and 2, 13.3% once `node!` classifies a dependency's field paths (stage 3), whose trials walk 2 nodes a store and rises 2 more, against the sweeps' 3; `mesh-create`: 11%, 17 nodes per trial against the sweeps' 1.5 per sweep, and 1.5–1.6× the time at one CPU. Half of `write-loop`'s remaining trials end at an anchored neighbour and would go with one more rule (Results); the mesh's would not |
| 4. 32 threads letting go of independent hubs wait for more than a tenth of their time | not measured | needs 16 cores; command above |
| 5. A validation case leaks under `live_nodes` | not met | none does, at any stage |

Without loops B does what it promised: letting go is a count, `create` does a third of the work, a hub's
watchers go for a decrement each, and nothing in it is process-wide. With loops it pays more than the sweeps it
replaces wherever a loop's nodes lose their handles one at a time, as a store's fields do when the bundle drops
or a mesh's when its vector does: each loss starts a trial over what is still held. By the round's own rule
that points at C for such graphs. Independently of B, stage 2's inline drops remove the drop threads' cost:
they are what makes `hub-drop` and `store-create` faster here, and they would serve today's sweeps as well.
Stage 3 makes B sound by the model's rules at no cost in time on these cases; its rise-side walk does about
the work the sweeps did wherever a writer registers, and is the next thing to narrow.

What remains: narrow the walk (a visited set that is not hashed, then a per-node "cascade in flight" bit);
spare the trial a candidate whose in-neighbour is an anchor; classify a `move` body's dependency by its field
paths too; spare inline drops their box; and run the scaling rows on 16 cores.
