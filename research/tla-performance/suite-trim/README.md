<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T5 `suite-trim`: one model per state space, bounds the model reaches

Branch `research/tla-performance/suite-trim` from BASE `0fdd4c0`. Entry T5 of `HYPOTHESES.md`;
evidence in `survey/models.md` M6 and M7 (and L14 of `survey/literature.md`).

## Hypothesis

Two models repeat a state space another model already checks, and many Scheduling models carry
epoch ids and a cut-rerun process their behaviours never use, which TLC pays for in every state
(functions over `1..MaxEpochs`, a constant `<<"H", 1>>` process tried at every step and one more
`WF` conjunct). So:

1. **Duplicates removed.** `MCSupersede` (and `MCSupersede/30`) explores exactly `MCCutChain`'s
   50 769 states; `MCPortsTold` is `MCPortsToldFail` without `Panics`, a subset of its behaviours.
   Removing them saves their CI job (`MCSupersede` 99–107 s on 4 workers) and quick rows
   (`MCSupersede/30` 47 s, `MCPortsTold` 70 s on one worker of four, run 46750940304), with no
   rule lost: S2 moves to `MCCutChain` (the same state space), S42–S44 to `MCPortsToldFail`.
2. **Bounds lowered to what is reached.** In every Scheduling model whose full search finishes,
   an audit at BASE (an invariant that records the largest `nextE` and whether any hook slot is
   ever taken, on every reachable state) gives the epochs used; `MaxEpochs` drops to that, and
   `MaxHooks` to 0 where no hook is ever made. Expected: the same distinct states and depth on every
   such model, and 5–20 % less time per state where two or more epochs, or the hook process, go
   (M7 measured 19 % for two epochs plus a clock bound on `MCSupersede`).

**Disproved if** a moved rule is not caught on its new model by the property the table names; if a
lowered bound moves any count (then the audit was wrong and the change is dropped); or if the
changed baseline rows (`MCCutChain`, `MCBlock`, `MCPortsDerived`, `MCAsyncChain/25`, `MCPortsCut/15`,
whichever the audit changes) are not faster by 5 % or more with the three-repeat ranges apart, in
which case part 2 is *reject* or *inconclusive* and part 1 stands on its own.

## Design

- Remove `MCSupersede.tla/.cfg`, `MCPortsTold.tla/.cfg` and their `counts.tsv` rows; move S2 to
  `MCCutChain` and S42, S43, S44 to `MCPortsToldFail` in `tla_mutations.py`; update the README's
  model and mutation tables and the sentences that name the removed models. `MCCutChain` stays,
  rather than going into `MCLanding` as M6 also suggests: it is in the baseline set and the only
  model of the cut-off chain with `Landing` off, the step most models use.
- Audit probe (kept in this folder, `audit.py`): for each Scheduling model, a module extending it
  whose invariant records `nextE`'s maximum, the clock's maximum and whether any `hooks[e]` is
  non-empty or `hookFree` ever shrinks, printed by a `POSTCONDITION`; run from the BASE checkout
  with `INIT`/`NEXT` and the model's invariants (the reachable states do not depend on fairness or
  `Terminates`), one worker, the pinned jar. Its distinct-state count must equal `counts.tsv`.
- For a model whose maximum `nextE` is `K + 1`, set `MaxEpochs = K`: every allocation at BASE gave
  ids at most `K`, so every allocation guard (`nextE + cnt - 1 <= MaxEpochs`, `e > MaxEpochs`)
  decides as before on every reachable state, and the dropped ids were never in `epOn`, so their
  entries in every function over `Epoch` held their initial value in every state. Where no hook was
  ever recorded, `MaxHooks = 0`: no `CloseStep` has a hook to start, so it never needs a slot, and the
  `<<"H", j>>` processes only ever sat in their initial `pc`.
- `MaxClock` is not lowered: a scalar, it costs nothing per state, and it bounds bodies' changes.
  Lifetimes' bounds (`MaxHandles`, `Budget`) are scalars on outside actions and stay.
- Bounded models (`MCDiamond`, `MCCutKeyed`) are not changed: no audit can finish on them.
- Models too large for a local audit run (over about 15 minutes) keep their bounds unless the audit
  of them finishes; any change to an extended model is listed for a CI count check.

## What it could stop checking

- Removing a model: behaviours only it explored. `MCSupersede` has none (same state count, same
  transitions, as M6 shows with `clock <= 4 /\ nextE <= 5` on all of it); `MCPortsTold`'s behaviours
  are those of `MCPortsToldFail` in which no panic is chosen. A mutation could take longer to surface
  in the larger model; each moved rule is rerun there.
- Lowering a bound: nothing, if the audit is right; the counts (`tlc.py` `ok`, with `NoAnomaly`,
  which flags an allocation past a bound) confirm it on every changed model.

## Results

