<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T6 `let-binding`: less work per state, same state space

Branch `research/tla-performance/let-binding` from BASE `0fdd4c0`; survey: profile sinks 1, 3, 4, 5,
models M8, M11, literature L7–L9, L11.

**Hypothesis.** TLC evaluates a `LET` used inside an action's `\E` or `[q \in Procs |-> …]` again at
every use (38–45 % of CPU). Binding such values once, and computing some operators and invariants more
cheaply, keeps every state: Lifetimes rows 2–4.6×, whole Scheduling rows 1.2–1.4×, `/D` rows up to 2×,
the set at least 1.4×. *Disproved if* a count moves, or the set gains under 10 % with ranges overlapping.

## Change

`Scheduling.tla`, `Lifetimes.tla`; no `.cfg`, fairness or property changed. Four kinds:

1. `LET x == e IN P` → `\E x \in {e} : P`, after the guard that made `e` defined: `CloseStep` (`k > 0`
   first), `T_Poll`, `ReleaseStep`, `T_Start`, `T_End`, `T_Mark`, `Fin`, `FrameStep`, `SeedStep`,
   `ChildDelTo`, `LinkAll`, `T_Abandon`, `H_Seed`, `H_Eval`, `D_Retire`; `SweepEnd`, `Rise`, `CreateRegister`.
2. A value computed once and passed on: `Refs(n) == RefsT(n, Torn)`; `TrueSup` in `SupportHolds`,
   `LetGoSound`; `C[r]`, `C[q]` in `Carried`, `ChangesSeen` (uncached recursion: depth d cost 3^d).
3. Constant functions for `Creator`, `MadeBy`, `KeyedOf`, `PortsOf`, `ReadsOf`, `PortChanges`, `Root`,
   `Captures`, `Supportable`.
4. `TokensConserved`, `Owed` summed with `SumSeq` over `NodeSeq`/`ProcSeq`; `WaitsCounted` as `w > 0 => w
   <= Owed`. `SetToSeq` as a recursion on TLC's least element (`tools/settoseq/`).

## Evidence

- Counts: quick tier 62 of 62 (11 min against BASE's 24); 33 full models locally. Catches on own models
  53 of 54 by the recorded property at BASE's state counts (S38 `AbsorbedReleased` at 161, as BASE); S5
  timed out at 346 397 states in 12 min. Quick tier 50 of 54, missing S5, S35, L2, L4 as BASE.
  `SetToSeq` equal on sets of up to 5 integers, 4 tuples, 3 records, 4 process tuples.
- CI run 46979672615 at df69beb (`ci-results/let-binding.json`), five repeats, jar `71c10e61…`:

| Row | BASE s | branch s | ratio | fastest | verdict |
| --- | --: | --: | --: | --: | --- |
| `MCCutChain`, `MCBlock` | 100.1, 47.7 | 110.0, 52.0 | 1.098, 1.092 | 1.104, 0.773 | overlap |
| `MCPortsDerived`, `MCDiamond/22` | 34.1, 33.9 | 25.3, 26.6 | 0.743, 0.784 | 0.748, 0.548 | faster, in 0.6–1.6 |
| `MCReturn`, `MCReturnFast`, `MCLateChild` | 102.4, 144.5, 36.4 | 27.2, 48.1, 14.5 | 0.266, 0.333, 0.398 | 0.341, 0.367, 0.521 | faster |
| `MCAsyncChain/25`, `MCPortsCut/15`, `MCWriter/6` | 30.3, 35.5, 42.1 | 14.6, 12.6, 12.1 | 0.483, 0.355, 0.287 | 0.774, 0.522, 0.360 | faster |
| set | 577.7 | 338.1 | **0.585** | **0.615** | faster |

- After the write-up (ADOPTION.md): `MCDiamond`, `MCCutKeyed` no error within 270 min (runs
  46997630307, 46997635164; 4 770 513 and 12 528 253 states); S5 caught on `MCWhole` by
  `AbsorbedReleased` at 775 597 states, as at BASE (25 min); 11 full models passed with their counts
  (runs 46997602419–46997625818).

## Verdict

**Adopt.** Set 0.585 (0.615 by the fastest runs); Lifetimes 2.5–3.8×, `MCPortsCut/15` 2.8×,
`MCAsyncChain/25` 2.1×; nothing slower beyond noise. The whole Scheduling rows' 1.2–1.4× did not hold
(about 1.0): fairness is two thirds of them, and its per-transition check sees complete states, where a
`LET` was already evaluated once. With T1 they become safety searches, which this speeds.

## Pitfalls

- Bindings are eager: a bound value is computed even where a lazy `LET` was never needed because an
  earlier primed equality failed (`NS(n)`, `served`, `sd2`, `si`). Put a cheap guard (`pc[p] = …`) first.
- Only `LET`s around primed assignments need binding; one inside an expression is evaluated once.
- A constant function called outside its domain is a TLC error; an invariant rewrite must be equal on
  every state, not only the reachable ones, which counts cannot show.
- `SetToSeq`'s recursion relies on TLC's `CHOOSE` order: rerun `tools/settoseq/` when the jar moves.

Full folder: research/tla-performance/let-binding/ at 691afd7
