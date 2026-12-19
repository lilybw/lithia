<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `counted-model`: option B in the lifetimes model

Branch `research/ownership/counted-model` (tip `6ccd03d`) from BASE `af703d4`. TLA+ only:
`docs/tla/Lifetimes.tla` under a constant `Counted`, off in the 16 sweep models, which kept their counts.
Commits: `6698b60` (`Counted`), `671921c` (the models; B as designed loses nodes), `eae845e` (the repair),
`a3b5a06` (a trial cut short tries again; `MCTrialWriter`), `b0b8cb2` (TLA+ mutations L23–L31), `4c7a93a`
(write-up, quick rows), `6ccd03d`.

**Hypothesis.** Option B of [options.md](../design/options.md) (§2, §7 "The model, first"): support counted
per node, with local trial deletion for nodes that may lie on a support loop, keeps `CountsExact`,
`LetGoSound`, `NoLeak`, `SupportHolds`, `CountsMatch` and `Terminates` on `MCTrialRise`, `MCTrialTrial` and
every existing graph. *Disproved if* TLC finds a race between a trial and an increment that only a
process-wide lock closes.

## Change

One step per atomic operation or lock section: a count per node (an anchor plus one per support edge from
a supported node); a crossing of zero, a later step under the node's lock that brings its state in line
with the count and gathers a ±1 for each node its edges reach; edges from parent, creator and registered
writer; the marks *written above* and *writes below*, looped where both meet; candidates, made by a
decrement that leaves a looped node above zero with nothing outside every loop counting it; trials at the
operation's end that claim looped nodes, subtract the loop's edges and let go of what only the walk
counts; increments into claimed nodes that leave a flag instead of crossing. New properties:
`CountsMatch`, `SupportExact`, `LastRefSound`.

## Result

**B as designed loses nodes, in the counting, not the trials.** `MCReturnCounted` (sources `a` and `y`, an
effect `e` on `a`, an effect `c` on `e` and `y`; thread 1 holds `a`, thread 2 holds `y`), 18 states:

1. T1 drops `a`'s last handle: 1 → 0, its crossing pending.
2. T2 clones `a` out of `e`'s body (0 → 1; `a` still supported, nothing to do) and drops it (1 → 0): T2's
   crossing lets `a` go and, by its −1, `e`; `c` keeps `y`'s edge.
3. T2 clones `a` again: 0 → 1, its crossing pending.
4. T1's stale crossing runs first, reads 1, brings `a` up and puts +1 for `e` on T1's worklist.
5. T2's crossing finds `a` in line: the handle is T2's.
6. T2 drops `y`: `c` falls to zero and, held by nothing, is freed.
7. T1's +1 reaches `e`, which rises; `c`, an effect on `e`, is gone (`LastRefSound`, then `LetGoSound`).