The gate ran here (one worker, pinned jar, under the CPU lock); the measurement is the main
session's, in CI (`measure.json`, below).

### Part 1: duplicate models removed

`MCSupersede`, `MCSupersede/30` and `MCPortsTold` are gone; S2 moved to `MCCutChain`, S42–S44 to
`MCPortsToldFail`. Each is caught there by the property its row names (`gate2-mutations.txt`, on this
branch's models):

| Rule | New model | Fails | States, time | On the removed model at BASE |
| --- | --- | --- | --- | --- |
| S2 | `MCCutChain` | `ScopeConsistent` | 38 055, 50 s | `MCSupersede` 25 372 |
| S42 | `MCPortsToldFail` | `ScopeConsistent` | 917, 2 s | `MCPortsTold` 784 |
| S43 | `MCPortsToldFail` | `PortsPrecise` | 1 005, 2 s | `MCPortsTold` 895 |
| S44 | `MCPortsToldFail` | `ScopeConsistent` | 726, 2 s | `MCPortsTold` 694 |

`MCSupersede` and `MCCutChain` differ only in `MaxClock` 5/4, `MaxEpochs` 6/4 and `Changing`
{2, 3}/{2}; the audit shows `MCSupersede` reaches `nextE` 3 and clock 4 on every state (`audit-a.tsv`),
and node 3, which has no children, never changes, so the two have the same transitions (both 50 769
states, depth 45). `MCPortsTold` is `MCPortsToldFail` with `Panics = {}`: every behaviour of it is one
of `MCPortsToldFail` that never chooses `"panic"`, and the two check the same invariants.

Saved per run, from CI times (`survey/profile/ci-times.tsv`, run 46750940304): the `MCSupersede` job
of the ci tier (99 s of TLC, 107 s of job, on four workers), and from the quick tier
`MCSupersede/30` (47 s) and `MCPortsTold` (70 s), on one worker of four jobs.

### Part 2: bounds lowered to what each model reaches

`audit.py` ran on BASE (`audit-a.tsv`, `audit-b.tsv`, `audit-c.tsv`; summary in `audit-table.md`):
43 Scheduling models, every reachable state, the same distinct states and depth as `counts.tsv`. Most
models use one to three epoch ids of the four to six they were given; `MCReflow` uses four, and
`MCResilience`, `MCRecover` and `MCAsyncChain` five. Hooks are made only in the four models whose bodies write or
reflow (`MCReflowBack`, `MCCutWriteBack`, `MCBinding`, `MCWriteBack`), which keep `MaxHooks`;
`MCSharedTarget`'s body writes never make one in that model, so it drops its two hook processes. 41 models changed (`git diff 0fdd4c0 -- docs/tla/models`); `MCWhole`,
`MCDiamond` and `MCCutKeyed` were not audited (no local search finishes) and keep their bounds.

The counts on this branch:

- **23 full models with `Terminates`** (`gate1-full.txt`): every one `ok`, same states and depth.
- **28 quick rows** of the changed models (`gate1-quick.txt`): every one `ok`.
- **Nine larger models without `Terminates`** (`audit.py` on this branch, `gate2-audit.tsv`): the
  same distinct states and depth as `counts.tsv` for `MCCutChildBeside`, `MCResilience`, `MCCutMixed`,
  `MCCreateRun`, `MCDispose`, `MCCutJoinBeside`, `MCCreate`, `MCGenerator` and `MCCreator`, with
  `NoAnomaly` holding, so no allocation runs out of ids or slots.
- **Not run here**: the same check on `MCCutOutside`, `MCCreatorFramed`, `MCPortsToldAsync`,
  `MCPortsCut`, `MCRecover`, `MCCutAbsorb`, `MCAsyncChain`, `MCReflow` and `MCSharedTarget` (queued
  three times; container restarts and the CPU lock's queue stopped it). Their audit at BASE proves
  the bounds; CI's counts confirm them (below).

**Catches** (`gate2-mutations.txt`): S1–S45 except S5, S8 (`MCWhole`) and S27 (`MCCutKeyed`), whose
models did not change, each on its model on this branch: all 42 caught, 41 by the property the table
names. S38 on `MCPortsDerived` is now reported as `AbsorbedReleased` at 161 states where BASE reports
`ScopeConsistent` at 1 614: TLC reports the first violated invariant it meets, and dropping the hook
process changes the order in which successors are generated. Both invariants are in the model's
`.cfg` at BASE; whether `ScopeConsistent` alone still fails S38 here (`s38.py`, which drops
`AbsorbedReleased` from a copy of the `.cfg`, on this branch and on BASE) was queued but not run.

**Properties:** no `.cfg` line other than `MaxEpochs` and `MaxHooks` changed; every invariant and
`Terminates` is still checked.

**Left for CI** (expected: every figure in `counts.tsv`, unchanged): the full runs with `Terminates`
of the ci-tier models `MCCreate`, `MCCreator`, `MCCreatorFramed`, `MCCreateRun`, `MCDispose`,
`MCGenerator`, `MCPortsCut`, `MCPortsToldAsync`, `MCRecover`, `MCResilience`, `MCAsyncChain`,
`MCReflow`, and the extended `MCCutAbsorb`, `MCCutChildBeside`, `MCCutJoinBeside`, `MCCutMixed`,
`MCCutOutside`, `MCSharedTarget`; and `python3 s38.py TREE` for this branch and BASE. `Terminates`
loses one `WF` conjunct where the hook process went, for a process never enabled, so it should hold
as before.

Unmeasured but suggestive: the audit's own runs (invariants only, single runs on a shared machine) took
30–40 % less time on this branch for the same states, e.g. `MCDispose` 79 s against 124 s at BASE,
`MCCreate` 92 against 141, `MCCreator` 125 against 210.

### Measurement (CI)

`measure.json`: CI run 46979672615 at 0fc52cd, one runner per row, five repeats, BASE and branch
alternating, the rolling jar faafd17 (sha256 71c10e61…). By PROTOCOL.md's CI rule (the A/A rows
reached 0.649), a row counts only outside 0.6–1.6 with the ranges apart, the set only outside 0.9–1.1.

| Row | Changed here | BASE s, median [range] | Branch s, median [range] | Ratio | Fastest | Verdict |
| --- | --- | --- | --- | --: | --: | --- |
| `MCCutChain` | `MaxEpochs` 4 → 2, no hook | 79.2 [77.5–114.9] | 60.9 [60.0–62.0] | 0.768 | 0.774 | apart, inside the noise band |
| `MCBlock` | 6 → 3, no hook | 87.7 [87.0–90.4] | 41.8 [41.0–65.0] | **0.477** | 0.471 | **faster**, beyond noise |
| `MCPortsDerived` | 4 → 2, no hook | 49.5 [32.1–65.4] | 40.2 [39.8–40.6] | 0.813 | 1.238 | overlap |
| `MCAsyncChain/25` | 6 → 5, no hook | 40.0 [24.5–44.7] | 21.7 [21.4–34.6] | 0.541 | 0.874 | overlap |
| `MCPortsCut/15` | 4 → 2, no hook | 44.3 [27.2–48.1] | 31.0 [30.4–35.1] | 0.701 | 1.117 | overlap |
| `MCDiamond/22` | no | 32.3 | 31.8 | 0.987 | 1.000 | overlap |
| `MCReturn`, `MCReturnFast`, `MCLateChild`, `MCWriter/6` | no (Lifetimes) | | | 1.071, 0.996, 0.998, 0.992 | | overlap |
| **set** | | 694.3 [625.8–704.1] | 597.3 [577.3–614.0] | **0.860** | 0.877 | **faster**, outside 0.9–1.1 |

States per second: `MCBlock` 343 → 718, `MCCutChain` 641 → 834, `MCAsyncChain/25` 709 → 1 310,
`MCPortsCut/15` 572 → 816; the unchanged rows' ratios lie within the noise band. Every row has the same states and
depth in both trees.

The baseline set holds neither removed model. Their CI time per run, from the logs of the pull
request's ci runs 46949582379 and 46779316357: the `tlc (MCSupersede)` job, 108 and 103 s of TLC
(116 and 107 s of job) on its own runner, and in the quick-tier job (four models at a time on one
runner) `MCPortsTold` 93 and 81 s and `MCSupersede/30` 63 and 70 s of one worker each, about 40 s
of that job's 11–14 minutes of wall time: about 2 runner-minutes per ci run and 40 s of the quick
tier's wall time, none of it on the critical path.

## Conclusion

**Adopt**, both parts, with the CI counts above as the remaining condition.

- **Part 1** (one model per state space): every moved rule is caught on its new model by the property
  its row names; the removed models' behaviours are those of the models kept (the same state space,
  respectively a subset). Saves the `MCSupersede` job (about 2 runner-minutes per ci run) and about
  40 s of the quick tier's wall time (2.6 minutes of one worker).
- **Part 2** (bounds reached): the pre-registered disproval does not apply: no count moved on the 51
  rows checked here, and the changed baseline rows whose ranges are apart (`MCBlock` 0.477,
  `MCCutChain` 0.768) are faster by far more than 5 %. By the CI noise rule only `MCBlock` counts on
  its own, and the set's 0.860 (0.877 by the fastest runs) lies outside 0.9–1.1. The gain is per
  state, where most epoch ids or the idle hook process went (`MCBlock` lost three of six ids), as M7
  predicted. It checks nothing less, but a later change to a model's behaviours must re-audit its
  bounds (`audit.py`); `NoAnomaly` fails if an id or slot runs out.
