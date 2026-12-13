<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T5 `suite-trim`: one model per state space, bounds the model reaches

Branch `research/tla-performance/suite-trim` from BASE `0fdd4c0`; survey: models M6, M7, literature L14.

**Hypothesis.** (1) `MCSupersede` (and `MCSupersede/30`) explores exactly `MCCutChain`'s 50 769 states
and `MCPortsTold` is `MCPortsToldFail` without `Panics`: remove them, moving S2 to `MCCutChain` and
S42–S44 to `MCPortsToldFail`. (2) Many Scheduling models carry epoch ids and an idle cut-rerun process
they never use; lowering `MaxEpochs` and `MaxHooks` to what an audit at BASE shows each model reaches
keeps every count and costs 5–20 % less per state. *Disproved if* a moved rule is not caught by its
row's property, a lowered bound moves a count, or the changed baseline rows gain under 5 % with the
ranges apart (part 2 alone).

## Change

- Removed `MCSupersede.tla/.cfg`, `MCPortsTold.tla/.cfg` and their `counts.tsv` rows; S2, S42–S44 moved
  in `tla_mutations.py`; `docs/tla/README.md`'s tables. `MCCutChain` kept (in the baseline set; the
  only cut-off chain with `Landing` off).
- 41 `.cfg`s: max `nextE` reached `K + 1` gives `MaxEpochs = K` (most models use 1–3 ids of 4–6;
  `MCReflow` 4; `MCResilience`, `MCRecover`, `MCAsyncChain` 5). `MaxHooks` 1 → 0 (`MCSharedTarget` 2 → 0)
  except where bodies write or reflow (`MCReflowBack`, `MCCutWriteBack`, `MCBinding`, `MCWriteBack`).
- Unchanged: `MaxClock`, Lifetimes' bounds, and `MCWhole`, `MCDiamond`, `MCCutKeyed` (not audited).

## Evidence

- Audit (`tools/audit.py`) at BASE: 43 Scheduling models, same states and depth as `counts.tsv`;
  `MCSupersede` reaches `nextE` 3 and clock 4 on every state (`MCCutChain`'s transitions).
- Moved rules, on this branch: S2 `MCCutChain` `ScopeConsistent` 38 055 states, 50 s (`MCSupersede`
  25 372); S42 917, S43 1 005 (`PortsPrecise`), S44 726 on `MCPortsToldFail` (`MCPortsTold` 784, 895, 694).
- Counts ok: 23 full models with `Terminates` and 28 quick rows (51 rows), and 9 larger models by
  `audit.py` with `NoAnomaly` holding. Catches: S1–S45 but S5, S8, S27 (unchanged models), 42 of 42, 41
  by the named property.
- CI run 46979672615 at 0fc52cd (`ci-results/suite-trim.json`), five repeats, jar faafd17:

| Row | Bounds | BASE s [range] | branch s [range] | ratio | fastest | verdict |
| --- | --- | --: | --: | --: | --: | --- |
| `MCCutChain` | `MaxEpochs` 4 → 2, no hook | 79.2 [77.5–114.9] | 60.9 [60.0–62.0] | 0.768 | 0.774 | apart, in noise band |
| `MCBlock` | 6 → 3, no hook | 87.7 [87.0–90.4] | 41.8 [41.0–65.0] | **0.477** | 0.471 | faster |
| `MCPortsDerived`, `MCAsyncChain/25`, `MCPortsCut/15` | 4 → 2, 6 → 5, 4 → 2, no hook | 49.5, 40.0, 44.3 | 40.2, 21.7, 31.0 | 0.813, 0.541, 0.701 | 1.238, 0.874, 1.117 | overlap |
| set | | 694.3 [625.8–704.1] | 597.3 [577.3–614.0] | **0.860** | 0.877 | faster |

- States/s: `MCBlock` 343 → 718, `MCCutChain` 641 → 834, `MCAsyncChain/25` 709 → 1 310, `MCPortsCut/15`
  572 → 816. Unchanged rows (`MCDiamond/22`, Lifetimes) 0.987–1.071.
- Removed models' CI time per run (runs 46949582379, 46779316357): the `tlc (MCSupersede)` job, 108 and
  103 s of TLC; quick tier `MCPortsTold` 93 and 81 s, `MCSupersede/30` 63 and 70 s: about 2
  runner-minutes per ci run and 40 s of quick-tier wall time.
- After the write-up (ADOPTION.md): 18 full models kept their counts in CI (runs
  46987082232–46987113979).

## Verdict

**Adopt**, both parts: every moved rule caught; no count moved on 51 rows; `MCBlock` 0.477 and the set
0.860 lie beyond CI noise.

## Pitfalls

- A later change to a model's behaviours must re-audit its bounds (`tools/audit.py`); `NoAnomaly` fails
  a run that runs out of ids or slots.
- S38 (`MCPortsDerived`) is reported as `AbsorbedReleased` at 161 states. The folder compared it with
  `ScopeConsistent` at 1 614, the README table's BASE figure; BASE itself already reports
  `AbsorbedReleased` at 161 (T6's and T1's gates). With `AbsorbedReleased` dropped from the `.cfg`, S38
  fails `ScopeConsistent` at 1 637 states on both BASE and the branch (ADOPTION.md): TLC reports the
  first violated invariant it meets, and successor order moves it.

Full folder: research/tla-performance/suite-trim/ at 691afd7
