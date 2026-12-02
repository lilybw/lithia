<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Candidates from the three surveys: [the profile](survey/profile.md), [the literature](survey/literature.md)
(L1–L18) and [the model review](survey/models.md) (M1–M13). The maintainer asked for the round to be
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
- **Some work per state is repeated for nothing:** `LET` definitions in actions, `SetToSeq`'s
  `CHOOSE`, substituted constants, `Torn` inside `Refs` (L7–L9, L11, M8, M11).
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
| T6 | Less work per state: `LET` hoisting, `SetToSeq` override, constant caching, constant operators as constant functions, `Torn` once per `Refs`, three invariant rewrites | L7–L9, L11, M8, M11 | 10–30% per state, counts unchanged | nothing: same state space, same predicates | small–medium | **go** |
| T7 | TLC and JVM options: a pinned jar, `-noGenerateSpecTE`, `-checkpoint 0`, faster JVM start for the quick tier; one worker for temporal checks | L15, literature's notes | quick tier wall time; reproducible counts; sound liveness | nothing | small | **go** |
| T8 | Reset data no path reads (an idle run task's stale fields; `settled`) | L12, M9 | up to 40% fewer states where it applies | a read the argument missed; each field needs a proof no path reads it | medium | *later*: after T3, which removes some of the same states |
| T9 | Rules for the 24 models no mutation covers, starting with the README's MCDiamond rule | M10 | none: it widens the gate the other experiments pass through | — | small | **go**, before the gate is applied to those models |
| — | `-lncheck final` | L4, M3 | no change on MCCutChain (83 against 84 s) | — | — | *dropped* |
| — | Apalache, more constraints, state-level caching, `StateDeque` | L3, L10, L15, L17 | — | — | — | *dropped* (literature's reasons) |

## Waves

The machine has two cores and its CPU lock is not first come, first served, so at most three
experiments run at once.

1. **Wave 1:** T1, T3, T6, then T5 and T9 (small, one agent).
2. **Wave 2:** T4 on T1; T7; T8 if T3 leaves room; T2 only if T1 fails.
3. **Combination:** everything adopted, on one branch, measured on the baseline set against `BASE`.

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

### T9: rules for uncovered models

- **Show:** each new rule fails its model at `BASE`, and is added to `tla_mutations.py` with the
  property that fails.
