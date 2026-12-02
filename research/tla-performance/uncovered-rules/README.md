<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T9 `uncovered-rules`: rules for the models no mutation covers

Branch `research/tla-performance/uncovered-rules` from BASE `0fdd4c0`. Entry T9 of `HYPOTHESES.md`;
evidence in `survey/models.md` M10.

## Hypothesis

24 models carry no rule in `.github/scripts/tla_mutations.py`, among them the costliest
(`MCDiamond`, `MCReflow`, `MCAsyncChain`): 37 % of the finite models' states and the most expensive
job. An experiment that changes one of them can then pass the equivalence gate's "same catches" with
nothing to catch. Each of these models exists to check something (the README's model table says
what), so for most of them a rule can be undone that the model's own property catches. This is not a
performance claim: it widens the gate the other experiments pass.

**Expected:** a rule, as code, for at least 20 of the 24 models, each failing its model at BASE
with the property named, within minutes (bounded where the model is too big, as `tla_mutations.py`
does with `--minutes`). **Disproved for a model** if no rule the model exists to check fails it:
then that is recorded as a finding (the model checks no rule we can name), not forced.

## Design

New rows at the end of `MUTATIONS`, S46 onwards and L10 onwards, so they merge beside the other
experiments' edits. Each row is one of:

1. **A rule the README already describes** with this model and no code: `MCDiamond`'s "a frame that
   meets an entry already open adds a wait" (README, the `NoGlitch` forms); the v0.4.0.2 lifetimes
   fixes the README lists without a table (a rise walks, a new writer walks, a walk continues past
   its starting node, a sweep does not trust held nodes inside its region) on `MCReturn`, `MCScoped`,
   `MCWriter`.
2. **An existing row's rule on a model the README's table already names beside the coded one**
   (`MCPortsCut` for S37, `MCPortsToldFail` for S42).
3. **A rule the model exists to check**, from its description: the reflow on `MCReflow`, child
   epochs on `MCAsyncChain`, restoring a recovered child on `MCResilience`, the link re-framing on the
   `…Beside` and `MCCutOutside` models, only solo sources unframed on `MCCutMixed`, cut reruns on the
   body-writing models, the releases of a creator's run on `MCGeneration`, and each base model's rule
   on its `…Fast` twin (the twin exists to show `FastRise` and `SkipSupported` keep what the base
   model checks).

Each is run with `tla_mutations.py ID` at BASE (the worktree's spec is BASE's), one worker, under the
CPU lock, `--minutes` capped for the large models; the states and seconds go into the README's table
and the row. A rule that fails nothing is not added; the model is listed as still uncovered with why.

## What it could stop checking

Nothing: no spec or model changes. The CI job `tla mutations` grows by the new rows' time.

## Results

`run1.txt` and `run2.txt` are `tla_mutations.py --minutes 12` at BASE's spec (one worker, pinned jar,
under the CPU lock). All 24 models now carry a rule that fails them, 25 rows (S46–S59, L10–L20):

| ID | Rule undone | Model | Fails | States | Time |
| --- | --- | --- | --- | --: | --: |
| S46 | A frame that meets an entry already open adds a wait | `MCDiamond` | `ScopeConsistent` | 132 445 | 252 s |
| S47 | A reflow makes its node run (S12's) | `MCReflow` | `ReflowRan` | 2 361 | 5 s |
| S48 | A later poll's item reaches the epochs the run served through child epochs | `MCAsyncChain` | `ScopeConsistent` | 13 964 | 30 s |
| S49 | S37's port carry | `MCPortsCut` | `PortsPrecise` | 817 | 3 s |
| S50 | S42's tell carry | `MCPortsToldAsync` | `ScopeConsistent` | 552 | 2 s |
| S51 | S25's link re-framing | `MCCutOutside` | `NoGlitch` | 4 939 | 10 s |
| S52 | S25's link re-framing | `MCCutJoinBeside` | `NoGlitch` | 1 504 | 5 s |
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
| L18 | L4 | `MCKeyedFast` | `NoLeak` | 37 575 | 67 s |
| L19 | L1 | `MCDisposalFast` | `GhostsReleased` | 9 623 | 11 s |
| L20 | L5 | `MCLateChildFast` | `OrphansDisposed` | 725 | 2 s |

Tried and replaced (`run1.txt`): a replacement run's first item reaching the epochs its predecessor
released (T_Mark's child epochs) on `MCAsyncChain`, not caught in 12 minutes (256 000 states); S43's
filtering on `MCPortsToldAsync`, not caught in 12 minutes (374 776 states); a creator's next run
sweeping what it releases, on `MCGeneration` and `MCGenerationFast`, fails nothing in the full
models (68 491 and 90 428 states): in that graph the released node shares its creator's only anchor
as parent, so the sweep never changes support. These are recorded as findings in `docs/tla/README.md`.

The new rows add about 13 minutes of TLC on one worker to the `tla mutations` CI job, `S46` on
`MCDiamond` (4 minutes) and `S55` (2.3 minutes) the largest.

## Conclusion

**Adopt.** Every one of the 24 models has a rule recorded as code that fails it at BASE with the
property named, most within seconds; no spec or model changed. The gate the other experiments pass
now has catches on all 62 models (60 after T5's removals, whose rules move).

Merging with T5 (`suite-trim`): T5 moves S42–S44 to `MCPortsToldFail`, so S56 (S42 there) then
duplicates S42 and can be dropped; nothing else overlaps.
