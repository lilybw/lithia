<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# What the adoption carries

Kept up to date as experiments finish. The adoption is one branch, `verify/tla-performance`, built
fresh from `BASE` (or `nightly` once 1.0.0-rc.2 is there): the adopted changes to `docs/tla` and the
TLC scripts, every count recorded, the quick tier and `tla_mutations.py` passing, and
`docs/tla/README.md` and `docs/VERIFICATION.md` updated.

## Adopted

Passed every check; go into `verify/tla-performance`. Combined there on `nightly` 81b9884 (b85b4d9, in the order T10, T9, T5, T6, T3, T1); its counts, catches, docs and memory reflect all six.

| experiment | verdict | evidence | checks |
|---|---|---|---|
| T5 [suite-trim](experiments/suite-trim.md) | adopt | MCSupersede, MCSupersede/30, MCPortsTold removed, their rules caught on MCCutChain and MCPortsToldFail; `MaxEpochs`/`MaxHooks` lowered in 41 `.cfg`s to what an audit at BASE shows each model reaches (`NoAnomaly` fails any run past a bound); counts unchanged on 23 full models, 28 quick rows and 9 audited ones; 42 of 42 catches. Set 0.860, MCBlock 0.477; about 2 min of TLC per CI run saved by the removed models | passed: 18 full models kept their counts in CI (runs 46987082232-46987113979); with `AbsorbedReleased` dropped, S38 fails `ScopeConsistent` at 1 637 states on both BASE and the branch (`s38.py`), so only the property TLC meets first moved |
| T1 [liveness-invariant](experiments/liveness-invariant.md) | adopt | `Terminates` checked as the invariant `Progress` (quiet, or a fair step `ENABLED <<ProcNext(p)>>_vars`) plus `Acyclic == <>[][UNCHANGED vars]_vars` under `Unfair` (no fairness): together they imply `Terminates`, and fail only where it holds through a fair cycle. 62 `.cfg`s; counts ok on 62 quick rows and 29 full models; 54 of 54 rules caught, S11/S16/S23/S24 now by `Progress` at fewer states; quick tier 50 of 50. Set 0.688; MCCutChain 0.414, MCBlock 0.288, MCPortsDerived 0.415; Lifetimes within noise | passed: MCDiamond and MCCutKeyed, no error within 270 min on one worker (runs 46993235714, 46993240741; 4 770 513 and 9 600 232 states). The 15 full models passed on one worker with their counts, `Progress` and `Acyclic` (runs 46993195332-46993230359), as fast as four workers with fairness: MCReflow 21 min, MCSharedTarget 40, MCWhole 48 (62 on four workers for T6). With `-workers auto` (four) and the pinned jar: 5, 11 and 15 min, counts ok (run 47017859722); BASE's MCWhole took 93 min the same way (run 47017863867). Single runs on runners whose CPUs vary |
| T6 [let-binding](experiments/let-binding.md) | adopt | `LET` values around primed assignments bound with `\E x \in {e} :` (SweepEnd, CloseStep and 17 more actions), `Torn` once per `Refs`, constant operators as constant functions, `TokensConserved`/`Owed` summed in linear time, `SetToSeq` as a recursion on TLC's least element. Counts ok on 62 quick rows and 33 full models; 53 of 54 rules caught by their recorded property at BASE's state counts; quick tier 50 of 54 (BASE's four misses). Set 0.585; Lifetimes rows 0.27-0.40, quick rows 0.29-0.48; MCCutChain and MCBlock unmoved (fairness's per-transition check dominates them; combine with T1) | passed: MCDiamond and MCCutKeyed, no error within 270 min (runs 46997630307, 46997635164; 4 770 513 and 12 528 253 states). S5 is caught on MCWhole by `AbsorbedReleased` at 775 597 states, as at BASE (25 min here); the 11 full models passed with their counts (runs 46997602419-46997625818) |
| T3 [merged-steps](experiments/merged-steps.md) | adopt | `CloseEnd`, `DrainEnd` (where its drain start allows) and an empty `T_Rec` merged into the steps before them, each with a reduction argument (the second half commutes, cannot stall, and every property reads the dropped state as its twin; `HooksHeld` and `SpawnOnce` hold at BASE for the second). The 37 ci and quick full rows: 5 880 502 to 1 288 491 states, all pass and recorded; 45 of 45 Scheduling rules caught on their own models, most sooner (S5 at 262 184 against 775 477); quick tier 43 of 45 (BASE's misses). Set 0.667; MCCutChain 0.282, MCBlock 0.187, MCPortsDerived 0.164. `<>Quiet` does not carry back through a reduction (a ghost's task can leave a quiet state, MCDispose, at BASE too); `<>[]Quiet` does, and holds on 8 merged models; T1's `Progress` and `Acyclic` close it | passed: MCSharedTarget 180 238 states, depth 52, and MCWhole 580 831, depth 70, the counts the combination recorded (runs 47011268577, 47011272687); MCDiamond and MCCutKeyed finished within the bound at 637 673 and 1 843 017 states (runs 47011276204, 47011280157) |
| T9 [uncovered-rules](experiments/uncovered-rules.md) | adopt | S46-S59 and L10-L20: every model has a rule that fails it at BASE; about 12 min more for the mutations job. After T5, S56 duplicates S42 | passed: every rule caught by its row's property on BASE and in the combination |
| T10 [bounded-check](experiments/bounded-check.md) | adopt | `tlc.py` fails a bounded run TLC left early (exit status, memory, TLC's last lines in the log); a SIGKILL after 20 s now fails where BASE printed `ok`. MCDiamond most likely finishes (4 770 513 states twice) | passed: MCDiamond's whole search, 4 770 513 states, depth 71, in 211 min, reported as finished (run 46987119308); recorded in the combination, where it takes 6 min |

The combination measured against BASE in CI (run 47034752056, `ci-results/combined.json`): set 747.7 → 131.9 s, **0.176** (fastest 0.186); Scheduling rows MCCutChain 0.044, MCBlock 0.050, MCPortsDerived 0.051; Lifetimes rows 0.21–0.29; bounded rows 0.21–0.43 (a superset of BASE's states at the same depth). Its extended models in CI (run 47031726573): MCCutKeyed 1 843 017 states, depth 88, 12 min; MCDiamond 637 673, 55, 4 min; MCSharedTarget 180 238, 52, 34 s; MCWhole 580 831, 70, 3 min, all as recorded.

For the adoption (all done in `verify/tla-performance`):

- After T5, S56 (S42 on MCPortsToldFail) duplicates S42: drop it.
- T3 suggests moving MCCutChildBeside, MCCutMixed, MCCutJoinBeside, MCCutOutside and MCCutAbsorb from the extended to the ci tier (2-5 min each once merged), and MCCutKeyed's quick row from /40 to /33 (still catches S27; a merged depth D covers BASE's depth D, not BASE's 40).
- T3's memory says TLC refuses an invariant with `ENABLED`; T1's `Progress` is one and runs: correct that line when the memories merge.
- The mutations table lists S38 under `ScopeConsistent`, but at BASE TLC already reports `AbsorbedReleased` first (T1's gate); record both.

## Candidates

Verdicts the experiments gave, waiting on the CI runs named; adopted once those pass. CI ratios
are the branch's median over BASE's on the baseline set (run 46979672615; PROTOCOL's CI noise rule).

| experiment | verdict | evidence | waiting on |
|---|---|---|---|
| T7 [tlc-options](experiments/tlc-options.md) | adopt (pin, `-checkpoint 0`); reject start-up options; keep `-workers auto` | No URL serves one tlaplus build for good (the v1.8.0 and rolling assets are replaced on every master build; CalVer tags have no assets; Maven keeps only snapshots). `tlc.sh` pins TLC 2026.12.01.201816 (faafd17, sha256 71c10e61…), tries a mirror on lithia's releases then v1.8.0, accepts only that sha256, fails loudly otherwise. The multi-worker temporal bug (tlaplus #971) is fixed by c61bad9 (2024-07-25), an ancestor of the pinned build; a later SCC-scan false success (#1523) is fixed by bfe0877 (2026-11-27), also in it. Start-up is 3 % of the quick tier; AppCDS, serial GC, -UsePerfData, -noGenerateSpecTE within noise. Quick tier 62 of 62 ok, 13 of 13 sampled catches | the maintainer's choice of where the pinned jar lives (until then CI breaks on tlaplus' next master build). In CI the pinned jar downloaded, matched its sha256 and checked MCDefer and MCWhole with their counts (run 47017863867) |


## Rejected

None yet.
