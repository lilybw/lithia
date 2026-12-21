<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `baseline-adopted`: the merged engine against BASE (step 10)

Not an experiment: the instrument on `research-and-development` at `4242d12` (every adopted experiment,
counted support with its cascade mark, inline drops), and the actual change against the round's BASE
`8ecc78c`, beside what [combined](combined.md) measured for `c02e6b4`. Hub commit `617fe7a`.

- The suite's report of `4242d12` (`run.py --label base`), every stage and case: the survey of the rounds
  that start from it (`research/node-size`'s `BASE` is `4242d12`).
- `4242d12` against BASE, timed in turn, with traces and allocations (`run.py --against 8ecc78c --stages
  times,trace,allocations`).

Both on one machine, two vCPUs (Intel Xeon at 2.10 GHz), Ubuntu 24.04.5, rustc 1.97.0, the system
allocator, on 2026-12-10. It ran slower than the combined run's machine (BASE's `deep` 76.5 µs here, 51.0
there), so times are compared only as ratios within one run. Every lithia-bench case built and ran on
BASE's engine, the five letting-go cases included.

## Against BASE

Time is `4242d12`'s median over BASE's, ≈ where the fastest-to-slowest ranges overlap; in brackets what
`combined` measured for `c02e6b4`. `4242d12` allocates what `c02e6b4` did in all fifteen first cases.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | ≈0.79× (0.78×) | ≈0.77× (0.80×) | −17.6% (−17.9%) | −20.0% | 16.3 → 1.0 |
| broad | 0.75× (0.77×) | ≈0.74× (≈0.67×) | −16.9% (−17.2%) | −26.2% | 85.5 → 14.0 |
| diamonds | ≈0.82× (0.80×) | ≈0.80× (≈0.81×) | −14.7% (−15.1%) | −20.0% | 28.6 → 19.0 |
| tree | 0.80× (0.80×) | ≈0.80× (0.79×) | −16.7% (−17.0%) | −24.7% | 12.1 → 4.0 |
| avoidable | ≈0.86× (≈0.87×) | ≈0.85× (0.85×) | −18.0% (−17.7%) | −17.8% | 7.0 → 1.0 |
| create | 0.25× (0.25×) | 0.18× (0.12×) | −71.0% (−71.1%) | −83.2% | 31 569 → 14 024 |
| parallel | ≈0.99× (≈1.00×) | ≈0.94× (≈1.00×) | — | — | 23.0 → 8.0 |
| store | 0.32× (0.35×) | 0.33× (0.35×) | −44.5% (−45.0%) | −82.1% | 17.0 → 4.0 |
| store-all | ≈0.83× (≈0.83×) | ≈0.89× (≈0.83×) | −15.5% (−15.8%) | −18.1% | 27.0 → 15.0 |
| store-split | 0.49× (0.52×) | 0.48× (0.53×) | −9.1% (−9.5%) | −73.5% | 11.0 → 4.0 |
| store-projections | 0.77× (≈0.79×) | ≈0.57× (0.79×) | −15.8% (−16.1%) | −25.5% | 56.7 → 41.0 |
| store-create | 0.36× (0.35×) | ≈0.58× (0.61×) | −20.0% (−20.3%) | −22.6% | 2 148 → 1 710 |
| cell | 0.67× (0.66×) | ≈0.61× (0.66×) | −8.8% (−8.5%) | −47.2% | 18.0 → 4.0 |
| store-outputs | 0.32× (0.35×) | 0.31× (0.34×) | −49.1% (−48.6%) | −84.2% | 17.0 → 4.0 |
| cell-outputs | 0.55× (0.57×) | 0.19× (0.56×) | −28.9% (−27.9%) | −53.4% | 89.0 → 6.0 |
| write-loop | ≈0.62× | ≈0.52× | +5.7% | −8.9% | 47 093 → 55 533 |
| hub-drop | 0.45× | 0.39× | −15.6% | −17.6% | 122 330 → 130 074 |
| rerun-children | ≈0.81× | ≈0.72× | −5.5% | −0.1% | 103 372 → 100 081 |
| create-writer | 0.24× | 0.15× | −71.0% | −83.2% | 30 570 → 14 024 |
| mesh-create | ≈1.49× | ≈1.06× | **+49.7%** | +34.4% | 3 952 → 5 447 |

- Instructions land within a point of `combined` in every case: `4242d12`'s counts are `c02e6b4`'s plus the
  cascade mark's +0.0–0.6% (`deep` 356 653 → 358 317, `store` 32 097 → 32 112); the rest of each gap is
  BASE's own count, which moved between the machines (`cell-outputs` 91 922 → 93 549).
- Time is within noise of the expectation, or better, in every case but `create` at two CPUs (below).
  `cell-outputs` and `store-projections` at two CPUs come out far better than `combined` because BASE is
  slow there on this machine (`cell-outputs` 65.4 µs at two CPUs against 19.6 at one, in every repeat).

## `4242d12` on its own

