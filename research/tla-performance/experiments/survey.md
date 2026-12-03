<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Survey: the profile, the literature, the model review

The round's first phase, at BASE `0fdd4c0` (1.0.0-rc.2: 62 models, 54 mutations). Local figures are one
TLC run on one worker under the CPU lock: the profile on `2026.11.28.004411` (`40a7882`, sha256
`df7cef5d…2469`), the model review on `2026.11.19.180144` (`bc1b506`), which agreed within 3 %. The
literature ran nothing. The hypotheses (`HYPOTHESES.md`) cite these by ID.

## Profile

| Sink | Share | Evidence | Became |
| --- | --- | --- | --- |
| 1. TLC's `LET` cache check (`LazyValue.getCachedValue`) | 38–45 % of CPU, every model | cache off: MCCutChain 13 % slower, MCReturn 758 states in 13 min against 23 240 in 54 s | T6 |
| 2. Per-process fairness | 62–68 % of a Scheduling run | `ENABLED ProcNext(p)` 36–39 %, fairness action per transition 21–23 %, cycle search under 1 s; without `Terminates` MCCutChain, MCBlock 3.1×, MCPortsDerived 2.9×, MCResilience 2.9–4.3×; Lifetimes 19–40 % | T1 |
| 3. `SweepEnd` recomputing `Vis` | 80–85 % of Lifetimes evaluations | `Vis` 921 525 times for 7 008 `SweepEnd`s (MCReturn); binding it: MCReturn 4.6× without properties (49.6 → 10.7 s), 2.2–3.0× whole, MCReturnFast 1.8× | T6 |
| 4. `CloseStep`'s functions over `Procs` | 45–72 % of Scheduling evaluations | `SetToSeq` five times per generated state; binding: MCCutChain without properties 21.0 → 10.2 s, whole 83.4 → 68.0 | T6 |
| 5. `TokensConserved`, `WaitsCounted` | 21–49 % of a search without liveness | 235 M of MCResilience's 602 M evaluations, 70.0 s with, 35.6 without | T6 |

- Noise: about one run in five 1.3–1.5× slow, in spells (MCCutChain 82.9–85.4 s eleven times, 122.1–123.7
  twice; 13 of 60 A/A runs). The local A/A moved medians up to 1.33 (set 1.064) while fastest-run ratios
  stayed within 0.971–1.014: `measure.py` prints both. CI times of one model vary 1.8× between runs
  (MCSharedTarget 27 and 48 min).
- CI at BASE (runs 46750940304, 46750940340): the full models are 4.6 h of four-worker TLC at 385–1 160
  states/s whatever their size; the quick tier 40 one-worker minutes, Lifetimes rows 103–364 states/s.
  `MCDiamond` ended after 119 of 270 min at 4 770 513 states and passed however it ended (T10: it finished).
- Options on MCCutChain: `-workers 2` 1.7× (1.9 with liveness); G1 4 % slower; serial GC 6 % slower at a
  sixth of the memory; C1 only 1.7× slower; `-fpmem`, `OffHeapDiskFPSet`, `-lncheck final` nothing.
- The baseline set (`BASELINE`): ten rows, 7.2 min per tree at the fastest, 7.9 at the median.

## Literature

| ID | Technique | For lithia | Became |
| --- | --- | --- | --- |
| L1 | Symmetry sets | writers interchangeable in 17 models (three in MCCutAbsorb); unsound with liveness | T4, dropped |
| L2 | `VIEW` | never over what a property reads; a measuring tool for L1, L12 | — |
| L3 | Constraints | already the quick tier's `Shallow`; no further use | dropped |
| L4 | `-lncheck final` | one flag; no liveness at all on time-bounded runs | dropped (M3) |
| L5 | Fairness formulation | one `WF_vars(Next)`, a stronger property | T2 |
| L6 | `Terminates` as invariants plus acyclicity | the largest lever | T1 |
| L7 | What TLC evaluates once | zero-arity constants once; substituted constants and action `LET`s at every use | T6 |
| L8 | Costly constructs | `CHOOSE` enumerates and sorts; `SetToSeq` builds `k^k` functions (27, 256, 3 125) | T6 |
| L9 | Constant operators as constant functions | `Creator`, `PortsOf`, `Root`, … | T6 |
| L10 | `TLCCache`, `TLCGet`/`TLCSet` | nothing beyond L9 | dropped |
| L11 | Java overrides | `SetToSeq`, `SumP`; Java built against the pinned jar | T6 did it in TLA+ |
| L12 | Dead data reset | run tasks keep a dozen stale fields | T8, later |
| L13 | Merging steps by hand | advised against (the grain); a proof per merge | T3, from M4 |
| L14 | Constants | slack `MaxEpochs` exact; smaller constants check less | T5 |
| L15 | TLC and JVM options | pinned jar, `-checkpoint 0`, CDS, `-noGenerateSpecTE`; a 2024 multi-worker temporal bug | T7 |
| L16 | Depth-first, simulation | a first pass for late catches (S5, S35, L2, L4) | — |
| L17 | Apalache and others | no liveness, no `CHOOSE` | dropped |
| L18 | Profiling (`-coverage`, JFR) | the profile above | — |

## Model review

| ID | Finding (MCCutChain: 50 769 states, 84 s at BASE, 25–26 s without `Terminates`) | Became |
| --- | --- | --- |
| M1 | No explored graph has a cycle; `Progress` plus `Acyclic` say what `Terminates` says; Lifetimes' rank `LRank` holds on MCReturn, MCDisposal | T1 |
| M2 | One `WF` over all processes: 56 s | T2, not needed |
| M3 | `-lncheck final`: 83 s | dropped |
| M4 | Processes before `CloseEnd` in 32 786 states (65 %), `DrainEnd` 16 674 (33 %), `T_Pick` 3 846 (7.6 %), `FrameEnd` 1 364 (2.7 %), empty `T_Rec` 288 (0.6 %); `CloseEnd` merged keeps 33–48 % on nine models; an ample set of one step 25 249 (50 %) | T3 |
| M5 | Writer symmetry in 18 models; a bag view: 25 385 states (50.0 %), 16 s against 26 | T4, dropped |
| M6 | `MCSupersede` = MCCutChain; `MCLanding` contains it; `MCPortsTold` ⊂ `MCPortsToldFail` | T5 |
| M7 | Unused bounds: `MCSupersede` 31 s against 26 (19 %); no hook in the 47 models with empty `Targets` | T5 |
| M8 | Invariants a fifth of a run without liveness; `WaitsCounted`, `TokensConserved` rewritten 22 s against 26 | T6 |
| M9 | Observer variables: 36 339 states without them (an unsound view, a bound); `settled` never read | T8, later |
| M10 | 24 models, 4.4 M of 11.9 M finite states (37 %), had no mutation | T9 |
| M11 | Lifetimes' `Torn`, `Refs` recomputed at every use | T6 |
| M12 | The quick tier's `NotStuck` counted `Tell` and outside actions as progress | T1 |
| M13 | README gave `MCWhole` 4 278 523 states, `counts.tsv` 2 519 575; `Changing` lists childless nodes | — |

The probe modules (`Counts`, `Ample`, `Sym`, `LRank`, `AcyMCCutChain`) are not kept; `tools/count.tla` carries
the counting registers on.

Full folder: research/tla-performance/survey/ at 691afd7
