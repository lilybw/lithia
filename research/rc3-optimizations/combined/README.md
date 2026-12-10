<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Combined

Every adopted experiment, with ownership's counted support and inline drops, on `verify/rc3-adoption`
(`c02e6b4`), against `BASE`, before the full verification. The suite's report is in [`profile/cloud`](profile/cloud/report.md),
its comparison in [`profile/cloud/diff.md`](profile/cloud/diff.md).

| case | time, 1 CPU | time, 2 CPUs | instructions | allocations |
|---|---:|---:|---:|---:|
| deep | 0.78× | 0.80× | −17.9% | 16.3 → 1.0 |
| broad | 0.77× | ≈0.67× | −17.2% | 85.6 → 14.0 |
| diamonds | 0.80× | ≈0.81× | −15.1% | 28.6 → 19.0 |
| tree | 0.80× | 0.79× | −17.0% | 12.1 → 4.0 |
| avoidable | ≈0.87× | 0.85× | −17.7% | 7.0 → 1.0 |
| create | 0.25× | 0.12× | −71.1% | 31 567 → 14 024 |
| parallel | ≈1.00× | ≈1.00× | — | 23.0 → 8.0 |
| store | 0.35× | 0.35× | −45.0% | 17.0 → 4.0 |
| store-all | ≈0.83× | ≈0.83× | −15.8% | 27.0 → 15.0 |
| store-split | 0.52× | 0.53× | −9.5% | 11.0 → 4.0 |
| store-projections | ≈0.79× | 0.79× | −16.1% | 56.7 → 41.0 |
| store-create | 0.35× | 0.61× | −20.3% | 2 148 → 1 710 |
| cell | 0.66× | 0.66× | −8.5% | 18.0 → 4.0 |
| store-outputs | 0.35× | 0.34× | −48.6% | 17.0 → 4.0 |
| cell-outputs | 0.57× | 0.56× | −27.9% | 89.0 → 6.0 |

Time is the branch's median over `BASE`'s; ≈ marks overlapping ranges. Guard variables worse: `parallel`'s
tail at 2 CPUs (p99 1.63×) and `store-all`'s slowest iteration at 1 CPU (1.27×), medians even, on two
shared vCPUs; `node!`'s check time per invocation for source and options (+15%), from single means.

Found on the way: a handle taken from zero on a node support holds walks everything supported below it,
whether or not a cascade is under way (`docs/known_bugs.md`; a derived hub of 20 000 children walks 20 001
nodes each time). A mark on a node with a cascade in flight would bound the walk; it needs modelling first.

## The cascade mark

Fixed before the full verification: a crossing up that leaves a node below it behind marks its node, and a
rise's walk goes below a node only while it is marked (`dd33def`; TLA+ `MCHubRise`). The hub's accessor
walks 50 nodes over 50 rises, not 1 000 050. Against the commit before (`c02e6b4`), every time within noise;
`mesh-create` −6.8% instructions, `write-loop` −0.6%, the rest within +0.6% (the mark's test, about 17
instructions a crossing up). The suite's report is [`profile/cascade-mark`](profile/cascade-mark/report.md).
Kept mutation R6 (a mark lifted while a node below lags) survives every test, as its TLA+ twin L34 needs the
full `MCReturnCounted`.
