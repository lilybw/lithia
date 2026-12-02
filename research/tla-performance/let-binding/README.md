<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T6 `let-binding`: less work per state, same state space

Branch `research/tla-performance/let-binding` from BASE `0fdd4c0`. Entry T6 of `HYPOTHESES.md`;
evidence in `survey/profile.md` (sinks 1, 3, 4, 5), `survey/models.md` (M8, M11),
`survey/literature.md` (L7–L9, L11).

## Hypothesis

TLC evaluates a `LET` definition used inside an action's `\E` or `[q \in Procs |-> …]` again at
every use, because its cache check compares against a next state that grows between uses (38–45 % of
the CPU on every profiled model). Binding such values once, by quantifying over a singleton
(`\E V \in {Vis} : …`), and computing a few constant operators, invariants and helpers more cheaply,
makes every model faster per state with exactly the same states:

- **Lifetimes** (`SweepEnd`'s `Vis`, `Torn` once per `Refs`): 2–4.6× on `MCReturn`, `MCReturnFast`,
  `MCLateChild` and `MCWriter/6`, whole runs (liveness there is a smaller share).
- **Scheduling** (`CloseStep`'s values, `T_Poll` and other actions' costly `LET`s, `TokensConserved`
  and `WaitsCounted`, constant operators, `SetToSeq`): 1.2–1.4× on whole models with `Terminates`
  (fairness, which this experiment leaves alone, is two thirds of their time), up to 2× on `/D` rows
  without liveness.
- The baseline set's total at least 1.4× faster, by both the median and the fastest-runs ratio.

**Disproved if** a rewrite changes any model's distinct states or depth (then it is not the same
relation and is dropped), or the baseline set's total gains under 10 % with the ranges overlapping.

## Design

Each rewrite is one of four kinds, and each is argued in **Rewrites** below:

1. **A `LET` value bound by a singleton quantifier**: `LET x == e IN P` becomes `\E x \in {e} : P`
   where `x` has no parameters. `\E x \in {e} : P(x)` equals `P(e)`, so the action has the same
   successors; TLC evaluates `e` once per binding. Where `e` could fail to evaluate on a path the
   `LET` never forced, the binding sits after the guard that made the `LET` safe.
2. **A state-level helper passed its operand once** (`Torn` into `Refs`): the same expression,
   substituted.
3. **A constant operator as a constant function** (`Anc`, `Root`, `Creator`, `PortsOf`, …):
   `F == [x \in D |-> Op(x)]` and `F[x]` for `Op(x)`, for `x \in D`; TLC computes `F` once.
4. **An invariant computed more cheaply**: a sum over fewer terms where the dropped terms are zero,
   an implication guarded where the dropped cases hold trivially. Same predicate on every state.

`SetToSeq` is replaced only if a recursive TLA+ definition gives the same sequence as TLC's `CHOOSE`
on every set the specs pass it (checked by an `ASSUME` over many sets, then by the counts).

Fairness and the liveness properties are left alone (T1 changes them).

## What it could stop checking

Nothing, if each rewrite keeps the predicate or the successors: the gate (identical distinct states
and depth on every model, every mutation caught by the same property) is the check. A risk is a
rewrite that is equal on reachable states but not in general, which the counts would not reveal
for an invariant; each invariant rewrite is argued for every state, not only reachable ones.

## Rewrites

Why each keeps the same predicate or the same successor states. Kind 1 (a value bound by `\E x \in
{e}`) needs one argument for all of them: `\E x \in {e} : P(x)` is `P(e)`, and where `e` is now
evaluated on a path that never used it (named below), `e` is defined there, so no evaluation error can
appear or vanish. Lines are those of the branch.

### `Lifetimes.tla`

