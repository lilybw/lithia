<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Survey: the specs and the model suite

A review of `docs/tla/Scheduling.tla`, `docs/tla/Lifetimes.tla` and the 62 models at `BASE` (0fdd4c0)
for ways to make TLC faster without checking less, in the sense of [PROTOCOL.md](../PROTOCOL.md)'s
equivalence gate. Each finding gives its evidence (file, line, numbers), the expected effect and what
it could stop checking. The candidates to try first are at the end.

## How the numbers were taken

Probes ran on scratch copies of `docs/tla`, never in the repository: TLC 2026.11.19 (rev bc1b506, the
jar in `target/`), one worker, `-Xmx3g`, under the machine's CPU lock, beside a profiling agent's
runs. Times are TLC's own `Finished in`, lock waits excluded; one run each, so a difference under
about 10 % means nothing (the protocol's three alternating repeats are for the experiments). Line
numbers are `Scheduling.tla` and `Lifetimes.tla` at `BASE`. The probe modules (`Counts`, `Ample`,
`Sym`, `LRank`, `AcyMCCutChain`) and the `CloseEnd` merge (`close-merged.diff`) are in
[models-probes/](models-probes); each runs from a copy of `docs/tla/models` with a model module that
extends it and the model's constants.

The reference point is `MCCutChain` (= `MCSupersede`, M6): 50 769 states, depth 45.

| `MCCutChain` with | States | Time |
| --- | --: | --: |
| `BASE` (invariants, `Terminates` under one `WF` per process) | 50 769 | 84 s |
| one `WF` over all processes (M2) | 50 769 | 56 s |
| no `Terminates`, invariants only | 50 769 | 25–26 s |
| no `Terminates`, `Progress` invariant in its place (M1) | 50 769 | 29 s |
| no `Terminates`, no `AbsorbedReleased` | 50 769 | 26 s |
| no `Terminates`, no invariants | 50 769 | 20 s |
| no `Terminates`, `Progress`, local steps taken first (M4) | 25 249 | 12 s |
| no `Terminates`, writer symmetry as a view (M5) | 25 385 | 16 s |
| no `Terminates`, observer variables out of the fingerprint (M9, not sound) | 36 339 | 15 s |

## M1. `Terminates` costs two thirds of a scheduling run; an invariant can check it

**Evidence.** Every one of the 62 `.cfg` files lists `PROPERTIES Terminates` (Scheduling `<>Quiet`,
`Scheduling.tla` 1556–1559; Lifetimes `<>[]Quiescent`, `Lifetimes.tla` 553–556, 585). TLC keeps the
behaviour graph for it, evaluates every fairness conjunct on every state and transition, and checks it
again every few minutes and at the end. On `MCCutChain` the run takes 84 s with it and 25 s without;
`docs/tla/README.md` (Quick tier) measured 2.6 to 2.9 times on the scheduling models it tried. For
Lifetimes it costs less: `MCReturn` (23 240 states) takes 69 s with it, 52 s without, 56 s with the
`Progress` invariant below in its place; one fairness condition there, and the per-state work of
`Refs` (M11) dominates.

**The argument.** Both specs are finite, and no state graph explored here has a cycle:

- *Lifetimes*, proved: every step lowers, lexicographically, `<<budget, |live|, Σ stage of creating,
  #threads disposing, |bodies|, #threads rising, Σ sweep phase>>` (stage hold 3, register 2, orphan 1;
  phase 4·[queue ≠ {}] + 2·[taken ≠ {}] + [keep ≠ {}]). Outside steps spend `budget` (`Outside`, line
  164; `LeaseEnd` too); `Free` shrinks `live`; `CreateHold`/`CreateRegister`/`CreateOrphan` advance
  the creation; `DisposeTear` empties `disposing`; `BodyDrop` drops a body; `RiseEnd` ends a rise;
  `SweepBegin`, `SweepEnd`, `KeepDrop` move one sweep 4 → 2 → 1 → 0. Each raises only later
  components. TLC checks this as an action property, `[][LexLess(Rank', Rank)]_vars` (probe
  `LRank.tla`): it holds on `MCReturn` (23 240 states, 58 s with `Progress`, against 69 s with
  `Terminates`) and `MCDisposal` (71 693 states).
- *Scheduling*, observed: the graphs of `MCReflowBack`, `MCDefer`, `MCCutWriteBack`, `MCShutdown`,
  `MCBinding`, `MCWriteBack`, `MCCutChild`, `MCCutJoin` (dumped with `-dump dot`, 685 to 1 328 states,
  1 716 to 3 824 edges) and of `MCFastRise`, `MCSkip` (Lifetimes) have no strongly connected component
  larger than one state and no self-loop. Nor do `MCPortsRecover` (5 971 states), `MCCutFail` (13 533),
  `MCCutChain` (50 769, 164 022 edges) and, in Lifetimes, `MCLateChild` (13 842) and
  `MCReturn` (23 240), streamed through a pipe into the same check. TLC can check this itself: under `Init /\
  [][Next]_vars` with no fairness at all, `Acyclic == <>[][UNCHANGED vars]_vars` fails exactly on a
  behaviour that changes the state infinitely often, which in a finite graph is a cycle. It fails on a
  three-state toy cycle as it should, and holds on `MCCutChain` (50 769 states, 27 s with no invariants
  against 20 s without the property: liveness without fairness conditions is cheap). A variant function
  for Scheduling, checked as an action property, would be cheaper still: clock, `nextE`, `made`,
  `ghost`, `started` only grow, and within an epoch work moves down the topological order (a multiset
  ordering over obligations), but runs that start without a clock tick (gated nodes woken and gated
  again) need care.

With no cycles every behaviour is finite, so a fair one ends in a state where no fair action is
enabled. Hence:

- Lifetimes (`WF_vars(Internal)`, line 548): `Terminates` holds exactly when every reachable state
  satisfies `Quiescent \/ ENABLED Internal`. Outside actions are not fair, so a behaviour may stop
  wherever `Internal` is disabled.
- Scheduling (`\A p : WF_vars(ProcNext(p))`, line 1442; `Tell` is not fair): `Progress == Quiet \/ \E p
  \in Procs : ENABLED ProcNext(p)` implies `Terminates`. The converse fails only for a stuck state
  reached solely through `Quiet` states; after `Quiet` only a ghost's pick or a shutdown's drop can run
  (`ObligationsHeld`, line 1480), and both return to `Quiet`. So `Progress` is the stronger check.

**Catches.** The four rules only `Terminates` catches (S11, S16, S23, S24) are caught by the quick
tier's `NotStuck`, the same shape of invariant (quick-tier logs of 2026-12-01: S16 on
`MCCreateRun/30` at 10 914 states, S24 on `MCReflowSync/30` at 16 610, S23 and S11 on
`MCCreatorFramed/30` at 145 003 and 147 817). An invariant fails at the first stuck state in
breadth-first order, where `Terminates` reports after the whole graph: S11 takes 9 minutes on
`MCCreator` today.

