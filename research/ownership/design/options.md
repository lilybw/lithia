<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ownership: the options

The options for the round's two questions (`../README.md`), for the maintainer to decide. They rest on
`survey/lithia.md` (cited as "lithia §n"), `survey/prior-art.md` ("prior art"), the spec
(`docs/spec/LITHIA_design_spec_v1.0.0.md`, cited as "§n") and the validation cases it names. Nothing was
built or run for this note. Figures are the surveys' or their sources'; an estimate is marked as one, and
is reasoning from those figures, not a measurement.

The maintainer's constraints of 2026-12-05 frame every option: the graph is messy, not a tree, and nothing
may assume or enforce a topological order; no new constraint on `node!` and no declaration for an effect to
live; cycles are the normal case; her lead is clear, consistent reference counting, each node freed by
itself, a net whose pieces tear off in chunks; no thread of lithia's for clean-up; and lita's work on
letting go bounded per call and placeable off its hot threads, against a live-audio block of 5.3 ms.

## In short

- **What must be decided** is whether something outside lithia can still make a node run. That is support,
  a reachability from anchors that runs the other way from references and has loops by design. Counts
  decide it wherever the graph has no loop, and nowhere else.
- **A, today's support made cheaper.** The start check trusts per node instead of per process, and drops
  move off lithia's threads. Low risk; the sweep lock and sweeps as large as their region stay.
- **B, counted support with local trial deletion (the net).** A support count per node; a count that reaches
  zero lets its node go at once and cascades; a decrement that leaves a count above zero on a node that may
  lie on a support loop makes it a candidate, and a trial deletion at the operation's end tears off the loops
  it finds. No global lock and no process-wide mode. Only nodes that lie between a written node and a writer
  below it are ever walked.
- **C, one count per strongly connected group.** Loops share a count, so every let-go is a count reaching
  zero; groups merge when a writer closes a loop and are traced again when an edge inside one goes.
