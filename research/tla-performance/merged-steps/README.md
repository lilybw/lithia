<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T3: merged steps

Experiment T3 of the TLA+ performance round (`HYPOTHESES.md`), from BASE `0fdd4c0`, on branch
`research/tla-performance/merged-steps`.

## Hypothesis

Some steps of `Scheduling.tla` are the model's bookkeeping between the engine's lock sections: they
read and write only their process's own variables (or shared ones no other process's step reads), and
once their process reaches them nothing else it can do is enabled. Every state in which another process
moves while one stands before such a step has a twin after it that every property reads the same way
(survey `models.md` M4; literature L13, Lipton's reduction). Merging the step into the one before it
removes those twins:

- `CloseEnd` (the close loop's end): MCCutChain from 50 769 to about 18 000 distinct states and from
  26 s to about 12 s on its invariants; on the nine models the survey's probe ran, 33-48 % of the
  states are kept.
- then, each only if it can be argued: `DrainEnd` (33 % of MCCutChain's states stand before it),
  an empty `T_Rec` (0.6 %), `FrameEnd` where a model has no `Tells` (2.7 %), `T_Pick` where there is
  no shutdown (7.6 %).

Expected on the baseline set: the Scheduling rows (MCCutChain, MCBlock, MCPortsDerived, and the
quick rows MCAsyncChain/25, MCDiamond/22, MCPortsCut/15) 1.5-3x faster; the Lifetimes rows
(MCReturn, MCReturnFast, MCLateChild, MCWriter/6) unchanged, since nothing in `Lifetimes.tla` changes.

**Disproved if** a merge loses a rule BASE catches on the affected models, a property fails on a merged
model, or the argument fails for the step (then that merge is dropped); or if the Scheduling rows are
not faster by ranges that do not overlap.

## Design

- One merge per commit. A merged step is written out (TLC has no action composition): each step after
  which the process may stand before the bookkeeping step goes past it at once when its guard holds,
  computing the bookkeeping step's writes from the step's own primed values. The bookkeeping action
  stays only where some entry to its position is left unmerged.
- Each merge's argument in this README: (1) the second half reads and writes only variables no other
  process's action reads, or writes shared ones only by commuting updates no guard reads; (2) once the
  first half is taken, the second half is the only step the process can take and stays enabled (no
  process can be stuck between the halves, so `Terminates` under weak fairness is preserved); (3) every
  invariant and property either does not read what the second half changes, or reads it so that a
  violation in the state between the halves is also one in the state after them.
- Counts move by design: recorded with `tlc.py --record` for every model that finishes here in about
  15 minutes, the others listed with their expected counts for CI. Depth-bounded quick rows keep their
  depth bound and are recorded anew.
- Gate: `tla_mutations.py` on every Scheduling rule (S1-S45) on its own model (with `--minutes` where
  its model is long; a catch is what counts), and `--tier quick`; every `.cfg` keeps its properties.

## What it could stop checking

States in which another process moved while one stood between the merged halves. If an invariant could
fail only there, merging hides it: each merge's argument says why none can. A mutation of the
bookkeeping step itself (say, `CloseEnd` returning a deferred function's scope token twice) is now a
mutation of the merged steps; it stays observable at the merged state. The engine's grain is unchanged
where it matters: every merged step is model bookkeeping or an atomic counter update, not a lock section
whose interleavings the models exist to check.

## Merges

Notation: a process `p` stands *between the halves* when it has taken the first half and not the
second. `X` is such a state, `X'` the state after `p`'s second half from it. The reduction maps each
behaviour of BASE to one of the merged spec by moving each second half left, to just after the step
that enabled it (Lipton; Cohen and Lamport 1998 with fairness). That needs (1) the second half to be a
left mover: for every step `T` of another process or `Tell`, `X -T-> Y -half-> Z` implies `X -half-> X'
-T-> Z`; (2) the second half to be the only step `p` can take between the halves, and to stay enabled
there, so no fair behaviour leaves `p` between them; (3) every property to read the dropped states `X`
no differently from their twins `X'`.

### 1. `CloseEnd` (the close loop's end)

`CloseEnd(p)` read `pc[p]`, `cl[p]`, `cd[p]`, `loc[p].live`, `loc[p].out`, and wrote `pc[p]` and, for a
deferred function's writer at `w_close`, `scope - 1`. It is now taken inside every step after which `p`
stands at a close pc with nothing pending (`Closing`, `ScopeBack`): `DrainEnd`, `CloseStep` (with the
counters it leaves), `T_AfterMark` and `T_Snap` without a run (both to `t_end`). No state has a process
at a close pc with nothing pending any more, so the action left the spec.

1. *Left mover.* `cl[p]` and `cd[p]` are written only by `p`'s own steps (`CloseStep` writes `cd[q]` and
   `loc[q]` of the hook processes it starts, which are `free`, never `p`). `pc[p]` is read by another
   process's step only in `CloseStep`'s `Fire(q)`, as `pc[q] = "f_wait"`, never a close pc. `scope` is
   read by no guard and no update: every step changes it by adding or subtracting (`SubInc`, `SubDec`,
   `W_Deliver`, `C_Deliver`, `D_Rerun`, `CloseStep`), and those commute with `CloseEnd`'s `- 1`. `Tell` reads none of
   them. So `T` is enabled at `X'` with the same effect.
2. *Not stuck.* At a close pc with nothing pending, `CloseStep` is disabled (`k > 0`) and no other
   action of `p` has a close pc in its guard, so `CloseEnd` was `p`'s only step, enabled by `p`'s own
   variables alone; under `WF_vars(ProcNext(p))` it is taken.
3. *Properties.* Invariants that read what `CloseEnd` changes:
   - `TreeCounts`, `PendingDefers`, `DefersRan`: the deferred writer `j` is in `PendingDefers` at `X` and
     out of it at `X'`, and `scope` is one lower; `TreeCounts` reads both and holds at `X` iff at `X'`.
     `DefersRan` and every invariant guarded by `scope = 0` (`ScopeConsistent`, `ResilienceConsistent`,
     `ReflowRan`, `SurvivorsRerun`, `FirstRuns`, `RefreshRan`) hold vacuously at an `X` with `p` a
     deferred writer (its token keeps `scope >= 1`), and read the same at `X` and `X'` otherwise
     (`scope` unchanged; none reads `pc` except `DefersRan`, through `p`'s token). `YieldsHeld` asks
     `scope > 0`, read the same or more strictly at `X'`.
   - `FailUndelivered` (inside `ResilienceConsistent`): `t_lclose` and `d_rclose` are in its list, and so
     are their targets, `t_fail` or `t_snap` (under the same `out = "panic"`) and `d_retire`.
   - `Quiet`, inside `Terminates == <>Quiet`: false at every `X` (`p` stands at a close pc). By (1) and
     (2), each fair behaviour of BASE maps to a fair one of the merged spec, which differs from it only
     at states `X`, replaced by `X'`. If BASE's behaviour never reaches `Quiet`, the merged one could
     reach it only at some `X'`: everyone else idle, done or free with no work, and `p` closed into
     `idle` or `done`. Then the merged behaviour passes `Terminates` where BASE's fails only if a step
     of another process leaves such a state and the behaviour never comes back. `Quiet` is not stable:
     `[][Quiet => Quiet']_vars` fails on MCDispose at BASE and merged (a ghost's spawned task is picked
     from a quiet state; `probes/chain2.log`), so this is checked another way, below (*`Terminates`*).
   No other invariant reads `pc`, `scope`, `cl`, `cd` or `loc` (`TokensConserved` reads `cl` and `cd`,
   which `CloseEnd` does not change).

Effect (one worker, under the lock, `Terminates` included): MCCutChain 50 769 to 17 983 states (depth
45 to 39), 36 s; MCDefer 821 to 289; MCShutdown 1 033 to 496; MCCutJoin 1 328 to 539; MCCutChild 1 295
to 517; MCReflowBack 685 to 261. These are the survey probe's figures exactly: `T_Snap` without a run
never reaches `t_end` with something pending in these models. 17 983 is BASE's 50 769 less the 32 786
states the survey counted with a process before `CloseEnd`: every one was a twin.

### 2. `DrainEnd` (the end of `drain_deferred`)

`DrainEnd(p)` reads `pc[p]`, `rl[p]`, `rs[p]`, `hk[p]`, `sp[p]`, `own` (for its anomaly), and writes
`hk[p]`, `sp[p]`, `pc[p]` (through `Closing`, so also `scope`), `hooks` (adds `hk[p]`'s cut reruns),
`spawned` (adds `sp[p]`'s nodes) and `anomaly`. It is now an operator, `EndDrain(p, pcv, w, sc, ow,
lc)`, of the work `w`, scope count, own counts and `loc` the step before it leaves, taken inside every
step after which `p` may stand at a drain pc with nothing to release or resume: the drain's own steps
(`ReleaseStep`, `ResumeStep`, through `SetWKD`), and the steps that start a drain whose work is easy to
compose, `FrameEnd`, `T_Mark` (to `t_mdrain`) and `T_End` (to `t_fdrain`, with the `loc` it leaves:
`live` is false). The action `DrainEnd` stays for the other starts (`T_Start`, `T_Fin`, `T_Shut`,
`T_Abandon`, `H_Eval`, `D_Retire`), where `Fin`, `ChildDelTo` and `SetWK` assign the work in pieces;
merging them would need those rewritten as functions of the work record.

1. *Left mover.* `rl[p]`, `rs[p]`, `hk[p]`, `sp[p]` are written only by `p`'s steps; `pc[p]` and `scope`
   as in merge 1. The shared writes:
   - `hooks`: read only by `CloseStep` of another process `q` settling an epoch `e` (`o = 0`), which
     then takes and clears `hooks[e]`. Every cut rerun in `hk[p]` is for an epoch in which `p` still
     holds a token: `HooksHeld == \A p : \A h \in hk[p] : cl[p][h.e] + cd[p][h.e] > 0` (the settle that
     queued it added to `cl[p]`); checked as an invariant on BASE and on the merged spec, below. By
     `TokensConserved`, `own[h.e]` counts that token, and `q` closes only its own, so `q`'s `o` is
     positive for `h.e`: `q` never settles an epoch `p` is about to publish a hook for. For the same
     reason `DrainEnd`'s anomaly (`own[h.e] = 0`) is never raised, whatever the order.
   - `spawned`: `DrainEnd` and `T_Poll` set entries (an `\/`, which commutes); `T_Pick` and `T_Drop`
     read `spawned[loc[q].n]` and clear it. `SpawnOnce == \A p : \A n \in sp[p] : ~spawned[n] /\ \A q #
     p : n \notin sp[q]` (a node joins an `sp` only while not queued, and stays queued until its task
     starts) means no `T_Pick` or `T_Drop` of a node in `sp[p]` is enabled at `X`; those of other nodes
     read and write entries `DrainEnd` does not touch. Checked like `HooksHeld`.
   - `anomaly`: written, never read by a step.
2. *Not stuck.* At a drain pc with `rl[p] = rs[p] = {}`, `ReleaseStep` and `ResumeStep` have nothing to
   take, and no other action of `p` has a drain pc in its guard: `DrainEnd` is `p`'s only step, enabled
   by `p`'s own variables alone.
3. *Properties.* `X'` differs from `X` in `hooks` and `spawned` (more entries), `hk[p]`, `sp[p]` (empty),
   `pc[p]` and `scope` (merge 1's argument). `NoAnomaly`: `anomaly` is the same. `ObligationsHeld`
   reads `spawned` monotonically (`spawned[n] => …`): a violation at `X` is one at `X'`. No invariant
   reads `hooks`, `hk` or `sp`. `FailUndelivered` lists `t_ldrain` and `d_rdrain` and their successors
   `t_lclose`, `d_rclose`, and the successors of those (merge 1). `Quiet` is false at `X` (`p` stands at
   a drain pc); `Terminates` as in merge 1.

`HooksHeld` and `SpawnOnce` hold on BASE (MCCutChain, MCDefer, MCShutdown, MCCutJoin, MCCutChild,
MCReflowBack, MCWriteBack, MCCutWriteBack, MCBlock, MCPortsDerived, MCCutFail, MCDispose: every state
of each) and on merges 1 and 2 (`probes/chain1.log`, from `probes/probe.py` with `probes/count.tla`).

Effect, invariants only, one worker (merge 1 → merge 2): MCCutChain 17 983 → 10 905 states (depth 39
→ 34), MCBlock 10 470 → 6 587, MCDefer 289 → 214, MCShutdown 496 → 402, MCCutJoin 539 → 456, MCCutChild
517 → 434, MCReflowBack 261 → 206. From BASE, MCCutChain keeps 21 % of its states.

### 3. An empty `T_Rec` (a first poll with nothing to deliver)

`T_Rec(p)` with `loc[p].ws = loc[p].cs = {}` read `pc[p]` and those two fields and wrote only `pc[p]`
(`t_rec` to `t_mark`). Only `T_Snap` (a first poll whose run is still on) leads to `t_rec`, and it now
goes to `t_mark` at once when the poll has nothing to deliver; `T_Rec` keeps the delivering branch.

1. *Left mover.* `loc[p]` is written by another process's step only for a free hook process
   (`CloseStep`), and `pc[p] = "t_rec"` is read by no other process's step or `Tell`.
2. *Not stuck.* At `t_rec` only `T_Rec` has `p`'s pc in its guard, and its guard reads `p`'s own state.
3. *Properties.* No invariant names `t_rec` or `t_mark` (`FailUndelivered` lists `t_snap` and `t_child`,
   not these); `Quiet` is false on both sides.

Effect (merge 2 → merge 3): MCCutChain 10 905 → 10 833, MCBlock 6 587 → 6 433, MCDefer 214 → 208,
MCShutdown 402 → 398; MCCutJoin, MCCutChild, MCReflowBack unchanged (`probes/chain2.log`).

### Dropped

- *`FrameEnd` merged into the step before it* (2.7 % of MCCutChain's states at BASE): it turns
  `plan[p]` into releases in `rl[p]`, and `WaitsCounted`'s `Owed` counts a plan as one release per
  parent and epoch but its releases as one per message, so two plans of one parent in one epoch read
  as 1 at `X` and 2 at `X'`: a violation at `X` need not be one at `X'` (survey M4). `Tell` also reads
  `plan`. Not argued, not merged. (The drain's end after `FrameEnd` is merged: that is merge 2.)
- *`T_Pick`* (7.6 %): it is not its own process's next step after a step of that process but is
  enabled by another process's `DrainEnd` (`spawned`); merging it there would pick a task in another
  process's step, which with `Slots > 1` chooses among tasks, and `S_Down` disables it. That is the
  ample-set form (survey M4, way 2), which needs T1 for liveness.
- *`DrainEnd` after `T_Start`, `T_Fin`, `T_Shut`, `T_Abandon`, `H_Eval`, `D_Retire`*: the same argument
  holds, but those steps assign the work in pieces (`Fin`, `ChildDelTo`, `SetWK` with `UNCHANGED`
  lists), so composing needs them rewritten as functions of the work record. What is left: 72 of
  MCCutChain's 10 833 states, 754 of MCBlock's 6 433 have a process at a drain with nothing left.

### `Terminates`

`Terminates == <>Quiet`, and `Quiet` can be left (above), so the reduction alone does not carry
`Terminates` from the merged spec to BASE: a BASE behaviour could delay a close past a transient quiet
state of the others and then never come back to `Quiet`, while its merged twin was quiet once. The
stronger `<>[]Quiet` does carry: if every fair merged behaviour is eventually always quiet, the twin of a
fair BASE behaviour is, and the BASE behaviour differs from it only at states `X`, each followed (by
fairness) by its process's second half, which lands in a state of the twin: so it reaches `Quiet`.
`<>[]Quiet` (`QuietForever`) holds on the merged spec on MCDefer, MCShutdown, MCCutJoin, MCCutChild,
MCReflowBack, MCCutChain, MCBlock and MCDispose (`probes/chain2.log`). The suite still checks `<>Quiet`
as before; the catches of S11, S16, S23 and S24 (below) show its rules are still caught.

## Results

### Equivalence gate

**Counts** (`docs/tla/models/counts.tsv`, recorded from `probes/chain2.log`, `probes/rec-a.log`,
`probes/rec-b.log`, `probes/rec-c.log`; one worker, invariants and `Terminates`, every run passing).
Every Scheduling model's full search, BASE against the merged spec:

| Model | BASE states, depth | merged states, depth | kept |
| --- | --: | --: | --: |
| MCReflowBack | 685, 58 | 206, 45 | 30 % |
| MCDefer | 821, 49 | 208, 36 | 25 % |
| MCCutWriteBack | 947, 58 | 246, 45 | 26 % |
| MCShutdown | 1 033, 43 | 398, 32 | 39 % |
| MCBinding | 1 051, 57 | 322, 44 | 31 % |
| MCWriteBack | 1 277, 63 | 335, 50 | 26 % |
| MCCutChild | 1 295, 49 | 434, 37 | 34 % |
| MCCutJoin | 1 328, 51 | 456, 39 | 34 % |
| MCPortsRecover | 5 971, 53 | 1 137, 41 | 19 % |
| MCPortsToldSource | 11 590, 45 | 1 954, 33 | 17 % |
| MCPortsDerived | 12 944, 75 | 1 681, 59 | 13 % |
| MCCutFail | 13 533, 45 | 4 145, 35 | 31 % |
| MCPortsTold | 17 087, 33 | 4 540, 25 | 27 % |
| MCPortsToldFail | 18 641, 33 | 5 210, 26 | 28 % |
| MCBlock | 30 034, 58 | 6 433, 43 | 21 % |
| MCCutChain | 50 769, 45 | 10 833, 33 | 21 % |
| MCSupersede | 50 769, 45 | 10 833, 33 | 21 % |
| MCLanding | 51 752, 49 | 11 202, 37 | 22 % |
| MCAbsorb | 53 761, 49 | 11 989, 37 | 22 % |
| MCCutReflow | 59 764, 61 | 14 390, 48 | 24 % |
| MCReflowSync | 60 906, 47 | 12 135, 35 | 20 % |
| MCKeyedRerun | 81 225, 66 | 16 689, 51 | 21 % |
| MCPorts | 81 718, 71 | 7 293, 55 | 9 % |
| MCPortsAsync | 85 321, 42 | 24 257, 32 | 28 % |
| MCCreateFramed | 88 344, 60 | 20 065, 45 | 23 % |
| MCResilience | 116 805, 101 | 43 989, 83 | 38 % |
| MCCreateRun | 136 773, 75 | 31 705, 56 | 23 % |
| MCDispose | 179 979, 69 | 39 329, 55 | 22 % |
| MCCreate | 262 058, 68 | 56 240, 51 | 21 % |
| MCGenerator | 264 669, 66 | 60 329, 50 | 23 % |
| MCCreator | 377 877, 61 | 81 173, 46 | 21 % |
| MCCreatorFramed | 404 647, 65 | 97 563, 50 | 24 % |
| MCPortsToldAsync | 459 593, 68 | 110 908, 51 | 24 % |
| MCPortsCut | 479 857, 45 | 105 321, 33 | 22 % |
| MCRecover | 538 407, 90 | 117 693, 69 | 22 % |
| MCAsyncChain | 775 839, 88 | 156 845, 66 | 20 % |
| MCReflow | 1 101 432, 80 | 220 005, 60 | 20 % |

The 37 ci and quick full rows hold 5 880 502 states at BASE and 1 288 491 merged (22 %). Of the
extended models, MCCutChildBeside (104 734 → 16 302, 45 s), MCCutMixed (129 303 → 16 389, 65 s) and
MCCutJoinBeside (182 263 → 31 388, 90 s) ran here and are recorded; so are MCCutOutside (397 728 → 58 676, 3 min) and MCCutAbsorb (608 383 → 98 446, 5 min). MCSharedTarget
and MCWhole are left to CI (BASE 1 159 561 and 2 519 575 states; by the other models' 20–25 %, about
250 000 and 550 000 expected), MCDiamond and MCCutKeyed stay bounded runs. The Lifetimes models are
untouched (`Lifetimes.tla` is unchanged).

**Catches.** `tla_mutations.py` on each rule's own model (`probes/mut1.log`, `probes/mut2.log`): all 45
Scheduling rules caught, each by the property its table names, mostly sooner: S1 at 8 155 states
(BASE 12 189), S2 9 120 (25 372), S5 on MCWhole 262 184 (775 477), S11, `Terminates` on MCCreator,
77 761 in 185 s (303 813, 9 min), S16 4 861 (14 661), S23 56 911, S24 12 543, S33 6 283 (26 013), S35
on MCCutAbsorb 78 580 (343 635), S36 14 636 (58 732). One differs in the property: S38 (MCPortsDerived)
now fails `AbsorbedReleased` at 105 states, where the table names `ScopeConsistent` (1 614 at BASE);
with `AbsorbedReleased` taken out of the `.cfg`, the mutated merged spec fails `ScopeConsistent` at
517 states (BASE: at about 1 400), so the table's property still catches it (`probes/s38.log`). The quick tier (`tla_mutations.py --tier quick`, `probes/mutq.log`) catches 43 of 45, missing
S5 and S35 as at BASE, the four `Terminates` rules through `NotStuck`; S11 is caught on
`MCCreatorFramed/30` (row 9) where BASE catches it too: `MCCreator/20`, its own row, misses it at BASE (26 869 states) as merged
(20 935).

**Properties.** Every `.cfg` checks what it checked at BASE; no property, constant or model changed.
`HooksHeld` and `SpawnOnce`, which merge 2's argument rests on, hold on twelve models at BASE and on
the merged spec, and `<>[]Quiet`, which carries `Terminates` to BASE (Merges, *`Terminates`*), on eight
merged models (`probes/chain1.log`, `probes/chain2.log`).

### Measurement

CI run 46979672615 at `7e16bc3`, one runner per row, five repeats, rolling jar `faafd17`
([`measure.json`](measure.json)); in CI a row counts outside 0.6–1.6 without overlap, the set outside
0.9–1.1 (PROTOCOL.md). The set: 682.2 s → 455.0 s, **0.667** median (0.689 by the fastest runs),
faster. MCCutChain 77.5 → 21.8 s (**0.282**, fastest 0.286), MCBlock 111.2 → 20.8 s (**0.187**, 0.289),
MCPortsDerived 60.5 → 10.0 s (**0.164**, 0.250): faster, ranges apart. The Lifetimes rows overlap
(MCReturn 0.978, MCReturnFast 0.755, MCLateChild 1.032, MCWriter/6 1.008), as expected. States per
second fall on two of the three full rows (MCCutChain 655 → 496, MCPortsDerived 214 → 169, MCBlock
270 → 309): a merged step evaluates `CloseDone` and `EndDrain` where it ends, so it costs more, and
the states it removes were the cheap ones; the run time follows the states, 3.5 to 6 times fewer.

The depth-bounded rows do not compare like for like. A merged step does in one step what took two or
three, so a search to depth D reaches behaviours BASE reaches only deeper: every BASE state within D
steps is reached within D merged steps, or its twin is, so the merged row checks a superset of BASE's
row, but it is a different search. MCAsyncChain/25 holds 15 317 states against 28 375 (0.498,
overlapping), MCDiamond/22 17 821 against 19 037 (0.965) and MCPortsCut/15 24 423 against 25 307
(1.101, a costlier step on fewer states). Over the 32 Scheduling quick rows the merged searches hold
692 939 states against 1 060 040 (65 %); only MCCutKeyed/40 (78 011 → 117 187, three minutes here)
and MCSharedTarget/30 (23 315 → 24 948) grew. 
**The quick tier's bounds.** Keep every bound but one. At an unchanged bound a merged row checks a
superset of what BASE's row checks (above), so its catches cannot fall, and they did not: 43 of 45
Scheduling rules, missing S5 and S35 as BASE does, each caught on the same row as at BASE (S11 on
`MCCreatorFramed/30`, as at BASE, whose `MCCreator/20` misses it too). Lowering the bounds to give
BASE's state counts back would trade that superset for time the tier no longer needs: its Scheduling
rows hold 65 % of BASE's states. The exception is `MCCutKeyed/40`, which grew to 117 187 states and
three minutes, the slowest row of the tier: at depth 33 it holds 30 843 states (33 s) and still
catches S27, its only rule, at 27 852 states, as at 36 (54 691) and 40 (`probes/keyed.log`); the row
is now `MCCutKeyed/33`. MCAsyncChain/25, MCDiamond/22 and MCPortsCut/15, the baseline set's quick rows,
keep their bounds: no rule is assigned to them (they guard their models' invariants and `NotStuck`), and their times in CI are 0.498, 0.965 and 1.101 of BASE's, within the A/A band. Of
the commits after `7e16bc3`, only this row changes a model's search (`counts.tsv`), and it is not in
the baseline set: no row of the CI measurement needs measuring again.

## Conclusion

**Adopt.** Merging the three bookkeeping steps keeps 20–25 % of the states of almost every Scheduling
model (9–39 %; 22 % over the 37 full ci and quick rows) and makes the full Scheduling rows of the
baseline set 3.5 to 6 times faster in CI (MCCutChain 0.282, MCBlock 0.187, MCPortsDerived 0.164; the
set 0.667, 0.689 by the fastest runs, Lifetimes untouched), against a predicted 1.5–3×. The gate holds:
all 45 Scheduling rules caught on their own models, each by its table's property (S38 first by
`AbsorbedReleased`, and by `ScopeConsistent` without it), most at fewer states; the quick tier catches
the 43 it caught; every `.cfg` checks what it did. Each merge rests on a stated reduction (left mover,
not stuck, properties read twin states alike), with the two invariants it needs checked, and one gap
of `<>Quiet` itself closed by `<>[]Quiet` on eight models.

What it costs: the spec's grain is no longer one step per lock section for three bookkeeping steps
(`docs/tla/README.md`, *Merged steps*, says which), a new step that leaves a process at a close or
drain pc must go through `Closing` or `EndDrain`, and a merged step costs more per state (MCCutChain
655 → 496 states per second in CI).

For adoption: record MCSharedTarget and MCWhole from CI (`tlc.py --record-from`); MCCutChildBeside,
MCCutMixed, MCCutJoinBeside (under 2 minutes here), MCCutOutside (3) and MCCutAbsorb (5) could move
from `extended.yml` to the ci tier. T8 (reset data no path reads) and T1 combine with this: T1's
`Progress` and `Acyclic` would replace the `<>Quiet` argument; T4's writer symmetry is orthogonal.
Not done: `FrameEnd` and `T_Pick` (dropped, Merges), and `DrainEnd` after the six steps that assign
their work in pieces (754 of MCBlock's 6 433 states remain before it).
