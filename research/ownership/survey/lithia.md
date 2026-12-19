<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# How lithia lets nodes go today

What lithia does at the round's [`BASE`](../BASE) (`af703d4`) to let go of nodes and drop their values,
why each part exists, what it costs, and how it got here. Code paths are under `crates/lithia/src/`
unless named otherwise. The spec is `docs/spec/LITHIA_design_spec_v1.0.0.md` (2026-12-05, rc.3).
Measurements come from `docs/BENCHMARKS.md`, `docs/design/freeing.md` and `locking.md`, and the rc.3
optimisation round (`origin/research/rc3-optimizations/main` at `d25a215`), whose `BASE` (`8ecc78c`) has
the same engine source as this round's. Nothing was built or run for this survey.

A word on names: "scope" already means two things in lithia. §11.3's scope is a task's subtree of
epochs, which `flush` waits for; `.scoped()` (§10.2) returns one node to plain reference counting. The
memory scope of the round's first question is neither.

## In short

- **The rule.** A node lives while anything holds it. Besides handles, children and captures, a run's
  generation holds what the run created, and support holds a top-level node with parents while an
  anchor reaches it. `.scoped()` opts out; `dispose` stops a node whatever holds it and leaves ghosts.
- **Where the cost is.** Support's sweeps: 79% of the instructions of building and dropping a
  1 000-node chain, 31.6 allocations per node, one process-wide lock. And the drop threads: a quarter
  to a third of the CPU time of building and dropping a 129-node store is in the kernel, waking them.
  Elsewhere, lifetimes cost 1–3% of a write's instructions.
- **Where the complexity is.** Support and its sweeps: least fixpoints, a region walk with a trusted
  border, rises from zero against concurrent sweeps, re-holding walks, three process-wide flags. Five
  faults the TLA+ model found in 2026-11 were all there.
- **Earlier scopes.** Explicit owners with `owner.scope(…)` (migration revisions 2–4, 2026-11-08)
  were dropped because they needed declarations and left the motivating example dead under a plain
  `#[tokio::main]`. On 2026-12-03 the maintainer ruled that `node!` takes no constraints, so a
  scope that owns what its body makes went to lita's `process!`, not to lithia.
- **Cycles.** lithia's own strong edges (parent, creation, holdover, capture, lease) cannot close a
  reference cycle unless a handle is stored after creation: in a value, a captured `Arc`, a task or other
  shared state. Those cycles (Cases AF, W) leak under plain reference counting, as they do today. The
  other cycles lithia handles (C, AS, AX, AW) are in the support graph, not in references (§1.5).

## 1. What lithia does today

### 1.1 The rule

Spec §10:

> A node lives while anything holds it. Handles, children and captures hold nodes as plain references,
> and there are two more holders:
>
> > A node created by a run is held by that run until its creator's next run is decided. A node with
> > parents created anywhere else is held by support: while something outside lithia can still make it
> > run.
>
> There is no owner hierarchy, no declaration and no process-wide owner. Outside any run, the graph is
> the implicit root: support starts where something outside lithia holds the graph and flows the way
> changes flow. One opt-in, `.scoped()`, returns a node to the plain reference-counting rule (10.2).

The holders and when each lets go (§10.1, with the plain references added):

| Holder | Holds | Lets go when |
| --- | --- | --- |
| Handles, children, captures, values | every node, as `Arc`s | dropped, as in any Rust program |
| A run's generation | what a run's poll, or blocking work it started, created | "the creator's next run is decided, the creator is freed or disposed, or the node is scoped; a keyed node then goes to the holdover instead" |
| A creator's holdover | keyed nodes of released generations | "a run of the creator reclaims the node into its generation, a run ends without being superseded, the creator is freed or disposed, or the node is scoped" |
| Support | a top-level node with parents, by a self-reference | "a sweep finds that no anchor reaches the node any more, until an anchor's return holds it again (Sweeps, below), or the node is scoped" |

"Letting go drops one reference. The node is freed only if nothing else holds it: it is never stopped
and never made a ghost. `lithia::dispose` stays the one way to stop a node that something still holds."

### 1.2 The mechanisms

Each below gives the rule, why it exists (the validation cases in
`crates/validation/tests/validation_cases/` that need it), what it costs, and what breaks without it.

#### Reference counts and freeing

- **Rule.** Handles, a child's parent list, a body's captures and the holders above are `Arc`s;
  subscriber lists, queued and running runs, and writer and target lists are `Weak`s (§10.1). A node is
  freed when its last `Arc` goes. `Node::drop` (`graph/node.rs:383–437`) closes its epoch tokens, cancels
  and wakes a parked run, releases its generation, keyed set and holdover, queues its value, body,
  comparator, key and kept inputs for the drop threads, raises its write targets as starting points, and
  puts its parents on a thread-local worklist (`lifetime/drops.rs`, `release_parents`), so freeing never
  recurses. It runs as an operation (below).
- **Why.** This was the whole rule in spec v0.2.4 (`633ad54`): "A node lives while something holds it:
  a handle, or a child that depends on it. There is no owner hierarchy, and nothing keeps a node alive on
  its behalf." Cases I (a returned memo keeps its parents), J, AF (a value cycle leaks, caught only by
  `live_nodes`); the 20 001-node chain edge test.
- **Cost.** Rust's own. Freeing a plain source node costs about 250 ns (CHANGELOG 1.0.0, §6.4/§10.3
  row).
- **Without it.** Nothing: every other mechanism adds holders to it.

#### Anchors and the handle count

- **Rule.** "An anchor is a node that is not a ghost and has an outside handle, other than an
  `Accessor` to a plain source node" (§10.1). Each handle carries a flag saying it is internal and a
  once-cell for a lease (`handles.rs:337–347`); outside handles count in the node's `anchors` atomic,
  captured ones in `captured`. Only a fall from one to zero does more: with an anchored parent and no
  node ever scoped, nothing; otherwise the node becomes a sweep's starting point (`support.rs:242–283`). A
  rise from zero sets a `RISING` bit, fences, reads `SWEEPING` and `LET_GO`, and takes the sweep lock
  only if a sweep runs or a node support let go of still lives (`support.rs:102–128`).
