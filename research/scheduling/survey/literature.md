<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Literature survey: scheduling change propagation cheaply

Phase 1 of the scheduling research ([PROTOCOL.md](../PROTOCOL.md)): what has been learned since
2018, and the older work it rests on, about propagating a change cheaply, and what lithia could
borrow. Surveyed on 2026-11-30 against spec v1.0.0 at `BASE`. Every claim links its source; sources
that could not be read are listed at the end. The candidate hypotheses (L1–L8) follow the template
in [HYPOTHESES.md](../HYPOTHESES.md).

## What lithia must keep, and where its time goes

What the spec promises ([spec](../../../docs/spec/LITHIA_design_spec_v1.0.0.md)):

- **Glitch-free within an epoch:** a join waits for every parent the epoch reached, so synchronous
  diamonds run once with consistent inputs (§7, §8 "Eventual consistency", Case B).
- **Concurrent writers from any thread:** each outside batch seeds its own epoch, epochs pipeline
  through shared nodes, and concurrent epochs are only eventually consistent; `batches = WHOLE`
  reads epochs whole (§7.1, §7.2, §8, §11.3, §11.4 step 3).
- **Async and generator bodies:** a run releases its children at its first `yield` or suspension;
  later items open child epochs (§7.1, §7.3, §8).
- **Bodies create nodes and write to other nodes mid-propagation,** with writer sets cutting
  attributed cycles (§7.1, §7.4, §11.4 step 7).
- **`flush()` waits for a write's effects** through atomic epoch counts (§11.3, §11.4 step 6).
- **One run per node,** with supersession and protected replacements (§7.3, §11.4).

How it keeps them: framing (§7.2, §11.4 step 2) walks the whole downstream region of a delivery
before releasing anything; at each node it takes the scheduling lock, opens an entry for the epoch
and clones the node's subscriber list and `Arc` (`frame_level` in
[`propagate.rs`](../../../crates/lithia/src/protocol/propagate.rs)). Each framed node is later
released once under its lock again (`release_children`), changed or not, so a node that settles
unchanged still releases its whole framed region.

What it costs (the plan for this survey, and [BENCHMARKS.md](../../../docs/BENCHMARKS.md)):

- About 8 000 instructions and 1–2 µs per node a write reaches, even with empty bodies.
- A write whose first reader keeps its value still costs about 1 µs per node below it. On the
  `spectra` machine, `avoidable` (100 nodes below the cut) takes 23.0 µs against 744 ns in Sycamore
  and 373 ns in Dioxus; the 100-node chain `deep` takes 66.7 µs against 5.73 µs in Sycamore
  ([spectra results](../../../docs/comparative/spectra/README.md)).
- Framing alone: 1.0 ms per write into a 1 000-wide fan-out, about 1 µs per framed node
  (BENCHMARKS.md, current figures).
- Synchronous work runs about twice as fast on 1 CPU as on 2: hand-offs between threads are costly.
  A run spawned as its own task costs about 4 µs, one on the fast path about 1.2 µs (§11.2, §15).
- Creating a node costs about 15 µs.
- Allocation is mostly done: 3.2 allocations per chain run after the v0.5.0 tuning (BENCHMARKS.md).

## 1. REScala after 2018

### MV-RP (OOPSLA 2018) and FrameSweep (Drechsler's thesis, 2019)