From the suite's report (`--label base`), per iteration; instructions, locked instructions and L1 misses
from callgrind at one CPU, allocations from DHAT, kernel share and switches from the process's accounting:

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 57.8 µs | 59.2 µs | 358 397 | 3 663 | 11 207 | 1.0 | 0.0% | 0.0 |
| broad | 580.3 µs | 577.1 µs | 3 552 041 | 36 649 | 75 761 | 14.0 | | 0.0 |
| diamonds | 21.6 µs | 21.4 µs | 134 569 | 1 295 | 4 192 | 19.0 | 0.8% | 0.0 |
| tree | 6.3 µs | 6.3 µs | 37 462 | 358 | 1 474 | 4.0 | 1.1% | 0.0 |
| avoidable | 1.6 µs | 1.6 µs | 8 272 | 92.3 | 719 | 1.0 | | 0.0 |
| create | 2.31 ms | 2.37 ms | 14 482 740 | 126 142 | 222 325 | 14 024 | 0.8% | 0.0 |
| parallel | 2.75 ms | 1.52 ms | | | | 8.0 | | |
| store | 4.4 µs | 4.4 µs | 32 036 | 225 | 1 278 | 4.0 | 0.0% | 0.0 |
| store-all | 79.1 µs | 125.1 µs | 472 827 | 5 253 | 12 332 | 15.0 | 0.0% | 0.0 |
| store-split | 4.1 µs | 4.1 µs | 29 576 | 203 | 1 120 | 4.0 | | 0.0 |
| store-projections | 28.7 µs | 31.6 µs | 163 189 | 1 910 | 5 694 | 41.0 | | 0.0 |
| store-create | 294.7 µs | 406.0 µs | 1 843 941 | 16 525 | 31 782 | 1 710 | | 0.0 |
| cell | 9.8 µs | 10.9 µs | 60 297 | 755 | 3 144 | 4.0 | 0.6% | 0.0 |
| store-outputs | 4.2 µs | 4.3 µs | 31 829 | 200 | 1 316 | 4.0 | 0.6% | 0.0 |
| cell-outputs | 10.6 µs | 11.6 µs | 66 469 | 743 | 3 311 | 6.0 | 0.6% | 0.0 |
| write-loop | 8.87 ms | 9.02 ms | 56 638 848 | 402 131 | 1 792 904 | 55 533 | 0.0% | 0.0 |
| hub-drop | 23.58 ms | 22.80 ms | 140 437 706 | 1 226 002 | 1 913 324 | 130 074 | 0.2% | 0.1 |
| rerun-children | 26.27 ms | 26.30 ms | 136 761 784 | 1 576 060 | 2 657 658 | 100 081 | | 0.1 |
| create-writer | 2.32 ms | 2.34 ms | 14 495 037 | 126 140 | 222 755 | 14 024 | 0.1% | 0.0 |
| mesh-create | 1.17 ms | 1.94 ms | 6 183 179 | 43 258 | 56 862 | 5 476 | 11% | 141 |

Its findings: `lifetime and support` is now the largest phase by mean share (15%), then releases and
decide (14%) and value storage and equality (10%); the hottest function is `Place::read_or_panic`, 6.1% on
average and 25% of `store-split`; `propagate::release_children` makes 10 of `broad`'s 14 allocations, 10 of
`diamonds`' 19 and 7 of `store-all`'s 15, and `Subscribers::live` 33 of `store-projections`' 41.

`node!` per invocation, from a crate of many copies of each form against one without:

| form | check, ms | expand | type check | borrow check | release build, ms | expands to, lines |
|---|---:|---:|---:|---:|---:|---:|
| source | 1.27 | 0.35 | 0.51 | 0.21 | 2.20 | 40 |
| derived | 3.14 | 0.67 | 0.70 | 1.51 | 13.68 | 53 |
| derived-4 | 4.18 | 1.15 | 0.90 | 1.67 | 24.54 | 88 |
| options | 3.34 | 0.78 | 0.75 | 1.54 | 15.47 | 46 |
| async | 5.25 | 0.99 | 1.09 | 2.76 | 21.48 | 59 |
| generator | 5.28 | 0.92 | 1.13 | 2.82 | 25.54 | 58 |
| keyed | 4.44 | 1.03 | 1.01 | 1.93 | 20.42 | 74 |
| outputs | 8.40 | 1.90 | 3.41 | 2.32 | 29.95 | 147 |
| fields | 6.31 | 1.50 | 1.73 | 2.24 | 18.27 | 134 |
| source-host | 6.01 | 1.30 | 3.10 | 1.00 | 17.00 | 118 |

## The letting-go cases

lithia-bench's five cases of letting go came after BASE; this round measured them only against `c02e6b4`
(the cascade mark), and the ownership round its counted support against BASE alone
(`research/ownership/experiments/counted-support.md`).