- **Why.** Anchors are support's roots (Case AI). A plain source changes only when written, so an
  `Accessor` to it supports nothing (AZ). A ghost is never an anchor: undoing that fails `NoLeak` on
  `MCDisposal` (TLA+ mutation L2). The lock-free rise and the skipped fall (`7c26b43`) came from a
  last-handle drop costing 91 µs on each of 32 threads, against 311 ns on one (`locking.md`).
- **Cost.** A handle's clone and drop take 21 ns against 11 ns for a bare `Arc`; a helper's
  `&x.accessor()` on a supported node 0.42 µs per drop (BENCHMARKS, current figures). On a 16-core
  desktop a last-handle drop on a supported node takes 20 ns on one thread and 26 ns on each of 32
  (§15). Two process-wide modes change every count's cost: once any node has been scoped
  (`ANY_SCOPED`), no last-anchor fall skips its sweep; while any node support let go of still lives
  (`LET_GO`), every rise from zero takes the sweep lock and walks.
- **Without it.** Support has no roots: nothing tells what outside lithia holds the graph.

#### Capture mode, writer edges and leases

- **Rule.** §4.2: "a body, or an async source block, captures a clone of everything it references. The
  clones are internal handles (10.1), recorded with whether the body may write them." A writer edge runs
  from a node with a body to each node captured through a `SourceNode`, `Setter` or `DerivedNode`,
  unless the capture is read-only; field paths classify the handles of a value captured whole. A handle
  a `move` block took over is leased; when the block ends, "every leased handle still alive counts as
  an outside handle from then on, before the support that changes with it". Code: `expand/capture.rs`,
  `handles.rs:350–419`, and the macro's analysis in `crates/macro/src/captures.rs`.
- **Why.** "Counting captured handles as outside handles | Every effect would anchor its own parents,
  and nothing would ever be freed" (migration revision 12, §11). Writer edges: a writer keeps its
  targets' watchers alive (AJ); a reader keeps nothing alive (AK, AY). Captures through a `Vec`, `self`
  and generic helpers are internal (AP); a two-way binding of `move` bodies is freed once unanchored
  (AS). Leases: BP, AN; TLA+ finding 1 (the lease ended before its handles counted).
- **Cost.** A thread-local check on every handle clone; one recorded `NodeRef` per capture; a weak
  writer-list entry per target. Every creation of a node whose body may write takes the process-wide
  sweep lock to register (`add_writer`, `expand/create.rs:376–378`). The classification errs towards
  writes: a handle in a container, generic code or an unparsed macro "counts as possibly written", so its
  node's other watchers live as long as the body.
- **Without it.** Either every body anchors its parents and nothing is freed, or a living writer feeds
  watchers that were freed (AJ fails).

#### Run generations and creator order

- **Rule.** A node "created while a run is being polled, or by blocking work that a run started" is held
  by "that run's generation, whatever kind of node it is, plain source nodes included" (§10.1). The
  generation is released when the next run is decided with none in flight, when a superseded run has
  stopped, at every run start, and at disposal or the creator's freeing; each release drops its
  references and then sweeps once, before the step's spawns. Creator order (§7.2): a node its creator
  holds "does not start a run while the creator may still replace or keep it". A generation is a
  creation edge for support, not an anchor. Code: `graph/sched.rs` (`generation`, `take_generation`,
  `gated`, `decides`) and the release and gating points in `protocol/` (`lifecycle.rs`, `propagate.rs`,
  `work.rs`, `link.rs`).
- **Why.** A body's children live without a handle and are rebuilt on every run, "which is what
  `effect!(|a| effect!(|b| …))` reads as" (migration revision 12, §2): Cases A, AL, AM (nothing
  accumulates across reruns), AO, AQ, AR, BA, BC, BR, U. As an edge rather than an anchor, a creator and
  a child that may write the creator's input are freed together (AX); "generations as anchors" made
  "a cycle no sweep could break" (revision 12, §11).
- **Cost.** A creation takes its creator's scheduling lock to join the generation; a run start takes
  its creator's scheduling lock inside its own; one sweep per release. A rerun that creates 100 children
  and releases the last run's takes 282 µs; one creating 10 000 takes 30 ms (BENCHMARKS, current).
