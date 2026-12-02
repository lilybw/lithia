<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# What the adoption carries

Kept up to date as experiments finish. The adoption is one branch, `verify/tla-performance`, built
fresh from `BASE` (or `nightly` once 1.0.0-rc.2 is there): the adopted changes to `docs/tla` and the
TLC scripts, every count recorded, the quick tier and `tla_mutations.py` passing, and
`docs/tla/README.md` and `docs/VERIFICATION.md` updated.

## Adopted

None yet.

## Candidates

Verdicts the experiments gave, waiting on the CI runs named; adopted once those pass. CI ratios
are the branch's median over BASE's on the baseline set (run 46979672615; PROTOCOL's CI noise rule).

| experiment | verdict | evidence | waiting on |
|---|---|---|---|
| T5 [suite-trim](suite-trim/) | adopt | MCSupersede, MCSupersede/30, MCPortsTold removed, their rules caught on MCCutChain and MCPortsToldFail; `MaxEpochs`/`MaxHooks` lowered in 41 `.cfg`s to what an audit at BASE shows each model reaches (`NoAnomaly` fails any run past a bound); counts unchanged on 23 full models, 28 quick rows and 9 audited ones; 42 of 42 catches. Set 0.860, MCBlock 0.477; about 2 min of TLC per CI run saved by the removed models | full runs of 18 models in CI (runs 46987082232-46987113979); S38's catch by `ScopeConsistent` with `AbsorbedReleased` dropped (`s38.py`) |
| T9 [uncovered-rules](uncovered-rules/) | adopt | S46-S59 and L10-L20: every model has a rule that fails it at BASE; about 12 min more for the mutations job. After T5, S56 duplicates S42 | — |
| T10 [bounded-check](bounded-check/) | adopt | `tlc.py` fails a bounded run TLC left early (exit status, memory, TLC's last lines in the log); a SIGKILL after 20 s now fails where BASE printed `ok`. MCDiamond most likely finishes (4 770 513 states twice) | MCDiamond with this `tlc.py` (run 46987119308), then `--record-from` to make it a counted model |

Measured, gate still running: T6 let-binding set 0.585 (Lifetimes 0.27-0.40, quick rows 0.29-0.48);
T1 liveness-invariant set 0.688 (Scheduling liveness rows 0.29-0.42); T3 merged-steps set 0.667
(Scheduling full rows 0.16-0.28, fewer states; its depth-bounded rows need new bounds).

## Rejected

None yet.
