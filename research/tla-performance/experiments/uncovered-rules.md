<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T9 `uncovered-rules`: rules for the models no mutation covers

Branch `research/tla-performance/uncovered-rules` from BASE `0fdd4c0`; survey: models M10.

**Hypothesis.** 24 models carried no rule in `tla_mutations.py`, the costliest among them (`MCDiamond`,
`MCReflow`, `MCAsyncChain`: 37 % of the finite models' states), so a change to them passed the gate's
"same catches" with nothing to catch. Expected: a rule for at least 20 of the 24, each failing its model
at BASE within minutes. *Disproved for a model* if no rule it exists to check fails it (a finding, not
forced). Not a performance claim.

## Change

`.github/scripts/tla_mutations.py`: 25 rows at the end of `MUTATIONS` (S46–S59, L10–L20); the findings
in `docs/tla/README.md`. No spec or model changed. Rules: one the README described without code
(`MCDiamond`), an existing rule on a model the README already named beside its own, the rule a model
exists to check, and each base model's rule on its `…Fast` twin.

## Evidence

`tla_mutations.py --minutes 12` at BASE, one worker, pinned jar. All 24 models fail:

| ID | Rule undone | Model | Fails | States | Time |
| --- | --- | --- | --- | --: | --: |
| S46 | A frame that meets an entry already open adds a wait | `MCDiamond` | `ScopeConsistent` | 132 445 | 252 s |
| S47 | A reflow makes its node run (S12's) | `MCReflow` | `ReflowRan` | 2 361 | 5 s |
| S48 | A later poll's item reaches the epochs served through child epochs | `MCAsyncChain` | `ScopeConsistent` | 13 964 | 30 s |
| S49 | S37's port carry | `MCPortsCut` | `PortsPrecise` | 817 | 3 s |
| S50 | S42's tell carry | `MCPortsToldAsync` | `ScopeConsistent` | 552 | 2 s |
| S51, S52 | S25's link re-framing | `MCCutOutside`, `MCCutJoinBeside` | `NoGlitch` | 4 939, 1 504 | 10, 5 s |
| S53 | S26's two re-framings | `MCCutChildBeside` | `NoGlitch` | 5 015 | 10 s |
| S54 | Only a batch's solo sources go unframed | `MCCutMixed` | `NoGlitch` | 5 561 | 12 s |
| S55 | A node its parents no longer fail is restored | `MCResilience` | `ResilienceConsistent` | 80 322 | 139 s |
| S56 | S42's tell carry | `MCPortsToldFail` | `ScopeConsistent` | 917 | 3 s |
| S57–S59 | A settled epoch starts its cut reruns | `MCWriteBack`, `MCBinding`, `MCCutWriteBack` | `ScopeConsistent` | 533, 898, 234 | 2–3 s |
| L10, L15 | A rise walks from its node when support has let go | `MCReturn`, `MCReturnFast` | `SupportHolds` | 2 589, 2 213 | 4–5 s |
| L11 | A sweep trusts no supported node inside its region | `MCReturn` | `NoLeak` | 751 | 2 s |
| L12 | A walk continues past the node it starts from | `MCScoped` | `SupportHolds` | 28 019 | 61 s |
| L13, L16 | A new writer holds again what support let go of | `MCWriter`, `MCWriterFast` | `SupportHolds` | 18 780, 15 037 | 49–51 s |
| L14, L17 | A generation holds its members | `MCGeneration`, `MCGenerationFast` | `RefsHeld` | 309, 299 | 2 s |
| L18, L19, L20 | L4, L1, L5 | `MCKeyedFast`, `MCDisposalFast`, `MCLateChildFast` | `NoLeak`, `GhostsReleased`, `OrphansDisposed` | 37 575, 9 623, 725 | 67, 11, 2 s |

Tried and replaced (findings in `docs/tla/README.md`): a replacement run's first item reaching epochs
its predecessor released, on `MCAsyncChain` (not caught in 12 min, 256 000 states); S43's filtering on
`MCPortsToldAsync` (not caught, 374 776 states); a creator's next run sweeping what it releases, on
`MCGeneration`, `MCGenerationFast` (no failure in the full models, 68 491 and 90 428 states: the released
node shares its creator's only anchor, so the sweep never changes support).

Cost: about 13 min more TLC on one worker for the `tla mutations` job (S46 4 min, S55 2.3 min).
After the write-up (ADOPTION.md): every rule caught by its row's property on BASE and in the combination.

## Verdict

**Adopt.** Every one of the 24 models has a rule as code that fails it at BASE by a named property;
the gate has catches on all 62 models (60 after T5).

## Pitfalls

- After T5 moves S42–S44 to `MCPortsToldFail`, S56 (S42 there) duplicates S42: the adoption drops it.
- A new model needs a rule of its own in `tla_mutations.py` (the tla-models skill's step 5); a rule the
  BFS cannot reach in 12 min is replaced, not kept.

Full folder: research/tla-performance/uncovered-rules/ at 691afd7
