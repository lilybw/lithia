<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Counted support in the lifetimes model

Option B of `research/ownership/design/options.md` (§2, "Option B"; §7, "The model, first") modelled in
`docs/tla/Lifetimes.tla` before it is built. **Verdict: B as first designed loses nodes; B with helping keeps
every property.** A rise and a fall of the same node, on two threads, can leave a rise's increments on the
falling thread's worklist after the rising thread's operation has ended; a later fall then frees an effect
that the rise reaches ("The race that remains"). The repair ("The repair: helping") makes a crossing's
increments visible at once and has a rise finish what it finds unfinished below it before its handle is the
caller's: no process-wide lock or state, one node lock at a time. Every model then keeps every property.

## What is modelled

Everything sits behind the constant `Counted`, off in the 16 existing models, which keep their state counts
exactly (`tlc.py` against `counts.tsv`). Under `Counted` the sweep's steps never run and these replace them,
one step per atomic operation or lock section:

- **Counts.** `cnt[n]`, one for an anchor plus one per support edge from a supported node; `supd`, each node's
  state under its own lock. A change is one atomic step. One that crosses zero leaves a *crossing*, a later
  step under the node's lock that brings the node in line with its count as read then (`SyncUp`, `SyncDown`):
  its state, support's self-reference and the ±1 it gathers for each node its edges reach. The ±1s are
  separate steps, made after the lock (`todo`), each holding a strong reference to its node.
- **Edges** (`OutE`): parent to child, creator to generation and holdover, a registered writer to its
  targets. Creation counts supported parents under each parent's lock, and the creator; registration adds
  one to each target; a creator's next run, a run's end, freeing and teardown take one from what they release.
  `.scoped()` makes the count its anchor alone; the blocked count is kept exact (`BlockedOf`), and a change in
  it is a crossing.
- **Marks.** *Written above* on targets, spread down children and generations, inherited at creation;
  *writes below* on the writer, spread up parents and creator. Both are set once. `Looped == wa \cap wb`.
- **Candidates.** A decrement that leaves a looped node above zero, with no anchor and no in-edge from a
  supported node that is not looped, makes it a candidate of the thread (`IsCand`).
- **Trials,** at the end of the thread's operation (`TrialStart`): a walk that claims each supported looped
  node by compare-and-swap on its mark, reads its count and subtracts one from each looped node its edges
  reach (`TrialClaim`); a younger trial that meets an older one's mark yields, handing over its candidates,
  and an older one waits. Then a second read of the counts (`TrialDecide`): what is counted from outside at
  the first read, or whose count changed since, is kept with what it reaches; the rest is let go
  (`TrialLetGo`), marks cleared (`TrialEnd`), flags carried out (`TrialCarried`).
- **Increments into claimed nodes** (an anchor's return, a lease's end, a writer's registration, a ±1 of a
  cascade) read the mark in the same step as the add and, finding it, leave a flag (`fl`) instead of a
  crossing.

Abstracted: the marks spread in one step at registration (in the engine they spread under each node's lock
while children may be created); the blocked count is exact rather than counted; an increment's add and its
read of the mark are one step (splitting them only adds cases where both the trial and the increment see each
other); a trial's second read reads every walked count in one step.

## What the design needed beyond its text

Each rule below is in the model because TLC found a violation without it, on the model named.

