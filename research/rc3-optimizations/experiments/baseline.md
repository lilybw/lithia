<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `baseline`: the round's starting point

Not an experiment: the unchanged engine at BASE `8ecc78c` (1.0.0-rc.3's engine, `research-and-development`
on 2026-12-05), measured as every experiment was. Branch `research/rc3-optimizations/baseline` points at
`8ecc78c` itself. Where BASE spends its instructions, and its one-CPU times against rc.2, are in the
[profile](../survey/profile.md) and the [hotspots](../survey/hotspots.md).

## On `cloud`

`run_all.py` with the hub's harness (`5205a6a`), three repeats, system allocator; the 2-vCPU KVM guest
(Intel Xeon, Ubuntu 24.04.5, rustc 1.97.0). Hub commit `405e732`; the first preparation's run at rc.2's
`a1030a6` (`d85c5d3`) is in the history. Median [fastest–slowest], p99 and allocations per iteration:

| case | 1 CPU | 2 CPUs | p99, 1 / 2 CPUs | allocations, 1 / 2 CPUs |
|---|---|---|---|---|
| parallel | 2.05 ms [2.04–2.14 ms] | 1.17 ms [1.15–1.46 ms] | 2.21 / 1.26 ms | 23 / 173 |
| deep | 53.3 µs [50.3–70 µs] | 50.8 µs [50.6–54.1 µs] | 69.8 / 69.3 µs | 16.3 / 16.3 |
| broad | 543 µs [533–571 µs] | 836 µs [675–887 µs] | 595 / 955 µs | 85.3 / 333.4 |
| diamonds | 18.2 µs [18.1–23.7 µs] | 18.2 µs [18.1–23.1 µs] | 36.9 / 35.8 µs | 28.7 / 28.7 |
| tree | 5.28 µs [5.25–5.68 µs] | 5.32 µs [5.26–7.1 µs] | 7.74 / 7.78 µs | 12.1 / 12 |
| avoidable | 1.21 µs [1.2–1.33 µs] | 1.22 µs [1.2–1.31 µs] | 1.41 / 1.41 µs | 7 / 7 |
| create | 6.53 ms [6.21–7.32 ms] | 15.08 ms [14.10–15.88 ms] | 6.98 / 15.57 ms | 31 568 / 31 569 |
| store | 9.2 µs [8.92–9.93 µs] | 9.06 µs [8.87–9.43 µs] | 23.3 / 24.3 µs | 17 / 17 |
| store-all | 67.5 µs [67.3–79.2 µs] | 146 µs [128–169 µs] | 100 / 179 µs | 27 / 56.5 |
| store-split | 5.46 µs [5.43–6.45 µs] | 5.45 µs [5.37–5.73 µs] | 8.1 / 8.09 µs | 11 / 11 |
| store-projections | 25.3 µs [25.1–26.7 µs] | 26.6 µs [25.1–36.7 µs] | 42.4 / 89.7 µs | 56.6 / 56.8 |
| store-create | 636 µs [334–833 µs] | 847 µs [576–935 µs] | 976 µs / 1.48 ms | 2 148 / 2 179 |
| cell | 10.5 µs [10.2–12.1 µs] | 11 µs [10.5–12.6 µs] | 24.3 / 35.1 µs | 18 / 18 |
| store-outputs | 9.25 µs [9.07–12.6 µs] | 9.22 µs [9.01–9.73 µs] | 24.7 / 23.4 µs | 17 / 17 |
| cell-outputs | 13.1 µs [13–14.7 µs] | 23.1 µs [13.6–61.6 µs] | 29 / 81.7 µs | 89 / 92 |

Identical builds differ by up to 15% on this guest, and a second CPU slows creation and wide writes
there ([second-cpu](second-cpu.md)), so each experiment timed BASE again beside itself with `ab_time.py`,
and its own figures are the ones it was judged by.

## On `minas-tirith`

AMD Ryzen 9 7950X3D, 16 cores and 32 threads, Windows 11, mimalloc, rustc 1.97.0; hub commit `e958d5f`,
run beside [heavy-spread](heavy-spread.md) at 1, 2, 4, 8 and 16 CPUs for `parallel`, `broad`, `create`,
`deep` and the `width` and `work` series. Its medians are in
[comparisons/minas-tirith](../comparisons/minas-tirith/README.md): `parallel` 1.54 ms at one CPU to 239 µs
at 16, `create` 3.26–3.51 ms at every count, `deep` 33.7–35.4 µs.

The results (`baseline/<host>/cpus-<n>/<os>.json`) are in the hub's history at `617fe7a`.
