<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `combined`: every adopted experiment together, before the full verification

No branch of its own: the adoption branch `verify/rc3-adoption` at `c02e6b4`, measured against BASE
`8ecc78c` with the profiling suite on `cloud`, the 2-vCPU KVM guest (protocol step 8, measured together).
It carries every adopted experiment, with the ownership round's counted support (option B with its repair)
in place of creation-sweeps' trust and drops made inline in place of drop-wakes' pool. Hub commits
`e494a81` and, for the cascade mark, `19d597f`.

## Result against BASE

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

Time is the branch's median over BASE's; ≈ marks overlapping ranges. Guard variables worse: `parallel`'s
tail at two CPUs (p99 1.63×) and `store-all`'s slowest iteration at one CPU (1.27×), medians even;
`node!`'s check time per invocation for `source` and `options` +15%, from single means.

## The cascade mark

Found on the way: a handle taken from zero on a node support holds walked everything supported below it,
cascade or not (a derived hub of 20 000 children walked 20 001 nodes each time; `docs/known_bugs.md`).
Fixed before the full verification: a crossing up that leaves a node below it behind marks its node, and a
rise's walk goes below a node only while it is marked (`3b5ab30`, TLA+ `64edbab` and `MCHubRise`; measured
at `dd33def`). The hub's accessor then walks 50 nodes over 50 rises, not 1 000 050. Against `c02e6b4`
every time within noise; `mesh-create` −6.8% instructions, `write-loop` −0.6%, the rest within +0.6% (the
mark's test, about 17 instructions a crossing up). Kept mutation R6 (a mark lifted while a node below
lags) survives every test; its TLA+ twin L34 needs the full `MCReturnCounted`.

## Outcome

`verify/rc3-adoption` passed the full verification and merged into `research-and-development` as
`4242d12`, 1.0.0-rc.3; [baseline-adopted](baseline-adopted.md) measures it against BASE.

The suite's reports (`combined/profile/cloud`, `combined/profile/cascade-mark`) are in the hub's history at
`617fe7a`.
