<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# The new baseline

Step 10 of the protocol: the instrument on the merged engine, `research-and-development` at `4242d12` (every
adopted experiment, counted support with its cascade mark, inline drops), and the actual change against the
round's `BASE`, `8ecc78c`, beside what adoption expected.

- [`profile/cloud`](profile/cloud/report.md): the suite's report of `4242d12`, every stage and every case
  (`run.py --label base`).
- [`against-base/cloud`](against-base/cloud/diff.md): `4242d12` against `BASE`, timed in turn, with traces and
  allocations (`run.py --against 8ecc78c --stages times,trace,allocations`).

Both on one machine, two vCPUs (Xeon at 2.10 GHz), Ubuntu 24.04, rustc 1.97.0, the system allocator, on
2026-12-10. It runs slower than the machine of the combined run (`BASE`'s `deep` 76.5 µs here, 51.0 µs there),
so times are compared only as ratios within one run. lithia-bench's every case built and ran on `BASE`'s engine,
the five letting-go cases included; none is left out.

## Against BASE

The change per case; in brackets, what `combined/README.md` measured for `c02e6b4` against `BASE`. Time is
`4242d12`'s median over `BASE`'s, ≈ where the fastest-to-slowest ranges overlap. `4242d12` allocates what
`c02e6b4` did in all fifteen cases.

| case | time, 1 CPU | time, 2 CPUs | instructions | allocations |
|---|---:|---:|---:|---:|
| deep | ≈0.79× (0.78×) | ≈0.77× (0.80×) | −17.6% (−17.9%) | 16.3 → 1.0 |
| broad | 0.75× (0.77×) | ≈0.74× (≈0.67×) | −16.9% (−17.2%) | 85.5 → 14.0 |
| diamonds | ≈0.82× (0.80×) | ≈0.80× (≈0.81×) | −14.7% (−15.1%) | 28.6 → 19.0 |
| tree | 0.80× (0.80×) | ≈0.80× (0.79×) | −16.7% (−17.0%) | 12.1 → 4.0 |
| avoidable | ≈0.86× (≈0.87×) | ≈0.85× (0.85×) | −18.0% (−17.7%) | 7.0 → 1.0 |
| create | 0.25× (0.25×) | 0.18× (0.12×) | −71.0% (−71.1%) | 31 569 → 14 024 |
| parallel | ≈0.99× (≈1.00×) | ≈0.94× (≈1.00×) | — | 23.0 → 8.0 |
| store | 0.32× (0.35×) | 0.33× (0.35×) | −44.5% (−45.0%) | 17.0 → 4.0 |
| store-all | ≈0.83× (≈0.83×) | ≈0.89× (≈0.83×) | −15.5% (−15.8%) | 27.0 → 15.0 |
| store-split | 0.49× (0.52×) | 0.48× (0.53×) | −9.1% (−9.5%) | 11.0 → 4.0 |
| store-projections | 0.77× (≈0.79×) | ≈0.57× (0.79×) | −15.8% (−16.1%) | 56.7 → 41.0 |
| store-create | 0.36× (0.35×) | ≈0.58× (0.61×) | −20.0% (−20.3%) | 2 148 → 1 710 |
| cell | 0.67× (0.66×) | ≈0.61× (0.66×) | −8.8% (−8.5%) | 18.0 → 4.0 |
| store-outputs | 0.32× (0.35×) | 0.31× (0.34×) | −49.1% (−48.6%) | 17.0 → 4.0 |
| cell-outputs | 0.55× (0.57×) | 0.19× (0.56×) | −28.9% (−27.9%) | 89.0 → 6.0 |

- **Instructions** land within a point of `combined` in every case. The cascade mark's section put its cost at
  +0.0–0.6% on these, and `4242d12`'s counts are `c02e6b4`'s plus that (`deep` 356 653 → 358 317, `store`
  32 097 → 32 112); the rest of each gap is `BASE`'s own count, which moved between the two machines
  (`cell-outputs` 91 922 → 93 549, `store` 58 351 → 57 838). The two runs of `4242d12` here agree within 0.3%.
- **Time** is within noise of the expectation, or better, in every case but `create` at two CPUs (below);
  `broad` and `store-all` at two CPUs and `diamonds` at one sit a little above theirs, each within noise.
  `cell-outputs` and `store-projections` at two CPUs come out far better than `combined` because `BASE` is slow
  there on this machine (`cell-outputs` 65.4 µs at two CPUs against 19.6 µs at one, in every repeat; 13.9
  against 12.8 µs in the combined run), not because `4242d12` is faster.

## The letting-go cases

lithia-bench's five cases of letting go came after `BASE`; this round measured them only against `c02e6b4`
(the cascade mark's section), and the ownership round's counted support against `BASE` alone
(`research/ownership/counted-support/README.md`: its stage 2 for `hub-drop`, `rerun-children`, `create-writer`
and `mesh-create`; for `write-loop`, its field-path fix on stage 3).

| case | time, 1 CPU | time, 2 CPUs | instructions | allocations | counted support, against `BASE` | the cascade mark, against `c02e6b4` |
|---|---:|---:|---:|---:|---|---|
| write-loop | ≈0.62× | ≈0.52× | +5.7% | 47 093 → 55 533 | +12.2%, 64 593 allocations | ≈0.98×, ≈0.97×, −0.6% |
| hub-drop | 0.45× | 0.39× | −15.6% | 122 330 → 130 074 | 0.50×, 0.43×, −9.7%, 132 296 allocations | ≈0.98×, ≈1.04×, +0.3% |
| rerun-children | ≈0.81× | ≈0.72× | −5.5% | 103 372 → 100 081 | ≈1.01×, ≈0.88×, +1.1% | ≈1.02×, ≈0.99×, +0.2% |
| create-writer | 0.24× | 0.15× | −71.0% | 30 570 → 14 024 | 0.28×, 0.15×, −69.0% | ≈1.01×, ≈0.99×, +0.3% |
| mesh-create | ≈1.49× | ≈1.06× | +49.7% | 3 952 → 5 447 | ≈1.53×, ≈0.95×, +50.3%; its walk +9.6% more at stage 3 | ≈0.94×, ≈0.97×, −6.8% |

Each does as well as counted support alone, or better, in instructions and allocations, and allocates as the
cascade mark's commit did (`dd33def`, whose engine `4242d12` keeps unchanged; `mesh-create` 5 458 there). Three
are still worse than `BASE` in some measure, as that experiment found them.

**Counters** (lithia-bench's `--counters`, built with its `counters` feature; one iteration, from 10 and 30
fixed iterations at one CPU):

| case | `BASE`: sweeps, nodes walked, let go | `4242d12`: falls, trials, nodes claimed, let go | rises, nodes walked |
|---|---|---|---|
| write-loop | 1 000, 3 000, 1 000 | 7 500, 1 000, 2 000, 1 000 | 1 000, 1 500 |
| hub-drop | 1, 10 001, 10 000 | 20 001, none | none |
| rerun-children | none | 20 000, none | none |
| mesh-create | 33 from 152 starting points, 49, 16 | 288, 32, 543, 32 | 16, 240 |

## Worse than expected, or than BASE

### mesh-create: a trial for each node let go

+49.7% instructions (4.14 → 6.20 M), ≈1.49× at one CPU (every repeat 1.44–1.55×; the ranges overlap only at
their ends), p99 1.42 → 2.09 ms, slowest sample 1.31 → 1.91 ms, 3 952 → 5 447 allocations and 616 → 772 KB;
≈1.06× at two CPUs. As counted support measured it, not worse.

`lifetime and support` takes +2.03 M of the +2.06 M (0.87 → 2.89 M, 47% of the case): `support::trials` 1.16 M
(19%), its member index's growth and inserts 0.20 M, then `settle_one`, `apply`, `release` and `hold`; `BASE`'s
`Search::supported`, `sweep` and `run_sweeps` (0.34 M) are gone. DHAT puts 1 067 allocations an iteration in
`trials`. The counters say why: letting go of the 16 sources and their 16 bindings takes 32 trials, one for
each node let go, and each claims 17 nodes on average: 543 claims an iteration,
where `BASE`'s sweeps walked 49 nodes. The mesh's handles are dropped one at a time outside any operation, and
a fall outside an operation is settled, and its trials run, at once (`op::settle_later`). For n sources that
write each other that is about 2n trials of n + 1 claims: quadratic in the mesh.

At one CPU the case also switches threads more: 45 → 70 voluntary switches an iteration, 90 → 136 µs in the
kernel (at two CPUs fewer: 74 → 54, 931 → 646 µs), measured with the suite's threads stage on both runners.
The baseline's report flags its kernel share (11%); `BASE` had 9%.

**Research of its own.** This is counted support's threshold 3, met in the ownership round ("each loss starts a
trial over what is still held"), which pointed at option C for such graphs. Before that, two questions on the
merged engine: whether the falls of one container's drop can share one trial (an operation around the drop of
a `Vec` of handles, or trials deferred to the thread's next quiet point), and why each trial lets go of only one
node of the 17 it claims.

### write-loop: more support work for each store

+5.7% instructions (53.6 → 56.6 M), 47 093 → 55 533 allocations (+18%), 8.60 → 9.18 MB (+6.7%); the time is
≈0.62× and ≈0.52×. `lifetime and support` +5.07 M (24.8 → 29.9 M, about 5 070 a store), everything else
−2.0 M. For each store, `BASE` ran one sweep over three nodes; `4242d12` makes 7.5 falls, one rise over 1.5 nodes
and one trial over two, the store's loop: `trials` 1.58 M, `op::run` 1.59 M, `apply` 1.41 M, `settle_one` 1.01 M,
`spread` 0.79 M (the writer marks as each synchronizer registers), against `Search::supported` 1.43 M,
`run_sweeps` 1.01 M, `sweep` 0.87 M and `raise` 0.52 M. Allocations a store: +7 in `trials`, +7 in `spread`, +5
growing the operation's settle list, +2 in `op::run`, against −9 in `Search::supported` and −3 in `sweep`. The
time is won elsewhere: `BASE`'s drop threads cost 1 598 voluntary switches and 2.75 ms in the kernel an
iteration at one CPU (11.4 ms at two); `4242d12` has none at one CPU and 4 switches at two.

Counted support alone measured +12.2% after its field-path fix; here everything outside `lifetime and support`
does 2.0 M less. Half of the remaining trials end at an anchored neighbour and would go with one more rule
(counted support, Results): research for the ownership round, with `mesh-create`'s.

### hub-drop: one allocation for each node support lets go

Allocations 122 330 → 130 074 (+6.3%), while bytes fall (26.4 → 24.6 MB) and the time halves. DHAT puts +10 000
at `Change::finish` (`support.rs:408`), `keep_to_end(vec![me])`: a one-element `Vec` for every node whose
self-reference support drops, one a watcher. The same line makes 1 000 an iteration in `write-loop` and 16 in
`mesh-create`. A single node, or an inline list, would spare them; a small experiment for the next round.

### create at two CPUs

0.18× against an expected 0.12×, with instructions as expected (−71.0%). The ratio's denominator moved: `BASE`
at two CPUs takes 1.64× its one-CPU time here, 2.11× in the combined run; and `4242d12`'s two-CPU median,
2.80 ms, lies inside its own range (2.26–3.53 ms; 2.37 ms in the baseline's run). Not a change in the engine.

### Tails

- `parallel`'s slowest sample: 2.90 → 4.10 ms at one CPU (1.41×), 2.78 → 4.32 ms at two (1.55×); the medians are
  even and the p99 even or lower (2.99 → 2.99, 3.61 → 3.27 ms). `parallel` is timed only, so no trace speaks to
  it; `combined` saw its p99 at two CPUs at 1.63×, which did not recur here. Two shared vCPUs; it belongs on
  the 16-core machine.
- `broad`'s p99 at one CPU 1.14 → 1.20 ms (1.04×) and `store-projections`' at two 158 → 166 µs (1.05×), with
  medians at 0.75× and ≈0.57×.
- `store-all`'s slowest iteration at one CPU, 1.27× in `combined`, is 0.77× here.

### Not measured here

- `node!`'s compile time against `BASE`: the comparison's stages are times, traces and allocations. The
  baseline's own figures are in `profile/cloud`, on a slower machine than the combined run's, so not comparable
  with it.
- The node record's size (1 024 bytes on the combined branch, `ADOPTION.md`), left to `research/node-size`.
- The longest single call on one thread: drops now run on the thread that lets go, and `hub-drop`, which drops a
  hub of 10 000 watchers, is 0.45× as a whole iteration; the drop alone is not timed.

### Found on the way: the diff's "in" column

`diff.md`'s "Functions that moved most" names the wrong case for a function that some cases lack:
`suite/report.py` takes the case by the function's position in its own list of changes, not in the list of
cases. Here `support::trials`' +27.9% is `mesh-create`'s (not `broad`), `Search::supported`'s −34.5% is
`create`'s (not `deep`), `ExtractIf::next`'s −11.8% is `store`'s (not `broad`), `Ports::stamp_for`'s −16.7% is
`store-outputs`' (not `tree`) and `_int_malloc`'s −7.9% is `create-writer`'s (not `hub-drop`). Earlier diffs,
`combined`'s included, have the same fault. The figures are right; only the column is wrong.

## The next rounds' base

[`profile/cloud`](profile/cloud/report.md) is the survey of `4242d12`, the base of the rounds that start from it:
`research/node-size`'s `BASE` is `4242d12`. Its findings: `lifetime and support` is now the largest phase by
mean share (15%), then releases and decide (14%) and value storage (10%); the hottest function is
`Place::read_or_panic` (6.1% on average, 25% of `store-split`); `propagate::release_children` makes most of
`broad`'s, `diamonds`' and `store-all`'s allocations and `Subscribers::live` 33 of `store-projections`' 41; and
`mesh-create` spends 11% of its time in the kernel.
