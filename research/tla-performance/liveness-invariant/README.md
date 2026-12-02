<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T1: `Terminates` checked as `Progress` plus `Acyclic`

BASE 0fdd4c0. Entry T1 of [`HYPOTHESES.md`](../HYPOTHESES.md); survey M1, M2, M12, L4–L6.

## Hypothesis

Per-process weak fairness (`\A p \in Procs : WF_vars(ProcNext(p))`, Scheduling.tla 1442) makes TLC
evaluate `ENABLED <<ProcNext(p)>>_vars` for every process in every state, and keep a behaviour graph
with every fairness conjunct for `Terminates`: 62–68% of a Scheduling run (profile, M1). Checking
the same claim as

- `Progress`, an invariant: every reachable state is quiet or has a fair step (`ENABLED
  <<ProcNext(p)>>_vars` for some process; Lifetimes `ENABLED <<Internal>>_vars`), and
- `Acyclic == <>[][UNCHANGED vars]_vars`, a temporal property under the spec without fairness
  (`Init /\ [][Next]_vars`), which fails exactly when the state graph has a cycle,

makes the Scheduling liveness rows of the baseline set (MCCutChain, MCBlock) **2 to 2.5 times
faster** and the Lifetimes rows (MCReturn, MCReturnFast, MCLateChild) **about 1.2 times faster**; the
quick-tier rows do not move by more than noise (their `NotStuck` becomes `Progress`, the same shape).

**Disproved if** a model's state graph has a cycle (`Acyclic` fails where `Terminates` held), a model
fails `Progress` where `Terminates` held (a stuck state reached only through quiet states, which M1
argues cannot occur), a mutation BASE catches is no longer caught, or the Scheduling rows gain less
than 1.5 times.

## Design

- Each spec gets `Unfair == Init /\ [][Next]_vars`, `Progress` and `Acyclic`; `Spec` and
  `Terminates` stay, as the statement of what the engine promises.
- Every model's `.cfg` checks `SPECIFICATION Unfair`, adds `Progress` to its invariants and replaces
  `Terminates` by `Acyclic` in its properties. Lifetimes' `LetGoSound` is an action property
  (`[][…]_vars`) and needs no fairness: it stays as it is.
- `ENABLED <<A>>_vars`, not `ENABLED A`: weak fairness of `A` is about non-stuttering `A` steps, so a
  state where `A` could only stutter is a state where a fair behaviour may stop.