- **Without it.** Under v0.2.4's rule an unbound child is freed at once. Held by support instead, a
  rerun's children would pile up while their parents anchor. Without creator order an old child runs
  once more on the input that replaces it (revision 12 §6.5's residual, fixed by `53a15b1`).

#### Keyed nodes and the holdover

- **Rule.** §10.1, Keyed nodes: a release hands a generation's keyed nodes to the creator's holdover,
  which is let go "when a run of the creator ends and no follow-up run takes over from it". A keyed
  creation reclaims a node made "at the same site with an equal key of the same type (3.2), is of the
  same kind and value type, has the same shape (`batches`, `resilience` and `disposed`, Case BN) and the
  same parents as a set, and is not a ghost (Case BF)"; probes compare its captures (§4.7) to keep it,
  refresh it or replace it. Code: `expand/keyed.rs`, `expand/create.rs:67–147`,
  `crates/macro/src/node/keyed.rs`.
- **Why.** Identity across reruns, opt in. Automatic identity was "Dropped by Lily: a body's children
  being rebuilt on every run is what `effect!(|a| effect!(|b| …))` reads as. Opt-in reuse is a roadmap
  item (14)" (revision 12, §11); keys came in v0.3.1 (`99537ca`, `e545fdf`). Cases BD–BK, BN, and BI (a
  superseded creator's keyed nodes wait for its follow-up run).
- **Cost.** A rerun over 100 rows with one changed costs 69–72 µs keyed against 331–345 µs rebuilt;
  with every row changed, 421 µs keyed (BENCHMARKS, current). Candidates are found under the creator's
  scheduling lock and keys compared after it.
- **Without it.** Rows lose their nodes, and the state in them, on every rerun.

#### Support

- **Rule.** §10.1: "Support flows along three kinds of edge: from a parent to each of its children; from
  a run's node to each node in its generation or its holdover, until that holder lets go of it; from a
  node with a body to each node it captured through a `SourceNode`, `Setter` or `DerivedNode` handle,
  unless that capture is read-only (4.2), whether or not a run actually writes it." A node is supported
  when an anchor reaches it; "Support is the least fixpoint of this rule, so a cycle that no anchor
  reaches supports nothing." Support holds a top-level node with parents by a self-reference from its
  creation until a sweep finds it unsupported.
- **Why.** The motivating example: `node!(|parent| println!(…))` runs for as long as `parent` can
  change, with no handle and no declaration (AI). Support flows only downstream, so nothing a body writes
  extends its own life (J, AK); a writer keeps its targets' watchers alive (AJ); write cycles live while
  anchored and go once not (AS, AX); per-request memos on long-lived state live as long as that state
  (AT); an effect on nothing held is freed before its first run, with a warning (AU); support returns
  through a handle a body sends out (AV); both kinds of source behave alike (BC).
- **Cost.** A node held by support takes 0.95 µs to create against 0.92 µs bound (BENCHMARKS, current).
  The self-reference, writer list, creator link, lease slot and mark sit in each node's header; by field
  types, the lifetime state of a node (header `Lifetime`, `KeyedState`, targets, creator, and the
  generation, keyed set, holdover and gated list in `Sched`) comes to about 330 of the record's 984–1 000
  bytes. That is an estimate, not a measurement.
- **Without it.** v0.2.5's rule: the effect of Case AI stops at once. Self-support is its own cost: a
  node whose value or captured `Arc` holds a handle upstream supports itself until scoped or disposed
  (AW).

#### Sweeps and the sweep lock

- **Rule.** §10.1, Sweeps. Every operation that drops references runs in a thread-local operation
  context (`lifetime/op.rs`): it drops them, collecting starting points, then sweeps once from all of
  them, and repeats with what those sweeps let go of. A sweep checks each starting point by "an exact
  search backward to an anchor, which trusts nothing and gives up after 64 nodes"; from those that lost
  support or gave up it walks downstream to anchors and computes the least fixpoint over that region,
  trusting nodes support holds at its border; it lets go of what it found unsupported. An anchor's
  return, or a new writer, walks downstream and holds again what support let go of that still lives.
  Answers live in a mark on each node, not in maps (`0a0eb28`). §11.4, step 1: "One sweep lock
  serializes sweeps, the rises of anchor counts from zero that meet a sweep or a node support let go
  of, and writers' registration (10.1); other rises and falls take no lock." Code:
  `lifetime/support.rs` (636 lines), `op.rs` (155), `sweep_lock.rs` (242, most of it lock variants for
  the scaling benchmark).
- **Why.** Support is exact: let go only of what no anchor reaches, and of everything once lithia is
  idle (`LetGoSound`, `NoLeak`, `SupportHolds` in `Lifetimes.tla`). The operation context makes "a
  release therefore sweeps once" and keeps freeing from recursing. The start check keeps temporary
  anchors cheap: an internal `Accessor` was declined because "the sweep's check of its starting points
  already keeps the helper idiom cheap" (revision 12, §11). Re-holding: BQ, and TLA+ findings 2–5 (a
  rise walking too late, a sweep missing a rise, a walk stopping at its start, a new writer holding
  nothing). One lock: the border's trust "relies on sweeps never overlapping" (`locking.md`, approach 5).
- **Cost.** Building and dropping a 1 000-node chain (`create`) spends 78.9% of its 49.7 M instructions
  in lifetime and support, `Search::supported` alone 17.2 M, with 31.6 allocations per node, half of
  them the search's lists (rc.3 profile, hotspots): each step drops the previous handle, and the start
  check gives up 64 nodes short of the chain's anchor. Building and dropping a 129-node store
  (`store-create`) spends 34.8% there; cases that create nothing 1.0–2.8%. Letting go of 10 000
  handle-less watchers of a hub takes 25 ms, 15–55 ms over three runs (BENCHMARKS, current). On a
  16-core desktop, 32 threads each sweeping 2 000 effects "spend 24 of 29 ms waiting for each other"
  (`docs/known_bugs.md`). A sweep runs on whichever thread drops the last reference, a tokio worker
  included, and its work grows with the region it walks; bounded teardown (rc.3 O2) is deferred.
- **Since BASE, on the rc.3 round only.** `creation-sweeps` (`6e11dfc`) lets the start check trust
  nodes support holds while no writer edge exists in the process (`ANY_WRITER`): `create` falls 61% in
  instructions and from 6.50 to 2.20 ms. Its write-up notes "one writer anywhere turns the trust off for
  good", and lita's graphs will have writers.
- **Without it.** Support must be decided some other way: counted support with tracing only for cycles
  (`freeing.md`, approach 7, "high, model first"), or ownership that needs no reachability.

#### `.scoped()`

- **Rule.** §10.2: from the call on, "the node lives by its handles, children and captures alone:
  support, any run's generation and any holdover let go of it at once"; "support from upstream stops at
  it"; "what depends on it needs it: while it has no outside handles, a node that depends on it,
  directly or through nodes that have none either, is not supported"; "scoping marks the node for every
  holder and cannot be undone". Code: `support.rs` `scope` and `Search::blocked`, about 90 lines.
- **Why.** Stopping a top-level node early without ghosts: per-request memos (AT), effects owned by a
  struct field (BB), selector memos that would hold themselves (AW), and children kept by their run's
  value (BA). Chosen over "Only `lithia::dispose`, wrapped in a guard, to stop early | Every server writes
  the guard, and other handles become ghosts. Lily chose `.scoped()`." (revision 12, §11).
- **Cost.** Scoping sets `ANY_SCOPED` for the life of the process: from then on no last-anchor fall
  skips its sweep, and every search also asks whether a scoped node blocks the node. A library that
  scopes a handle it was given changes the node for every holder.
- **Without it.** A memo per request on long-lived state runs until disposed, and disposal makes ghosts
  of other handles.

#### Disposal and ghosts

- **Rule.** §10.4: `lithia::dispose(&node)` "frees the node and every descendant that has no live
  parent outside the freed branch, regardless of outstanding handles." Each freed node becomes a ghost
  under its write lock, then is torn down: entries and run settled, subscriber lists left, streams ended,
  payload released, generation, keyed set and holdover released, support dropped, all in one operation
  whose sweeps follow. §10.5: the `disposed` option says what readers and children see (`FAIL`: reads
  panic, children see a failed parent, value dropped at disposal; `MASK`: last value, ready parent; `PEND`:
  last value, parent pending forever; both kept until the last handle drops). A node created with only
  ghosts for parents is disposed at once. Code: `lifetime/dispose.rs` (140), `teardown.rs` (45, shared
  with freeing), `protocol::retire`.