| What | Kind | Why it is the same |
| --- | --- | --- |
| `SweepEnd`: `V`, `An`, `R`, `L` | 1 | The probe's `V`, `An`, extended to `R` and `L`, used by `support'`, `letGo'`, `keep'`. `R` and `L` were evaluated on every path. |
| `Rise`: `re`; `CreateRegister`: `re` | 1 | `re` is used by `support'` and `letGo'` on every path. |
| `Refs(n) == RefsT(n, Torn)`; `Vis` and `Quiescent` compute `Torn` once by `LET` | 2 | `{c \in live : n \in PP(c)}` = `{c \in live \ Torn : n \in Parents[c]}`, since `PP(c)` is `{}` exactly for `c \in Torn` and `Parents[c]` otherwise; the captures term already ranged over `live \ Torn`. A `LET` inside an expression (not around primed assignments) is evaluated once by TLC. |
| `Captures`, `Supportable` as `CapturesF[n]`, `SupportableF[n]` | 3 | Every caller passes a node. |
| `SupportHolds`, `LetGoSound`: `TrueSup` once by `LET` | 2 | `TrueSup` is a state function of the unprimed state, the same at every `n`. |

### `Scheduling.tla`

| What | Kind | Why it is the same |
| --- | --- | --- |
| `CloseStep`: `k`, `L`, `slots`, `cnt`, `HP`, `par2`, `sd2` | 1 | The probe, extended to `par2` and `sd2`. `k > 0` moves ahead of the bindings: `/\` commutes, and every other conjunct was defined whatever `k`. |
| `T_Poll`: `n`, `r`, `newN`, `re`, `mine`, `res` | 1 | `res` was evaluated once per node in `queued'` and `spawned'`, `newN` once per node in `linkAt'`. All were used on every path. |
| `ReleaseStep`: `w0`, `r`, `si` | 1 | `si` (`SubInc` on `sub` and `epPar`, total on `Epoch`) is now also evaluated when the entry is not new, where `sub'` and `scope'` ignore it. |
| `T_Start`: `n`, `s`, `st`, `take`, `served` | 1 | Used on every path (`gated'` reads `st`). |
| `T_End`, `T_Mark`: `n`, `s`, `sv2`, `ent2` | 1 | Each on the paths that used it. |
| `Fin`: `s`, `ent2`; `FrameStep`, `SeedStep`: `s` (and `RS`) | 1 | `s` was used on every path (`Upgrade`, `counted`); `RS` by `uw'` on every path. |
| `ChildDelTo`: `S`, `tg`, `si` | 1 | `si` (`SubIncAll` over epochs of `es`, which are in `Epoch`) is now also evaluated on the paths that deliver nothing. |
| `LinkAll`: `L`, `RL`, `si` | 1 | Used by `own'`, `fr'`, `sub'` on every path. |
| `T_Abandon`: `n`, `s`, `r1`, `w1`; `H_Seed`: `s`, `si`; `H_Eval`, `D_Retire`: `r` | 1 | Each inside the branch that used it. |
| `Carried`, `ChangesSeen`: `C[r]`, `C[q]` once by `LET` | 2 | The same application of the same function; a recursive function's applications are not cached by TLC, so a chain of depth d cost 3^d. |
| `Creator`, `MadeBy`, `KeyedOf`, `PortsOf`, `ReadsOf`, `PortChanges`, `Root` as constant functions | 3 | Every caller passes a node (`MadeBy` also `0`); a call outside the domain would be a TLC error, not a silent change. |
| `TokensConserved`: `SumSeq` over `NodeSeq`, `ProcSeq` for `SumP` over `Node`, `Procs` | 4 | `NodeSeq` and `ProcSeq` list each node and process exactly once, and `+` is commutative: the same sums, in linear time instead of a recursive `CHOOSE` per element. |
| `WaitsCounted`: `w > 0 => w <= Owed` | 4 | `Owed` is a sum of cardinalities and 0/1 terms, never negative, so `w = 0` satisfies `w <= Owed` in every state. `Owed` sums with `SumSeq`. |

`SetToSeq`: the recursion takes TLC's least element first, `CHOOSE y \in S : TRUE`,
and TLC's `CHOOSE` over `[1..n -> S]` takes the first injective function in its normal order, which
lists `S` in that order. [`gate/STS.tla`](gate/STS.tla) checks the two equal on every set of up to 5
integers, of up to 4 `<<epoch, writers>>` tuples, of up to 3 `[n, wr]` and `[s, e, ca]` records, and of
up to 4 process tuples ([`gate/settoseq-check.txt`](gate/settoseq-check.txt)): the shapes the specs pass
it (`DOMAIN ent[c]`, `hookFree`, `hooks[e]`, `es`, `L`, `RL`). The counts below confirm it on the models.

## Results

### Equivalence gate

All on one worker with the pinned jar (`df7cef5d…`), at 56373ea (the spec change; later commits change
no spec or model).

