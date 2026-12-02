<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Where TLC's time goes

A profile of TLC on lithia's models at `BASE` (0fdd4c0, `verify/rc2`), for the TLA+ performance round.
Raw figures are in [`profile/`](profile); every local number below is one TLC run on one worker, under
the machine's CPU lock, unless it says otherwise.

## The five biggest sinks

1. **Checking that LET values are still valid: 38–45 % of the CPU on every model profiled.** TLC
   2026.11 caches a LET definition's value and, at every later use, checks that the current and next
   states still match the ones it was computed under (`LazyValue.getCachedValue` →
   `TLCState.isSubset`, comparing the spec's variables one by one with `Objects.equals`). Scheduling
   has 59 variables and Lifetimes 26, and the specs use LETs everywhere (66 in `Scheduling.tla`, 21 in
   `Lifetimes.tla`).
   The cache cannot simply go: with it off (`-Dtlc2.value.impl.LazyValue.off=true`) `MCCutChain`
   takes 13 % longer and `MCReturn` 1 000 times longer (758 states in 13 minutes against 23 240 in 54
   s). What it does show is that a value used many times should be bound once, by a quantifier,
   rather than named by a LET (sink 3).
2. **Fairness, not the liveness check: 62–68 % of a Scheduling model's run.** `Spec` (Scheduling.tla:1442)
   asks `WF_vars(ProcNext(p))` for every process, 5 to 7 of them in these models. TLC therefore
   evaluates `ENABLED ProcNext(p)` for each process in every state (36–39 % of the CPU) and the action
   `<<ProcNext(p)>>_vars` for each process on every transition (21–23 %). The search for bad cycles
   itself takes under a second (`Finished checking temporal properties in 00s`), and `-lncheck final`
   changes nothing (84.1 s against 83.4). Dropping `Terminates` makes `MCCutChain` 3.1 times faster,
   `MCBlock` 3.1, `MCPortsDerived` 2.9 and `MCResilience` 2.9 to 4.3; Lifetimes, with one fairness
   conjunct (`WF_vars(Internal)`, Lifetimes.tla:548), loses only 19–40 %.
3. **Lifetimes: `SweepEnd` recomputing `Vis` at every use of `V`: 80–85 % of a Lifetimes model's
   evaluations.** `SweepEnd` (Lifetimes.tla:472) binds `V == Vis` and `An == AnchorsIn(V)` by LET
   outside `\E fell, gaveUp, rose`, then uses `V` in a dozen places inside it. In the next-state
   relation the partial next state changes between uses, so the cache check fails and `Vis`
   (Lifetimes.tla:106, `{n \in live : Refs(n) > 0}`) is computed again: 921 525 times in `MCReturn`
   for 7 008 enabled `SweepEnd`s, and with it `Refs` (Lifetimes.tla:95), `Torn` (:92), `SumF` (:51),
   `PP` (:93) and `Captures` (:46). Binding the two values with `\E V \in {Vis} : \E An \in
   {AnchorsIn(V)} :` (a probe on a scratch copy, [`profile/probes.diff`](profile/probes.diff), same
   states and depth) made `MCReturn` 4.6 times faster without properties (49.6 s → 10.7 s) and 2.2 to
   3.0 times faster whole (66.5–89.6 s → 30.1 s), `MCReturnFast` 1.8 times (95.5 s → 53.6 s). The
   comment above `SuccIn` ("callers compute once per step") assumes a caching that TLC does not do
   here.
4. **Scheduling: `CloseStep` building functions over `Procs`: 45–72 % of a Scheduling model's
   evaluations.** `CloseStep` (Scheduling.tla:638) names `k`, `o`, `L`, `slots`, `ok`, `cnt` and `HP`
   by LET, then builds `cd'`, `pc'` and `loc'` as `[q \in Procs |-> …]`, each element of which asks
   for `HP` and `Ix(q)` again: `SetToSeq` (Scheduling.tla:94, a `CHOOSE` over all functions
   `[1..n -> S]`) runs five times per generated state in `MCCutChain`, once per process, and
   `Pending` (:596) once per epoch. `CloseStep` is 70 % of `MCCutChain`'s evaluations, 65 % of
   `MCBlock`'s, 45 % of `MCPortsDerived`'s. Binding those values with `\E` (the same probe) halved
   `MCCutChain` without properties (21.0 s → 10.2 s) and took a fifth off the whole run (83.4 s →
   68.0 s; liveness now dominates it).
5. **Invariants over epochs and nodes on the larger scheduling models: 21–49 % of a search without
   liveness.** `TokensConserved` (Scheduling.tla:1455, three `SumP`s per epoch, `SumP` :96 a recursive
   `CHOOSE`) and `WaitsCounted` (:1471, `Owed` for every child, epoch and node) are 235 million of
   `MCResilience`'s 602 million evaluations, as many as `CloseStep`; its search takes 70.0 s with them
   and 35.6 s without. On `MCCutChain` they cost 21 %, on `MCPortsDerived` 30 %. Lifetimes'
   invariants cost 3–8 %.

Beside these, three things that cost or mislead:

- **About one run in five is 1.3 to 1.5 times slow.** `MCCutChain` whole took 82.9–85.4 s in eleven
  runs and 122.1–123.7 s in two, with the same jar, flags and state count; `MCReturn` 65.7–73.4 s in
  seven and 89.1–92.0 s in seven; in the A/A measurement below 13 of 60 runs were slow, on whole models
  and `/D` rows alike (`MCDiamond/22` 23.8–24.1 s four times, 36.9 twice). A slow run is slow from its
  first progress report (80 000 states generated a minute against 120 000) and its CPU time grows with
  its wall time, so it does more work or runs on a slower CPU, not waiting; the guest counted 71
  seconds of steal in three hours, and nothing else held the CPU lock. Slow runs come in spells: in
  the A/A run they hit both trees' runs of one repeat three times and the second of the two four
  times. Medians of three can land either way; the fastest run is steady. See
  [Measuring](#measuring).
- **CI times vary by 1.8 times between runs of the same model.** `MCSharedTarget` took 27 minutes on
  the pull request's run and 48 on a dispatched one; `MCCreator` 7 and 12, `MCCutOutside` 10 and 16.
  The six dispatched runs of 2026-12-01 19:44 were all slow. CI times compare only within one run.
- **A bounded model that stops early passes.** On the pull request's extended run `MCDiamond` ended
  after 119 minutes, not 270, with 4 770 513 states (on 2026-11-29 it reached 13 866 999 in 270
  minutes), and `tlc.py` reported `ok … no error within 270 min`: it passes a bounded model whenever
  TLC's output has no error line, so a TLC that dies (out of memory or disk, most likely, as the
  liveness graph grows) looks like one that ran its time. The job log does not keep TLC's output, so
  the cause is not known.

## The jar

Every local number here is from the TLA+ tools' v1.8.0 rolling release, `tla2tools.jar` built
2026-11-28 (TLC `2026.11.28.004411`, git `40a7882`), sha256
`df7cef5d37bcca879817424c001696e07fd094d68a72690449af3045fd972469`, pinned at
`/tmp/claude-0/-home-claude/2f651456-48d8-55bd-9132-cde6a4fba1ca/scratchpad/tla2tools-pinned.jar`. It is the jar `tlc.sh` fetched for `BASE`'s worktree
on 2026-12-01, so what CI ran that day. `tlc.sh` takes another through `TLA_TOOLS`, and `tlc.py`
passes its environment on, so `TLA_TOOLS=… tlc.py …` and `measure.py --jar` run a chosen one.

The first runs (the `p1-` and `jfr-` rows and the `v-` probes in
[`profile/local-runs.tsv`](profile/local-runs.tsv), marked by their `jar` column) used the build of
2026-11-19 (`2026.11.19.180144`, git `bc1b506`, sha256 `fdffef247f563ef6…`). Repeated with the pinned
jar they agree within 3 % (`MCCutChain` without properties 27.2 → 26.6 s, bare 20.8 → 21.0;
`MCReturn` without properties 55.3 → 53.7; `MCPortsDerived` whole 29.7 → 29.7), apart from the
slow runs above. Every comparison below sets like against like.

## CI figures

From `verify/rc2`'s pull request: ci run 46750940304 (every ci-tier model, one job each, `-workers
auto` on four-core runners) and extended run 46750940340, and the six `extended.yml` dispatches of
2026-12-01 19:44 (46729701106 … 46729728642). A time in seconds is `tlc.py`'s own; where `tlc.py`
rounds to minutes and the model had a job of its own, the time is the job's length less six seconds
(the setup the jobs with second-precise times show). Sorted by states. The quick tier's rows (one
worker each, four at a time) are in [`profile/ci-times.tsv`](profile/ci-times.tsv).

| Model | Spec | Tier | States | Depth | CI wall | States/s | Other runs |
| --- | --- | --- | --: | --: | --: | --: | --- |
| `MCWhole` | Scheduling | extended | 2 519 575 | 90 | 53.5 min | 786 | 47.6 min in 46729710921 |
| `MCSharedTarget` | Scheduling | extended | 1 159 561 | 68 | 26.8 min | 721 | 48.2 min in 46729706076 |
| `MCReflow` | Scheduling | ci | 1 101 432 | 80 | 21.9 min | 838 |  |
| `MCAsyncChain` | Scheduling | ci | 775 839 | 88 | 20.7 min | 626 |  |
| `MCCutAbsorb` | Scheduling | extended | 608 383 | 43 | 16.0 min | 634 | 16.0 min (rounded) in 46729728642 |
| `MCRecover` | Scheduling | ci | 538 407 | 90 | 13.2 min | 682 |  |
| `MCPortsCut` | Scheduling | ci | 479 857 | 45 | 11.7 min | 685 |  |
| `MCPortsToldAsync` | Scheduling | ci | 459 593 | 68 | 11.1 min | 689 |  |
| `MCCreatorFramed` | Scheduling | ci | 404 647 | 65 | 11.1 min | 606 | 8.0 min (rounded) in 46729701106 |
| `MCCutOutside` | Scheduling | extended | 397 728 | 57 | 10.0 min | 662 | 16.0 min in 46729723666 |
| `MCCreator` | Scheduling | ci | 377 877 | 61 | 6.8 min | 931 | 12.0 min (rounded) in 46729701106 |
| `MCGenerator` | Scheduling | ci | 264 669 | 66 | 6.3 min | 700 |  |
| `MCCreate` | Scheduling | ci | 262 058 | 68 | 6.8 min | 642 |  |
| `MCCutJoinBeside` | Scheduling | extended | 182 263 | 62 | 4.5 min | 675 | 4.0 min (rounded) in 46729717198 |
| `MCDispose` | Scheduling | ci | 179 979 | 69 | 6.2 min | 484 |  |
| `MCCreateRun` | Scheduling | ci | 136 773 | 75 | 3.2 min | 701 |  |
| `MCCutMixed` | Scheduling | extended | 129 303 | 45 | 2.4 min | 886 | 4.0 min (rounded) in 46729728642 |
| `MCScopedFast` | Lifetimes | ci | 117 418 | 24 | 106 s | 1108 |  |
| `MCResilience` | Scheduling | ci | 116 805 | 101 | 117 s | 998 |  |
| `MCCutChildBeside` | Scheduling | extended | 104 734 | 59 | 2.7 min | 639 | 2.0 min (rounded) in 46729717198 |
| `MCGenerationFast` | Lifetimes | ci | 101 780 | 24 | 88 s | 1157 |  |
| `MCDisposalFast` | Lifetimes | ci | 93 074 | 24 | 92 s | 1012 |  |
| `MCWriterFast` | Lifetimes | ci | 91 167 | 25 | 3.5 min | 430 |  |
| `MCCreateFramed` | Scheduling | ci | 88 344 | 60 | 2.7 min | 549 |  |
| `MCKeyedFast` | Lifetimes | ci | 87 730 | 24 | 107 s | 820 |  |
| `MCPortsAsync` | Scheduling | ci | 85 321 | 42 | 100 s | 853 |  |
| `MCPorts` | Scheduling | ci | 81 718 | 71 | 119 s | 687 |  |
| `MCKeyedRerun` | Scheduling | ci | 81 225 | 66 | 87 s | 934 |  |
| `MCGeneration` | Lifetimes | ci | 78 358 | 24 | 99 s | 791 |  |
| `MCScoped` | Lifetimes | ci | 77 166 | 23 | 2.2 min | 580 |  |
| `MCDisposal` | Lifetimes | ci | 71 693 | 24 | 103 s | 696 |  |
| `MCWriter` | Lifetimes | ci | 66 731 | 26 | 2.7 min | 409 |  |
| `MCReflowSync` | Scheduling | ci | 60 906 | 47 | 96 s | 634 |  |
| `MCCutReflow` | Scheduling | ci | 59 764 | 61 | 57 s | 1048 |  |
| `MCKeyed` | Lifetimes | ci | 53 870 | 24 | 47 s | 1146 |  |
| `MCAbsorb` | Scheduling | ci | 53 761 | 49 | 104 s | 517 |  |
| `MCLanding` | Scheduling | ci | 51 752 | 49 | 86 s | 602 |  |
| `MCCutChain` | Scheduling | ci | 50 769 | 45 | 89 s | 570 |  |
| `MCSupersede` | Scheduling | ci | 50 769 | 45 | 99 s | 513 |  |
| `MCReturnFast` | Lifetimes | ci | 36 236 | 21 | 94 s | 385 |  |
| `MCBlock` | Scheduling | ci | 30 034 | 58 | 45 s | 667 |  |
| `MCReturn` | Lifetimes | ci | 23 240 | 19 | 45 s | 516 |  |
| `MCLateChild` | Lifetimes | ci | 13 842 | 19 | 25 s | 554 |  |
| `MCLateChildFast` | Lifetimes | ci | 12 695 | 17 | 20 s | 635 |  |


`MCDiamond` and `MCCutKeyed` are bounded at 270 minutes. `MCDiamond` reached 13 866 999 states in
them on 2026-11-29 (run 46282480031, an older spec; 856 states/s) and 4 770 513 in 119 minutes on
the pull request's run before TLC stopped (above). `MCCutKeyed`'s job on that run was cancelled
after 169 minutes, so it has no figure.

What the table says:

- **States per second barely depend on size.** Four workers manage 385 to 1 160 distinct states a
  second on every model, from 13 000 states to 2.5 million: the cost is per state, and a state costs
  milliseconds of CPU, not microseconds. Nothing in the table is dominated by the fingerprint set,
  the queue or the disk (under 1 % of samples in every recording).
- **Lifetimes is the slowest per state** where its models are small: the quick tier's Lifetimes rows
  run at 103 to 364 states/s on one worker (`MCReturnFast/6` 107, `MCScopedFast/6` 103), against 300
  to 900 for Scheduling's rows. Their 16 rows are 7.4 of the quick tier's 40 minutes for 8 % of its
  states. Sink 3 is why.
- **Ports models are the slowest Scheduling models per state**: the quick tier runs `MCPortsDerived`
  at 185 states/s, `MCPortsTold` 244, `MCPortsToldFail` 249 (and `MCCutFail` 246), against 600 to 900 for
  `MCCutChain/30` or `MCLanding/30`. These are whole models in the quick tier, so they carry
  `Terminates` (sink 2) where the `/D` rows do not, and they have more processes (7 in
  `MCPortsDerived`, 5 in `MCCutChain`), which multiplies sinks 2 and 4.
- **The full models are 4.6 hours of TLC** on four workers (the ci and extended tiers without the two
  bounded models), of which `MCWhole`, `MCSharedTarget`, `MCReflow` and `MCAsyncChain` are two; the
  quick tier is 40 minutes of one-worker TLC.

## The breakdown, model by model

Each model whole, without its `PROPERTIES` (so without `Terminates` and, for Lifetimes, without
`LetGoSound`), without its `INVARIANTS`, and without both; wall seconds on one worker, the pinned jar
except where marked †. Where a model ran more than once, every time is given.

| Model | Spec, what it covers | States | Whole | No properties | No invariants | Neither | Liveness share | Invariants' share, safety only |
| --- | --- | --: | --: | --: | --: | --: | --: | --: |
| `MCCutChain` | Scheduling, the cut-off | 50 769 | 83.1, 83.4, 85.3, 123.7; † 83.6, 122.1 | 26.6, 26.2, 26.5; † 27.2, 27.0 | 76.3; † 77.4 | 21.0; † 20.8 | 68 % | 21 % |
| `MCBlock` | Scheduling, async block | 30 034 | 52.6; † 54.1 | 16.9 | 47.1 | 13.1 | 68 % | 22 % |
| `MCPortsDerived` | Scheduling, ports | 12 944 | 29.7; † 29.7 | 10.1; † 10.3 | 25.4; † 25.7 | 7.1; † 6.8 | 66 % | 30 % |
| `MCResilience` | Scheduling, failures, depth 101 | 116 805 | 298.7, 199.6 (JFR) | 70.0 | 160.1, 163.2 | 35.6 | 65–77 % | 49 % |
| `MCReturn` | Lifetimes | 23 240 | 89.1, 89.6, 66.5, 66.8, 73.4 (JFR); † 92.0 | 53.7; † 55.3, 54.8 | 65.7; † 83.4 | 49.6; † 49.1 | 19–40 % | 8 % |
| `MCReturnFast` | Lifetimes, `Fast` | 36 236 | 95.5 | 66.1 | 85.8 | 64.0 | 31 % | 3 % |
| `MCLateChild` | Lifetimes, disposal | 13 842 | 22.9; † 22.0 | | | | | |

The liveness share is (whole − no properties) / whole, the invariants' share (no properties −
neither) / no properties; the ranges come from the slow runs. The large gaps between whole
and no-invariants on `MCResilience` (298.7 against 160.1) and `MCReturn` (89.1 against 65.7) are that
noise, not the invariants: the other mode gives 199.6 and 66.5. The quick tier's `NotStuck` (`Quiet \/
ENABLED Next`, which `tlc.py` adds to each `/D` row) costs 2 to 25 %: `MCAsyncChain/25` 22.7 s with it
and 19.6 s without, `MCCutChain/30` 24.7 and 20.9, `MCDiamond/22` 25.4 and 22.1, `MCKeyed/8` 18.7
and 14.1, `MCWriter/6` 19.6 and 19.3.

## Where the evaluations go: TLC's coverage

`-coverage 1` counts how often TLC evaluates each expression, by the path it was reached on
([`profile/coverage-*.txt`](profile)). Summed by the definition that holds each expression's line and
by the action or invariant it was reached from:

| Model | Evaluations | Largest action or invariant | Costliest definitions inside it |
| --- | --: | --- | --- |
| `MCCutChain` | 245 M | `CloseStep` 70 %, `TokensConserved` 11 %, `T_Poll` 4 % | `CloseStep` body 72 %, `Pending` 18 %, `SetToSeq` 9.5 % |
| `MCBlock` | 140 M | `CloseStep` 65 %, `TokensConserved` 15 %, `T_Poll` 4 % | `CloseStep` 73 %, `Pending` 14 %, `SetToSeq` 13 % |
| `MCPortsDerived` | 68 M | `CloseStep` 45 %, `WaitsCounted` 17 %, `TokensConserved` 15 % | `CloseStep` 77 %, `Pending` 16 %, `SetToSeq` 7 % |
| `MCResilience` | 602 M | `CloseStep` 41 %, `TokensConserved` 20 %, `WaitsCounted` 20 % | `SumP` 127 M, `Owed` 55 M, `Pending` 48 M, `SetToSeq` 32 M |
| `MCReturn` | 997 M | `SweepEnd` 85 %, `Free` 4 %, `SupportHolds` 3 % | `Refs` 34 %, `Torn` 17 %, `SumF` 15 %, `PP` 10 %, `Captures` 9 % |
| `MCReturnFast` | 1 255 M | `SweepEnd` 80 %, `Free` 5 %, `SweepBegin` 3 % | the same, in the same proportions |
| `MCReturn` with the `Vis` probe | 215 M | `SweepEnd` 29 %, `Free` 19 %, `SupportHolds` 14 % | `Refs` 17 %, `Torn` 15 %, `Idle` 13 % |

The costly definitions, by file and line:

- `Scheduling.tla:638` `CloseStep`: the LET at :641–657 and the three `[q \in Procs |-> …]` at
  :672–678, which re-ask `HP`, `Ix(q)` and `Fire(q)` for every process.
- `Scheduling.tla:596` `Pending`, evaluated for every epoch by `CloseStep`'s `\E e \in Epoch`.
- `Scheduling.tla:94` `SetToSeq`, a `CHOOSE` over `[1..Cardinality(S) -> S]`, used by `CloseStep`,
  `Retire` (:329), `LinkAll` (:407–408), `ReleaseStep` (:533), `ChildDelTo` (:1105), `T_Abandon`
  (:1266) and `H_Eval` (:1307).
- `Scheduling.tla:96` `SumP` and `:1450` `Tokens`, under `TokensConserved` (:1455); `:1467` `Owed`
  under `WaitsCounted` (:1471).
- `Scheduling.tla:1442` `Spec`'s `\A p \in Procs : WF_vars(ProcNext(p))`, with `Procs` (:73) one
  process per writer, per derived node and slot, per cut-rerun slot, per disposal and per creation.
- `Lifetimes.tla:472` `SweepEnd`, its LET at :474–475; through it `Vis` (:106), `Refs` (:95–103),
  `Torn` (:92), `PP` (:93), `SumF` (:51), `Total` (:53), `Captures` (:46).
- `Lifetimes.tla:434` `Free` and the invariants `SupportHolds` (:570) and `NoLeak` (:569), whose
  `Quiescent` (:553) asks `Refs` of every live node: the next costs once `SweepEnd` is fixed.

Coverage itself slows TLC by 0–75 % (`MCCutChain` 111 s against 83–122, `MCReturnFast` 169 against
96), and the counts measure evaluations, not time: an evaluation of `Refs` costs more than one of
`pc[p]`. They agree with the CPU profile below on what dominates.

## Where the CPU goes: Java Flight Recorder

`-XX:FlightRecorderOptions=stackdepth=2048 -XX:StartFlightRecording=settings=profile` on whole
runs, summarised by the frames each sample passes through ([`profile/jfr-*.txt`](profile)). A
sample counts towards every phase on its stack, so the shares overlap.

| | `MCCutChain` | `MCResilience` | `MCReturn` |
| --- | --: | --: | --: |
| Samples | 6 810 | 16 576 | 5 725 |
| LET cache check (`LazyValue.getCachedValue`) | 43 % | 41 % | 43 % |
| Liveness (`tlc2.tool.liveness`) | 66 % | 62 % | 13 % |
| of which `ENABLED ProcNext(p)` / `ENABLED Internal` | 39 % | 36 % | 6 % |
| of which the fairness action on each transition | 23 % | 22 % | 5 % |
| of which fingerprinting the behaviour graph | 3 % | 4 % | 0.3 % |
| Next states (`getNextStates`) | 33 % | 37 % | 87 % |
| Invariants | 7 % | 18 % | 5 % |
| Fingerprints, all | 7 % | 8 % | 0.6 % |
| Fingerprint set | 0.2 % | 0.2 % | 0.1 % |
| `Objects.equals`, self time | 40 % | 37 % | 42 % |

`Objects.equals` is the LET cache check's comparison of state variables. Without properties
`MCCutChain` spends 38 % in the check and `MCReturn` 45 % (shallower recordings, which do not split
the rest reliably).

## TLC and JVM options

On `MCCutChain` without properties (26.2–27.2 s on one worker with `tlc.sh`'s flags) unless
said; one run each:

| Option | Time | Effect |
| --- | --: | --- |
| `-workers 2` (2 cores) | 15.5, 15.8 s; whole 44.2 s against 83.4 | 1.7 times faster without liveness, 1.9 with. CPU time is unchanged (29 s), so on this shared machine it only helps when nothing else waits for the lock. `/D` rows must stay on one worker. |
| `-lncheck final` | whole 84.1 s; `MCReturn` 89.2; `MCPortsDerived` 28.9 | Nothing: the periodic checks of the behaviour graph take under a second; the cost is in building it (sink 2). |
| `-fpmem 0.02` | 25.5 s; `MCDefer` 2.4 s against 2.5 | Nothing measurable: the fingerprint set is 0.2 % of the samples. |
| G1 (no `-XX:+UseParallelGC`) | 27.6 s; `MCDefer` 2.6 s | 4 % slower. Keep ParallelGC. |
| `-XX:+UseSerialGC -Xmx2g` | 28.2 s, 254 MB resident against 1.6 GB | 6 % slower, a sixth of the memory: `MaxRAMPercentage=75` gives every run a 4 GB heap it does not need. |
| `-Dtlc2.tool.fp.FPSet.impl=tlc2.tool.fp.OffHeapDiskFPSet` | 26.5 s | Nothing. |
| `-XX:TieredStopAtLevel=1` (C1 only) | 44.3 s | 1.7 times slower: C2 matters. |
| `-Dtlc2.value.impl.LazyValue.off=true` | 29.9 s; `MCReturn` 758 states in 13 min, stopped | 13 % slower on Scheduling, unusable on Lifetimes (sink 1). |

Startup is small: `MCDefer` (821 states) takes 2.4–2.6 s from `java` to exit, so the quick tier's 62
rows spend about 2.5 minutes of its 40 starting JVMs and parsing. `tlc.sh` runs `unzip` on the jar
for its version line on every run; that is milliseconds. Checkpoints (`-checkpoint`, every 30 minutes
by default) touch only `MCWhole` and `MCSharedTarget`'s CI runs, once or twice each.

Nothing in `tlc.sh` is worth changing for speed. Two things are worth changing for measurement and
memory: a pinned jar (the rolling release changed at least once in nine days: builds of 2026-11-19 and
2026-11-28 are on this machine), and `-Xmx` on runs that
share a machine (`tlc.py --jobs` already gives each run a share of the fingerprint set, not of the
heap).

## Measuring

- **An A/A measurement:** `measure.py` on the baseline set with `BASE` against itself, three
  repeats, took 48 minutes ([`profile/aa-report.txt`](profile/aa-report.txt), runs in
  [`profile/aa-measure.txt`](profile/aa-measure.txt) and [`profile/aa-measure.json`](profile/aa-measure.json)).
  Every row's ranges overlapped, as they should, but the medians moved up to 1.33 (`MCReturnFast`
  92.2 s against 122.8: two slow runs on one side) and the set's total by 1.064. The ratio of each
  row's fastest runs stayed within 0.971–1.014, and the sums of the fastest within 0.997. So
  `measure.py` prints that ratio beside the protocol's median and verdict: a gain should show in both,
  and one the medians show but the fastest runs do not is noise. With 13 slow runs in 60, a real 20 %
  gain can still overlap; five repeats are worth it on rows that matter to an experiment.
- Safety-only runs vary less than whole ones but are not immune (`MCCutChain` without properties
  26.2–27.2 s in five runs; `MCDiamond/22` above).
- An earlier A/A of two tiny rows (`MCDefer` 2.3 s, `MCSkip/8` 4.8 s, two repeats) gave ratios of
  1.05 and 1.03 with parted ranges: below 5 seconds, a few per cent is noise even when ranges part.
- TLC's coverage and JFR runs are for finding sinks, not for timing them.

## The baseline set

[`BASELINE`](../BASELINE) holds ten rows that take 7.2 minutes per tree and repeat at their fastest
and 7.9 at the median (the A/A run's sums: 432 and 474 s), so `measure.py` on both trees with three
repeats takes about 48 minutes, the A/A run's time:

| Row | Time here | Why it is in |
| --- | --: | --- |
| `MCCutChain` | 83–124 s | Scheduling under the cut-off (solo region, unframed waves), with `Terminates` and every invariant: `CloseStep` (sink 4) and fairness (sink 2) as they are on most ci-tier models. Its twin `MCSupersede` explores the same states. |
| `MCBlock` | 53 s | Scheduling with creations, an async block that polls twice and a kill: actions `MCCutChain` does not reach (`C_Link`, `T_Poll` twice, `BlocksStop`). |
| `MCPortsDerived` | 30 s | Ports and `Reads` on a derived node with a deferred batch: the slowest Scheduling model per state, seven processes. |
| `MCReturn` | 67–92 s | Lifetimes whole, `LetGoSound` and `<>[]Quiescent`: `SweepEnd` (sink 3) and `WF_vars(Internal)`. |
| `MCReturnFast` | 96 s | The `Fast` variant: `FastRise` and `SkipSupported`, the extra `rose` choice in `SweepEnd`. |
| `MCLateChild` | 23 s | Lifetimes with disposal, ghosts and `OrphansDisposed`; small, so startup and parsing weigh. |
| `MCAsyncChain/25` | 23 s | A quick-tier `/D` row: an async chain, invariants and `NotStuck` without liveness, the prefix of a 20-minute ci model. |
| `MCDiamond/22` | 25 s | A `/D` row of the model that never finishes: a join, so framed writes. |
| `MCPortsCut/15` | 25 s | A `/D` row with ports under the cut-off and racing writes. |
| `MCWriter/6` | 20 s | A Lifetimes `/D` row, among the slowest per state in the quick tier (145 states/s in CI). |

Not in, and why: `MCResilience` (the most invariant-bound, but 3.3 to 5 minutes whole; measure it
when an experiment touches the invariants), the 10-minute-plus ci models and the extended ones (CI),
and the tiny quick-tier models (2 to 5 s, mostly startup).

## Method and raw files

- CI: `gh api repos/lilybw/lithia/actions/runs/RUN/jobs` and each TLC job's log, the `tlc.py`
  summary lines kept in [`profile/ci-summary-lines.tsv`](profile/ci-summary-lines.tsv) (run, job,
  job name, job seconds, line) and tabulated in [`profile/ci-times.tsv`](profile/ci-times.tsv).
- Local: TLC from a scratch copy of `docs/tla` at `BASE`, with `tlc.sh`'s JVM flags and `-workers 1`,
  every run under the CPU lock, `.cfg` variants with the `PROPERTIES` or `INVARIANTS` line removed,
  `/D` rows written by `tlc.py`'s own `shallow()`. Every run is a row of
  [`profile/local-runs.tsv`](profile/local-runs.tsv): tag, states, depth, wall and user seconds,
  resident memory, jar.
- Coverage: `-coverage 1`, the last report summed per definition and per action
  ([`profile/coverage-*.txt`](profile), [`profile/coverage-sections.txt`](profile/coverage-sections.txt)).
- JFR: the flags above, read with `jfr print --events jdk.ExecutionSample`.
- The two probes are scratch rewrites to size sinks 3 and 4, not experiments: they have not been
  through the equivalence gate beyond keeping each model's states and depth.