- **What it does.** Each update first *frames*: it places a placeholder on every node it may
  reevaluate, queued for that node's exclusive lock. It executes once it has placeholders on all
  affected nodes and its predecessors in the stored serialization graph (SSG) have started. A
  reevaluation runs when its placeholder is first on the node and, on completion, releases the node
  to the next transaction, which pipelines updates. Nodes keep version histories; dynamic edges are
  repaired by retrofitting
  ([preprint](https://www.st.informatik.tu-darmstadt.de/preprints/PREPRINT%20Thread-Safe%20Reactive%20Programming%20Camera-Ready.pdf),
  [DOI](https://doi.org/10.1145/3276477)). Drechsler's thesis generalises it to distributed graphs
  as FrameSweep; its local variant runs an update's tasks on the calling thread and guards the SSG
  with one global lock ([thesis](https://tuprints.ulb.tu-darmstadt.de/5228),
  [PDF](https://core.ac.uk/download/226765475.pdf)).
- **Cost.** The authors name three overheads: framing, searching version histories and recording
  SSG relations. On the philosophers benchmark at one thread, the global-lock baseline G-Lock does
  about 75 op/ms, about 6.5 µs per update; MV-RP is 25% slower (20% without the summing chain), the
  STM baseline 55%. To scale to near 16 threads the topology benchmarks needed about 160 µs of user
  computation per update, about 10 µs per node in chains and grids. The two-thread slowdown is put
  down to the serializability machinery and some lock contention; dynamic edges cost "negligible"
  (preprint §5; thesis ch. 8).
- **Guarantees.** Abort-free strict serializability between concurrent updates, glitch freedom,
  dynamic dependencies; no async bodies.
- **Lazy framing** (thesis §7.2) recurses only where an update places the first placeholder on a
  node; later updates' placeholders move on when the earlier one is removed. It saves placeholders
  and retrofitting walks, but "does not reduce the cost of framing traversals, but only shifts it
  onto the propagation phases" of earlier updates, and the thesis reports no measurements.
- **For lithia.** Even MV-RP needed about 10 µs of body per node to scale, the same crossover lithia
  shows. Making framing lazier only moves its cost; removing it needs another way for a join to know
  what is still coming (section 2). The local FrameSweep's run-on-the-calling-thread choice is the
  run-to-completion idea of L2.

### What the REScala line did next

- Distribution and fault tolerance: snapshots and recovery with CRDT-based eventual consistency
  ([ECOOP 2018](https://drops.dagstuhl.de/opus/volltexte/2018/9206)); a calculus combining change
  propagation, crash recovery and replication
  ([OOPSLA 2019](https://tuprints.ulb.tu-darmstadt.de/14554)); algebraic replicated data types and
  LoRe, verified local-first software
  ([ECOOP 2023, ARDTs](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECOOP.2023.14),
  [LoRe](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECOOP.2023.12)).
- The [repository](https://github.com/rescala-lang/REScala) now describes a `Reactives` module of
  "time-changing values in a transactional dataflow graph" beside RDTs, Replication and LoRe, and
  says nothing about schedulers. In REScala 0.35.1 the `default` API uses the `parrp` scheduler
  ([javadoc](https://javadoc.io/static/de.tu-darmstadt.stg/rescala_3/0.35.1/rescala/default$.html)),
  and `ParRP` extends `Levelbased` and `Twoversion` and offers `parrpWithBackoff`
  ([javadoc](https://javadoc.io/static/de.tu-darmstadt.stg/rescala_3/0.35.1/rescala/parrp/ParRP.html)):
  by its supertypes a level-ordered, two-version scheduler with a backoff option, not MV-RP.
- No independent evaluation of MV-RP's overhead turned up, nor any later publication changing its
  scheduler.
- **For lithia.** The shipped default of the library MV-RP came from orders by level. Nothing in the
  later work lowers framing's cost.

### SID-UP (2014) and QPROP (2019): glitch freedom without a framing walk

- **SID-UP.** Each node stores the set of source ids that reach it; an update carries the set of
  changed sources, and a node waits only for parents whose sets intersect it. Every reached node
  sends a pulse whether or not it changed. Turns are mutually exclusive, admitted by a coordinator
  with two messages; messages scale with the reachable set, against every node for Elm
  ([paper](https://aaxiyao1823.github.io/assets/pdf/papers/2014_Distributed_REScala_An_Update_Algorithm_for_Distributed_Reactive_Programming.pdf)).
- **QPROP.** An exploration phase teaches each node which sources reach it through which
  predecessor; values carry per-source clocks, and a node combines inputs whose clocks agree. No
  coordinator; eventual consistency; the check costs O(M^N) for N predecessors; 700 against 100
  requests per second over SID-UP in a fleet application
  ([Programming 2019](https://arxiv.org/abs/1902.00524)).
- **For lithia.** Precomputed reachability can replace the framing walk, but the unchanged pulses
  stay, so `avoidable` would improve only by the framing half. In lithia any node can become a seed
  mid-epoch (§7.1: new nodes, reflows, cut writers), and an exact set that wrongly expects a pulse
  deadlocks the join. A conservative order that is only slower when wrong is safer: heights (L1),
  refined by signatures (L5).

### The cost of consistency (Margara and Salvaneschi, DREAM)

- Defines FIFO, causal, single-source glitch freedom, complete glitch freedom and atomic
  consistency. In simulation, causal took 18.6 ms, single-source glitch freedom 20.6 ms, complete
  glitch freedom 33.8 ms, atomic 40.4 ms and SID-UP 41.1 ms; complete glitch freedom and atomic
  consistency need a lock manager
  ([paper](https://re.public.polimi.it/bitstream/11311/1059154/2/11311-1059154_Margara.pdf)).
- **For lithia.** Single-source glitch freedom, which is what lithia promises per epoch, costs
  little over causal order; ordering concurrent updates is what costs, and lithia already declined it
  (§11.4).

### Elm's concurrent FRP (2013), for contrast

Every event reaches every source node; the unaffected ones emit "no change", and every node waits
for all its inputs ([summary](https://blog.acolyer.org/2015/12/09/elm/),
[paper](https://elm-lang.org/assets/papers/concurrent-frp.pdf)). lithia's framing plus unchanged
releases is the same pattern confined to the downstream region.

## 2. Height-ordered propagation without a framing pass

### FrTime (2006)

Each signal's height exceeds its producers'; the engine processes nodes "in order of increasing
height" from a priority queue, which "guarantees the absence of glitches and redundant
computation", and adjusts heights when the graph changes
([paper](https://rd.springer.com/content/pdf/10.1007/11693024_20.pdf)). This is the origin of
height ordering in reactive engines.

### Jane Street Incremental

- **What it does.** Stabilization takes nodes from a recompute heap in height order. The heap is an
  array indexed by height of intrusive doubly linked lists: add and remove are O(1), and taking the
  minimum scans up from a lower bound
  ([recompute_heap.ml](https://ocaml.org/p/incremental/v0.17.0/doc/src/incremental/recompute_heap.ml.html)).
  A node's height exceeds its inputs'; a new edge that breaks this raises heights through an
  adjust-heights heap, which also detects cycles
  ([adjust_heights_heap.ml](https://ocaml.org/p/incremental/v0.17.0/doc/src/incremental/adjust_heights_heap.ml.html)).
- **History.** The first version marked everything downstream dirty and counted dirty inputs, which
  is lithia's framing and release counting, and handled cut-offs poorly. A timestamp version was 1.5
  to 4 times slower; heap-based versions were slow because "heaps are kind of expensive data
  structures"; version 6's never-decreasing pseudo-heights with an array of lists matched version 1,
  since even large graphs have only a few dozen to a few hundred heights. Removing closures later
  made applications about three times faster
  ([talk](https://www.janestreet.com/tech-talks/seven-implementations-of-incremental/),
  [transcript](https://gist.github.com/lotuc/66474ac6d4643c21e84cc8d5a36c305a)).
- **Cost.** O(1) per node that actually receives a change, and nothing below a node whose value
  did not change: "no cell is ever marked dirty unless one of its inputs actually change"
  ([How to recalculate a spreadsheet](https://lord.io/spreadsheets/)).
- **Guarantees.** Glitch-free, single-threaded.
- **For lithia.** The costly part of Incremental, height adjustment, does not arise: a node's
  dependencies are fixed when it is created and `NodeId` order is already topological (§7.2), and
  rewiring is only on the roadmap (§16). A height is `1 + max(parent heights)`, computed once (L1).

### Solid 2.0 (`@solidjs/signals` 2.0.4)

- **What it does.** Read from the published package
  ([npm, 2.0.4 of 2026-11-25](https://www.npmjs.com/package/@solidjs/signals),
  `dist/dev-shared.js`): a write runs `insertSubs`, which puts only the *direct* subscribers into a
  dirty heap bucketed by `_height` (`enqueueSub`, `insertIntoHeap`); `runHeap` walks the heights
  upward and recomputes each queued node, and a changed node queues its own subscribers in turn;
  `adjustHeight` fixes heights lazily when dependencies moved. A full downstream mark
  (`markHeap`/`markNode`, DIRTY and CHECK flags) runs only when a read has to pull mid-tick. Writes
  are batched and flushed asynchronously per microtask
  (the package's README).
- **History.** In 2022 Solid used the same colouring as Reactively, pushing updates into a queue
  first ([Milo, 2022](https://dev.to/modderme123/super-charging-fine-grained-reactive-performance-47ph)).
  Solid 2.0, whose signal model lithia follows (§1), moved to height order.
- **For lithia.** The engine lithia models itself on no longer walks the downstream region on a
  write (L1), and batches writes per microtask, which tokio can approximate (L8).

### Sycamore 0.9 (a comparison library)

On a write, a DFS over every dependent builds a reverse topological order; direct dependents are
marked dirty, nodes run in order only when dirty, and a node whose callback reports no change marks
no dependents. Nodes live in a `SlotMap` arena
([root.rs](https://docs.rs/crate/sycamore-reactive/0.9.4/source/src/root.rs)). The walk is
framing-like, yet `avoidable` costs Sycamore 744 ns for 100 nodes: a whole-region walk costs a few
nanoseconds per node when each step is a plain visit, against about 1 µs per node for lithia's
locked entries (L3).

## 3. Mark, then pull: the push–pull family

- **MobX (classic).** A change sends "stale" to observers, then "ready" with whether it changed; a
  derivation waits until it has a ready for every stale it received
  ([Weststrate](https://medium.com/@mweststrate/55995262a254)). This is lithia's framing and release
  counting, single-threaded. MobX has since become lazy, like Reactively
  ([Milo, 2022](https://dev.to/modderme123/super-charging-fine-grained-reactive-performance-47ph)).
- **Reactively (2022).** A changed node is coloured dirty and every node below it "check"; a read
  pulls, walking up to find a dirty source, and clears the checked nodes when none is found
  ([Milo, 2022](https://dev.to/modderme123/super-charging-fine-grained-reactive-performance-47ph)).
- **alien-signals 3.2.1.** `propagate` sets a pending flag on every node below a write in an
  iterative walk with an explicit stack over doubly linked `Link` records, stopping at flagged nodes
  and notifying watched effects; `checkDirty` pulls iteratively
  ([npm](https://www.npmjs.com/package/alien-signals), `esm/system.mjs`). Its author credits the
  speed to linked lists, no recursion, a fast path for linear chains and reuse of dependency links
  ([deep dive](https://gist.github.com/johnsoncodehk/59e79a0cfa5bb3421b5d166a08e42f30)). It is
  marked out in the framework list of a fork of the
  [js-reactivity-benchmark](https://github.com/johnsoncodehk/js-reactivity-benchmark), whose cases
  (avoidable propagation, deep, broad, diamond) match lithia's
  ([original](https://github.com/milomg/js-reactivity-benchmark)).
- **Preact Signals.** Per-signal versions plus a global version; dependency nodes sit in two linked
  lists and are reused across runs; a computed rechecks its dependencies' versions in order of use;
  a notified node does not forward a second notification
  ([Signal Boosting](https://preactjs.com/blog/signal-boosting/)).
- **Angular signals.** Dirty notifications go only to live consumers; consumers poll producers'
  versions before running, and an equal value does not bump a version
  ([README](https://github.com/angular/angular/blob/main/packages/core/primitives/signals/README.md)).
- **Leptos `reactive_graph`.** Clean, Check and Dirty states; an effect is marked once, queued once
  and runs once ([book](https://book.leptos.dev/appendix_reactive_graph.html)).
- **Cost.** The mark still visits everything below a write, like framing, but costs one flag write
  per node; the pull revisits upstream nodes for every check. None of them describes concurrent
  propagation.
- **For lithia.** A framing walk can cost nanoseconds per node if a mark is an atomic flag rather
  than a locked entry (L3). Pull itself does not fit: every lithia derived node runs eagerly (lazy
  memos are out of scope, §1), bodies run on many workers, and concurrent pulls would need salsa's
  blocking. Link reuse is largely done (3.2 allocations per chain run).

### Adapton and miniAdapton

Changing a ref marks its readers dirty transitively, stopping at nodes already dirty; nothing is
recomputed until something is forced, which then recomputes dirty nodes on demand
([miniAdapton](https://arxiv.org/abs/1609.05337),
[Adapton, PLDI 2014](https://people.mpi-sws.org/~hammer/adapton-pldi2014.pdf)). In the worst case
each change marks the whole graph ([lord.io](https://lord.io/spreadsheets/)). Stopping at marked
nodes is already lithia's framing rule; demand-driven evaluation is out of scope.

### salsa and rustc's red–green algorithm

- **What it does.** One current revision; inputs record the revision they last changed in; a memo
  is reused if its dependencies did not change since it was verified, and an equal result is
  backdated; durability classes let a query skip checking its edges when only less durable inputs
  changed ([salsa book](https://salsa-rs.github.io/salsa/reference/algorithm.html)). rustc's
  try-mark-green colours a query green when all its inputs are green
  ([rustc dev guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation.html)).
- **Concurrency.** A thread that needs a query another thread is computing blocks on it, with a
  dependency graph that turns would-be deadlocks into cycle errors; a write sets a cancellation flag,
  and a new revision starts only when the database is quiescent
  ([runtime.rs](https://docs.rs/crate/salsa/0.26.2/source/src/runtime.rs)).
- **For lithia.** Pull-based schemes buy their simplicity by serializing writes, which lithia
  cannot do. Durability, a coarse summary that lets a check skip a walk, is the idea behind L7.

### Anchors and "How to recalculate a spreadsheet" (2020)

A taxonomy of dirty marking, height-ordered recalculation, Adapton, Incremental and a hybrid
([lord.io](https://lord.io/spreadsheets/); [anchors](https://docs.rs/anchors/latest/anchors/), a
single-threaded engine with Adapton-style pull and Incremental-style push). Its central point fits
lithia's cheap-body cases: "when cells are cheap, marking a bit on a cell can cost roughly the same
as just recomputing the cell from scratch".

## 4. Parallel and concurrent propagation

### Naiad and timely dataflow: progress tracking

- **What it does.** Work is tracked as pointstamps (a time at a location) with occurrence counts
  and precursor counts; "could-result-in" is decided from precomputed path summaries between
  locations; a pointstamp with no precursors is in the frontier, and its notification may be
  delivered. Workers broadcast (pointstamp, delta) updates; projection to the logical graph and
  accumulation of updates, positive deltas before negative ones, cut protocol traffic by one or two
  orders of magnitude; a global barrier took a median 753 µs on 64 computers
  ([Naiad, SOSP 2013](https://www.cs.princeton.edu/courses/archive/fall22/cos418/papers/naiad.pdf)).
  The protocol has since been verified in Isabelle
  ([ITP 2021](https://www21.in.tum.de/~traytel/papers/itp21-progress_tracking/index.html)).
- **For lithia.** lithia's epoch accounting is already "a single-process form of the progress
  tracking in timely dataflow" (§11.4 step 6), but it only answers whether an epoch is done. Naiad
  also uses the frontier to decide *when an operator may act*: from outstanding work and a summary
  of what it could reach, not from a walk that marks every reachable node. A frontier with height as
  the summary is L1; finer summaries are L5; accumulation is L6.

### DBSP and Feldera

Circuits run in synchronous steps, and the pipeline takes no new input until the current change
has reached every view; each operator is sharded across a fixed number of worker threads, with
exchange operators between shards. Work per step is proportional to the size of the change; a
single-row change costs tens to hundreds of microseconds, and throughput peaks at batches of 2K–20K
records ([DBSP, extended](https://mihaibudiu.github.io/work/budiu-vldb25.pdf),
[arXiv](https://arxiv.org/abs/2203.16684)). Parallelism comes from data, not from independent
nodes, so little carries over beyond batching and static plans (L7).

### Noria

The dataflow graph is divided into thread domains; "only a single thread can process updates in a
given thread domain at a time", an update entering a domain is processed to completion before the
next, state is never shared between domains and is duplicated across boundaries instead, and
boundaries go before aggregations rather than joins
([thesis §2.5.2](https://pdos.csail.mit.edu/papers/jfrg:thesis.pdf),
[OSDI 2018](https://www.usenix.org/conference/osdi18/presentation/gjengset)). Views are eventually
consistent ([summary](https://blog.acolyer.org/2018/10/29/noria-dynamic-partially-stateful-data-flow-for-high-performance-web-applications/)).
**For lithia:** run a change to completion inside a region and hand off only at region boundaries
(L2).

### Excel's multi-threaded recalculation

Excel marks every direct and indirect dependent dirty and recalculates along a calculation chain,
which it reorders when a formula meets an uncalculated input; since 2007 independent sections of
the chain run on several threads
([docs](https://learn.microsoft.com/en-us/office/client-developer/excel/excel-recalculation)). The
patent divides the chain into dependency levels: an entry depends only on earlier levels or on its
own child chain, a dependent with a single supporter is attached as that supporter's child chain,
engines claim entries with interlocked increments, and all engines pause before the next level
([patent](https://patents.justia.com/patent/8032821)). **For lithia:** level-synchronous
parallelism, which L1's per-epoch frontier makes non-blocking, and child chains, which run a sole
dependent right after its supporter on the same thread (L2).

### oneTBB flow graph and Taskflow

- **oneTBB.** A `continue_node` counts the `continue_msg`s from its predecessors and spawns a task
  for its body once the count equals the number of predecessors
  ([dependence graph](https://www.intel.com/content/www/us/en/docs/onetbb/developer-guide-api-reference/2022-2/dependence-graph.html)).
  Scheduler bypass returns the next task to run instead of spawning it, avoiding deque operations
  and "stealing that can hurt locality"
  ([bypass](https://www.intel.com/content/www/us/en/docs/onetbb/developer-guide-api-reference/2022-2/task-scheduler-bypass.html)).
- **Taskflow.** The finishing worker atomically decrements each successor's join counter and
  submits a successor that reaches zero to its own queue, from which it usually runs it next;
  stealing is adaptive, keeping at least one thief while any worker is active, with a two-phase
  notifier for sleep. Creating a task costs 61 ns and an edge 14 ns, against 99 ns and 54 ns in
  oneTBB ([TPDS 2021](https://taskflow.github.io/papers/tpds21-taskflow.pdf)).
- **For lithia.** An atomic join counter in place of a locked entry for the common single-epoch
  case (L3), and bypass in place of a hand-off (L2).

### Parallel self-adjusting computation (SPAA 2021)

Writes mark the reads that depend on them and their ancestors in a series-parallel tree;
propagation descends only marked paths, parallel nodes concurrently and series nodes in order, in
O(W_Δ + R_Δ·h) work and O(s·h) span. The initial run costs 1.7–7.3 times the sequential baseline,
and larger updates reach self-speedups of 22–39 on 32 cores
([paper](https://arxiv.org/abs/2105.06712)). It confirms that parallel change propagation stays
work-efficient when marking is confined to affected paths and is cheap; lithia's graphs are not
series-parallel, so the structure does not carry over.

### Conservative against optimistic synchronization

- **Parallel discrete-event simulation.** Conservative protocols block until no earlier message
  can arrive and pay in null messages, relying on lookahead; optimistic ones (Time Warp) run ahead
  and pay in rollbacks, anti-messages and saved state, with possible cascading rollbacks
  ([Nicol and Fujimoto, 1992](https://ntrs.nasa.gov/api/citations/19930006243/downloads/19930006243.pdf)).
  lithia is conservative: its unchanged releases are null messages, and heights would be its
  lookahead (L1).
- **Deterministic databases.** BOHM writes placeholder versions for every transaction's writes
  before execution, which is MV-RP's framing, and makes it cheap by partitioning: "each record is
  always processed by the same thread", with barriers only between batches; it needs write sets in
  advance ([BOHM](https://arxiv.org/abs/1412.2324)). Aria needs no read or write sets: it runs a
  batch against a snapshot, then reserves and commits by rules
  ([summary](https://muratbuffalo.blogspot.com/2023/03/aria-fast-and-practical-deterministic.html),
  [paper](https://www.cs.arizona.edu/~caolei/papers/Aria.pdf)). lithia's effects cannot be rolled
  back, so run-then-validate can only measure what ordering costs (L4).
- **Sodium** holds one reentrant lock for a whole transaction and runs its work from a priority
  queue ordered by rank, then its "last" and "post" phases
  ([transaction.py](https://sodium-python.readthedocs.io/en/latest/_modules/sodiumfrp/transaction.html)):
  the shape of MV-RP's G-Lock baseline.

## 5. Cheap hand-off in task runtimes

- **tokio.** The 2019 scheduler puts a task woken by a running task into a "next task" slot that
  the worker polls before its queue, throttles searching workers to half, and wakes a parked worker
  only when none is searching: `chained_spawn` became about 12 times faster and Hyper served 34% more
  requests ([blog](https://tokio.rs/blog/2019-10-scheduler)). The slot "cannot be stolen by other
  worker threads", which can lower throughput when polls are long; `disable_lifo_slot` is an
  unstable workaround ([builder docs](https://docs.rs/tokio/1.52.2/src/tokio/runtime/builder.rs.html),
  [#4941](https://github.com/tokio-rs/tokio/issues/4941)), and the slot is polled at most three
  times per tick
  ([worker.rs](https://codebrowser.dev/rust/crates/tokio/src/runtime/scheduler/multi_thread/worker.rs.html)).
  The builder also has unstable `on_before_task_poll` and `on_after_task_poll` hooks (builder docs;
  L8). lithia's fast path (§11.4 step 4) avoids most spawns already, but a wide step is packed into
  about one runner task per worker, which wakes other workers.
- **Work-first.** Cilk-5's principle: "Minimize the scheduling overhead borne by the work of a
  computation", moving it onto steals
  ([PLDI 1998](https://people.cs.umass.edu/~emery/classes/cmpsci691w-spring2006/papers/cilk5.pdf)).
  `rayon::join` runs one closure on the caller and makes the other stealable, running it itself if
  no idle thread took it ([docs](https://docs.rs/rayon/latest/rayon/fn.join.html)).
- **Heartbeat scheduling (PLDI 2018).** Latent parallelism is promoted to tasks only at periodic
  heartbeats. With τ the cost of creating a task and N the interval, work is at most (1 + τ/N) times
  the sequential work and span grows by (1 + N/τ); with τ measured at about 1.5 µs the authors chose
  N = 30 µs for overheads under 5%. Their overheads were "systematically below 5%" where the tuned
  Cilk Plus codes exceeded 25% in 10 of 28 cases, with matching or better times on 40 cores
  ([paper](https://www.chargueraud.org/research/2018/heartbeat/heartbeat.pdf),
  [page](https://www.andrew.cmu.edu/user/mrainey/heartbeat/heartbeat.html)).
- **For lithia.** Spawning costs it about 4 µs (§11.2), so a heartbeat near 80 µs would bound
  promotion overhead near 5% while any step holding more work than that still spreads (L2).

## 6. Comparison against lithia's needs

| Approach | How a join knows what is still coming | Work below a node that kept its value | Glitch-free in a batch | Concurrent writers; parallel bodies | Async; writes and creation mid-propagation | What lithia can take |
|---|---|---|---|---|---|---|
| lithia today | framing opens a locked entry per node and epoch; releases counted | one framed entry and one unchanged release per node, about 1 µs | yes (§7.2) | yes; yes | yes; yes | — |
| MV-RP / FrameSweep | framing placeholders, SSG | framing plus histories; 20–25% over a global lock at 1 thread | yes, strictly serializable | yes; yes | no; dynamic edges by retrofitting | where lithia came from |
| Lazy framing | framing stops at an earlier update's placeholder | shifted to earlier updates, not removed | yes | yes; yes | no | nothing measured |
| SID-UP, QPROP | source sets or per-source clocks | a pulse per reached node | SID-UP yes (serial turns); QPROP eventual | coordinator or none; distributed | no | precomputed reachability (L5) |
| Elm (2013) | every node waits for every input | every node in the graph | yes | totally ordered; conceptually a thread per node | async nodes | contrast only |
| Heights: FrTime, Incremental, Solid 2.0 | queue by height; nothing lower is pending | none | yes | no; no | Solid: async values held | the frontier (L1) |
| Sycamore 0.9 | DFS topological sort per write | a plain visit per node, ns | yes | no; no | no | cheap walks (L3) |
| MobX (classic) | stale and ready counting | a ready message per node | yes | no; no | no | what lithia does now |
| Reactively, alien-signals, Preact, Angular, Leptos | flags pushed, versions pulled | a flag write per node | yes, by pull order | not described | no | flags instead of entries (L3) |
| Adapton | dirty marks, demand | a mark per node | from-scratch consistent | no; no | no | nothing new |
| salsa, rustc red–green | revisions, verified on demand | a check per dependency, on demand | yes | writes wait for quiescence; parallel reads | no | durability (L7) |
| Naiad / timely | frontier from counts and path summaries | none | per timestamp | yes; data-parallel | no | frontier readiness (L1, L5, L6) |
| DBSP / Feldera | synchronous steps, static circuit | operator work proportional to the change | per step | serial steps; sharded | no | batching, static plans (L7) |
| Noria | per-domain run to completion | per operator | eventual | yes; per domain | upqueries | run to completion (L2) |
| Excel MTR | dirty marks, levels, child chains | a mark per cell | yes | n/a; level-parallel | no | levels (L1), child chains (L2) |
| oneTBB, Taskflow | atomic join counters | a decrement per edge | n/a: task graphs | static graph; yes | no | lock-free counters (L3) |
| Parallel SAC (2021) | marks on affected paths of an SP tree | marks on affected paths only | from-scratch consistent | batch updates; yes | no | confirmation |
| Heartbeat, Cilk, rayon, TBB bypass, tokio | — | — | — | — | — | latent parallelism (L2) |

## 7. Candidate hypotheses

Ranked by expected effect on the measured overhead. L4 is the cheapest way to size L1 and L3, so
its profiling variant should run before either. L5–L8 are weaker.

### L1: A height-ordered epoch frontier instead of framing

- **Idea:** Give each node a height when it is created, `1 + max(parent heights)`; parents never
  change, so heights never need Incremental's adjustment. Drop framing. Each epoch keeps the nodes
  that hold a changed release, a seed or a forced rerun in it, bucketed by height, and counts its
  unreleased obligations per height: queued entries, and runs in flight that still owe the epoch.
  An entry at height h is ready once no obligation of its epoch sits below h; the worker that clears
  the last obligation at the lowest height releases the next bucket, as Incremental's and Solid
  2.0's `runHeap` do, and as Excel's dependency levels do without blocking. A node that settles
  unchanged touches no child. A write or a creation mid-epoch enqueues the written node's
  subscribers, or the new node, at their heights, which moves the frontier back down; runs already
  started are left to supersession, as now (§7.2, "During a run"). Entries are opened only by a
  changed release or a seed.
- **Where the time goes today:** framing a 1 000-wide fan-out costs 1.0 ms per write, about 1 µs per
  framed node (BENCHMARKS.md); a write whose first reader keeps its value still costs about 1 µs per
  node below it, so `avoidable` takes 23.0 µs on `spectra` against 744 ns in Sycamore and 373 ns in
  Dioxus; each framed node costs a scheduling lock, an entry, clones of its `Arc` and subscriber
  list (`frame_level`), and later a second lock for its release (`release_children`).
- **Expected effect:** `avoidable` loses its cost below the cut: about −80% of its instructions or
  more, and under 5 µs on `spectra`. `deep`, `diamonds` and `tree` do one lock and one
  queue push per node instead of two locks, an entry and a release: an estimated −25 to −40% of
  instructions. `broad` loses the framing half of each write. All core counts, clearest at 1 CPU.
  Creation mid-propagation gets cheaper too, since §11.4 step 7 opens no per-parent entries.
  Disproved if `deep` falls by less than 10% in instructions, or if the `parallel` or `width` series
  slow beyond noise.
- **Guarantees at risk:** §7.2: framing, release counting and one obligation per epoch (Case T must
  hold through the per-height obligation counts). §7.2 `batches = WHOLE` and §8 (Case BV): an epoch
  would "reach" a node only when a parent releases a change, so keeping BV needs selective framing
  into the subgraphs that hold a `WHOLE` node, flagged on their ancestors at creation. §7.5: ties by
  height, then `NodeId`. §11.4 steps 2, 4, 6 and 7. Glitch freedom (Case B) and termination need a
  new TLA+ argument, since `Scheduling.tla`'s framing actions go. A node also waits behind unrelated
  lower work of its own epoch, which can lengthen uneven graphs with heavy bodies (`parallel` is one
  level and unaffected; L5 recovers the rest); pipelining across epochs stays, since frontiers are
  per epoch. A shared per-epoch structure may become hot on wide steps at many cores (L6 mitigates).
- **Cost to try:** large: the core of `protocol/propagate.rs` and `deliver.rs`, an epoch-side queue
  that several workers share, the TLA+ scheduling spec and its counts, and loom models.
- **Sources:** [FrTime](https://rd.springer.com/content/pdf/10.1007/11693024_20.pdf);
  Incremental's [recompute heap](https://ocaml.org/p/incremental/v0.17.0/doc/src/incremental/recompute_heap.ml.html),
  [heights](https://ocaml.org/p/incremental/v0.17.0/doc/src/incremental/adjust_heights_heap.ml.html)
  and [history](https://www.janestreet.com/tech-talks/seven-implementations-of-incremental/);
  [Solid 2.0](https://www.npmjs.com/package/@solidjs/signals) (`runHeap`, `insertSubs`);
  [lord.io](https://lord.io/spreadsheets/);
  [Naiad](https://www.cs.princeton.edu/courses/archive/fall22/cos418/papers/naiad.pdf);
  [Excel MTR](https://patents.justia.com/patent/8032821);
  REScala's [ParRP](https://javadoc.io/static/de.tu-darmstadt.stg/rescala_3/0.35.1/rescala/parrp/ParRP.html).
- **Decision:** *open*.

### L2: Run to completion on the delivering thread, promoting parallelism on a heartbeat

- **Idea:** A step keeps every synchronous run it readies on its own thread, in a local deque,
  instead of packing a wide step into about one runner task per worker (§11.4 step 4). Parallelism
  becomes latent: once a thread has run inline for N µs and its deque holds more than one run, it
  splits off half into one stealable runner task, never the LIFO slot; a chain with nothing to split
  yields to tokio at the beat instead, as the 50 µs cap does now. With spawning at about 4 µs
  (§11.2), N near 80 µs bounds promotion overhead near 5% by heartbeat scheduling's (1 + τ/N).
  Async bodies and generators keep their own tasks.
- **Where the time goes today:** synchronous work runs about twice as fast on 1 CPU as on 2; a
  spawned run costs about 4 µs against 1.2 µs on the fast path (§11.2, §15); every step that readies
  two or more cheap runs wakes another worker even when the bodies take nanoseconds.
- **Expected effect:** the synchronous cases (`deep`, `diamonds`, `tree`, `avoidable`, small
  `broad`) on 2 CPUs approach their 1-CPU times, up to about twice as fast; the `parallel` and
  `width` series stay within noise once a step's work exceeds N; at many cores, `broad` may start
  spreading up to N µs later. Instruction counts move little, since callgrind serializes threads, so
  wall time at 2 CPUs decides. Disproved if the synchronous cases at 2 CPUs do not fall beyond noise,
  or `parallel` slows.
- **Guarantees at risk:** none of the semantics, since which task polls a body changes no result
  (§11.2). §11.4 step 4's limits (16 runs per batch, 32 runs or 50 µs per task, packing) are
  restated, keeping its bound on how long a task in the LIFO slot waits.
- **Cost to try:** small to medium: `exec/fast_path.rs` and `exec/spawn.rs`, and the loom models
  with and without the fast path.
- **Sources:** [heartbeat scheduling](https://www.chargueraud.org/research/2018/heartbeat/heartbeat.pdf);
  [Cilk-5](https://people.cs.umass.edu/~emery/classes/cmpsci691w-spring2006/papers/cilk5.pdf);
  [rayon::join](https://docs.rs/rayon/latest/rayon/fn.join.html);
  [TBB bypass](https://www.intel.com/content/www/us/en/docs/onetbb/developer-guide-api-reference/2022-2/task-scheduler-bypass.html);
  [tokio's scheduler](https://tokio.rs/blog/2019-10-scheduler) and
  [LIFO slot](https://docs.rs/tokio/1.52.2/src/tokio/runtime/builder.rs.html);
  [Noria's domains](https://pdos.csail.mit.edu/papers/jfrg:thesis.pdf);
  [Excel's child chains](https://patents.justia.com/patent/8032821);
  FrameSweep's local variant ([thesis](https://core.ac.uk/download/226765475.pdf)).
- **Decision:** *open*.

### L3: Lock-free join counters for a node's first epoch

- **Idea:** Keep framing's semantics, but give each node an inline slot for one epoch. Framing
  claims it with a compare-and-swap on (epoch, pending count) and increments the count; a release
  decrements it, and the thread that reaches zero decides. The change stamp is an atomic maximum;
  writer sets are empty in the common case and take the lock when not. A second concurrent epoch, a
  writer set, a handover or a run in flight that owes the epoch moves the node to today's locked
  entry map. Framing also borrows subscriber lists under an epoch guard instead of cloning them and
  their `Arc`s. An alternative to L1 with less semantic risk and a smaller gain: the walk and the
  unchanged releases stay.
- **Where the time goes today:** two scheduling-lock acquisitions per node and epoch, an entry and
  two `Arc` clones per framed node (`frame_level`, `release_children`), about 1 µs per framed node;
  the same walk costs a flag write in alien-signals and a plain visit in Sycamore.
- **Expected effect:** framing and release per node from about 1 µs towards 0.1–0.2 µs: `broad` and
  `avoidable` −30 to −60%, `deep` −15 to −30%, in instructions and time, clearest at 1 CPU; at 2
  CPUs fewer lock cache lines move between cores. Disproved if framing a 1 000-wide fan-out stays
  above about 0.5 ms.
- **Guarantees at risk:** none by intent. §11.4 step 1 (locks) and step 6 (tokens) change; the dual
  representation is where races hide, as with a disposal closing a token early, which is why batched
  token opens were not done (BENCHMARKS.md).
- **Cost to try:** medium to large: `graph/sched.rs`, `protocol/propagate.rs`, loom models.
- **Sources:** [Taskflow](https://taskflow.github.io/papers/tpds21-taskflow.pdf);
  [oneTBB `continue_node`](https://www.intel.com/content/www/us/en/docs/onetbb/developer-guide-api-reference/2022-2/dependence-graph.html);
  [MobX](https://medium.com/@mweststrate/55995262a254);
  [alien-signals](https://www.npmjs.com/package/alien-signals);
  [Sycamore](https://docs.rs/crate/sycamore-reactive/0.9.4/source/src/root.rs);
  MV-RP's placeholders
  ([preprint](https://www.st.informatik.tu-darmstadt.de/preprints/PREPRINT%20Thread-Safe%20Reactive%20Programming%20Camera-Ready.pdf)).
- **Decision:** *open*.

### L4: Measure what ordering costs (unsound, measurement only)

- **Idea:** A branch with no framing and no glitch freedom: a release with a change makes a child
  runnable at once, and a later release in the same epoch supersedes it (§7.3 item 4). It is Time
  Warp without rollback, or Aria without its checks: wrong for effects, but it bounds how much of
  each node's 8 000 instructions framing, waiting and unchanged releases take, the most L1 or L3
  could save. A callgrind attribution of the baseline's instructions to `frame`,
  `release_children`, `decide` and the run itself may answer the same question without a branch,
  and should come first.
- **Where the time goes today:** the split between ordering and running a body is not yet measured.
- **Expected effect:** if `deep` and `avoidable` fall by less than 20% in instructions, L1 and L3 are
  not worth their cost; above 50%, L1 first.
- **Guarantees at risk:** glitch freedom (§7, §8, Case B), dropped by design: **unsound,
  measurement only**.
- **Cost to try:** small to medium; no TLA+ work.
- **Sources:** [PDES](https://ntrs.nasa.gov/api/citations/19930006243/downloads/19930006243.pdf);
  [Aria](https://muratbuffalo.blogspot.com/2023/03/aria-fast-and-practical-deterministic.html);
  [BOHM](https://arxiv.org/abs/1412.2324).
- **Decision:** *open*.

### L5 (weaker; builds on L1): Ancestor signatures as a could-result-in test

- **Idea:** Each node keeps a 128–256-bit Bloom signature of its ancestors, its parents' signatures
  and id bits combined, fixed at creation. Under L1, an entry waits only for lower obligations of its
  epoch whose id bits its signature may contain; a per-epoch counting array of obligation bits makes
  the test a few word operations. A false positive only delays, unlike SID-UP's exact sets, where a
  pulse wrongly expected never comes.
- **Where the time goes today:** nowhere yet: it recovers the pipelining L1's per-epoch level
  barrier would lose in uneven graphs with heavy branches at different heights.
- **Expected effect:** neutral on the compare cases, none of which mixes heights with heavy bodies;
  disproved if a mixed-height heavy case shows no gain over L1.
- **Guarantees at risk:** as L1; correctness rests on the signature covering every ancestor.
- **Cost to try:** medium, on top of L1.
- **Sources:** [Naiad](https://www.cs.princeton.edu/courses/archive/fall22/cos418/papers/naiad.pdf);
  [SID-UP](https://aaxiyao1823.github.io/assets/pdf/papers/2014_Distributed_REScala_An_Update_Algorithm_for_Distributed_Reactive_Programming.pdf);
  [QPROP](https://arxiv.org/abs/1902.00524).
- **Decision:** *open*.

### L6 (weaker): Accumulate epoch token changes per thread

- **Idea:** Naiad's accumulation, positive before negative: a framing walk reserves tokens in chunks
  (say 64 before it opens entries, the unused returned after), and a thread's closes for one epoch
  accumulate until its step ends. A concurrent disposal's close can then never bring the count to
  zero early, the race that stopped batched opens (BENCHMARKS.md). Under L1 the same applies to the
  per-height counts.
- **Where the time goes today:** one atomic read-modify-write on the epoch's shared counter per
  open and per close, contended on wide steps at two or more CPUs.
- **Expected effect:** under 5% at 1–2 CPUs; more on wide fan-outs at 8–64 cores.
- **Guarantees at risk:** §11.4 step 6 and `flush` (§11.3), which must never return early; the
  reservation is what keeps it safe.
- **Cost to try:** small.
- **Sources:** [Naiad](https://www.cs.princeton.edu/courses/archive/fall22/cos418/papers/naiad.pdf);
  [verified progress tracking](https://www21.in.tum.de/~traytel/papers/itp21-progress_tracking/index.html).
- **Decision:** *open*.

### L7 (weaker): Cached propagation plans for stable regions

- **Idea:** Per source node, cache its downstream region as a topologically ordered array with
  in-region parent counts, like Excel's calculation chain, Taskflow's static graph or a DBSP
  circuit; framing copies a counter array instead of walking and locking, and a generation counter
  invalidates the plan when a link or a free touches the region. Complements L3; L1 makes it moot.
- **Where the time goes today:** the framing walk of every write, in graphs written often without
  changing shape.
- **Expected effect:** cheaper framing where graphs keep their shape between writes; a loss where
  bodies rebuild their children every run (§10.1, Generations), since invalidation adds work.
- **Guarantees at risk:** none by intent; §11.4 steps 2 and 7, since creation mid-propagation must
  invalidate.
- **Cost to try:** medium.
- **Sources:** [Excel](https://learn.microsoft.com/en-us/office/client-developer/excel/excel-recalculation);
  [Taskflow](https://taskflow.github.io/papers/tpds21-taskflow.pdf);
  [DBSP](https://mihaibudiu.github.io/work/budiu-vldb25.pdf);
  [salsa durability](https://salsa-rs.github.io/salsa/reference/algorithm.html).
- **Decision:** *open*.

### L8 (weaker; per write, not per node): Poll-boundary batches in plain tokio tasks

- **Idea:** Through tokio's unstable `on_before_task_poll` and `on_after_task_poll` hooks, a runtime
  built through a lithia helper delivers each plain task's writes as one batch when its poll ends, as
  `lithia::spawn` does (§6.2) and as Solid 2.0 flushes once per microtask. It answers §17's question
  about batching in tasks lithia did not start.
- **Where the time goes today:** outside lithia tasks every write is its own batch; 100 writes cost
  103 µs that way against 28 µs batched (BENCHMARKS.md).
- **Expected effect:** writes from plain tasks approach the batched cost, about 3.7 times cheaper on
  that benchmark; the compare cases do not move, since they run under `#[lithia::main]`.
- **Guarantees at risk:** §6.2 batch boundaries, a behaviour change that needs the spec and the
  CHANGELOG; it depends on `tokio_unstable`.
- **Cost to try:** small in the engine; the API is the maintainer's call.
- **Sources:** [tokio builder hooks](https://docs.rs/tokio/1.52.2/src/tokio/runtime/builder.rs.html);
  [Solid 2.0's README](https://www.npmjs.com/package/@solidjs/signals).
- **Decision:** *open*.

## Sources that could not be read

- Conal Elliott's "Push-pull functional reactive programming" (conal.net) and the REScala javadoc
  pages for `Levelbased` and `ParRPTransaction`: the permission request timed out, so ParRP is
  described only from its type signature.
- REScala's sources on GitHub (robots, and the GitHub API was not reachable from this machine) and on
  Maven Central (HTTP 403): REScala's current scheduler code was not read.
- The js-reactivity-benchmark's results are charts only; no ranking was taken from them.
- The Adapton PLDI 2014 and Aria papers are cited from their abstracts and secondary summaries.