- **Why.** The one way to stop a node that something holds. Cases F, AC (survivors rerun), AD (`MASK`
  and `PEND` fail no child), AR (a body disposed while it runs creates nothing that runs), BO (new
  children of ghosts), Y (streams end).
- **Cost.** Not benchmarked. A disposal collects every descendant in a `BTreeMap` and its freed ids in a
  `BTreeSet`, takes each freed node's write lock and scheduling lock, and then sweeps.
- **Without it.** No stop for a node held elsewhere; the `disposed` option and resilience against a
  vanished parent have nothing to act on.

#### Deferred drops and the drop threads

- **Rule.** §10.3: "Drops never run inside the scheduling protocol (11.4)." Replaced and discarded
  values and freed nodes' values, bodies, comparators, keys and inputs go to "lithia's drop threads
  under `catch_unwind`, inside the node's runtime context, so a `Drop` may spawn tasks, block or write
  nodes", except values with no drop glue and strings and byte buffers, which drop inline. A step's drops
  are gathered into parcels of at most 64 per runtime. One drop thread to start; another joins "when the
  queue has gone 10 ms with no parcel taken, or holds more than four parcels per thread, up to 64".
  Code: `lifetime/drops.rs` (376).
- **Why.** The rule is in the first spec, v0.2.4 (`633ad54`), on tokio's blocking pool; lithia's own
  threads replaced the pool in `2867390`, since "one drop of a hub of 2 000 effects made 45 000 futex
  calls, and makes 11 now" (CHANGELOG 1.0.0). A `Drop` may write nodes, block or panic, and none of that
  may happen under a scheduling lock, the sweep lock or a teardown. Case AN (a freed node wakes its run,
  which drops its future and captures); edge test `a_drop_that_blocks_holds_up_no_later_drop`.
- **Cost.** One to 64 threads plus a watcher thread, and a box per deferred payload (2 000 parcel
  allocations per `create` iteration of 1 000 nodes). Dropping 128 readers one at a time wakes a drop
  thread per node: `store-create` spends 24–31% of its CPU in the kernel with 290–407 thread switches per
  iteration, and the watcher grows the pool to five or six threads on two vCPUs (rc.3 profile, hotspots,
  `drop-wakes`). On the rc.3 round only, `drop-wakes` (`e1114b6`) lets a drop thread linger 1 ms through
  a burst: kernel time 1.4%, `store-create` 662 → 265 µs at one CPU. Since a body holds its captured
  handles, "a node held only by another node's body is therefore freed shortly after that body, not at
  the same instant" (§10.1): the drop threads also run the frees and sweeps those drops cascade into.
- **Without it.** A user `Drop` runs wherever the last reference goes: inside a sweep's caller, a
  protocol step or a teardown, where a write could deadlock and a panic could cut a step short.

#### Warnings

First-run (a node freed before its first run got under way: AN, AU), growth (support holds 1 000,
10 000, … nodes from one site: AT, AW) and unread memo (AT) name the site and the fix (§12). They make
the costs of support visible, not cheaper; the growth count is an atomic per site, changed at each hold
and let-go.

### 1.3 Host-nodes and sub-nodes today

Hosting is not holding. §3.7: "Hosting is not depending: a sub-node is not a child of its host-node,
nor the host-node a parent of its sub-nodes".

- **Outputs** live in their host-node's record. "An output is a node to whoever uses it: … a handle that
  keeps its host-node alive", and "Disposing, reflowing or scoping an output acts on its host-node, so
  on every output of it" (rule 1). An output handle is a reference to the host-node and its output's cell
  (`place.rs`, `Place::Output`), so outputs go with the host-node's record.
- **Fields** are nodes of their own. A node of fields expands to one `node!` per field and a host-node
  that is a plain `SourceNode<()>` holding the options (`crates/macro/src/node/hosted.rs:755–781`); the
  bundle holds the fields' handles. The host-node holds nothing of them: disposing or scoping the bundle
  acts on the host-node alone (`bundle.rs:229–260`). A derived field made outside any run is a top-level
  node, held by support while the earlier fields' handles in the bundle anchor it.
- **A body's creations.** A derived host-node's body is a run: what it creates joins its generation and
  is released at its next run, unless keyed (a host-node itself cannot be keyed yet, §4.6). A source
  host-node's synchronous body runs inside `node!` before the node exists (`expand/hosts.rs:94–135`), so
  what it creates belongs to the caller's run, or is top-level.

So a store built from fields today is many independent nodes kept together only by the bundle's
handles and by support between them; `store-create` measures building and dropping one.

### 1.4 Who does the work

The parts map onto a tracing collector's: anchors are its roots, the search and region walk its trace,
`Mark` its mark bits, the rise from zero under `SWEEPING` its barrier, one sweep lock its pause, and the
drop threads its finalizer threads. Unlike a collector, nothing runs in the background. A sweep runs at
the end of the operation that dropped the reference, on that thread, so a node is freed at the drop:
`live_nodes` is exact once a scope has settled, and `settled` and the first-run warning rely on it.
`locking.md` declined background sweeps (approach 4) because "nodes are freed later than their last
drop, which changes spec §10.1, what `live_nodes`, `settled` and the first-run warning see". lithia's own
threads run only the deferred drops and what they cascade.

### 1.5 Edges, and which can close a cycle

Every reference between nodes today, whether it holds, and where a cycle through it occurs. "Strong"
keeps the target alive; support's edges (§10.1) are listed apart, since they hold nothing themselves.