The same shape fails `MCWriterCounted`, `MCGenerationCounted` and `MCScopedCounted`. No per-node rule
closes it as designed: the rising operation's increment was absorbed by another thread's crossing, whose
±1s are what reach `c`, and only a lock that makes a rise atomic against a fall (today's sweep lock) or a
shared detector of cascades in flight makes the rise wait for them. By its own threshold B as designed is
disproved.

**The repair, helping, keeps every property without a lock.** A cascade's work is made visible, and
whoever meets it unfinished finishes it:

- **H1, eager edges.** A crossing makes its ±1s, atomic adds without the targets' locks, before it releases
  its own node's lock; so do releases, freeing, teardown and a trial's let-go. A cascade not done then shows
  as *lagging* nodes, whose state is behind their count.
- **The rise side.** Before its handle is the caller's, a rise, a creation or a lease's end walks down from
  what it raised through supported nodes and crosses each lagging node, until a pass crosses nothing.
- **H2**, a fall that helps the cascades above it before letting go, was the repair's first form; once rises
  finish below themselves it fails nothing (L24, L25) and was removed. The engine never had it.

The rules TLC needed, each with what failed without it:

| Rule | Without it | Model |
| --- | --- | --- |
| A trial lets go of nothing more once a flag is up | `LetGoSound`: an anchor's return lands after the second read | `MCTrialRise` |
| A trial holds what it walked until its carry-out is done, and a flagged rise is done only then | `LastRefSound`: `e` freed before the carry-out holds `a` again | `MCTrialRise` |
| A handle from a rise, a creation or a lease's end is the caller's once that operation's crossings and ±1s are done | `LetGoSound`, with no loop: a fall's cascade lets `e` go while a rise of `a` has counted and not reached it | `MCReturnCounted` |
| An anchor added onto a rise not done waits for it | `LetGoSound`: the add anchors `a` while its rise is on another thread's worklist | `MCReturnCounted` |
| An increment that finds a node's state behind its count brings it in line itself | `LetGoSound`: the increment lands on `e`, whose crossing up another thread has counted and not made | `MCReturnCounted` |
| The walk does not cross a node a trial has claimed | `NoLeak`: a let-go node still counts its loop edges, looks lagging, and the walk raises the loop again | `MCTrialRise` |
| A crossing whose node no longer needs to go becomes an ordinary crossing again | `SupportHolds`: the count rose meanwhile and nobody crosses it up | `MCReturnCounted` |
| A rise finishes the lagging cascades below what it raised (the rise side) | `LastRefSound`: a node below, held by a stale list entry or a freed body, loses its last reference first | `MCReturnCounted`, `MCWriterCounted` |
| A trial whose let-go a flag cut short makes its candidates candidates again | `NoLeak`: the loop holds itself up with no candidate left | `MCTrialWriter` |
| A writer's edges support from when its creation returns, as its handle does | `LastRefSound` as the property read it; a change of the property, not of the engine | `MCWriterCounted` |

**The cascade mark bounds the rise's walk** (added after rc.3 adopted counted support). Without it a rise
walked every supported node below what it raised, as large as a sweep's region: `helper(&hub.accessor())`
on a derived hub of 20 000 children walked 20 001 nodes. A crossing up that leaves a node below it behind
marks its node (one atomic OR under the lock it holds); the walk goes below a node only while it is marked;
a mark is lifted once nothing its edges reach lags or is marked. A child of a supported node can lag only if
that node's own crossing up left it behind, which marked it, so the walk misses nothing. `MarksLift` (no
mark is stuck, in loops included) and `MCHubRise`, the hub's shape, were added. Over every reachable state:

| Model | Most nodes a rise walks | Without the mark | With nothing marked |
| --- | --: | --: | --: |
| `MCHubRise` | 4 | 4 | 1 |
| `MCTrialRise` | 3 | 3 | 1 |
| `MCTrialWriter` | 1 | 2 | 1 |
| `MCLateChildCounted` | 2 | 3 | 1 |
| `MCReturnCounted` | 3 | 3 | 1 |
| `MCWriterCounted` | 5 | 5 | 1 |
| `MCScopedCounted` | 4 | 4 | 1 |

A rise with nothing in flight walks the node it raised alone, in every model; with a cascade in flight it
covers the marked region below, the work it must finish. The six other counted models give the same
picture. Mutations L32, L34 and L35 undo the mark's rules and fail `LetGoSound`; L33 (a mark that stays while
a node below is marked) fails nothing, as it needs two cascades in flight below a third rise.

## Verdict

**B as designed: disproved** (threshold 1), by a race in the counting that loops play no part in. **B with
H1, the rise side and the cascade mark: every counted model keeps every property**, with no process-wide
lock or state and one node lock at a time. The rules undone fail as `docs/tla/README.md` ("Lifetimes")
lists; the trial's second read of the counts (L27) and L33 fail nothing and are kept as not caught.

**Decided:** built in the engine by [counted-support](counted-support.md) (stage 3) and adopted with it
into 1.0.0-rc.3 (the maintainer, 2026-12-10): `Counted` with the repair reached `research-and-development`
as `effff09`, the cascade mark as `64edbab`, both merged by `4242d12`. The models, their counts and the
mutations live in `docs/tla`.

Full write-up, with every model's states, the walks' costs before the mark and the mutation tables:
`research/ownership/counted-model/README.md` at `c6b5521`.
