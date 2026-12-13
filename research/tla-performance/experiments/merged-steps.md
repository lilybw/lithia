<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T3 `merged-steps`: steps no other process can tell apart, merged

Branch `research/tla-performance/merged-steps` from BASE `0fdd4c0`; survey: models M4, literature L13.

**Hypothesis.** Some `Scheduling.tla` steps are bookkeeping between lock sections: every state where
another process moves while one stands before them has a twin after them (Lipton's reduction). Merging
each into the step before it (`CloseEnd` first: MCCutChain 50 769 → about 18 000) makes the Scheduling
rows 1.5–3× faster, Lifetimes unchanged. *Disproved if* a merge loses a rule or fails a property, its
argument fails, or the rows' ranges overlap.

## Change

`Scheduling.tla` (one merge per commit), `counts.tsv`, one mutation's pattern in `tla_mutations.py`,
`docs/tla/README.md` (*Merged steps*). Each merge argues: the second half is a left mover; it is the
process's only step and stays enabled; every property reads the dropped state as its twin.

1. **`CloseEnd`**, taken through `Closing`/`ScopeBack` in `DrainEnd`, `CloseStep`, `T_AfterMark`, `T_Snap`
   without a run; the action left the spec. MCCutChain 50 769 → 17 983 (BASE less the 32 786 states
   with a process before it).
2. **`DrainEnd`**, as `EndDrain(p, pcv, w, sc, ow, lc)` in `ReleaseStep`, `ResumeStep`, `FrameEnd`,
   `T_Mark`, `T_End`; the action stays after `T_Start`, `T_Fin`, `T_Shut`, `T_Abandon`, `H_Eval`,
   `D_Retire`. Rests on `HooksHeld` and `SpawnOnce`, which hold at BASE and merged on 12 models
   (`tools/count.tla`). MCCutChain → 10 905, MCBlock 10 470 → 6 587.
3. **An empty `T_Rec`**: `T_Snap` goes to `t_mark` when the poll delivers nothing. MCCutChain → 10 833.

Dropped: `FrameEnd` (`Owed` counts a plan as 1, its releases as 2, so a violation before it need not be
one after; `Tell` reads `plan`); `T_Pick` (enabled by another process's `DrainEnd`; the ample-set form
needs T1); `DrainEnd` after the six starts that assign work in pieces (754 of MCBlock's 6 433 states).

## Evidence

- Counts, every model passing: the 37 ci and quick full rows 5 880 502 → 1 288 491 states (22 %, 9–39 %
  per model); MCCutChain 50 769/45 → 10 833/33, MCBlock 30 034/58 → 6 433/43, MCPortsDerived 12 944/75 →
  1 681/59, MCReflow 1 101 432/80 → 220 005/60; extended MCCutAbsorb 608 383 → 98 446, MCCutOutside
  397 728 → 58 676.
- Catches: 45 of 45 Scheduling rules on their own models by their table's property, mostly sooner: S1
  8 155 (BASE 12 189), S2 9 120 (25 372), S5 262 184 (775 477), S11 77 761 in 185 s (303 813, 9 min), S35
  78 580 (343 635). S38 fails `AbsorbedReleased` at 105; without it, `ScopeConsistent` at 517 (BASE about
  1 400). Quick tier 43 of 45, missing S5, S35 as BASE.
- `<>[]Quiet` holds merged on MCDefer, MCShutdown, MCCutJoin, MCCutChild, MCReflowBack, MCCutChain,
  MCBlock, MCDispose.
- CI run 46979672615 at 7e16bc3 (`ci-results/merged-steps.json`): set 682.2 → 455.0 s, **0.667**
  (fastest 0.689); MCCutChain 77.5 → 21.8 s **0.282** (0.286), MCBlock 111.2 → 20.8 **0.187** (0.289),
  MCPortsDerived 60.5 → 10.0 **0.164** (0.250); Lifetimes 0.755–1.032, overlapping. States/s:
  MCCutChain 655 → 496, MCPortsDerived 214 → 169, MCBlock 270 → 309. `/D` rows are not like for like:
  MCAsyncChain/25 0.498, MCDiamond/22 0.965, MCPortsCut/15 1.101.
- After the write-up (ADOPTION.md): MCSharedTarget 180 238 states, depth 52, MCWhole 580 831, depth 70
  (runs 47011268577, 47011272687); MCDiamond and MCCutKeyed finished within the bound at 637 673 and
  1 843 017 states (runs 47011276204, 47011280157).

## Verdict

**Adopt.** 20–25 % of the states kept on almost every Scheduling model; the full Scheduling baseline
rows 3.5 to 6 times faster in CI, against a predicted 1.5–3×; every rule still caught.

## Pitfalls

- `<>Quiet` does not carry back through a reduction: `Quiet` can be left (`[][Quiet => Quiet']_vars`
  fails on MCDispose, at BASE too); `<>[]Quiet` does. T1's `Progress` and `Acyclic` close it.
- A new step that leaves a process at a close or drain pc must go through `Closing` or `EndDrain`.
- A merged step costs more per state (`CloseDone`, `EndDrain` evaluated where it ends).
- At an unchanged depth bound a merged row checks a superset of BASE's row; `MCCutKeyed/40` grew to
  117 187 states and became `MCCutKeyed/33` (30 843 states; still catches S27 at 27 852).

Full folder: research/tla-performance/merged-steps/ at 691afd7