**Expected effect.** On the scheduling models about 2.3 times faster with `Acyclic` kept, 2.5–3.4
without it; on the lifetimes models about 1.2 times; `Progress` costs `MCCutChain` 4 s of
29 (its `ENABLED` per state). The bounded runs of `MCDiamond` and `MCCutKeyed` get three times as far
in their 270 minutes, and may finish. It also makes M5 (symmetry) sound, which TLC does not promise
under liveness.

**What it could stop checking.** A livelock: a fair cycle that never reaches `Quiet`. None exists where
the graph is acyclic, so the replacement for `PROPERTIES Terminates` is `INVARIANT Progress` plus
`PROPERTIES Acyclic` under a fairness-free spec, which together say exactly what `Terminates` says (or
a variant function as an action property, cheaper still, where one is written). On `MCCutChain` that
should take about 37 s (the parts measured apart: 20 s search, 6 s invariants, 4 s `Progress`, 7 s
`Acyclic`; not run together) against 84 s, with nothing given up. Dropping `Acyclic` too gives the full
2.9 times but rests on the graphs staying acyclic; a weekly run with it would watch that.

## M2. One fairness condition instead of one per process

**Evidence.** `Spec == Init /\ [][Next]_vars /\ \A p \in Procs : WF_vars(ProcNext(p))` (line 1442):
`MCCutChain` has 5 processes, so 5 `WF` conjuncts, each an `ENABLED` per state and an action test per
transition in the liveness graph. With `WF_vars(\E p \in Procs : ProcNext(p))` the same model takes
56 s instead of 84 s and `Terminates` holds.