| Edge | From → to | Reference | Order §5.1 promises | Closes a reference cycle | Where |
| --- | --- | --- | --- | --- | --- |
| Parent | child → parent | strong, `Header::parents` | to a smaller id | with an edge back from the parent's side: a handle in a value or shared state | Case AF: a source's value holds its own subscriber |
| Subscriber | parent → child | weak, `Sched::subscribers` | | no | |
| Creation (generation) | creator → created | strong, `Sched::generation`; back-link `held_by` weak | to a larger id | with a parent, capture or value edge from the created node back to its creator or downstream of it | no case or test; the next run's release breaks it, so it lasts until the creator reruns |
| Holdover | creator → keyed node | strong, `Sched::keyed` and `holdover` | to a larger id | as the generation | none |
| Writer, target | writer ↔ target | weak both ways, `targets` and `writers` | none | no | |
| Captured handle | body → captured node | strong: an internal handle in `Node::body`, or in an async body's shared captures | none; the node exists at creation, but a keyed refresh replaces the captures with the new creation's | with a value or shared slot that holds the capturing node | Case W: `me`'s value holds `node`, whose body captures `me`; broken by hand with `me.set(None)` |
| Handle in a value | a node's value or output → any node | strong | none | with any edge back | Cases AF, W |
| Handle in shared state | a captured `Arc` or `Mutex`, a spawned task, a channel, a static, a comparator closure → any node | strong | none | with any edge back | Case AW's captured `Arc` holds the effect's parent, upstream only: no reference cycle |
| Lease | a block's lease → nodes it took over | strong until the block ends (`Lease::held`) | none; the nodes exist at creation | only with a value or shared slot | none |
| Kept inputs | a keyed node → an `Arc` or value it compares against | strong (`ArcProbe`, `EqProbe`; a handle keeps only its id) | as captures | as captures | none |
| Output | output handle → host-node | strong, `Place::Output` | | with an output value that holds the output's reader (AF's shape) | none |
| Support's self-reference | node → itself | strong, `Lifetime::support` | | always, by design | every top-level node with parents, until a sweep, `.scoped()` or `dispose` |
| Run task, `changes()` stream, gated list, `settled`'s list | → node | weak | | no | |

What §5.1 does and does not rule out. "A node is identified by its `NodeId`, a process-unique number
larger than its parents' and its creator's. Ids promise no other order". So a cycle of parent edges
alone, or of creation and holdover edges alone, is impossible: each moves the id one way. Nothing
rules out a cycle mixing the two directions (a created node that depends on its creator, or on a node
downstream of it), and §5.1 says nothing about captures, values, shared state, leases or kept inputs.
(The engine takes ids from one counter at creation, `graph/ids.rs:175`, so in practice they follow
creation; the spec does not promise it.)

Why lithia's own edges still close no cycle: a body can name only its parents and its captures, which
exist before its node and so cannot depend on it, and the nodes it creates from those. A handle to the
creator, or to anything downstream of it, reaches a body only through a handle stored after creation:
a value, a captured `Arc`, a task, a channel, a static. So every reference cycle runs through such a
handle. Reference counting alone, each node freed by its own count, would leak exactly those: Case
AF's shape, which leaks today too ("a leak that only `lithia::test::live_nodes` catches", §10.1, and one
of the mistakes §1's Loud Failures lists as undetectable); Case W's, broken by hand; and a creator whose
child reaches it through such a handle, which today lasts until the creator's next run.

The cycles lithia handles today are in the support graph instead, along parent, creation and writer
edges and anchors: write cycles (C, AS), a creator and a child that may write its input (AX), both freed
by the least fixpoint once unanchored; and self-support (AW), where a handle in a node's own value or
captured `Arc` anchors its parent, which supports it. Self-support is a leak support makes: under plain
reference counting AW's nodes go with their handles. What plain reference counting does not do is keep
a node without a handle alive: AI's effect, AJ's watcher and AS's binding would go at once, as under
v0.2.5. That is what generations and support are for, and what the round's first question asks a scope
to do instead.

Where lifetimes rely on id order today: disposal decides descendants "in `NodeId` order, which is
topological, so a node's parents are decided before it is" (§10.4, `lifetime/dispose.rs`); a creation
and a run start take the creator's scheduling lock inside their own, acyclic because "creators and
parents have smaller `NodeId`s than the node" (§11.4, step 1); a keyed reclaim needs the same parents so
that "`NodeId` order stays topological" (§10.1); and `Lifetimes.tla` numbers nodes so that "parents have
smaller ids than their children". Sweeps follow edges; id order only fixes the order in which they
visit a node's children.

## 2. How it got here

### 2.1 Timeline

| Date | Commit | Change | Why |
| --- | --- | --- | --- |
| 2026-11-08 | `633ad54` | Spec v0.2.4: plain reference counting, no owner hierarchy; nested effects kept by storing them in a value; drops off the protocol on `spawn_blocking`; `#[must_use]` on `DerivedNode` | the first design |
| 2026-11-08 | `ad13803` | Ownership migration revision 4: run generations, an implicit `Owner` per lithia task, explicit `Owner` with `run` and `scope`, `lithia::unowned` | "an effect nobody binds stops at once" |
| 2026-11-09 | `3ff7902` | Revision 10: owners replaced by directed support | §2.2 below |
| 2026-11-09/11 | `6ac8104`, `551fd7b` | v0.3.0: generations, support, sweeps under one lock, capture mode, read-only captures, field paths, `.scoped()`, Cases AI–BC; revision 12 | nine review rounds |
| 2026-11-17 | `99537ca`, `e545fdf` | v0.3.1: keyed nodes and the holdover, Cases BD–BK | opt-in reuse; 100 unchanged rows 2.73 ms rebuilt against 78 µs keyed |
| 2026-11-18 | `22d73c0` | Leases for moved handles; an anchor's return holds again | v0.3.0 residuals: moved handles uncounted, "letting go is final" |
| 2026-11-18 | `53a15b1` | Creator order | an old child ran once more on new input |
| 2026-11-20 | `bfcb8a1` | Drops gathered per step, one blocking task per runtime | performance |
| 2026-11-21 | `5446968` | `Lifetimes.tla`; five faults fixed | the model (finding list in `docs/tla/README.md`) |
| 2026-11-24 | `ce65c55` | A sweep trusts held nodes outside its region to be unblocked | quadratic chains beside a scoped node |
| 2026-11-28 | `7c26b43` | Rises and falls that change nothing take no lock (`locking.md`, approach 1) | last-handle drop 91 µs at 32 threads |
| 2026-11-28 | `0a0eb28`, `3546be8` | Marks instead of maps; shared counts once per sweep | lock hold halved |
| 2026-11-28 | `2867390` | lithia's own drop threads | the blocking pool woke per parcel |
| 2026-11-28 | `323fb26` | `freeing.md`: twelve approaches, among them regions per generation and counted support | §2.4 below |
| 2026-12-03 | `277fabb` | "lithia takes no usage constraints"; lithion concluded | §2.5 below |
| 2026-12-05 | `6e11dfc`, `e1114b6` | On the rc.3 round, not in `BASE`: the start check trusts held nodes while no writer exists; drop threads linger through bursts | `create` 79% support; `store-create` a third in the kernel |