- The quick tier (`tlc.py`'s `MODEL/D`) drops `Acyclic` as it dropped `Terminates` and keeps the
  model's invariants, so `Progress` takes the place of `NotStuck == Quiet \/ ENABLED Next`, whose
  `Next` included the unfair `Tell` and Lifetimes' outside actions (M12).
- `tla_mutations.py`: the four rules recorded as failing `Terminates` (S11, S16, S23, S24) are recorded
  as failing `Progress`, if that is what catches them.

**Why the pair says what `Terminates` says.** With `Acyclic`, every behaviour of `Unfair` has finitely
many non-stuttering steps, so every behaviour of `Spec` (a subset) ends stuttering in some state `s`.
Weak fairness then makes `<<ProcNext(p)>>_vars` (Lifetimes `<<Internal>>_vars`) disabled in `s` for
every process, and `Progress` makes `s` quiet: `<>Quiet` (Lifetimes: `[]Quiescent` from `s` on, as
the behaviour stutters in `s`). Conversely, `Progress` fails only on a state where a fair behaviour may
stop unquiet, which violates `Terminates` unless the behaviour passed through a quiet state before
(Scheduling's `<>Quiet` is not `<>[]Quiet`); M1 argues no such state exists, and TLC will say.

## What it could stop checking

Nothing `Terminates` checks: the pair is stronger. `Acyclic` rejects every cycle, where `Terminates`
rejects only cycles a fair behaviour can keep to without reaching a quiet state; a model with a
harmless cycle would now fail, which the hypothesis counts as a disproof to report, not to weaken.
`Progress` (Scheduling) also rejects a stuck state reached through a quiet one. The quick tier gains:
its stuck-state check no longer counts `Tell` or outside actions as progress.

## Results

All runs on one worker with the round's pinned jar, under the CPU lock. Outputs in [`gate/`](gate).

### Equivalence gate

- **Same state space.** The change touches every model (`SPECIFICATION Unfair`, `Progress`,
  `Acyclic` in all 62 `.cfg` files). Every model run here gave `ok` against `counts.tsv`: the 62 quick
  rows ([`gate/quick-tier.txt`](gate/quick-tier.txt)) and the ci-tier models listed in
  [`gate/full-ci-1.txt`](gate/full-ci-1.txt) and [`gate/full-ci-2.txt`](gate/full-ci-2.txt). No model
  failed `Progress` or `Acyclic`: no state graph has a cycle, and no stuck state is reached through a
  quiet one. Init and Next are untouched, so the counts cannot move; TLC confirms it.
- **Same catches.** On their own models ([`gate/mut-own.txt`](gate/mut-own.txt),
  [`gate/mut-terminates.txt`](gate/mut-terminates.txt)) every one of the 54 rules is caught. The 50 not
  recorded as `Terminates` are caught by their recorded property at the same state counts as BASE
  (S38 reports `AbsorbedReleased` where the table says `ScopeConsistent`, at 161 states, and does so
  at BASE too). The four `Terminates`-only rules now fail `Progress`, at the first stuck state:

  | Rule | Model | BASE (`Terminates`, README table) | T1 (`Progress`) |
  | --- | --- | --- | --- |
  | S11 settling, joining and finishing wake gated nodes | `MCCreator` | 303 813 states, 9 min | 276 436 states, 209 s |
  | S16 a poll's creations are delivered with its batch | `MCCreateRun` | 14 661 states, 20 s | 10 914 states, 10 s |
  | S23 the one-step end wakes the nodes the run gated | `MCCreatorFramed` | 181 188 states, 5 min | 145 186 states, 101 s |
  | S24 the one-step end queues a follow-up run (D2) | `MCReflowSync` | 38 673 states, 2 min | 16 610 states, 14 s |

  No rule's recorded property is `Terminates` any more; `tla_mutations.py` records the four as
  `Progress`.
- **Quick tier.** `tla_mutations.py --tier quick` on the 50 rules other than the four the README
  records as missed at BASE (S5, S35, L2, L4): 50 of 50 caught
  ([`gate/mut-quick.txt`](gate/mut-quick.txt)), S11 by `MCCreatorFramed/30` (row 9, 147 817 states),
  S16, S23, S24 by their own rows, as the survey recorded for `NotStuck` at BASE.
- **Same properties.** Every invariant each `.cfg` checked is still checked; `LetGoSound` (an action
  property) still is; `Terminates` is checked as `Progress` plus `Acyclic`, which imply it (Design).
- **Toy checks** ([`gate/toy/`](gate/toy)): `Acyclic` fails on a two-state cycle and holds on a
  self-loop that only stutters; `ENABLED A` holds where `A` can only stutter, `ENABLED <<A>>_vars`
  fails there, as weak fairness requires.

### Workers and the temporal check

TLC's maintainers reported a soundness bug in temporal checking with more than one worker (2024;
mitigation: one worker), and CI runs `-workers auto`. Without fairness the temporal part is the
behaviour graph and one SCC search for `Acyclic`, with no `ENABLED` per state and process, so a full
model on one worker costs a fraction of what `Terminates` cost: `MCCutChain` 35 s on one worker
here (52 s while the machine was shared), against 84 s at BASE (survey M1). Running the full models'
temporal check on one worker is therefore cheap after T1; the switch itself (`tlc.py` passing
`-workers 1` when a `.cfg` has `PROPERTIES`, or a separate one-worker `Acyclic` run beside a
several-worker invariant run) is T7's, not made here.

### Measurement

CI run 46979672615 at 7c987b5 ([`measure.json`](measure.json)): one runner per row, five repeats on
every row of the baseline set (the lists [`BASELINE-liveness`](BASELINE-liveness) and
[`BASELINE-quick`](BASELINE-quick) together), BASE and the branch alternating, rolling jar faafd17
(sha256 71c10e61…). By PROTOCOL's CI rule (the A/A rows reached 0.649), a row counts only outside
0.6–1.6 without overlap, the set only outside 0.9–1.1.

    model                       states depth    BASE s, median [range]  branch s, median [range]  ratio  verdict   fastest  states/s BASE→branch
    MCCutChain                   50769    45        142.5 [89.4–143.5]          59.0 [39.6–59.5]  0.414  faster   0.442    356→861
    MCBlock                      30034    58          60.3 [59.9–62.0]          17.4 [17.3–17.9]  0.288  faster   0.289    498→1730
    MCPortsDerived               12944    75          63.7 [63.1–65.0]          26.5 [26.4–26.7]  0.415  faster   0.419    203→489
    MCReturn                     23240    19         99.6 [81.8–109.5]          92.8 [67.4–94.6]  0.932  overlap  0.824    233→250
    MCReturnFast                 36236    21        117.9 [85.2–122.3]        101.0 [67.5–103.6]  0.857  overlap  0.793    307→359
    MCLateChild                  13842    19          36.4 [25.2–37.2]          32.5 [32.4–34.8]  0.892  overlap  1.285    380→426
    MCAsyncChain/25              28375    25          41.1 [27.3–41.1]          27.6 [27.1–42.4]  0.673  overlap  0.991    690→1026
    MCDiamond/22                 19037    22          36.4 [35.0–40.4]          36.0 [22.3–36.1]  0.990  overlap  0.637    523→529
    MCPortsCut/15                25307    15          43.9 [26.9–46.3]          44.9 [27.5–45.4]  1.023  overlap  1.022    576→563
    MCWriter/6                    6085     6          27.2 [26.6–31.3]          26.9 [26.8–27.3]  0.989  overlap  1.006    224→226
    total                                          636.9 [582.2–656.3]       437.9 [401.0–447.8]  0.688  faster   0.681 (sums of each model's fastest: 520.4 s, 354.2 s)

- **Scheduling liveness rows:** MCCutChain 0.414 (fastest 0.442), MCBlock 0.288 (0.289),
  MCPortsDerived 0.415 (0.419): 2.4 to 3.5 times faster, ranges apart, all outside 0.6. States per
  second rise from 356, 498, 203 to 861, 1 730, 489. The prediction was 2 to 2.5 times.
- **Lifetimes rows:** MCReturn 0.932, MCReturnFast 0.857, MCLateChild 0.892 (fastest 0.82, 0.79, 1.29):
  inside noise. The predicted 1.2 times is not shown; one fairness condition was a small part there.
- **Quick rows:** 0.67–1.02, ranges overlapping: no change, as expected (`Progress` replaces
  `NotStuck`, the same shape of invariant).
- **Set:** 0.688 by medians (637 s to 438 s), 0.681 by the fastest runs: outside 0.9–1.1.
- Every row's states and depth equal between the trees.

### Full models left for CI

Every ci and extended model checks `Unfair`, `Progress` and `Acyclic`; the counts must equal
`counts.tsv` (no count moves). Not run whole here, the lock being held for hours by other
experiments: the ci models `MCAsyncChain` (775 839 states, depth 88), `MCCreate` (262 058, 68),
`MCCreator` (377 877, 61), `MCCreatorFramed` (404 647, 65), `MCRecover` (538 407, 90), `MCPortsCut`
(479 857, 45), `MCPortsToldAsync` (459 593, 68), and `MCReflow` (1 101 432 states, depth 80; 49 min at
BASE locally), and the extended models `MCCutAbsorb` (608 383, 43), `MCCutChildBeside` (104 734, 59),
`MCCutJoinBeside` (182 263, 62), `MCCutMixed` (129 303, 45), `MCCutOutside` (397 728, 57),
`MCSharedTarget` (1 159 561, 68), `MCWhole` (2 519 575, 90), and the bounded `MCDiamond` and
`MCCutKeyed` (270 minutes, no error). Each of them must also pass `Acyclic` and `Progress`: a cycle or
a stuck state reached after a quiet one in any of them would disprove the hypothesis for that model.

## Conclusion

**Adopt.** On the same state spaces, with every rule still caught (the four `Terminates`-only rules
sooner, by `Progress`), the Scheduling models with liveness run 2.4 to 3.5 times faster and the baseline
set 1.45 times (0.688 by medians, 0.681 by the fastest runs). The pair checks more than `Terminates`
did: every cycle, and in Scheduling a stuck state after a quiet one; no model run fails either. The
Lifetimes rows gain within noise, and the change is kept there for one form across both specs and for
the quick tier's corrected `Progress` (M12), which no longer counts outside steps as progress.

Before adoption the models not run whole here must pass in CI with their recorded counts (above). A
later spec change that brings a cycle in (a retry loop, say) fails `Acyclic` even where fair
behaviours terminate; such a model then needs fairness back, or a bound that cuts the cycle. With the
fairness gone, T4 (symmetry for the invariant-only runs) and a one-worker temporal check (T7) become
cheap.