**Why it checks at least as much.** On these finite specs every behaviour fair to each process is
fair to the disjunction (a state where some `ProcNext(p)` stays enabled forever with no step violates
`p`'s own condition), so the weaker fairness admits more behaviours and `<>Quiet` over them is the
stronger claim. It differs only where a cycle starves one process while others move, which M1 says
does not occur.

**Effect.** 1.5 times on `MCCutChain`; the fallback if M1's acyclicity cannot be shown for a model.
Nothing is lost.

## M3. Liveness checked once, at the end

**Evidence.** With `Terminates`, TLC checks the partial graph periodically ("Checking temporal
properties for the current state space", every minute or so in the `MCCutChain` log) and again at the
end; each check walks the whole graph so far. TLC has a hidden `-lncheck final` option (present in
this jar's `tlc2.TLC`) that checks only at the end. On `MCCutChain` it changes nothing (83 s against
84 s: each periodic check took under a second); the cost of `Terminates` there is building and
checking the graph, not repeating the check.

**Effect.** Unmeasured where it could matter, the hour-long models whose graphs are large when each
periodic check runs; nothing is lost on a finished run (a violation is reported later, not missed).
Bounded runs stopped by time would check liveness never instead of on a prefix, so it pairs with M1
rather than standing alone there.

## M4. Steps no other process can tell apart: up to two thirds of the states

**Evidence.** Several steps of a process read and write only that process's own state, or commute with
every step of every other process; each splits the process's progress into two positions, and every
state of the other processes is explored once with the process before the step and once after it. A
counting probe (`Counts.tla`: a `TLCSet` register per condition, bumped by an invariant, one worker,
read by a `POSTCONDITION`) counted the states of `MCCutChain` in which some process stands before such
a step:

| Step (line) | What it touches | States of `MCCutChain` with a process before it |
| --- | --- | --: |
| `CloseEnd` (683) | its own `pc` (and `scope`, for a deferred function's writer) | 32 786 (65 %) |
| `DrainEnd` (571) | publishes `hk` into `hooks`, `sp` into `spawned` | 16 674 (33 %) |
| `T_Pick` (862) | `spawned[n]`, its `pc` | 3 846 (7.6 %) |
| `FrameEnd` (505) | its own `plan`, `rl`, `ev`, `pc` | 1 364 (2.7 %) |
| `T_Rec` with nothing to deliver (1087) | its own `pc` | 288 (0.6 %) |
| any but `DrainEnd` | | 34 992 (69 %) |

None of these is a lock section of the engine. `CloseEnd`, `FrameEnd` and an empty `T_Rec` are the
model's bookkeeping between the engine's sections (the close loop's end, the framing walk's end, a
`deliver_into` with nothing in it). `T_Pick` is tokio polling the task before `start_run`.
`DrainEnd` is the end of `drain_deferred`.

**Why each commutes.**

- `CloseEnd`, `FrameEnd`, empty `T_Rec`: they write only the process's own variables. Others read
  them only in properties: `Quiet`, `FailUndelivered` (both sides of `t_lclose` are in its list),
  `PendingDefers` and `TreeCounts` (consistent on both sides), `OwesTo` and `Owed` for `plan`/`rl`
  (`FrameEnd` turns a plan into the releases it stands for). Exception: `Tell` (line 1436) raises a
  plan's carry, so `FrameEnd` does not commute with it in the four `MCPortsTold…` models; leave it
  out there.
- `T_Pick`: `spawned[n]` is set only by `DrainEnd` from `sp`, and `n` joins an `sp` only while
  `~queued[n]` (`Decide` line 306, `ResumeStep` 564, `Fin` 1208/1221, `T_End` 1058, `Settle`/`Join`
  via `WholeDue` 223, `T_Poll` via `Resumes` 951), while a picked task's node stays queued until
  `T_Start`. It does not commute with `S_Down` (line 841): after a shutdown a picked task still
  starts its run, a behaviour the README names. Leave it out where `Shutdown = TRUE` (`MCShutdown`).
- `DrainEnd`: a left mover. Its `spawned` only enables the picks of nodes in `sp`, which no other
  step touches; its hooks are for epochs in which the process still holds a token to close (the
  settle that queued the hook added to its `cl`, lines 241–242), so no other process can settle those
  epochs before it, and `anomaly` cannot differ. `ObligationsHeld` and `NoAnomaly` only get worse
  across it, so a violation before it remains after it.

**Two ways to cash it in.**

1. *Merge* the step into the one before it. Done for `CloseEnd` in a probe (`vclose`: the last
   `CloseStep`, `DrainEnd` and `T_AfterMark` go past the close's end when nothing is left pending;
   `CloseEnd` stays for the one entry left, `T_Snap` without a run). Every model tried passes every
   invariant, and `Terminates` where it ran:

   | Model | `BASE` | `CloseEnd` merged | Share |
   | --- | --: | --: | --: |
   | `MCCutChain` (no liveness) | 50 769, depth 45, 26 s | 17 983, depth 39, 12 s | 35 % |
   | `MCAbsorb` (no liveness) | 53 761, depth 49 | 19 387, depth 43, 15 s | 36 % |
   | `MCDispose` (no liveness) | 179 979, depth 69 | 59 483, depth 61, 48 s | 33 % |
   | `MCBlock` | 30 034 | 10 470 | 35 % |
   | `MCDefer` | 821 | 289 | 35 % |
   | `MCShutdown` | 1 033 | 496 | 48 % |
   | `MCCutJoin` | 1 328 | 539 | 41 % |
   | `MCCutChild` | 1 295 | 517 | 40 % |
   | `MCReflowBack` | 685 | 261 | 38 % |

   `MCCutChain`'s 17 983 is exactly 50 769 less the 32 786 states the counting probe found with a
   process before `CloseEnd`: every one of those was a duplicate. The 17 rules assigned to these
   models (S2, S3, S6, S7, S12, S13, S19–S22, S25, S26, S28, S29, S32–S34) are all still caught, each
   by the property the table names, mostly sooner (S2 at 15 150 states against 25 372, S33 at 11 509
   against 26 013).
2. *An ample set of one step*, without touching any step: `NextR == IF \E p : LocalReady(p) THEN
   LocalStep(CHOOSE p : LocalReady(p)) ELSE Next` (probe `Ample.tla`), the partial-order reduction's
   ample-set condition with a single independent, invisible step; the cycle condition holds where M1
   holds. All five steps, with `Progress`: `MCCutChain` 25 249 states (50 %) in 12 s, `MCAbsorb`
   27 677 (51 %), `MCDispose` 77 286 (43 %), `MCCreateFramed` 41 442 (47 %), every invariant
   holding. S2, S32, S33, S34 are still caught on `MCCutChain` by the table's properties (at 20 593,
   1 104, 15 933, 532 states), and so are S3 on `MCAbsorb` (2 283), S6 and S7 on `MCDispose` (144,
   148) and S15 on `MCCreateFramed` (12 841, against 16 122 at `BASE`). The ample set keeps the
   state where the process arrives before the step, which merging removes, so merging gains more;
   merging all five is not measured.

**What it could stop checking.** States where another process moved while this one stood before the
step; each has a twin after the step, reached in the reduced graph, on which every invariant reads
the same. One gap: `WaitsCounted` counts a plan as one owed release per (parent, epoch) and its
releases as one per message (lines 1467–1470), so two plans of one parent in one epoch count 1
before `FrameEnd` and 2 after; a mutation that overcounts waits by exactly that could be seen only
before. S29 is the rule to rerun. Merging keeps `Terminates` meaningful (a merged behaviour is an old
one with the local step taken at once, and `vclose` passes it); the ample set changes the next-state
relation, so with it liveness needs M1 first.

## M5. Writer symmetry: 18 models have two or three interchangeable writers

**Evidence.** A writer process is `<<"W", i>>` with local state `loc[p].todo = Batches[i]` (lines 73,
109); its id appears nowhere else but as a key of the per-process functions (`pc`, `fr`, `plan`, `rl`,
`sp`, `hk`, `cl`, `cd`, `sd`, `ev`, `rs`, `loc`) and in `DeferJ`/`DeferProc` (lines 71–72, 602).
`wlog` records an outside write as `<<0, s, t>>`, routing sets hold node ids, epochs are numbered by
delivery order, not by writer; no `CHOOSE` ranges over processes. So with equal batches and no
deferred function the spec is symmetric in the writers, and so is every property (each quantifies
over `Procs`). Models with two or more equal batches and `DeferredBy = {}`: `MCAsyncChain`,
`MCCreateRun`, `MCCreator`, `MCCreatorFramed`, `MCCutAbsorb` (three), `MCCutChain`, `MCCutFail`,
`MCCutKeyed`, `MCDiamond`, `MCGenerator`, `MCKeyedRerun`, `MCLanding`, `MCPortsAsync`, `MCPortsCut`,
`MCRecover`, `MCResilience`, `MCSupersede`, `MCWhole`: most of the suite's cost, the two bounded
models among them.

A probe without changing the spec: `VIEW` the writers' local data as a bag (`Sym.tla`: a function
from each writer's tuple to how many writers have it), so states that differ only by which writer is
which are one. On `MCCutChain`, with every invariant: 25 385 states (50.0 %), 16 s against 26 s.

**Effect.** Up to 2 times fewer states with two writers, 6 with three (`MCCutAbsorb`), less the cost
of computing the view (or TLC's canonical form) per generated state. Done properly: writers as model
values (`CONSTANT Writers`, `Batches` a function on them) and `SYMMETRY Permutations(Writers)`.

**What it could stop checking.** Nothing for invariants, if the symmetry is exact. Under liveness TLC
does not promise soundness with symmetry, so it needs M1. A deferred function names its writer by
index (`DeferredBy = {<<1, 2>>}`), so `MCDefer` and the `MCPorts…` models with defers stay as they
are; `Lifetimes` threads start with different handles (`Hold0`) in every model but `MCFastRise`.

## M6. `MCSupersede` and `MCCutChain` are one model, and `MCLanding` contains it

**Evidence.** The two differ in `MaxClock` 5/4, `MaxEpochs` 6/4 and `Changing` {2, 3}/{2}. Node 3 has
no children, and a node without children never changes (line 970), so `Changing` is the same; and an
invariant `clock <= 4 /\ nextE <= 5` holds on all of `MCSupersede` (probe `MCSupDup`: 50 769 states),
so its larger bounds are never reached. Same transitions, same 50 769 states, depth 45, same
invariants. `MCLanding` is `MCCutChain` with `Landing = TRUE` (constants diffed): under
`ReadsStamped` the land step changes nothing another step reads (README, line 94), so every
`MCCutChain` behaviour is an `MCLanding` behaviour with each land followed at once by its stamp, and
the properties read the same there (`ReadFrom` gives `t - 1` instead of `t`, and no version equals a
stamp it does not carry, so `version[q] > ReadFrom(r, t)` does not change). 51 752 states against
2 × 50 769.

Likewise `MCPortsToldFail` is `MCPortsTold` with `Panics = {2}` and nothing else; `Panics` only adds
the outcome `"panic"` (line 948), so `MCPortsTold`'s behaviours are a subset, with the same
invariants (17 087 against 18 641 states).

**Effect.** Drop `MCSupersede` and `MCCutChain` (and their quick rows) and assign S2, S32, S33, S34 to
`MCLanding`; drop `MCPortsTold` and assign S42–S44 to `MCPortsToldFail`. About 100 000 states and
three minutes off the ci tier (more with liveness). Probed: every moved rule is caught on its new
model by the property the table names, S2 at 38 105 states (`MCSupersede`: 25 372), S32 at 2 733,
S33 at 26 499, S34 at 981, S42 at 917, S43 at 1 005, S44 at 726.

**What it could stop checking.** Nothing reachable; a mutation could in principle take longer to
surface in the larger model. Each moved rule must be rerun on its new model.

## M7. Bounds larger than the model ever reaches cost per state

**Evidence.** `own`, `sub`, `settled`, `epPar`, `wlog`, `hooks` and each process's `cl` and `cd` are
functions over `1..MaxEpochs`, and `TokensConserved`, `CloseStep`, `CloseEnd` and `LinkEps` quantify
over all epochs. `MCSupersede` (`MaxEpochs` 6) explores exactly `MCCutChain`'s states (`MaxEpochs` 4,
M6): 31 s against 26 s without liveness, 19 % more for two unused epochs and a clock bound never
reached. Which models leave epochs unused is not recorded: `NoAnomaly` only says they never run
out.

**Effect.** About a fifth per state where a model's `MaxEpochs` exceeds what it uses, with the
state count unchanged. An audit: run each model once with `nextE <= K` as an invariant for the
smallest `K` that holds (in CI for the large ones), set `MaxEpochs` to `K - 1`. `MaxClock` is a real
bound on bodies and must not move.

The same holds for cut-rerun processes. A cut needs a writer on the chain (`cut |-> @ \/ c \in wr2`,
lines 473 and 538), and only a body's write routes a writer (`T_Rec`, `ChildDel` with `{n}`); outside
writes, creations and disposals route `{}`. So in the 47 scheduling models whose `Targets` are all
empty, no hook is ever made, and the `<<"H", 1>>` process (`MaxHooks = 1`) never leaves `"free"`: a
constant part of every state, a `ProcNext` tried in every state, and one of the `WF` conjuncts of M2.
`MaxHooks = 0` there leaves the counts alone (`NoAnomaly` would flag a hook with no slot): on
`MCCutChain` 50 769 states, 23 s against 26 s without liveness, but 110 s against 84 s with it: one run
each on a shared machine, so unexplained and to be measured properly before it is believed either way.

**What it could stop checking.** Nothing if the count is unchanged; a bound that is reached changes
the count and is out of scope.

## M8. Invariants cost about a fifth; three are worth rewriting

**Evidence.** On `MCCutChain` without `Terminates`: all invariants 25–26 s, none 20 s, and the
counting probe (one cheap invariant) 21 s. So invariants are about a fifth of a run without
liveness, and under a tenth of one with it. `AbsorbedReleased` is not the cost the tla-modeler
memory recorded ("ChangesSeen makes TLC ~2x slower per state", timed with liveness on): dropping it
alone saves 0–1 s of 26.

- `WaitsCounted` (lines 1467–1471) evaluates `Owed(q, c, e)`, a `SumP` over every process (a
  recursive `CHOOSE`, quadratic in `|Procs|`) building a function per call, for every parent `q` of
  every entry, though almost every wait `w[q]` is 0 and `0 <= Owed` always. Guarding it with
  `w[q] > 0 =>` is the same predicate.
- `TokensConserved` (lines 1450–1455) sums, for every epoch, over every node twice and over every
  process, most terms 0. Summing over the members that add something
  (`SumP({p \in Procs : cl[p][e] + cd[p][e] # 0}, …)`) gives the same totals.
- `Carried` (lines 609–616), used by `ChangesSeen`: a recursive function applied three times per level
  (`C[r]` in line 615, and `C[q]` three times in line 630), which TLC evaluates again at each
  application, so a chain of depth d costs 3^d evaluations. `LET cr == C[r] IN` binds it once. Small
  for N ≤ 6, but it grows with any longer chain a future model adds.

Both rewrites together (probe `VInv.tla`, `WaitsCounted` and `TokensConserved` replaced): 22 s against
26 s, the same 50 769 states; most of the 6 s the invariants cost.

**Effect.** About 15 % of a run without liveness (a few per cent with it); the same states. **What
it could stop checking:** nothing, the predicates are equal.

## M9. Observer variables inflate the state space by 40 %; `settled` is never read

**Evidence.** Variables that no action reads, only properties (directly or through `Justified`,
`Carried`, `LaterWrite`, `Stale`): `relAt`, `linkAt`, `started`, `refreshDue`, `reflowAt`, `dueAt`,
`readAt`, `pchg`, `undelivered`, `loc[p].tk`, and `broken`, `glitch`, `anomaly` (constant in a passing
run). A view without them (`BView` in `Counts.tla`) leaves `MCCutChain` with 36 339 of 50 769 states
(15 s instead of 25): 28 % of its states differ only in what the properties remember.
`settled` (line 118) is written by `CloseStep` (line 662) and read by nothing, not even a property.

**Effect and what it could stop checking.** Dropping them through `VIEW` is **not** sound: TLC would
evaluate the properties on one member of each class only, and `ScopeConsistent`, `AbsorbedReleased`,
`ReflowRan`, `SurvivorsRerun`, `FirstRuns`, `RefreshRan` read them. The figure bounds what a redesign
could gain: properties checked at the step that decides them (as `broken` already does for
`CreatorFirst`, `SeededFirst`, `WholeTogether`, `PortsPrecise`), so the history they need need not
stay in the state. `AbsorbedReleased` resists that: its deep clause (via `Carried`) reads versions that
epochs still under way may change after the checked epoch settles, so it is a property of every later
state, not of the settling step. Removing `settled` changes no count if it equals `e \in epOn /\
own[e] = 0`; it saves a little memory.

## M10. 24 models, the costliest among them, have no mutation assigned

**Evidence.** `tla_mutations.py` names one model per rule. 38 models carry the 54 rules; these 24 carry
none (states from `counts.tsv`): `MCDiamond` (bounded, 270 min), `MCReflow` 1 101 432, `MCAsyncChain`
775 839, `MCPortsCut` 479 857, `MCPortsToldAsync` 459 593, `MCCutOutside` 397 728, `MCCutJoinBeside`
182 263, `MCCutMixed` 129 303, `MCResilience` 116 805, `MCCutChildBeside` 104 734, the lifetimes
models `MCGenerationFast` 101 780, `MCDisposalFast` 93 074, `MCWriterFast` 91 167, `MCKeyedFast`
87 730, `MCGeneration` 78 358, `MCScoped` 77 166, `MCWriter` 66 731, `MCReturnFast` 36 236,
`MCReturn` 23 240, `MCLateChildFast` 12 695, and `MCPortsToldFail`, `MCWriteBack`, `MCBinding`,
`MCCutWriteBack`. That is 4.4 million of the 11.9 million states of the finite models (37 %), plus the
single most expensive job.

So the smallest set that catches every recorded rule is at most the 38 assigned models, 36 after M6;
checking each rule against every model (a 54 × 62 matrix, extended-tier hours) would shrink it
further. That set is not an equivalence: the 24 explore behaviours no recorded rule needs, which is
what they are for. The README gives each one's purpose (`MCDiamond`: glitch freedom with one side
unchanging; `MCAsyncChain`: child epochs and protected runs; `MCResilience`: a recovered child
restored without a run; the `…Beside` and `MCCutOutside` cases of the cut-off), so the finding is a
gap in the mutation table: the tla-models skill's step 5 asks for a rule each new model catches.

- `MCDiamond` has one already, unrecorded as code: README lines 434–441, "a frame that meets an entry
  already open adds no wait", fails `ScopeConsistent` on `MCDiamond` at 131 383 states. Adding it to
  `tla_mutations.py` gives the most expensive model a catch.
- Mutation evidence also says where constants could shrink: S1, the only rule on `MCSharedTarget`
  (1.16 million states, extended), fails at 12 189 states; S8 on `MCWhole` (2.5 million) at 5 006;
  S27 on `MCCutKeyed` at 58 602. Shrinking any of them checks less and needs the README's argument
  for every dropped behaviour, so it is a later step, after M1, M4 and M5 have shown what they leave.

## M11. `Lifetimes.tla`: `Torn` and `Refs` recomputed in every use

**Evidence.** `PP(n)` (line 93) evaluates `Torn == ghost \ UNION {disposing[t] : t \in Thread}` at
every call; `Refs(n)` (lines 95–103) calls `PP(c)` for every live `c`, so one `Refs` costs `|live|`
`Torn`s, and `Visible`, `Vis`, `Quiescent` (`\A n \in live : Refs(n) > 0`) and `Free`'s guard for
every thread and node call `Refs`. TLC does not cache a definition that reads variables. Passing a
`Torn` computed once per step (as `SuccIn`/`PredIn` now take `V`) would cut it. Effect: likely tens of
per cent of the lifetimes models' time, all of which are small; the profile should say. Same states.

## M12. The quick tier's `NotStuck` asks for the wrong enabledness

**Evidence.** `tlc.py` writes `NotStuck == Quiet \/ ENABLED Next` (`shallow`, `.github/scripts/tlc.py`
line 75). In `Lifetimes.tla`, `Next` includes the outside actions (line 541), which are not fair: a
state where a sweep can never finish still satisfies `NotStuck` while another thread may clone a
handle, so the quick tier sees it only once the budget is spent, if within the depth bound. In
`Scheduling.tla`, `Next` includes `Tell` (line 1441), which is not fair and is enabled exactly when
an obligation is open, the case `NotStuck` is meant to catch (`MCPortsTold…`). M1's predicates,
`ENABLED Internal` and `\E p \in Procs : ENABLED ProcNext(p)`, are the ones `Terminates` implies.

**Effect.** Checks more, at the same cost. **What it could stop checking:** nothing.

## M13. Smaller things

- `docs/tla/README.md` line 150 gives `MCWhole` 4 278 523 states; `counts.tsv` has 2 519 575.
- `Changing` lists nodes without children in `MCAsyncChain`, `MCSupersede`, `MCCutChild` and others;
  such a node never changes (line 970), so the constant reads as if it did. Harmless, but it hid M6.

## Candidates to try first

1. **M4, `CloseEnd` merged into the step before it.** 33–48 % of the states on nine models (35 % of
   `MCCutChain`, exactly the duplicates the counting probe predicted), every invariant and
   `Terminates` holding, all 17 rules assigned to those models still caught by their properties. Then
   `DrainEnd`, `T_Pick` without shutdown, `FrameEnd` without `Tells`, empty `T_Rec`.
2. **M1, `Terminates` as `Progress` plus a fairness-free `Acyclic`.** About 2.3 times on the
   scheduling models (84 s to about 37 s on `MCCutChain`), 1.2 on lifetimes, with nothing given up:
   `Acyclic` fails on a cycle (toy) and holds on `MCCutChain`; the Lifetimes variant function holds on
   `MCReturn` and `MCDisposal`; the four `Terminates`-only rules are caught by `NotStuck` already. M2
   (one `WF`, 1.5 times, strictly stronger) is the fallback.
3. **M5, writer symmetry.** `MCCutChain` 25 385 states (50.0 %), 16 s against 26 s; 18 models, the
   two bounded ones among them, 6 times possible on `MCCutAbsorb`; needs M1.
4. **M6, duplicate models.** `MCSupersede` and `MCCutChain` into `MCLanding`, `MCPortsTold` into
   `MCPortsToldFail`; every moved rule caught on its new model. About 100 000 states.
5. **M7, unused bounds.** 19 % per state for two spare epochs (`MCSupersede` against `MCCutChain`);
   an audit of `MaxEpochs` per model, and `MaxHooks = 0` in the 47 models without body writes.

Then M8 (15 % of a run without liveness, same predicates), M12 (a fix, not a speed-up), M11, and
M10's missing rules before any constant shrinks. M3 showed nothing on `MCCutChain`. M9 is a bound,
not a candidate.