The migration's text is gone from the tree (`b81b694` removed it); its last revision is at `551fd7b`,
`docs/design/v0.3.0-ownership-migration.md`.

### 2.2 Owners and scopes in the ownership migration

Revisions 1–4 (2026-11-08) gave every node with a body an owner: "The innermost owner on the creating
thread: 1. An `Owner` entered with `owner.run(…)`, or polled through `owner.scope(…)` (4.5). 2. The run
being polled: the node's current generation. 3. The implicit `Owner` of a lithia task … 4. None: a plain
tokio task, a thread, rayon, `Drop` code that lithia runs, or `lithia::unowned(…)` (4.5)." An explicit
`Owner` released its nodes when "its last clone is dropped" (revision 4, §4.2–4.3). The run's generation
survived; the rest did not. Revision 12, §11, declines "Revisions 2–4: task roots plus an explicit
`Owner` (or `Root`) and `lithia::unowned`" for:

> Explicit declarations, and the motivating example stayed dead under a plain `#[tokio::main]`.

and revision 12, §2, sets:

> No explicit declarations and no process-wide owner. Outside any run, the graph is the implicit root: a
> node lives while the graph can still drive it.

Revision 4 had listed what owners left: "Lifetime depends on where code runs | … | Residual: a library
function's nodes live as long as its caller's owner", and "Long-lived tasks accumulate nodes: loops in
`main`, memo caches, Case I's `counter()` called in a loop". When `.scoped()` was proposed, the
simplification review "counts it as an explicit lifetime declaration, which you ruled out for roots"
(revision 10, Q1); the maintainer adopted it as one per-node opt-in, with no owner and no type.

### 2.3 What else the migration declined

From revision 12, §11, the rows that bear on ownership:

| Alternative | Why not |
| --- | --- |
| A process-wide owner | "Rejected by Lily: it would hold every top-level node for the life of the process." |
| An owner that stops its nodes whatever handles exist | "Handles kept in a registry or field become ghosts without any error." |
| Owners that free values too (Solid); owner-managed `Copy` handles (Leptos, Dioxus); compile-time owners | "Ghosts under kept handles; reads lose their lock-free load; async bodies must be `'static`." |
| Revision 5: undirected graphs merged through parents and captures | "A node's lifetime depended on unrelated nodes: one counter write or one read of global state merged graphs for good, and per-row children made graphs hold themselves." |
| Revision 6: generations as anchors | "A child that may write its creator's input kept its creator alive, and the creator kept the child: a cycle no sweep could break." |
| Revision 1: only nodes whose value is `()` are owned | "A trailing semicolon decides lifetime, and a generic `fn map<K>` flips behaviour at `K = ()`. A value's type may decide a warning, never a lifetime." |

Revision 4 adds: "Compile-time owners tied to a Rust lifetime | Async bodies must be `'static`, so the
scope cannot extend into them."

### 2.4 Regions per generation

`freeing.md` (`323fb26`, 2026-11-28), approach 6:

> **A region per generation.** The nodes one run creates are released together when its creator runs
> again (spec §10.1, Generations), which is what regions are for: everything in a region is freed at
> once, in constant time [8]. Counting the references into each region keeps that safe when a member
> escapes, by deleting a region only once nothing points into it [9]. Leptos ties its signals' lives to
> an ownership tree over an arena [10]; lithia has no owner hierarchy, but generations are one in all
> but name.

Rated "medium" risk, "Changes behaviour: no", and planned only "If the allocator dominates on Windows";
not taken up. Approach 7, counted support traced only for cycles, is the plan's choice for sweeps on
many threads, "modelled in `Lifetimes.tla` first"; not started.

### 2.5 Scopes as a constraint

lithion designed `cell!` for lithia: "D3 | A cell is a scope. What it creates, including the cells made
in its body, belongs to it and goes when it goes; only its body and outputs are lithia nodes. A cell
made in a body needs no key, and an edit or a reordered loop never moves one cell's state to another.
| Settled". It rested on D4, a body that uses only its inputs, outputs, items and plain constants,
enforced as a nested function item, and on handles "tied to their run by a lifetime, as
`std::thread::scope` ties its threads" (lithion design spec v0.0.1, §4). With those, "The region goes
when the cell does, in one step, with no reference counts or sweeps inside it."

The maintainer concluded lithion on 2026-12-03 (lithion spec, "Where the decisions go", `9f5aa04` on
`lilybw/lithion`):

> lithia's `node!` takes no constraints, now or as a separate `cell!` or `pure!` in lithia: lithia's
> purpose is flexibility and ease of use, and constraints in an established API are a bad idea. The
> optimizing constraints can only be introduced in lita, and `process!` is the right place for them.

D3 went to lita's `process!`: "A constraint, and constraints go only in lita." lithia's spec says the
same (`277fabb`), §16: "lithia is the general-purpose core and takes no usage constraints, in `node!` or
in a macro beside it; a variant can impose what the core cannot, such as borrowing scopes (1)"; and the
CHANGELOG row, found by "maintainer": "lithia takes no usage constraints: lita carries its own in
`process!`, built on `node!`, and lithion's design concluded without a crate."

The principle it applies, §1: "**Usage Limitations:** hard restrictions on API usage are acceptable only
where they prevent leaks, deadlocks or wrong results, or in favour of separation of concerns, such as a
read-only view." And: "what only a restricted domain could make stricter, such as borrowing scopes,
belongs in a variant built on it".

So scopes were declined twice, for two reasons: as declared owners, because lifetimes were to need no
declaration (2026-11-09); as a scope that owns its body's creations, because what makes such a scope
safe and cheap (a closed body, nothing escaping) is a constraint, and `node!` takes none (2026-12-03).

### 2.6 What lita needs from lithia's lifetimes

The maintainer describes lita as "Domain-agnostic, hardware-accelerated signal processing through
Slang shader-fusion, facilitated by a descriptor-graph upon lithia's signal engine", aiming to be
effectively real-time. Its spec (`lilybw/lita`, v0.0.1 at `a629c1c`, 2026-12-03):

- **Its own scopes.** "D14 | A process is a scope, and a process made in its body needs no key. Its
  scope also holds lita's state for it: its recorded expressions, feedback, Scan and GPU state." "D15 |
  process! carries the optimizing constraints that lithia's node! does not take." `process!` "carries
  them for keyless nesting and one-step freeing". Proposed (P23): "A process made in a body is part of
  its creator, not a lithia node", so lithia's generations and sweeps never see it.