| Rule | Without it | Model |
| --- | --- | --- |
| A trial lets go of nothing more once a flag is up | `LetGoSound`: an anchor's return lands after the second read; the trial lets `e` go while `a` is anchored, then holds it again | `MCTrialRise` |
| A trial holds what it walked until its carry-out is done, and a flagged rise is done only then | `LastRefSound`: the rise's handle is returned when the flag is cleared; `e` is freed before the carry-out holds `a` again | `MCTrialRise` |
| A handle from a rise, a creation or a lease's end is the caller's once that operation's crossings and ±1s are done | `LetGoSound`, without any loop: a fall's cascade lets go of `e` while a concurrent rise of `a` has counted and not yet reached it | `MCReturnCounted` |
| An anchor added onto a rise not done waits for it (today's L7, per node) | `LetGoSound`: the add's handle anchors `a` while `a`'s rise is still on another thread's worklist | `MCReturnCounted` |
| An increment that finds a node's state behind its count brings it in line itself | `LetGoSound`: the rise's increment lands on `e`, whose crossing up another thread has counted and not made | `MCReturnCounted` |

With these, `MCTrialRise` (two threads, a loop of two nodes, a rise or a new child at any point of the trial)
keeps every property, `LetGoSound` included.

## The race that remains

`MCReturnCounted` (sources `a` and `y`, an effect `e` on `a`, an effect `c` on `e` and `y`; thread 1 holds `a`,
thread 2 holds `y`), 18 states:

1. T1 drops `a`'s last handle: `a`'s count 1 → 0; T1's crossing for it is pending.
2. T2 clones `a` out of `e`'s body: 0 → 1. T2's crossing finds `a` still supported, so it has nothing to do,
   and the handle is T2's. T2 drops it: 1 → 0, and T2's crossing lets go of `a` and, by its −1, of `e`; `c`
   keeps `y`'s edge. T1's crossing from step 1 is still pending.
3. T2 clones `a` again: 0 → 1, its crossing pending.
4. T1's stale crossing runs first, under `a`'s lock: it reads 1, so it brings `a` up and gathers +1 for `e`
   onto T1's worklist.
5. T2's crossing finds `a` in line: its rise is done and the handle is T2's.
6. T2 drops `y`: `y` falls, its −1 takes `c` to zero, and `c` is let go and, held by nothing, freed.
7. T1's +1 reaches `e`, which rises; `c` is gone. `a` has an outside handle and `e` runs, but `c`, an effect
   on `e`, was freed: `LastRefSound` fails at step 6, and `LetGoSound` with it.

The same shape fails `MCWriterCounted` (a writer's registration counted into a target whose crossing up
another thread has made, its +1s not yet arrived), `MCGenerationCounted` and `MCScopedCounted`.

**Why no local rule closes it.** The rising operation's increment was absorbed by a crossing another thread
made; that thread's ±1s, and the crossings they cause, are what reach `c`. To keep `c`, the rising operation
must not return its handle until every cascade its increment joined has run,
transitively across threads: when two rises meet in a loop, each would wait for the other's. Per-node state
cannot express it: a flag on `a` that clears once `a`'s ±1s are made clears while `e`'s crossing is still
pending, and `c` is lost below it. What closes it is a lock that makes a rise's walk atomic against a fall's,
which is today's sweep lock (findings 2 and 3 of `docs/tla/README.md`, "Lifetimes"), or a detector of
cross-thread termination of cascades, a shared structure in all but name. By the round's own threshold
("TLC finds a race between a trial and an increment that only a process-wide lock closes", §7), B as designed
is disproved. The race is not the trial's: it is in the counting, and loops play no part in it.

`options.md` named the fallback: "B then keeps today's structure over a smaller domain". The model suggests
where the domain could end: a fall whose cascade meets a node with a rise in flight (state behind its count,
or ±1s not yet made) is the one place that needs the lock; every other fall is a count.

## The repair: helping

No process-wide lock or state, and one node lock at a time. A cascade's work is made visible, and whoever
meets it unfinished finishes it.

- **H1, eager edges.** A crossing makes the ±1s it gathers, atomic adds without the targets' locks, before
  it releases its own node's lock (`Gathered`). Releases, freeing, teardown and a trial's let-go do the
  same. A cascade not yet done is then never only an entry on some thread's list: it shows as *lagging*
  nodes, whose state is behind their count (`Lagging`). Whoever crosses one does so in line with the count
  it reads, so crossings stay idempotent.
- **H2, a fall helps before letting go.** A crossing that would let `n` go first walks up from `n` through
  the nodes that are down (`Ups`), crosses each lagging one it met (`HelpCross`), then, under `n`'s lock
  and after a fence, reads the counts it walked again: if one moved it walks again, otherwise it lets `n` go
  (`HelpDone`).
- **The rise side.** Before its handle is the caller's, a rise, a creation or a lease's end walks down from
  the nodes it raised through supported nodes and crosses each lagging node it meets (`RiseHelp`,
  `Below`). H2 alone is not enough: the losses TLC found after it are not falls but a node's last
  reference going (a freed node's body dropped, a stale list entry consumed), which no crossing sees.
  Each was below a node another thread had made lagging while this thread's rise passed through it in
  line.

What TLC required beyond that starting design, each with the failure it gave without it:

| Rule | Without it | Model |
| --- | --- | --- |
| The walk does not cross a node a trial has claimed: the trial carries out what reaches it | `NoLeak`: a node the trial has let go still counts its loop edges, looks lagging, and the walk raises the loop again | `MCTrialRise` |
| A crossing whose node no longer needs to go goes back to being an ordinary crossing, rather than being dropped | `SupportHolds`: the node's count had risen meanwhile, and nobody crosses it up | `MCReturnCounted` |
| A rise finishes the lagging cascades below what it raised before its handle is the caller's (the rise side) | `LastRefSound`: the rise is absorbed by another thread's crossing; a node below, held by a stale list entry or a freed node's body, loses its last reference before that crossing reaches it | `MCReturnCounted`, `MCWriterCounted` |
| A trial whose let-go a flag cut short makes its candidates candidates again | `NoLeak`: a stale crossing raises a node the trial has let go, whose count still has the loop's edge; the trial stops, carries out, and the loop holds itself up with no candidate left | `MCTrialWriter` |
| A writer's edges support from when its creation returns, as its handle does (rule 3) | `LastRefSound`, as the property read it: a node below the writer's target dies while the creation that registered the writer is still finishing its rise | `MCWriterCounted` |

The last row changes what the properties mean, not what the engine does: under `Counted`, `TrueSup`
counts a writer's edges once its creation has returned (`RegDone`), as it already counts a handle once
its operation has returned. Until then nothing outside holds the writer and its body has not run.

### What the walks cost

Measured over every reachable state of each model (a scratch wrapper records the largest walk with
`TLCSet`; `N` is the model's node count). A let-go walk counts `n` and the down nodes it walked; a rise's
walk counts the nodes `Below` gives.

| Model | `N` | Largest let-go walk | States where it would walk again | Largest rise walk | States where a rise crosses a lagging node |
| --- | --: | --: | --: | --: | --: |
| `MCTrialRise` | 3 | 3 | 116 | 3 | 9 |
| `MCTrialTrial` | 2 | 2 | 12 | 2 | 0 |
| `MCTrialWriter` | 2 | 2 | 0 | 2 | 0 |
| `MCFastRiseCounted` | 2 | 2 | 48 | 2 | 28 |
| `MCSkipCounted` | 3 | 3 | 8 | 3 | 4 |
| `MCLateChildCounted` | 4 | 3 | 6 | 3 | 0 |
| `MCReturnCounted` | 4 | 4 | 320 | 3 | 715 |
| `MCDisposalCounted` | 4 | 4 | 283 | 3 | 46 |
| `MCKeyedCounted` | 4 | 4 | 1 006 | 4 | 286 |
| `MCGenerationCounted` | 4 | 4 | 1 043 | 4 | 601 |
| `MCWriterCounted` | 5 | 5 | 648 | 5 | 1 911 |
| `MCScopedCounted` | 4 | 4 | 3 222 | 4 | 1 902 |

- **Walks reach the whole region.** In every model some walk covers every node that can be in it: a let-go
  walks all of `n`'s ancestors that are down, and a rise all of its supported downstream. The models are
  too small to give a bound better than that. For the prototype: during a cascade that lets a chain of
  `k` nodes go, each fall walks up through the nodes already let go above it, about `k²/2` visits in all;
  a rise of a hub walks every supported node below it, as large as today's sweep region.
- **Walks repeat.** Every model but `MCTrialWriter` has states where a let-go walk would walk again,
  because a count it read moved. Yet no model needs the repeat (L25), nor the help itself (L24).
- **What to build.** H1 and the rise side are needed (L23, L26); H2 is not. The rise side's walk is the
  cost to measure. A narrower walk is likely enough and is not modelled: a per-node bit set by a crossing
  up and cleared once its targets are in line, with the rise walking only through nodes that have it.

## Models

| Model | Graph and load | States, depth | Before the repair |
| --- | --- | --: | --- |
| `MCTrialRise` | `a`, and `e` on `a` writing `a`: T1 drops `a`'s last handle and runs the trial; T2 clones `a` out or creates `c` on `a` at any point | 5 672, 25 | held (11 662) |
| `MCTrialTrial` | the same loop; `a`'s and `e`'s last handles drop on two threads, two trials | 1 732, 22 | held (2 175) |
| `MCTrialWriter` | the same loop made by `e`'s registration on one thread while the other drops `a`'s last handle | 870, 22 | new |
| `MCSkipCounted` | `MCSkip`'s graph | 2 325, 18 | held |
| `MCLateChildCounted` | `MCLateChild`'s | 13 483, 17 | held |
| `MCKeyedCounted` | `MCKeyed`'s | 68 290, 32 | held |
| `MCFastRiseCounted` | `MCFastRise`'s, three threads | 3 507, 22 | `LetGoSound` failed |
| `MCDisposalCounted` | `MCDisposal`'s | 59 113, 24 | `LetGoSound` failed |
| `MCReturnCounted` | `MCReturn`'s | 56 543, 33 | `LastRefSound` failed: the trace above |
| `MCWriterCounted` | `MCWriter`'s | 120 220, 39 | `LastRefSound` failed |
| `MCGenerationCounted` | `MCGeneration`'s | 83 529, 33 | `LastRefSound` failed |
| `MCScopedCounted` | `MCScoped`'s | 134 852, 37 | `LastRefSound` failed |

Every model keeps every property of its graph and `CountsMatch`, `SupportExact` and `LastRefSound`,
`LetGoSound` included; the 16 sweep models keep their counts. The largest takes 3 minutes on one worker.
The trial models and `MCFastRiseCounted`, `MCSkipCounted` and `MCLateChildCounted` are in the quick tier
whole; the six others in ci, each with a depth-bounded quick row of 26 000 to 32 000 states.

## Properties added

| Property | Meaning |
| --- | --- |
| `CountsMatch` | Once nothing is left to do, every count is its anchor plus its in-edges from supported nodes, and every node's state follows its count. |
| `SupportExact` | Once nothing is left to do, the supported nodes are exactly those an anchor reaches. |
| `LastRefSound` | A node support's self-reference would hold loses its last strong reference only when no anchor reaches it. |

`CountsExact` existed; it also counts a lease's handles while its rises are not done.

## Mutations

Kept as code in `.github/scripts/tla_mutations.py`.

| Rule undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| L23 A crossing makes its ±1s before it releases its node's lock (H1) | `LetGoSound` | `MCFastRiseCounted` (also `MCReturnCounted`) | 1 475, 5 s |
| L24 A fall walks up through down nodes and crosses the lagging ones (H2) | nothing | all 13 counted models | |
| L25 A fall reads the walked counts again and walks again if one moved (H2) | nothing | `MCFastRiseCounted`, `MCSkipCounted`, `MCDisposalCounted`, `MCReturnCounted` | |
| L26 A rise finishes the lagging cascades below it before its handle is the caller's | `LastRefSound` | `MCReturnCounted` (also `MCWriterCounted`) | 58 192, 68 s |
| L27 A trial reads the counts again before letting go | nothing | `MCTrialRise`, `MCTrialTrial`, `MCTrialWriter` | |
| L28 A decrement that leaves a looped node above zero makes it a candidate | `NoLeak` | `MCTrialRise` (also `MCTrialTrial`, `MCTrialWriter`) | 2, 1 s |
| L29 A writer's registration spreads the marks | `NoLeak` | `MCTrialWriter` | 177, 2 s |
| L30 A crossing reads the count under the node's lock | `LetGoSound` | `MCFastRiseCounted` (`CountsMatch` on `MCReturnCounted`) | 1 374, 4 s |
| L31 A trial cut short by a flag makes its candidates candidates again | `NoLeak` | `MCTrialWriter` | 850, 3 s |

The quick tier (`tla_mutations.py --tier quick`) catches L23 and L30, and the trial rules on the trial models it runs whole, but not L26, whose
`LastRefSound` lies deeper than `MCReturnCounted/12` goes; the full models catch it.

Three rules fail nothing. Each is redundant rather than under-checked:

- **H2's help (L24, L25).** Once every rise finishes the lagging cascades below what it raised before its
  handle is the caller's, everything a finished anchor reaches is in line: a node it reaches can fall only
  if one above it falls, and an edge added later comes with its own rise. A fall then finds nothing to
  help. Every model passes without H2, with fewer states. H2 stays in the spec as the starting design had
  it; the prototype can leave it out, keeping H1 and the rise side.
- **The trial's second read (L27).** The walk reads a count right after its compare-and-swap claims the
  node, so any increment after the read finds the mark and leaves a flag, and a flag stops the let-go
  (rule 1). Only loops of two nodes were checked; a larger loop, or a creation edge released inside the
  walk before a node's first read, is where it could still matter.

## The cascade mark: a rise walks only where work is pending

Added to `research/ownership/counted-model/README.md` after rc.3 adopted counted support. The rise side's
walk (above) entered every supported node below what a rise raised, so a handle taken from zero on a
supported hub walked its whole downstream (`docs/known_bugs.md`, rc.3: `helper(&hub.accessor())` on a
derived hub of 20 000 children walks 20 001 nodes). A mark per node now says where a cascade is in flight,
and the walk goes below a node only while it is marked.

**Rules, as modelled** (`docs/tla/Lifetimes.tla`, `MarkIf`, `Settled`, `CLift`, `Below`):

1. *Set.* A crossing up of `n`, after making its +1s (H1) and under `n`'s lock, marks `n` if a node its
   edges reach is still down after the add: a node it has left behind. One atomic OR on `n`'s flags. A
   crossing down, a release, a free and a teardown set no mark.
2. *Walk.* A rise, creation or lease's end walks from the nodes it raised: each is visited and crossed if
   it lags; the walk goes on to the nodes a visited node's edges reach only if that node is supported and
   marked, and crosses each lagging node it meets that no trial has claimed. It walks again until a pass
   crosses nothing, as before.
3. *Lift.* A node's mark is lifted once no node its edges reach lags or is marked. The model lets any
   thread lift any mark whenever that holds, so every order of lifting is covered. In the engine, the
   thread whose crossing set a mark lifts it once its own cascade is done, the nodes below first; a mark it
   cannot lift yet, because a node below is still marked by another thread's cascade, is lifted by the
   thread that lifts that node's mark, which then looks at the marked nodes whose edges reach it.

Why that is enough: a child of a supported node can lag only if that node's own crossing up left it
behind, since while the node is supported the child's count includes its edge. That crossing marked the
node, and the mark stays while the child lags. So a walk that stops at unmarked nodes misses no lagging
node it could reach.

What the model no longer has: the fall's help (H2), which the engine never built and which failed nothing
once rises finish below themselves (L24, L25 above, now gone). A writer's registration needs no mark: its
edges count from when its creation returns, and the creation's own walk starts at the targets it
registered on.

**Checked.** Every counted model keeps every property with the mark, and the new `MarksLift` (once nothing
is left to do, some mark can be lifted, so none is stuck, in loops included). `MCHubRise` is the bug's
shape: a hub `h` that only support holds, with effects on it, and a handle taken on `h` from zero.

| Model | States, depth | Model | States, depth |
| --- | --: | --- | --: |
| `MCHubRise` (new) | 3 197, 22 | `MCReturnCounted` | 35 848, 25 |
| `MCTrialRise` | 6 192, 34 | `MCWriterCounted` | 69 203, 31 |
| `MCTrialTrial` | 1 596, 24 | `MCGenerationCounted` | 40 275, 27 |
| `MCTrialWriter` | 685, 22 | `MCScopedCounted` | 51 838, 28 |
| `MCFastRiseCounted` | 1 496, 16 | `MCKeyedCounted` | 36 579, 25 |
| `MCSkipCounted` | 1 431, 14 | `MCDisposalCounted` | 42 478, 19 |
| `MCLateChildCounted` | 10 818, 14 | | |

Fewer states than before the mark, as the fall's help is gone. The 24 sweep models keep their counts.

**Mutations** (`.github/scripts/tla_mutations.py`):

| Undone | Fails | Model |
| --- | --- | --- |
| L32 The walk goes below a marked node (it stops at what it raised) | `LetGoSound` | `MCReturnCounted` |
| L34 A mark stays while a node below it lags (lifted too early) | `LetGoSound` | `MCReturnCounted`, `MCWriterCounted` |
| L35 A crossing up that leaves a node behind marks its node | `LetGoSound` | `MCReturnCounted` |
| L33 A mark stays while a node below it is marked | nothing | `MCHubRise`, `MCReturnCounted`, `MCWriterCounted`; it needs two cascades in flight on other threads below a third rise, past these models' size, and is kept as the conservative rule |

The quick tier's rows catch L32 and L35 (`MCReturnCounted/14`); L34 needs the full `MCReturnCounted`.

**What the walk costs.**

Measured over every reachable state of each model with a scratch wrapper (`TLCSet` maxima):

| Model | Most nodes a rise walks | The same walk without the mark | With nothing marked | Most marks at once |
| --- | --: | --: | --: | --: |
| `MCHubRise` | 4 | 4 | 1 | 2 |
| `MCTrialRise` | 3 | 3 | 1 | 1 |
| `MCTrialTrial` | 2 | 2 | 1 | 1 |
| `MCTrialWriter` | 1 | 2 | 1 | 0 |
| `MCFastRiseCounted` | 2 | 2 | 1 | 1 |
| `MCSkipCounted` | 3 | 3 | 1 | 2 |
| `MCLateChildCounted` | 2 | 3 | 1 | 1 |
| `MCReturnCounted` | 3 | 3 | 1 | 3 |
| `MCDisposalCounted` | 3 | 3 | 1 | 2 |
| `MCKeyedCounted` | 4 | 4 | 1 | 3 |
| `MCGenerationCounted` | 4 | 4 | 1 | 3 |
| `MCWriterCounted` | 5 | 5 | 1 | 4 |
| `MCScopedCounted` | 4 | 4 | 1 | 3 |

A rise with nothing in flight walks the node it raised and nothing else, in every model, the hub's
included. While a cascade is in flight the walk covers the marked region below what it raised, which in
these graphs of at most five nodes can still be all of it; the worst case stays the region a concurrent
cascade has left behind, as it must, since that is the work the rise finishes.

**Cost of the mark.** Setting it is one atomic OR in a crossing that already holds the node's lock and makes
its ±1s. Lifting it reads the node's out-edges once, only where a crossing left a node behind, which is
the order of that cascade's own ±1s. In the common case, a crossing whose targets are all in line, nothing
is marked and nothing is lifted.
