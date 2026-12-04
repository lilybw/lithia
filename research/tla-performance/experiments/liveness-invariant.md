<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T1 `liveness-invariant`: `Terminates` checked as `Progress` plus `Acyclic`

Branch `research/tla-performance/liveness-invariant` from BASE `0fdd4c0`; survey: models M1, M2, M12,
literature L4–L6.

**Hypothesis.** Per-process weak fairness makes TLC evaluate `ENABLED <<ProcNext(p)>>_vars` for every
process in every state: 62–68 % of a Scheduling run. Checking instead `Progress` (every state quiet or
with a fair step) as an invariant and `Acyclic == <>[][UNCHANGED vars]_vars` under the spec without
fairness makes MCCutChain and MCBlock 2–2.5× faster, Lifetimes about 1.2×, quick rows unmoved.
*Disproved if* a graph has a cycle, a model fails `Progress` where `Terminates` held, a rule is lost, or
the Scheduling rows gain under 1.5×.

## Change

- Both specs gain `Unfair == Init /\ [][Next]_vars`, `Progress` (Scheduling `Quiet \/ \E p : ENABLED
  <<ProcNext(p)>>_vars`; Lifetimes with `ENABLED <<Internal>>_vars`) and `Acyclic`; `Spec` and
  `Terminates` stay. All 62 `.cfg`s: `SPECIFICATION Unfair`, `Progress` among the invariants, `Acyclic`
  for `Terminates`; `LetGoSound`, an action property, stays.
- `tlc.py`: `/D` rows drop `Acyclic` and keep the invariants, so `Progress` replaces `NotStuck == Quiet
  \/ ENABLED Next`, whose `Next` counted the unfair `Tell` and Lifetimes' outside actions as progress.
- `tla_mutations.py`: S11, S16, S23, S24 recorded as failing `Progress`.

**Why the pair implies `Terminates`.** With `Acyclic` every behaviour of `Unfair` has finitely many
non-stuttering steps, so a fair one ends stuttering in a state where no fair action is enabled, which
`Progress` makes quiet. It is stronger: it rejects every cycle, and a stuck state reached after a quiet one.

## Evidence

- Counts ok on the 62 quick rows and the 29 ci-tier models run here; no model failed `Progress` or
  `Acyclic`. Catches: 54 of 54 on their own models, the other 50 at BASE's state counts (S38 by
  `AbsorbedReleased` at 161, as BASE). Quick tier 50 of 50 (all but BASE's misses S5, S35, L2, L4).
- The four `Terminates`-only rules now fail `Progress`, sooner: S11 `MCCreator` 276 436 states, 209 s
  (BASE 303 813, 9 min); S16 `MCCreateRun` 10 914, 10 s (14 661, 20 s); S23 `MCCreatorFramed` 145 186,
  101 s (181 188, 5 min); S24 `MCReflowSync` 16 610, 14 s (38 673, 2 min).
- CI run 46979672615 at 7c987b5 (`ci-results/liveness-invariant.json`), five repeats, jar faafd17:
  MCCutChain 142.5 → 59.0 s **0.414** (fastest 0.442), MCBlock 60.3 → 17.4 **0.288** (0.289),
  MCPortsDerived 63.7 → 26.5 **0.415** (0.419); states/s 356 → 861, 498 → 1 730, 203 → 489. Lifetimes
  MCReturn 0.932, MCReturnFast 0.857, MCLateChild 0.892, overlapping; quick rows 0.67–1.02,
  overlapping. Set 636.9 → 437.9 s, **0.688** (fastest 0.681).
- `tools/acyclic-toy/`: `Acyclic` fails on a two-state cycle, holds on a stuttering self-loop;
  `ENABLED A` holds where `A` can only stutter, `ENABLED <<A>>_vars` fails there.
- After the write-up (ADOPTION.md): MCDiamond and MCCutKeyed no error within 270 min on one worker
  (runs 46993235714, 46993240741; 4 770 513 and 9 600 232 states); the 15 full models passed on one
  worker with their counts (runs 46993195332–46993230359): MCReflow 21 min, MCSharedTarget 40, MCWhole
  48. With `-workers auto` and the pinned jar 5, 11 and 15 min (run 47017859722); BASE's MCWhole 93 min
  the same way (run 47017863867).

## Verdict

**Adopt.** Same state spaces, every rule caught (the four `Terminates`-only ones sooner); Scheduling
liveness rows 2.4–3.5× faster, the set 1.45×. Lifetimes gains within noise; kept there for one form
across both specs and the quick tier's corrected `Progress`.

## Pitfalls

- `ENABLED <<A>>_vars`, not `ENABLED A`: weak fairness is about non-stuttering steps.
- A spec change that brings in a cycle (a retry loop, say) fails `Acyclic` even where fair behaviours
  terminate: such a model needs fairness back, or a bound that cuts the cycle.
- `Progress` uses `ENABLED` and runs as an invariant (a memory line saying TLC refuses that is wrong).
- Without fairness, writer symmetry (T4) and a one-worker temporal check (T7) become cheap.

Full folder: research/tla-performance/liveness-invariant/ at 691afd7
