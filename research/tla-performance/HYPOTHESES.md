<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Candidates from the three surveys: [the profile](experiments/survey.md#profile), [the literature](experiments/survey.md#literature)
(L1–L18) and [the model review](experiments/survey.md#model-review) (M1–M13). The maintainer asked for the round to be
run through to adoption while 1.0.0-rc.2's checks ran (2026-12-01), so the culling below is Claude's,
on that instruction; the maintainer culls the branches at the end.

## What the surveys found

- **Liveness is most of a full run.** MCCutChain takes 84 s with `Terminates`, 25 s without it
  (M1); the README's 2.6–2.9× across scheduling models agrees. Every rule only `Terminates` catches
  (S11, S16, S23, S24) is a stuck state, which an invariant catches.
- **About two thirds of some models' states are a process's own last step.** `CloseEnd` changes only
  its own `pc` (and a deferred writer's `scope`); a process waits before it in 32 786 of MCCutChain's
  50 769 states (M4).
- **Two or three writers are interchangeable in 18 models** (M5, L1), but TLC's symmetry and views
  are only sound without liveness.
- **The suite repeats itself:** MCSupersede is MCCutChain's state space with unreachable bounds, and
  MCLanding contains both; MCPortsToldFail contains MCPortsTold (M6, M7).
- **TLC re-evaluates `LET` values it means to cache.** Checking a cached value against the growing
  next state takes 38–45% of CPU on every model; a `LET` used inside `\E` or `[q \in Procs |-> …]`
  in an action is recomputed at each use. Binding `SweepEnd`'s `Vis` and `CloseStep`'s values with
  `\E v \in {expr}` made MCReturn 4.6× faster without properties and halved MCCutChain's (profile).
  Also repeated: `SetToSeq`'s `CHOOSE`, substituted constants, `Torn` inside `Refs`, and the epoch
  invariants `TokensConserved` and `WaitsCounted` (21–49% of a search without liveness) (L7–L9,
  L11, M8, M11).
- **Per-process fairness costs 62–68% of a Scheduling run:** `ENABLED` for every process in every
  state; the cycle check itself is about free (profile, M1, M2).
- **A bounded model passes even when TLC stops early:** on PR #7's extended run MCDiamond's TLC
  ended after 119 of 270 minutes and `tlc.py` printed `ok` (profile). A verification gap.
- **The jar is not pinned** (`tlc.sh` fetches a rolling release), and TLC's maintainers reported a
  soundness bug in temporal checking with several workers (2024; mitigation: one worker), while CI
  checks `Terminates` with `-workers auto` (L15, literature's notes).

## Summary

| id | hypothesis | sources | expected effect | what it could stop checking | cost | decision |
|---|---|---|---|---|---|---|
| T1 | `Terminates` becomes a `Progress` invariant plus `Acyclic`, a liveness property needing no fairness | M1, M12, L6 | scheduling full runs 2–3× faster; lifetimes ~1.2× | termination under fairness: the pair is stronger (no cycles at all), so a model with a fair cycle would fail, not pass | medium | **go** |
| T2 | One `WF_vars(Next)` instead of one fairness conjunct per process | M2, L5 | 1.5× where `Terminates` stays | nothing: the property is stronger | small | *combine*: the fallback if T1 is rejected |
| T3 | Merge steps no other process can tell apart (`CloseEnd`, then `DrainEnd`, `FrameEnd` without tells, `T_Pick` without shutdown) | M4, L13 | 33–67% fewer states on the models that have them | an interleaving at the merged boundary; each merge needs a reduction argument | medium | **go** |
| T4 | Writer symmetry through a view in the invariant-only runs | M5, L1 | 2× on 18 models, up to 6× on MCCutAbsorb | unsound with liveness, so only after T1, and only for invariants | medium | **go**, stacked on T1 |
| T5 | One model per state space; bounds the model reaches; no idle cut-rerun process where nothing writes from a body | M6, M7, L14 | MCSupersede and MCPortsTold gone; 10–20% per state on over-bounded models | coverage a removed model alone gave: its rules must be caught elsewhere | small | **go** |
| T6 | Less work per state: `LET` values bound once (`SweepEnd`, `CloseStep` first), `SetToSeq` override, constant caching, constant operators as constant functions, `Torn` once per `Refs`, the epoch invariants rewritten | profile, L7–L9, L11, M8, M11 | Lifetimes up to 4.6×, Scheduling safety search up to 2×; counts unchanged | nothing: same state space, same predicates | small–medium | **go** |
| T7 | TLC and JVM options: a pinned jar, `-noGenerateSpecTE`, `-checkpoint 0`, faster JVM start for the quick tier; one worker for temporal checks | L15, literature's notes | quick tier wall time; reproducible counts; sound liveness | nothing | small | **go** |
| T8 | Reset data no path reads (an idle run task's stale fields; `settled`) | L12, M9 | up to 40% fewer states where it applies | a read the argument missed; each field needs a proof no path reads it | medium | *later*: after T3, which removes some of the same states |
| T10 | A bounded run passes only if TLC ran to its bound, and its log keeps TLC's last lines | profile | none: it closes a gap in what CI reports | — | small | **go** |
| T9 | Rules for the 24 models no mutation covers, starting with the README's MCDiamond rule | M10 | none: it widens the gate the other experiments pass through | — | small | **go**, before the gate is applied to those models |
| — | `-lncheck final` | L4, M3 | no change on MCCutChain (83 against 84 s) | — | — | *dropped* |
| — | Apalache, more constraints, state-level caching, `StateDeque` | L3, L10, L15, L17 | — | — | — | *dropped* (literature's reasons) |

## Waves

The machine has two cores and its CPU lock is not first come, first served, so at most three
experiments run at once.

1. **Wave 1:** T6, T1, T3; then T5, T9 and T10 (small, one agent).
2. **Wave 2:** T4 on T1; T7; T8 if T3 leaves room; T2 only if T1 fails.
3. **Combination:** everything adopted, on one branch, measured on the baseline set against `BASE`.

Wave 2 after wave 1's results (2026-12-03): T7 **go**, beside the combination. T4 **dropped**: with T1
every full model keeps a temporal property (`Acyclic`), so a symmetry view could only reach the quick
tier, which T3 and T6 already cut by half or more. T2 **not needed** (T1 is adopted). T8 **later**:
stacked on the combination, once T3's merges are in.

## Entries

The detail behind each entry is in the survey sections it cites; these are what each experiment must
show.

### T1: `Terminates` as `Progress` plus `Acyclic`

- **Show:** on every model with `Terminates`, `Progress` (no stuck state except quiescence, with
  enabledness of the fair actions only, M12) and `Acyclic` (`<>[][UNCHANGED vars]_vars` under the
  spec without fairness) both hold; S11, S16, S23 and S24, and every rule a model's `Terminates`
  caught, are still caught; the quick tier's `NotStuck` gets the same corrected enabledness. Lifetimes'
  variant function as an action property where that is cheaper.
- **Disproved if** a model's graph has a cycle (then `Acyclic` fails where `Terminates` held) or a
  rule is lost.

### T3: merged steps

- **Show:** for each merged step, why no other process's step can observe the state between the two
  (it writes only the process's own variables, which no other action reads, and no property reads in
  that window); counts before and after; every rule assigned to the affected models still caught.
- **Disproved if** a merge loses a rule, or the argument fails for the step.

### T4: writer symmetry

- **Show:** writers whose batches are identical are interchangeable in every invariant; a view that
  sorts or bags them; only in configurations without temporal properties (after T1, `Acyclic` stays on
  the unreduced model, or is argued separately).

### T5: suite and bounds

- **Show:** each removed model's rules caught by the model that contains it; bounds lowered only to
  what the model reaches (an invariant proves it at `BASE`); counts recorded.

### T6: work per state

- **Show:** every touched model's counts identical; time per state on the baseline set.

### T7: options

- **Show:** wall time of the quick tier and the baseline set; a pinned jar's sha256 in `tlc.sh`.

### T10: bounded runs that stop early

- **Show:** `tlc.py` fails a bounded run whose TLC exits before its time or depth bound without
  finishing, says why (TLC's last lines in the CI log), and MCDiamond's stop on 2026-12-01 is
  explained if the logs allow.

### T9: rules for uncovered models

- **Show:** each new rule fails its model at `BASE`, and is added to `tla_mutations.py` with the
  property that fails.