- **lithia's rules elsewhere.** "Propagation, pending, supersession and lifetimes follow lithia's rules
  wherever the control plane allows; inside a process, its scope decides lifetimes (D14, D15)." Top-level
  processes, and processes made by plain lithia bodies, are lithia nodes; for the latter lita wants to
  require lithia's `key`, which needs `lithia::in_run()` (lilybw/lithia#6). Teardown "follows lifetimes".
- **The drop threads.** A process's scope lives in its body, so it goes when lithia drops the body, on a
  drop thread inside the node's runtime; lithion's hooks note lists a teardown hook as not needed for
  that reason, adding that "A `Drop` that blocks holds up the drop queue for about 10 ms, so a scope only
  enqueues slow frees, such as lita's GPU frees."
- **Bounded work.** lita aims to be "Effectively real-time": "Consistency counts as much as speed: a rule
  that makes evaluation time unpredictable, or costs data-plane throughput, is revisited rather than
  accepted." Its live-audio benchmark measures against a 256-sample block's 5.3 ms at 48 kHz. Today a
  sweep's work grows with the region it walks (a 10 000-watcher hub: 15–55 ms) and lands on the thread
  that drops the last reference or releases a generation; sweeps on different threads wait for one
  lock; a creation that registers writers takes that lock. rc.3's O1 entry names lita: "every graph edit
  and planner rebuild creates nodes."

## 3. Where the cost and the complexity sit

### 3.1 By mechanism

Lines are of the engine (14 316 lines in `crates/lithia/src`) unless a macro file is named. TLA+
mutations are `.github/scripts/tla_mutations.py`'s, engine mutations `mutations.py`'s.

| Mechanism | Code (lines) | TLA+ models, properties | Kept mutations | Known bugs | Measured cost |
| --- | --- | --- | --- | --- | --- |
| Anchors, capture mode, writer edges, leases | `handles.rs` 105, `expand/capture.rs` 232; macro `captures.rs` 1 224, shared with capture | Lifetimes `MCReturn`, `MCFastRise`: `CountsExact`, `LetGoSound` | R1; L6, L7, L10, L15 | by design: self-support, classification by name (§1) | clone+drop 21 ns (`Arc` 11 ns); helper drop 0.42 µs; 26 ns at 32 threads |
| Support and sweeps, operation context, sweep lock | `lifetime/support.rs` 636, `op.rs` 155, `sweep_lock.rs` 242 | all 16 Lifetimes models, 929 051 states: `LetGoSound`, `NoLeak`, `SupportHolds`, `Terminates` | S2, S3, M1, R2, R3; L8, L11, L13, L16 | one process-wide lock (24 of 29 ms waiting at 32 threads); surviving mutants in sweeps deferred to an operation's end | `create` 78.9% of instructions, 31.6 allocations per node; hub of 10 000: 15–55 ms; other cases 1.0–2.8% |
| `.scoped()` | in `support.rs`, about 90 | `MCScoped`, `MCScopedFast`: `SupportHolds`, `NoLeak` | S1, R4; L9, L12 | none | not measured alone; turns off the skipped fall for the process |
| Generations, creator order | `graph/sched.rs` and four `protocol/` files, about 150 (estimate) | `MCGeneration`(`Fast`): `RefsHeld`, `GenerationsExact`; Scheduling `MCCreator`, `MCCreatorFramed`, `MCCreateRun`: `CreatorFirst`, `SeededFirst` | L14, L17, S10, S14 | surviving mutants in creator gating's resume paths; overlapping generations by design | 100 children rebuilt 282 µs per rerun; 10 000 in 30 ms |
| Keyed nodes, holdover | `expand/keyed.rs` 571, `expand/create.rs` 81; macro `node/keyed.rs` 129 | `MCKeyed`(`Fast`): `NoLeak`; Scheduling `MCKeyedRerun`, `MCCutKeyed`: `CreatorFirst`, `RefreshRan` | L4, L18, S17, S18 | an equivalent mutant (kept inputs dropped inline) | 100 rows, one changed: 69–72 µs (331–345 rebuilt); all changed 421 µs |
| Disposal, ghosts | `lifetime/dispose.rs` 140, `teardown.rs` 45 | `MCDisposal`, `MCLateChild` (`Fast`): `GhostsReleased`, `OrphansDisposed`; Scheduling `MCDispose`, `MCOutputsFail`: `GhostsRetired`, `SurvivorsRerun`, `OutputsFail` | K2, W7; L1–L3, L5, L19, L20, S6 | surviving mutants in children linked during a disposal | not benchmarked |
| Freeing, deferred drops | `graph/node.rs` 55, `lifetime/drops.rs` 376 | not modelled; loom builds drop inline | K3, D1, D2, Q3 | undetected mutants: drops grouped by runtime, parents released without the worklist | `store-create`: 24–31% of CPU in the kernel, 290–407 switches per iteration |

Together `lifetime/` is 1 605 lines; with keyed creation, capture mode, the handle count, `Node::drop`
and the protocol's release points, about 2 800, a fifth of the engine. The checks are as large:
`Lifetimes.tla` (598 lines, 16 models), the lifetime parts of `Scheduling.tla`, 29 of the 69 loom models
(`lifetime.rs`, `creation.rs`, `keyed.rs`, two in `wakes.rs`, Case J's), 73 edge tests (`edge/lifetime.rs`,
`support.rs`, `keyed.rs`, `capture.rs`), 20 Lifetimes and 5 Scheduling TLA+ mutations, and 14 engine
mutations.

The cost concentrates in two places. Sweeps are most of the cost of creating and dropping many
handle-less nodes, and their lock is what remains on many cores. Drop threads are most of the cost of
dropping many nodes one at a time. A write that creates nothing pays 1–3%. The complexity concentrates
in support: the least fixpoint, the trusted border, rises racing sweeps, re-holding walks, and three
process-wide modes (`ANY_SCOPED`, `LET_GO`, and on the rc.3 round `ANY_WRITER`) whose setting anywhere
changes every node's path.

### 3.2 What a reader must learn to predict when a node goes

§10 is 5 798 of the spec's 34 390 words; §4.2's capture rules add 1 535 and §4.7's keyed creation 353.
§2's table of lifetime terms has 22 entries. To tell when a given node goes, a reader must know:

