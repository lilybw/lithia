<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Counted support in the lifetimes model

Option B of `research/ownership/design/options.md` (§2, "Option B"; §7, "The model, first") modelled in
`docs/tla/Lifetimes.tla` before it is built. **Verdict: B as designed loses nodes.** A rise and a fall of the
same node, on two threads, can leave a rise's increments on the falling thread's worklist after the rising
thread's operation has ended; a later fall then frees an effect that the rise reaches. No rule that reads or
waits on one node closes it; today's sweep lock does. Details below, with the trace.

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

## Models

| Model | Graph and load | States | Verdict |
| --- | --- | --: | --- |
| `MCTrialRise` | `a` and `e` on `a` writing `a`; T1 drops `a`'s last handle and runs the trial; T2 clones `a` out or creates `c` on `a` at any point | 11 662 | all properties hold |
| `MCTrialTrial` | the same loop; `a`'s and `e`'s last handles drop on two threads, two candidates, two trials | 2 175 | all properties hold |
| `MCSkipCounted` | `MCSkip`'s graph | 1 958 | all properties hold |
| `MCLateChildCounted` | `MCLateChild`'s | 13 843 | all properties hold |
| `MCKeyedCounted` | `MCKeyed`'s | 46 078 | all properties hold |
| `MCFastRiseCounted` | `MCFastRise`'s, three threads | 1 668 | `LetGoSound` fails (13 states): the same absorbed rise; the node let go is held by the pending +1 and taken back, so `LastRefSound` holds |
| `MCDisposalCounted` | `MCDisposal`'s | 56 845 | `LetGoSound` fails (16 states), as `MCFastRiseCounted`; `LastRefSound` holds |
| `MCReturnCounted` | `MCReturn`'s | | `LastRefSound` fails, 18 states: the trace above |
| `MCWriterCounted` | `MCWriter`'s | | `LastRefSound` fails, 16 states: a writer's registration absorbed by another thread's crossing |
| `MCGenerationCounted` | `MCGeneration`'s | | `LastRefSound` fails, 20 states |
| `MCScopedCounted` | `MCScoped`'s | | `LastRefSound` fails |

States are the full search's; the two that fail only `LetGoSound` were counted with that property set
aside, and the four that lose a node are not recorded in `counts.tsv`. The five that pass are, in the quick
tier (`MCKeyedCounted` in ci, with `MCKeyedCounted/14` in quick).

Each `…Counted` model checks the properties of its graph and `CountsMatch`, `SupportExact` and
`LastRefSound`.

## Properties added

| Property | Meaning |
| --- | --- |
| `CountsMatch` | Once nothing is left to do, every count is its anchor plus its in-edges from supported nodes, and every node's state follows its count. |
| `SupportExact` | Once nothing is left to do, the supported nodes are exactly those an anchor reaches. |
| `LastRefSound` | A node support's self-reference would hold loses its last strong reference only when no anchor reaches it. |

`CountsExact` existed; it also counts a lease's handles while its rises are not done.

## Mutations

Not run: with the counting itself losing nodes, the four rules `options.md` names (the second read, the
candidate rule, the spread of marks, the crossing under the node's lock) would be checked against a design
that does not stand.