| case | counted support alone, against BASE | the cascade mark, against `c02e6b4` |
|---|---|---|
| write-loop | +12.2% instructions, 64 593 allocations | ≈0.98×, ≈0.97×, −0.6% |
| hub-drop | 0.50×, 0.43×, −9.7%, 132 296 allocations | ≈0.98×, ≈1.04×, +0.3% |
| rerun-children | ≈1.01×, ≈0.88×, +1.1% | ≈1.02×, ≈0.99×, +0.2% |
| create-writer | 0.28×, 0.15×, −69.0% | ≈1.01×, ≈0.99×, +0.3% |
| mesh-create | ≈1.53×, ≈0.95×, +50.3% | ≈0.94×, ≈0.97×, −6.8% |

Each does as well as counted support alone, or better, and allocates as the cascade mark's commit did
(`dd33def`, whose engine `4242d12` keeps unchanged; `mesh-create` 5 458 there). Counters per iteration
(lithia-bench's `--counters`, at one CPU):

| case | BASE: sweeps, nodes walked, let go | `4242d12`: falls, trials, nodes claimed, let go | rises, nodes walked |
|---|---|---|---|
| write-loop | 1 000, 3 000, 1 000 | 7 500, 1 000, 2 000, 1 000 | 1 000, 1 500 |
| hub-drop | 1, 10 001, 10 000 | 20 001, none | none |
| rerun-children | none | 20 000, none | none |
| mesh-create | 33 from 152 starting points, 49, 16 | 288, 32, 543, 32 | 16, 240 |

## Worse than expected, or than BASE

- **mesh-create, a trial for each node let go.** +49.7% instructions (4.14 → 6.20 M), ≈1.49× at one CPU
  (every repeat 1.44–1.55×), p99 1.42 → 2.09 ms, 3 952 → 5 447 allocations, 616 → 772 KB; ≈1.06× at two
  CPUs. `lifetime and support` takes +2.03 M of the +2.06 M, `support::trials` 1.16 M of it, and DHAT puts
  1 067 allocations an iteration in `trials`. Letting go of 16 sources and their 16 bindings takes 32
  trials, one per node let go, each claiming 17 nodes on average (543 claims, where BASE's sweeps walked
  49): handles dropped one at a time outside any operation settle at once (`op::settle_later`), about 2n
  trials of n + 1 claims, quadratic in the mesh. Kernel time 90 → 136 µs and voluntary switches 45 → 70 at
  one CPU. This is counted support's threshold 3, met in the ownership round, which pointed at option C;
  first questions: whether one container's falls can share one trial, and why each trial lets go of only
  one node of the 17 it claims.
- **write-loop, more support work per store.** +5.7% instructions (53.6 → 56.6 M), 47 093 → 55 533
  allocations, 8.60 → 9.18 MB; time ≈0.62× and ≈0.52×, won by BASE's drop threads going (1 598 switches
  and 2.75 ms in the kernel an iteration at one CPU). Per store BASE ran one sweep over three nodes;
  `4242d12` makes 7.5 falls, one rise over 1.5 nodes and one trial over two. Half of the remaining trials
  end at an anchored neighbour and would go with one more rule.
- **hub-drop, one allocation per node support lets go.** Allocations 122 330 → 130 074 (+6.3%) while bytes
  fall (26.4 → 24.6 MB) and time halves: DHAT puts +10 000 at `Change::finish` (`support.rs:408`),
  `keep_to_end(vec![me])`, a one-element `Vec` for each node whose self-reference support drops (1 000 an
  iteration in `write-loop`, 16 in `mesh-create`). A single node or an inline list would spare them.
- **create at two CPUs**: 0.18× against an expected 0.12×, with instructions as expected (−71.0%); BASE at
  two CPUs took 1.64× its one-CPU time here, 2.11× in the combined run. Not a change in the engine.
- **Tails**: `parallel`'s slowest sample 2.90 → 4.10 ms at one CPU and 2.78 → 4.32 ms at two, medians even
  and p99 even or lower (`combined`'s 1.63× p99 at two CPUs did not recur); `broad`'s p99 at one CPU 1.14 →
  1.20 ms and `store-projections`' at two 158 → 166 µs, with medians at 0.75× and ≈0.57×; `store-all`'s
  slowest iteration at one CPU, 1.27× in `combined`, 0.77× here.
- **Not measured**: `node!`'s compile time against BASE; the node record's size (1 024 bytes, left to
  `research/node-size`); the longest single call (drops now run on the thread that lets go; `hub-drop` is
  0.45× as a whole iteration, the drop alone not timed).
- **The diff's "in" column is wrong**: "Functions that moved most" names the wrong case for a function
  some cases lack, as `suite/report.py` takes the case by the function's position in its own list of
  changes, not in the list of cases. Here `support::trials`' +27.9% is `mesh-create`'s (not `broad`),
  `Search::supported`'s −34.5% is `create`'s (not `deep`), `ExtractIf::next`'s −11.8% is `store`'s,
  `Ports::stamp_for`'s −16.7% is `store-outputs`', `_int_malloc`'s −7.9% is `create-writer`'s. Earlier
  diffs, `combined`'s included, have the same fault; the figures are right.

The reports (`baseline-adopted/profile/cloud`, `baseline-adopted/against-base/cloud`) and their logs are in
the hub's history at `617fe7a`.