- **D, a budget per call.** A setting for a runtime or a thread (lita's hot ones): so much letting go per
  call, the rest carried to threads without a budget. It changes nothing elsewhere.
- **Drops** run where the thread first holds no lithia lock, the rest per D, and slow values (lita's GPU
  frees) say so by their type. No drop threads; a `Drop` that blocks then blocks the thread that let it go.
- **Scopes.** A host-node as the holder of its sub-nodes and of what its creation makes: one reference per
  member, no ghost, no declaration. It makes stores cheaper and composes with every option, but does not free
  the loop, which is made by use elsewhere.
- **Recommended:** B with D and the drops above, then the holder; C if trials over large loops show in
  measurement. The main risk is B's race between a trial and a count that rises during it, the race behind
  findings 2 and 3 of today's model. The first experiment is that model.

## 1. The problem

### What "alive" must mean

Two things keep a node, and only the second is hard.

- **Something can read it**: a handle, a child's dependency, a body's capture. That is `Arc`'s count, and
  every option keeps it as it is (lithia §1.2: "Without it. Nothing: every other mechanism adds holders to
  it").
- **Something outside lithia can still make it run.** §10.2: "An effect needs no handle. It runs for as long
  as something outside lithia can still make it run: while its parents can change, or while a living writer
  feeds them." Since the handle is optional (Case AI), this must hold with no reference to the node at all.

The second is support (§10.1). Its roots are anchors, "a node that is not a ghost and has an outside handle,
other than an `Accessor` to a plain source node"; its edges run the way changes flow; and "Support is the
least fixpoint of this rule, so a cycle that no anchor reaches supports nothing."

| | References | Support |
| --- | --- | --- |
| Edges | child → parent, body → what it captured, creator → its generation, handle → node | parent → child, creator → its generation and holdover, writer → what it may write |
| Direction | upstream, except creation | downstream, the way changes flow |
| What holds | an `Arc`; subscriber, writer and target lists are `Weak` | an anchor that reaches the node; support's self-reference keeps a top-level node with parents |
| Roots | none: a count per node | anchors |
| Loops | only through a handle stored after creation (lithia §1.5; Cases AF, W) | by design: a node that writes what it reads (Cases C, AS, AX) |

### Why counting references cannot decide it

- **Case AI.** Nothing refers to `node!(|parent| println!(…))`: `parent`'s subscriber list is weak. Counting
  alone frees it at once, as spec v0.2.5 did; "AI's effect, AJ's watcher and AS's binding would go at once"
  (lithia §1.5).
- **Strong subscriber lists** turn each parent and child into a reference cycle, so counting frees nothing,
  and they make holding a node the same as keeping it running. Case AK needs the two apart: an effect that
  only reads `temp` holds `temp`, yet `temp`'s watcher must go when `temp`'s handle does. Prior art: "Making
  both directions strong leaves every edge to a cycle collector; making one weak by rule drops one of the two
  meanings."
- **Case AJ.** After `drop(x)`, a writer of `x` keeps `x`'s watcher alive. Nothing refers to the watcher;
  what keeps it is the writer's ability to change `x`, which no reference records.
- **Case AS.** A two-way binding is the support loop `a → e1 → b → e2 → a`. While `a` or `b` has an outside
  handle all four live; once neither has, no count in the loop reaches zero, though nothing outside can make
  any of it run.

So the relation is a reachability from roots over a graph with loops. Counting decides it exactly where there
is no loop; a loop that lost its last root is seen only by looking at more than one node.

### The write loop, edge by edge

At the engine's grain each field of `local_user` is a node of its own with its own change stamp, and the
bundle holds their handles (§3.7, lithia §1.3). `|local_user.id|` makes the field `id` a parent;
`local_user.name.set(…)` is a field path, so the body captures `local_user` whole and has a writer edge to
`name` alone (§4.2, "Field paths classify; they do not split").

| Edge | Support | Reference |
| --- | --- | --- |
| `id` → `user_synchronizer` | parent | `user_synchronizer` holds `id` |
| `user_synchronizer` → `name` | writer | the body holds `id`, `name`, `age` and the host as internal handles |
| bundle → `id`, `name`, `age`, host | anchors | outside handles |
| support → `user_synchronizer` | | self-reference, as a top-level node with parents |

`user_synchronizer`'s own binding is gone by the time it matters, as her example means: "Nothing holds
`user_synchronizer` but `local_user`'s ability to change" (`../README.md`). As written, support runs along a
path, `id → user_synchronizer → name`. It closes into a loop as soon as the body writes what it reads,
`local_user.id.set(user_data.id)`, which is Case C's clamp in another form, and at the store's grain, where her
example draws it, it is a loop already. Each option is judged on both: **the path** as written, and **the
loop** `id → user_synchronizer → id`. Today both go by a sweep once the bundle's last handles do.

## 2. Letting go (question 2)

All options keep references as they are, freeing without recursion (the worklist), generations, the keyed
holdover, creator order, `dispose` and ghosts. None sees handles inside values: value cycles (AF, W) and
self-support (AW) stay as §10.1 describes them, caught by `live_nodes` and the growth warning. Seeing them
would need a trace of user types, which is a lifetime by type.

### Option A: today's support, made cheaper

**Rule.** Unchanged: §10.1's least fixpoint, decided by sweeps at the end of each operation under the sweep
lock. A counts what today counts, anchors and captures per handle (lithia §1.2); support is traced.

**Changes.**

1. **Trust per node.** rc.3's `creation-sweeps` (`6e11dfc`) lets a starting point's check trust the nodes
   support holds "only while no writer edge has ever been registered", because "Without writer edges support
   flows only from older nodes to newer ones (parent to child, creator to its generation), so nothing a
   starting point reaches backward lies downstream of it, and a held node there cannot owe its support to the
   fall being swept" (its README). The argument holds node by node: a held node can owe its support to the
   fall only if it lies on a support loop with the starting point, and only *looped* nodes can (B, below). So
   the check trusts every held node that is not looped. Its write-up noted that "one writer anywhere turns the
   trust off for good", and lita's graphs will have writers (lithia §1.2); per node, a writer turns it off
   only along its loop.
2. **Drops without drop threads** (§3).
3. **Not proposed:** starting points gathered per thread and swept once at the step's end or `flush`. Fewer
   lock holds, but frees after the drop, and `creation-sweeps` found that "A chain built outside an operation
   has no end to defer to".

**Events.** As today, plus B's marks, spread at writer registration under the sweep lock it takes already.

**Concurrency.** As today: one sweep lock; rises from zero without it unless a sweep runs or a node support
let go of still lives; the process-wide modes `ANY_SCOPED` and `LET_GO`. `ANY_WRITER` becomes per-node marks.

**Keeps** all of lithia §4. Changes the sentence of §10.1 on the start check, as `creation-sweeps` proposed,
and §10.3 by §3.

**Risks.** Low: one rule refined, in a modelled place. It leaves the two costs the round set out to remove:
one process-wide lock, on which 32 threads wait 24 of their 29 ms, and a sweep whose work is the region it
walks, on whichever thread drops the last handle, lita's hot threads included.

### Option B: counted support with local trial deletion (the net)

**Rule.** Each node keeps a support count: one if it is an anchor, plus one for each support edge into it
from a node that is itself supported. A node is supported while its count is above zero; support's
self-reference holds a top-level node with parents while it is supported. A count that reaches zero lets its
node go at once and takes one from each node its edges reach, down a worklist. A decrement that leaves a count
above zero on a node that may lie on a support loop makes the node a candidate, kept in its thread's
operation context. At the operation's end a trial deletion runs from the candidates: it subtracts the counts
that the nodes it walks give each other, keeps the nodes still counted from outside and whatever they reach,
and lets go of the rest. Each node let go of is then freed by its own reference count, as today.

This is Bacon and Rajan's synchronous algorithm applied to support instead of references. The prior art
already reads today's sweep this way: "a synchronous, local trial deletion whose external references are
anchors". What B changes is where the cost falls: a fall is a count, and only looped nodes are ever walked. A
loop that lost its last anchor tears off as a chunk, and each node in it, and each node hanging below it, is
freed alone, by its own count.

**Which nodes can lie on a support loop.** Parent and creation edges run from an older node to a newer one: a
node names parents that exist already and keeps them ("A reclaimed node has the parents it was created with",
§5.1), and a creator exists before what it creates. So every loop of support edges contains a writer edge, and
every node on it is downstream, by parent and creation edges alone, of a node some body may write, and
upstream, by the same edges, of a body that may write. Call such a node *looped*. Two marks per node record
it:

- *written above*: set on a writer target when its first writer registers, spread to its children and its
  generation and on down, and inherited at creation from any parent or creator that has it;
- *writes below*: set on a writer when it registers, spread to its parents and its creator and on up.

A node with both is looped. Each mark is set at most once in a node's life and never cleared, so the marks err
towards looped and cost one visit per node over its life. Never looped: chains and stores with no writer in
them (`create`, `store-create`), every node with no written node above it or no writer below it, and every
leaf at the moment of its fall, since a node with no outgoing support edge lies on no loop. This is the place
of Bacon and Rajan's acyclic classes, "usually reducing the objects considered as roots of cycles by an order
of magnitude", and of Nim's `acyclic`, derived here from the graph instead of declared.

The argument leans on creation order, that a node's parents and creator exist before it; it reads no `NodeId`
and asks no order of users. Rewiring a reclaimed node to new parents, which §16 says "needs a dynamic
topological order", would add parent edges that can close a loop; each such edge would spread marks as a
writer edge does.

A candidate needs no trial while something outside every loop still counts it: when it is an anchor, or one of
its in-edges comes from a supported node that is not looped. That check costs its in-degree.

**Counts on each event.** `s(n)` is a node's support count. C, below, is in the same table.

| Event | B: support counts | C: group counts |
| --- | --- | --- |
| Creation of `v` outside a run, with parents `P` | `s(v)` = 1 for the handle `node!` returns, plus 1 for each supported parent, read under that parent's scheduling lock as `v` subscribes (§11.4 step 7 takes it already); `v` inherits *written above* | `v` is a group of one, counted as in B |
| Creation in a run, or in blocking work a run started | as above, plus 1 if the creator is supported, read under the creator's lock, which creation takes already | as B |
| Writer registration, `v` may write each `t` in `T` | for each `t`, +1 if `v` is supported, under `t`'s lock as its writer list grows; marks set and spread | as B, then a search from `v` up through looped nodes; each `t` found merges the groups on its paths |
| A run's generation is released: next run decided, superseded run stopped, a run start | −1 on each member if the creator is supported: to zero, let go; above zero on a looped node, a candidate. A member nothing else holds is freed, and a supported node freed takes 1 from each node its edges reach | as B; an edge inside a group has the group traced again |
| A keyed node goes to the holdover, or is reclaimed | none: the creation edge stays (§10.1, "Support treats the holdover like the generation") | none |
| The holdover is let go | as a release | as a release |
| A handle is cloned; an internal handle is cloned out (`.accessor()`, `.setter()`, a clone outside capture mode); a lease ends | anchor count +1; from zero, `s` +1 | from zero, the group's count +1 |
| A handle is sent to another thread or task | nothing: a move | nothing |
| A handle is dropped | anchor count −1; at zero, `s` −1: to zero, let go; above zero on a looped node, a candidate | at zero, the group's count −1; to zero, the group is let go |
| A count crosses zero | under the node's lock: its state, its self-reference; after the lock, ±1 on each node its edges reach | under the group's lock: every member; then ±1 on the groups their edges reach |
| `.scoped()` | its in-edges stop counting (`s` is its anchor alone), its generation and holdover let go of it, and each child gets *blocked* +1 while it has no outside handle, spreading through children with none either | it leaves its group, which is traced again; then as B |
| `dispose` | a ghost counts zero for good and anchors nothing; teardown's releases and the ghost's own edges take 1 from its survivors, targets and members | as B, the ghost leaving its group |

**The write loop.** Path: the bundle's last handles drop; `id`'s count (its anchor) reaches zero, then
`user_synchronizer`'s (its one in-edge, from `id`), whose self-reference goes; it is freed, its body is
dropped (§3), and `name`, `id`, `age` and the host go by their own counts. No node on the path is looped, since
nothing writes `id`, so nothing is walked: one step per node, on the dropping thread, one node lock at a time.
Loop: `id` is written and `user_synchronizer` writes below it, so both are looped. `id`'s count falls from two
(its anchor, `user_synchronizer`) to one: a candidate whose only in-edge is looped. At the operation's end the
trial walks `{id, user_synchronizer}`, subtracts the two edges between them, finds both at zero and lets both
go: two nodes walked, on the dropping thread, under their own locks and marks.

**Concurrency.** No global lock.

- Counts are atomics. A change that crosses zero takes the node's own scheduling lock and brings the node in
  line with its count: supported or not, its self-reference taken or dropped, a node support let go of that
  still lives held again (Case BQ). It gathers the node's out-edges and changes them only after releasing the
  lock, so a thread holds one such lock at a time and needs no order among them.
- A new node reads each parent's state under that parent's lock as it subscribes, so a parent's change either
  counts the child or came before it. A writer and its targets do the same under each target's lock.
- Candidates live in the thread's operation context (`lifetime/op.rs`), as Nim's YRC keeps them: "Candidate
  roots are THREAD-LOCAL … the common path from 'suspicious dec' to 'freed' never crosses a thread".
- A trial claims each node it walks by compare-and-swap on a mark, as YRC's collections claim "a disjoint
  partition of the heap by compare-and-swap". When two trials meet, the younger clears its marks and leaves
  its candidate to the older, so they never stop each other.
- Only code holding an internal handle to a walked node can raise a count during a trial: a body that clones
  it out (an anchor's return, Cases AV and BQ), creates a child on it, or registers as its writer. An edge out
  of a walked node needs only the node's lock: the child counts the node as it is and sits in its subscriber
  list when it is let go. An edge into one, and an anchor's return, are increments. Each reads the mark after
  a fence, and the trial reads the counts again after a fence before letting go (Bacon and Rajan's Δ-test).
  Whichever comes second sees the other: a trial that sees an increment keeps that node and what it reaches;
  an increment that sees a trial leaves a flag, which the trial carries out as the rise would have before it
  clears its marks. The trial holds strong references to everything it let go of until then, so a node the
  rise reaches still lives to be held again. This is today's rule made per node: a rise is either read by the
  sweep or sees it, and the sweep's references outlive its lock (§10.1, Sweeps; findings 2 and 3 of
  `docs/tla/README.md` were this race).

**Keeps and changes.** Keeps every item of lithia §4: the same least fixpoint at the end of every operation,
so `LetGoSound`, `NoLeak` and `SupportHolds` keep their meaning and a node is let go in the operation that
drops its last support. Changes §10.1's Sweeps and §11.4 step 1: no sweep lock, and writers register under
their targets' locks. The process-wide modes `ANY_SCOPED`, `LET_GO` and `ANY_WRITER` go. `.scoped()` keeps its
rules with a second count: a node's *blocked* count is the number of its parents that are scoped or blocked
and have no outside handle, kept like the support count, and a blocked node counts as unsupported (§10.2,
"what depends on it needs it").

**Risks.**

- The trial against increments is new concurrent code in the engine's most checked part. The prior art calls
  a thread-safe trial-deletion collector one of the "beasts to verify and to get correct" (Nim, `yrc.nim`), and
  `freeing.md` said of counted support: "The hard part is the same one the sweep lock solves today: a count
  rising again while another thread lets go below it, which needs a model before code".
- Marks too broad. Capture classification "errs on the safe side" (§4.2): a handle in a container, in generic
  code or inside an unparsed macro counts as possibly written, so lita's graphs may have many looped nodes and
  many trials. It shows as the share of falls that start a trial.
- Marks too narrow. A spread that was missed leaves a dead loop held: a leak, which `NoLeak` and
  `live_nodes` catch, not a crash.
- The first spread of *written above* below a hub visits the hub's whole downstream, once in their lives.
- A node whose support toggles pays its out-degree each time, where today each fall pays a sweep of its region.

### Option C: one count per strongly connected group

**Rule.** Nodes on a common support loop form a group with one count: its members' anchors plus the support
edges into the group from supported nodes outside it; edges inside a group do not count. The groups form a
graph without loops, on which counting is exact, so every let-go is a count reaching zero: the group tears off
whole and each member is freed by its own reference count. Groups merge when a writer edge closes a loop,
found by a search from the writer up to its targets, since parent and creation edges never close one (B's
argument). A group is traced again when an edge inside it goes, and splits if it no longer holds together.
`freeing.md` cites the means: "Strongly connected components can be maintained as edges are added" (Haeupler
et al., 2011).

**Against revision 5.** Revision 5 had "undirected graphs merged through parents and captures", and "A node's
lifetime depended on unrelated nodes: one counter write or one read of global state merged graphs for good"
(lithia §2.3). A strongly connected group is what the least fixpoint already treats as one, since its members
are supported together or not at all, and it splits when it stops being one, so no lifetime changes. A group
that never split would repeat revision 5.

**The write loop.** Path: every group has one node; as B. Loop: `user_synchronizer`'s creation registers its
writer edge to `id`, the search finds `id` above it, and the two merge, the group counting `id`'s anchor. When
the bundle goes, the count reaches zero and both go: nothing is walked at the drop.

**Concurrency.** A group is a record with its count and a lock, and each node points at its group. A change of
a node's support goes to its group's count, read through the pointer and checked against it afterwards, since
a merge may replace the group meanwhile. A merge takes the groups' locks in an internal order, their creation,
as the protocol orders node locks by id today. `locking.md`, approach 5, named the difficulty: "A lock per part
needs concurrent union-find as edges come and go."

**Keeps and changes.** As B, with the work moved: no candidates and no trials at falls; a search at each
writer registration; a trace whenever a release falls inside a group, as Case AX's creator's does at every
rerun.

**Risks.** Higher than B: concurrent union-find with splits, and a group as large as a lita feedback loop
traced at each release inside it. C pays at creation and release what B pays at the fall, so it is ahead only
where loops lose their last anchor often and change seldom.

### D: a budget per call, carried over

A setting for B (or C or A), for lita; not an option alone.

**Rule.** A runtime or a thread may set a budget, the units of letting go one call may do there: a zero
crossing, a node a trial walks and a payload dropped (§3) count one each. What is left when it is spent (the
rest of the worklist, the candidates, the drops) goes to a shared queue in parcels; a trial that would overrun
it is handed over whole. Threads without a budget take one parcel at the end of each operation or step;
`flush`, `live_nodes`, a runtime's shutdown and a thread's exit drain the queue; a thread with a budget never
takes another's parcel, and lita may drain where it chooses, as basedrop's "`Collector::collect` runs where and
when the user calls it". This is crossbeam-epoch's shape, where "every 128 pins a thread tries to advance the
epoch and runs up to 8 expired bags", and ORC's threshold, with the hot threads exempt. Without a budget,
nothing changes.

**What it changes.** On a thread with a budget, a node may be let go after the call that dropped its last
support. A carried node is alive and unsupported meanwhile: it can still run through a run already under way,
or a write from a writer that is itself unsupported and not yet let go, and the first-run warning reports it
late. `locking.md` declined sweeping in the background because "nodes are freed later than their last drop,
which changes spec §10.1, what `live_nodes`, `settled` and the first-run warning see". D confines that to the
threads that ask for it, and `live_nodes` drains first. If no thread without a budget does lithia work, the
queue waits, as crossbeam's caveat says of its own: "In theory, `f` might never run".

**What it does not bound.** The `Arc` drops of a released generation (one per member, each as small as today's
`Node::drop`); a single slow `Drop`; and, under A, a rise from zero that meets a sweep, which still waits for
the sweep lock. Under B an increment that meets another thread's trial does not wait: the trial carries it out.

**A size (estimate).** 64 units, a parcel's size today, at about 1 µs each (a plain source frees in about
250 ns; an effect with its body costs more) is about 64 µs a call, about 1% of a 5.3 ms block.

### Cost against today's figures

Today's figures are lithia §1.2 and §3.1 and the `creation-sweeps` README; every other entry is an estimate.

| Measure | Today | A | B | C |
| --- | --- | --- | --- | --- |
| `create`: build and drop a 1 000-node chain | 49.7 M instructions, 78.9% of them in lifetime and support; 6.50 ms; 31.6 allocations per node | as `creation-sweeps` (−61% instructions, 2.20 ms, 17.1 allocations per node), now with writers elsewhere too | no start check: each fall leaves a count above zero on a node that is not looped; below A, since the final let-go is a cascade, not a sweep | as B |
| `store-create`: build and drop a 129-node store | 34.8% in lifetime and support; 24–31% of CPU in the kernel; 662 µs at one CPU | the sweep stays; the kernel time goes with §3 (`drop-wakes` alone: 1.4%, 265 µs) | one cascade over the store, nothing walked; kernel time as A | as B |
| Letting go of a hub's 10 000 handle-less watchers | 25 ms (15–55 ms) | unchanged | 10 000 zero crossings and frees, no search, no shared lock: about the frees' own cost | as B |
| A rerun that creates 10 000 children, releasing the last run's | 30 ms | unchanged | the release's sweep becomes one decrement per member | as B, plus a trace if the creator is in a group |
| 32 threads each letting go of 2 000 effects | 24 of 29 ms waiting for each other | unchanged | waiting only where they share nodes | where they share groups |
| Last-handle drop on a supported node | 20 ns on one thread, 26 ns on each of 32 | unchanged | two atomic operations unless a count crosses zero: about the same | as B |
| Creation, held by support | 0.95 µs (0.92 µs bound) | unchanged | a read of each parent's state under a lock creation takes anyway; registration without the sweep lock: about the same | plus a search per writer |
| The loop, at the bundle's drop | a sweep from `id` over the region below it, under the sweep lock | the same | a trial over two nodes | nothing at the drop |
| Lifetime state per node | about 330 of 984–1 000 bytes (an estimate already) | plus two mark bits | plus two counts and two marks, minus the sweep's mark: about the same | plus a group pointer; a record per group |

### The TLA+ Lifetimes models

`Lifetimes.tla` models sweeps (598 lines, 16 models, 929 051 states). Each option enters behind a constant off
in the existing models, so they keep their counts; the properties are kept as they are, since they state what
support means, not how it is found. B and C add `CountsMatch`: once lithia has nothing left to do, every count
equals its anchor plus its supported in-edges (for C, a group's, from outside the group).

| | Change | Models to add | Undone, must fail |
| --- | --- | --- | --- |
| A | `TrustStarts` (rc.3, `82ebd8b`) trusts held nodes that are not looped, with the marks modelled | each `…Trust` model of rc.3 again; `MCTrustWriter`; a trusted node on a loop | trusting a looped node: `NoLeak` |
| B | `Counted`: counts, marks, candidates and trials replace the sweep's steps; increments read marks | each graph with `Counted`; `MCTrialRise`; `MCTrialTrial` | letting go without reading the counts again: `LetGoSound`; a looped node not made a candidate: `NoLeak`; marks not spread at registration: `NoLeak`; a zero crossing outside the node's lock: `CountsExact` or `LetGoSound` |
| C | `Grouped`: group records, a merge at registration, a trace when an edge inside goes | each graph with `Grouped`; a merge racing a fall; a release inside a group (Case AX) | no split: `NoLeak` (revision 5's error); a merge without the search: `NoLeak` |
| D | carried work as a step of its own, weakly fair | the B models with a budget of one unit | a queue never drained: `Terminates` |

## 3. Drops without lithia's threads

Today (§10.3): "Drops never run inside the scheduling protocol (11.4)." Values, bodies, comparators, keys and
inputs are dropped "on lithia's drop threads under `catch_unwind`, inside the node's runtime context, so a
`Drop` may spawn tasks, block or write nodes", in parcels of at most 64 a step, on one to 64 threads and a
watcher; "A `Drop` that blocks therefore delays the others in its parcel, and those queued behind it for about
10 ms". Waking those threads is a quarter to a third of `store-create`'s CPU time (lithia §1.2).

Four places a drop can go without them:

1. **Inline, where the thread first holds no lithia lock.** That is the end of the operation, unless the
   operation ran inside an `update`, `modify` or `equals` closure, where "A sweep may start … with that node's
   write lock held" (§11.4 step 1): then the end of that call. Inside a protocol step, the step's end, after
   its spawns, which is where parcels are made today. Each drop still runs under `catch_unwind`, inside its
   node's runtime context and outside any run's batch, so its writes stay detached work (§7.4). This takes in
   `freeing.md`'s approach 1, "Free in place what runs no user code", and spares the box per payload, of which
   `create` makes 2 000 per iteration (lithia §1.2).
2. **At a step's end or `flush`**, by the host that ran the step: 1, later and in larger batches.
3. **Spread over threads already working**: D's shared queue, a parcel per call, as crossbeam-epoch spreads its
   bags.
4. **By the value's type**: a wrapper in basedrop's manner, whose drop is "two atomic operations on an
   intrusive list" that "allocates nothing", collected where its owner calls for it. lita would wrap its GPU
   frees; lithion's notes already planned that "a scope only enqueues slow frees, such as lita's GPU frees"
   (lithia §2.6). lithia's `!needs_drop` rule is the first step of this (prior art).

| | 1. Inline | 2. Step's end | 3. Spread | 4. By type | Today |
| --- | --- | --- | --- | --- | --- |
| A `Drop` that blocks | blocks the thread that let go, a tokio worker included | blocks the step's host | blocks the thread that took the parcel; the rest go on elsewhere | blocks where its collector runs | delays its parcel, and the queue about 10 ms |
| A `Drop` that spawns, writes nodes or panics | as today: runtime entered, detached batch, caught | as 1 | as 1 | the owner's choice | as specified |
| `live_nodes` exact | at the operation's end | at the step's end | after draining the queue | for lithia's part | after waiting for the queue |
| Bounded per call | no | no | one parcel | the push | the caller's part only |
| A node held only by another body | freed in the same operation | at the step's end | when the parcel runs | | "shortly after that body" (§10.1) |
| lithia threads | none | none | none | none | 1–64 and a watcher |

**What changes.** `live_nodes` and `settled` are as exact as today or more. Panics, spawns and writes keep
§10.3's rules. "A blocked drop holds up no later drop for long" (mutation D1) holds under 1 and 3, since other
threads drop their own. What changes is where a blocking `Drop` blocks: today a thread of lithia's, from now on
the thread that let the value go, a tokio worker or lita's hot thread included, as a `Drop` does in any Rust
program. Keeping blocking drops off tokio's workers without a thread of lithia's needs placement 4, a rule on
the value's type, though not on `node!` and not on lifetimes; that is for the maintainer to weigh.

**Recommended:** 1 by default, 3 for whatever a budget leaves (D), 4 for lita's GPU frees. The drop threads,
the watcher and §10.3's rule for adding threads go.

## 4. Scopes for host-nodes (question 1)

### The holder

A host-node holds a reference to each sub-node that is a node of its own (each field: outputs live in its
record already, §3.7) and to each node its body makes while `node!` creates it, as a run's generation holds
what the run made. A derived host-node's later runs keep their generations as any node's do. As a rule: *a
sub-node, and a node made while its host-node is created, is held by the host-node until the host-node is
freed or disposed.* Members hold nothing of their host.

- No declaration: the host is what `node!` returns. No constraint on the body: a handle that escapes keeps its
  node by its own count. No lifetime: handles stay `'static`. No ghost: the host's going drops one reference
  per member, and §10.1's "Letting go drops one reference" holds.
- A member kept alone keeps nothing of the store; the store kept keeps every member.

### What it saves for stores

Today a store of fields is "many independent nodes kept together only by the bundle's handles and by support
between them" (lithia §1.3), and each derived field is a top-level node with a self-reference of support's.

- Derived fields become members: no self-reference, and no sweep when the store goes. The host's last handle
  frees the store in one release, each member by its own count; under B that is a cascade with nothing walked.
- If the bundle held the host's handle alone, with the fields' handles in the host's record, cloning or
  dropping a bundle would change one count instead of one per field (21 ns each today, lithia §1.2): an
  estimate of what the bundle's layout allows, not a design of it.

### What changes

Members follow the host: a derived field, or an effect a source host-node's body made, goes with the host when
nothing else holds it, even while a parent outside still anchors it. Today such a top-level node lives while
its parents can change. That is what a scope means, and it adds one line to §10.1's "Which nodes have which
holder": made while a host-node is created, a place visible where the node is written, as a run's poll is.
Disposing or scoping a bundle still acts on its host-node alone (`bundle.rs`), and the hold then lets go of
each member as a holder does.

### With each option of question 2

The hold is a creation edge for support, from host to member, as a generation's is. Under A the host's freeing
is a release that sweeps once; under B and C each member counts its host as it counts a creator. The hold
closes no loop: it runs from host to members only, and members hold nothing of the host. A member whose value
holds the bundle is Case AF's shape and leaks as today.

It does not free the write loop: "The loop is made by use, across files; a host-node scope over `local_user`
would not hold `user_synchronizer`" (prior art). The holder makes stores cheaper; question 2 frees loops.

### Why not owners or regions

- **Owners** stop what they own whatever handles remain, and the handles then fail: Leptos and Sycamore panic,
  Dioxus returns `Err`, Solid freezes the value, Angular throws (prior art, "What breaks"). lithia declined it
  in revision 12, "Handles kept in a registry or field become ghosts without any error" (lithia §2.3), and
  §10.1 promises that a node let go of "is never stopped and never made a ghost".
- **Regions** keep everything while one pointer into them remains: Gay and Aiken's "deleteregion is a no-op
  when this reference count is nonzero", so "memory waits on its neighbours" (prior art), against her lead.
  typed-arena frees only at its end, bumpalo skips `Drop`, which node values need, and arena lifetimes need
  handles that are not `'static` (§11.1). `freeing.md`'s region per generation stays an allocation idea, for
  "If the allocator dominates on Windows".

### What the declined scopes needed

| Scope | Declined | It needed | The holder |
| --- | --- | --- | --- |
| Revisions 2–4: `Owner`, `owner.run`, `owner.scope`, task roots, `lithia::unowned` | 2026-11-09 | "Explicit declarations, and the motivating example stayed dead under a plain `#[tokio::main]`" | nothing declared; top-level nodes keep support |
| lithion's D3, now lita's `process!` (D14, D15) | 2026-12-03, for lithia | D4's closed body, enforced as a nested function item, and handles "tied to their run by a lifetime" | an open body, escapes counted, `'static` handles |

What the holder does not give is lithion's "The region goes when the cell does, in one step, with no reference
counts or sweeps inside it", nor keyless nesting. Both need the closed body, and stay in lita's `process!`.

## 5. Comparison

Against lithia §4's list and the maintainer's constraints. D is shown on B.

| | A | B | C | B with D |
| --- | --- | --- | --- | --- |
| No declaration for an effect to live (AI) | kept | kept | kept | kept: the budget says where work runs, not what lives |
| No constraint on `node!` | kept | kept | kept | kept; a setting on a runtime or thread |
| No lifetime by type | kept | kept | kept | kept |
| Handles never dangle | kept | kept | kept | kept |
| What support decides (AJ, AK, AS, AX, BC, AZ) | kept | kept at each operation's end | kept | kept once carried work has run |
| Generations, keys, creator order | kept | kept | kept; a release inside a group traces it | kept |
| Drops off the protocol | kept, but a blocking `Drop` blocks the thread that let it go (§3) | as A | as A | as A |
| Freed at the drop | kept | kept | kept | not on threads with a budget |
| Rust's limits (no hook on a send) | kept | kept | kept | kept |
| Checked properties | the same, one rule refined | the same, a new mechanism | the same, a new mechanism | plus a fairness obligation |
| lita: work bounded per call | no: a sweep's region, and the sweep lock | no: a cascade, or a trial's size | no: a cascade, or a trace | yes, except a release's `Arc` drops and one slow `Drop` |
| lita: off its hot threads | starting points can move, rises may still wait on the lock | with D | with D | yes |
| No topological order assumed | lock order and disposal by id, as today; trust leans on creation order | marks lean on creation order; no ids read; §11.4's lock order and disposal's order as today | as B, plus an internal order of group locks | as B |
| Loops, the normal case | a sweep of the region at each fall | a trial over looped nodes only | a merge at the writer's creation; nothing at the fall | as B |
| Each node freed by its own count | no: by a trace of its region | yes; loops by a local trial, then each node by its own count | by its group's count, then each member by its own | as B |
| No global lock | no | yes | yes | yes |
| No thread of lithia's | with §3 | with §3 | with §3 | with §3 |
| Process-wide modes | `ANY_SCOPED`, `LET_GO` | none | none | none |
| Risk | low | high: model first | higher: concurrent union-find with splits | medium, over B |

How each frees the write loop:

| Option | Shape | When | What it walks | Thread | Lock |
| --- | --- | --- | --- | --- | --- |
| Today, A | both | the end of the operation that drops the bundle's last handle | the search from `id` and the region below `id` to anchors | the dropping thread; values on drop threads (A: §3) | the sweep lock |
| B | path | at the drop, by counts | nothing | the dropping thread | one node lock at a time |
| B | loop | the end of that operation | a trial over `{id, user_synchronizer}` | the dropping thread | two node locks and marks |
| C | path | as B | nothing | as B | as B |
| C | loop | at the drop, by the group's count | nothing then; a search at `user_synchronizer`'s creation | the dropping thread | the group's lock |
| With D | any | up to the budget at once, the rest on a thread without one, or at `flush` | as the option | | |

## 6. Recommendation

Recommended, for the maintainer to decide:

1. **Question 2: B**, with D as a setting lita uses on its hot runtimes or threads. B follows her lead most
   closely: every node is let go by its own count and freed by its own reference count, and a loop that lost
   its last anchor tears off as a chunk, found by a walk of the loop alone. It removes the sweep lock and the
   three process-wide modes, and needs no thread. With D, lita's hot threads do bounded work and never wait on
   a global lock. A's per-node trust is the fallback if B's model or prototype fails, and uses the same marks.
2. **Drops:** inline where the thread first holds no lithia lock, the rest per D, lita's GPU frees by type. The
   drop threads and the watcher go.
3. **Question 1:** the host-node as the holder of its sub-nodes and of what its creation makes, a spec change
   (§3.7, §10.1): such a node goes with its host when nothing else holds it.
4. **C in reserve**, if measurement shows most falls in lita-shaped graphs starting trials over large loops.

The main risk is B's race between a trial and a count that rises during it: the family of the five faults the
model found in 2026-11, now without the one lock that closes it today. The second is marks too broad for lita's
graphs, through capture classification that errs towards writes, which would make trials common.

Order of work: the model; then B with the drops inline, behind configuration flags, measured; then D; then the
holder. Each lands as a spec change in §10 and §11.4 with its CHANGELOG row.

## 7. Experiments that would settle it

**The model, first.** `Lifetimes.tla` gains `Counted`, off in the 16 existing models. The first model,
`MCTrialRise`: Case AS's binding, `a` and `b` through `e1` and `e2`, on two threads. One drops the last anchor
and runs the trial; the other, in `e1`'s body, at any point of the trial, clones `b` out (an anchor's return)
or creates a child on `b`. It must keep `CountsExact`, `LetGoSound`, `NoLeak`, `SupportHolds`, `CountsMatch`
and `Terminates`, and fail as the table in §2 lists when the second read of the counts, the spread of the
marks or the candidate rule is undone. Then `MCTrialTrial`, two candidates in one loop on two threads, and
`Counted` on every existing graph.

**The prototype.** `lifetime/` behind a configuration flag: counts, marks, candidates, trials and the blocked
count; drops at the first lock-free point behind a second flag; D as a setting. The API stays as it is. Every
validation case, edge test and loom model passes under each flag; loom models are added for a trial racing an
anchor's return and a new child.

**The measurements**, today's build against each flag, on one thread, on 32 (the 16-core desktop of §15) and
on two vCPUs:

- `create` and `store-create`: instructions, allocations per node, kernel time;
- `write-loop`, new: the store and its synchronizer, the path and the loop, made and let go of 1 000 times;
- freeing many children: the hub of 10 000 watchers, a rerun that creates 10 000 children;
- the scaling rows: `last-handle`, and 32 threads each letting go of 2 000 effects;
- counters: falls that become candidates, nodes walked per trial, trials stopped by another; the longest call
  on the dropping thread, with and without D, against 5.3 ms.

**What would disprove B** (thresholds proposed for the maintainer):

- TLC finds a race between a trial and an increment that only a process-wide lock closes; B then keeps today's
  structure over a smaller domain;
- with one writer elsewhere in the process, `create` falls less than `creation-sweeps` did without one (61% of
  its instructions);
- in a graph with feedback loops and captures through containers, more than one fall in ten starts a trial, or
  trials walk more nodes than today's sweeps do; then C;
- 32 threads letting go of independent hubs still wait for more than a tenth of their time;
- any validation case leaks under `live_nodes`.

## Sources

- `research/ownership/README.md`; `survey/lithia.md` (`fa202a7`); `survey/prior-art.md` (`5181680`), and
  through it Bacon and Rajan (ECOOP 2001), Nim's `orc.nim` and `yrc.nim` (2.4.2), crossbeam-epoch 0.9.21,
  basedrop 0.1.3, Gay and Aiken (PLDI 1998), typed-arena 2.0.2, bumpalo 3.20.4, and the reactive libraries of
  its first table.
- The spec, `docs/spec/LITHIA_design_spec_v1.0.0.md`: §3.7, §4.2, §5.1, §7.4, §10, §10.1–§10.3, §11.1, §11.4,
  §16.
- Validation cases in `crates/validation/tests/validation_cases/`: `ai_effect_needs_no_handle.rs`,
  `aj_writer_keeps_watchers_alive.rs`, `ak_reader_keeps_nothing_alive.rs`,
  `as_move_bodies_take_internal_handles.rs`, `ax_child_writing_creators_parent.rs`, `aw_self_support.rs`,
  `af_live_nodes_catch_value_cycle.rs`, `av_support_returns_through_sent_handle.rs`, `bq_anchor_returns.rs`,
  `c_clamp_cycle.rs`.
- `docs/design/freeing.md` (approaches 1, 6, 7), `docs/design/locking.md` (approaches 4 and 5),
  `docs/tla/README.md` (Lifetimes: models, properties, findings).
- `research/rc3-optimizations/creation-sweeps` at `dcc4357`: `README.md` (design, guarantees, results).
- Haeupler et al., Incremental Cycle Detection, Topological Ordering, and Strong Component Maintenance (2011),
  as cited in `freeing.md`.