- **Same states and depth.** The quick tier: 62 of 62 rows `ok` ([`gate/quick.txt`](gate/quick.txt), 11
  minutes against BASE's 24). Full models run locally: 33 of the ci and extended tiers, every one `ok`
  ([`gate/full.txt`](gate/full.txt): the 14 lifetimes models, 17 scheduling ones up to `MCCreator`, and
  `MCCutMixed`, `MCCutChildBeside` of the extended tier). Left for CI, each expected at its `counts.tsv`
  figures: five the local chain did not reach before its two-hour limit, `MCCreatorFramed` 404 647 / 65,
  `MCRecover` 538 407 / 90, `MCPortsCut` 479 857 / 45, `MCPortsToldAsync` 459 593 / 68, `MCCutJoinBeside`
  182 263 / 62; and those over 15 minutes here, `MCReflow` 1 101 432 / 80,
  `MCAsyncChain` 775 839 / 88, `MCCutAbsorb` 608 383 / 43, `MCCutOutside` 397 728 / 57, `MCSharedTarget`
  1 159 561 / 68, `MCWhole` 2 519 575 / 90, and the bounded `MCDiamond`, `MCCutKeyed` (no error in 270 min).
- **Same catches, own models** ([`gate/mut-own.txt`](gate/mut-own.txt), `--minutes 12`): 53 of 54 caught,
  each by the property `tla_mutations.py` records, except S38 by `AbsorbedReleased` where the table says
  `ScopeConsistent`, which BASE does too ([`gate/mut-base-S38.txt`](gate/mut-base-S38.txt), 161 states).
  S5 (`MCWhole`, caught at BASE after 775 597 states) timed out at 346 397 states in 12 minutes: left for
  CI's `tla mutations` job, or a 30-minute run. Every rule the liveness-invariant experiment also ran on its
  own model (its invariants are BASE's) is caught at the same state count, which says the search visits
  states in the same order.
- **Same catches, quick tier** ([`gate/mut-quick.txt`](gate/mut-quick.txt)): 50 of 54, missing exactly
  the four the README records as missed at BASE (S5, S35, L2, L4); S11, S16, S23, S24 by `NotStuck`, at
  the rows and state counts the survey recorded.
- **Same properties.** Every `.cfg` is unchanged; `LetGoSound` and `Terminates` are checked as before.

### Measurement

CI run 46979672615 at df69beb, one runner per row, five repeats, the rolling jar of that day (sha256
`71c10e61…`), [`measure.json`](measure.json). The A/A rows of that run moved up to 0.649, so a row counts
only outside 0.6–1.6 without overlap, the set only outside 0.9–1.1.

| Row | BASE s | branch s | ratio | verdict | fastest |
| --- | --: | --: | --: | --- | --: |
| `MCCutChain` | 100.1 | 110.0 | 1.098 | overlap | 1.104 |
| `MCBlock` | 47.7 | 52.0 | 1.092 | overlap | 0.773 |
| `MCPortsDerived` | 34.1 | 25.3 | 0.743 | faster, within 0.6–1.6 | 0.748 |
| `MCReturn` | 102.4 | 27.2 | 0.266 | faster | 0.341 |
| `MCReturnFast` | 144.5 | 48.1 | 0.333 | faster | 0.367 |
| `MCLateChild` | 36.4 | 14.5 | 0.398 | faster | 0.521 |
| `MCAsyncChain/25` | 30.3 | 14.6 | 0.483 | faster | 0.774 |
| `MCDiamond/22` | 33.9 | 26.6 | 0.784 | faster, within 0.6–1.6 | 0.548 |
| `MCPortsCut/15` | 35.5 | 12.6 | 0.355 | faster | 0.522 |
| `MCWriter/6` | 42.1 | 12.1 | 0.287 | faster | 0.360 |
| set | 577.7 | 338.1 | **0.585** | faster | **0.615** |

Local single runs on one worker (`gate/probes-1.txt`, not the protocol's measurement): `MCCutChain`
without properties 25.7 → 11.5 s, `MCBlock` 16.9 → 8.6, `MCPortsDerived` 10.1 → 5.5, `MCReturn` without
properties 54 → 9.9; whole `MCCutChain` 63 s against BASE's 83–124.

**Why `MCCutChain` and `MCBlock` do not move.** They are the two whole Scheduling rows with
`Terminates`, where fairness is two thirds of the time (profile, sink 2): `ENABLED ProcNext(p)` for every
process in every state and `<<ProcNext(p)>>_vars` for every process on every transition. In the
transition check both states are complete, so a `LET` was already evaluated once there and the binding
gains nothing; worse, the bindings are eager, so where a lazy `LET` was never needed because the first
primed comparison already failed (the process checked is not the one that stepped), the bound value is
now computed anyway (`NS(n)`, `served`, `sd2`, `si`). The gain is in successor generation, a third of the
run; the safety-only rows (`/D` rows, `MCPortsDerived`'s search) show it. `MCCutChain`'s A/A row in the
same run moved 0.649 and `MCBlock`'s fastest-run ratio is 0.773, so both are within this run's noise; the
change can explain a small loss on such rows, not a large one. Once T1 replaces `Terminates`, these rows
become safety searches and should gain as the `/D` rows do; ordering a cheap guard (`pc[p] = …`, the
first primed equality) before each binding would recover what eagerness costs, if T1 is not adopted.

## Conclusion

**Adopt.** The baseline set runs in 0.585 of BASE's time in CI (0.615 by the fastest runs), outside
0.9–1.1; seven rows are faster beyond noise, the Lifetimes rows 2.5–3.8 times, `MCPortsCut/15` 2.8 and
`MCAsyncChain/25` 2.1 times; no row is slower beyond noise. The gate holds on every model run here (same
states and depth, same catches); what is left for CI is listed above. Against the pre-registration: the Lifetimes prediction (2–4.6×) and the set's (at least 1.4×) hold; the
whole Scheduling rows' 1.2–1.4× does not (about 1.0), for the reason above. It combines with T1: with
`Terminates` gone, the whole Scheduling rows become the searches this change speeds most.