1. **Where it was created.** In a run's poll or blocking work a run started (generation), anywhere else
   (top-level), or under a closed or freed creator (no holder). The same helper function behaves
   differently called from `main` and from a body.
2. **Its kind and parents.** Plain source, async source or derived; with parents or not. Plain sources
   and async source blocks have no support at the top level.
3. **Its key.** Whether its creator's next run reclaims it (site, key, kind, value type, shape, parent
   set, not a ghost), refreshes it, or lets it go when that run ends.
4. **Its anchors.** Which handles are outside: not clones made in capture mode, but `.accessor()` on a
   captured handle, a leased handle once its block ends, and handles inside an `Arc`; whether an
   `Accessor`'s node is a plain source, "which its type does not show"; whether it is a ghost.
5. **Its support edges.** Parents, its creator's generation or holdover, and writer edges, which depend
   on how each body that captures it uses it: read-only uses, field paths, containers, macros.
6. **The fixpoint.** Cycles hold nothing; a value or captured `Arc` holding a handle upstream holds
   itself.
7. **Scoping anywhere.** Whether any code, anywhere, scoped it or a node it depends on.
8. **Disposal.** Whether it or an ancestor was disposed, and what its `disposed` option shows.
9. **Timing.** Sweeps at the end of the operation; values and bodies later, on a drop thread or on the
   thread of a `Ref` that still holds the value; a node held only by a body after that body's drop.
10. **Replaced values.** Effects held in a replaced value live until the old value drops, so old and new
    react together meanwhile (§10.2, overlapping generations).

Items 1, 4, 5 and 7 are not visible where the node is created. The growth, unread-memo and first-run
warnings and `lithia::test::live_nodes` exist because these answers are hard to see.

## 4. What a replacement must keep

What the spec, its decisions and its checks hold lithia to today; a replacement that drops one needs
the maintainer's decision. For this round the maintainer adds (2026-12-05): lithia's nodes form a messy
graph, not a tree, and nothing may assume or enforce a topological order, which is lita's `process!` to
impose; her lead is clear, consistent reference counting, each node freed individually. §1.5 lists the
places lifetimes rely on id order today, and the cycles plain reference counting would leak.

- **No declaration for an effect to live.** §1, Goals: "Lifetime without declarations: reference
  counting, plus run generations and support, so a node with a body lives while something outside
  lithia can still make it run; no owner hierarchy (10)." Case AI, under `#[lithia::main]` and under a
  runtime lithia did not start.
- **No constraint on `node!`.** The decision of 2026-12-03 (§2.5): a scope that needs a closed body
  belongs in lita's `process!`.
- **No lifetime by type.** "A value's type may decide a warning, never a lifetime"; the line is drawn
  by syntax (§10.1).
- **Handles never dangle.** Letting go never stops a node or makes a ghost; only `dispose` does (§10.1).
  Owners that stop their nodes whatever handles exist were declined for making ghosts silently (§2.3).
- **What support decides.** A writer keeps its targets' watchers alive (AJ); a reader keeps nothing
  alive (AK); write cycles and creator–child cycles go once unanchored (AS, AX); both kinds of source
  behave alike (BC); an `Accessor` to a plain source anchors nothing (AZ).
- **What generations and keys decide.** Children rebuilt on every run unless keyed, nothing piling up
  across reruns (AL, AM); creator order (AO, BR); the reclaim conditions (BD–BK, BN, BI).
- **Drops off the protocol.** A `Drop` may block, spawn or write nodes, its panics are caught, and a
  blocked drop holds up no later drop for long (§10.3, mutation D1).
- **Freed at the drop.** Freeing never recurses (the 20 001-node chain), and a node is freed in the
  operation that drops its last reference, so `live_nodes`, `settled` and the first-run warning stay
  exact (`locking.md`, approach 4).
- **Rust's limits.** Handles are `Send + Sync` and move between threads with no hook to see them
  (`freeing.md`, approach 9); async bodies are `'static`, so no borrow-checked scope reaches into them
  (revision 4, §8); a read is a per-node operation with no owner lookup (revision 12, §11).
- **The checked properties.** `CountsExact`, `RefsHeld`, `LetGoSound`, `NoLeak`, `SupportHolds`,
  `GenerationsExact`, `GhostsReleased`, `OrphansDisposed` and `Terminates` in `Lifetimes.tla`;
  `CreatorFirst`, `SeededFirst`, `RefreshRan`, `GhostsRetired` and `SurvivorsRerun` in `Scheduling.tla`.
- **lita's needs.** Its scopes built on `node!` (D14, D15), its body's drop running lithia's way, and
  work per run that stays small and bounded.

## Sources

lithia, at `af703d4` unless dated:

- `docs/spec/LITHIA_design_spec_v1.0.0.md`: §1, §2, §3.7, §4.2, §4.7, §7.2, §10, §11.3, §11.4, §12,
  §13, §15, §16.
- `docs/design/v0.3.0-ownership-migration.md`: revision 4 at `ad13803`, revision 10 at `3ff7902`,
  revision 12 at `551fd7b`.
- Spec v0.2.4 at `633ad54` (`docs/spec/LITHIA_design_spec_v0.2.4.txt`), v0.2.5 at `bf9690c`.
- `docs/design/freeing.md`, `locking.md`, `cleanup.md`; `docs/known_bugs.md`; `docs/BENCHMARKS.md`;
  `docs/tla/README.md`, `docs/tla/Lifetimes.tla`, `docs/tla/models/counts.tsv`; `CHANGELOG.md`.
- `.github/scripts/mutations.py`, `.github/scripts/tla_mutations.py`.
- `origin/research/rc3-optimizations/main` at `d25a215`: `survey/hotspots.md`, `survey/profile.md`,
  `survey/profile/cloud/report.md`, `HYPOTHESES.md` (O1, O2, O18), `creation-sweeps/README.md`,
  `drop-wakes/README.md`, `record-size/README.md`.
- lita, `lilybw/lita` at `a629c1c` (2026-12-03): `docs/spec/LITA_design_spec_v0.0.1.md`, D14, D15, P23,
  §1, §11, §12, §15.
- lithion, `lilybw/lithion` at `9f5aa04` (2026-12-03): `docs/spec/LITHION_design_spec_v0.0.1.md` ("Where
  the decisions go", D3, D4, §4), `docs/design/research-lithia-hooks.md`.
