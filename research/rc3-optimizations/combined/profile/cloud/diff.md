<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc3-adopted against 8ecc78c

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | 0.78× | 0.80× | -17.9% | -21.7% | 16.3 → 1.0 |
| broad | 0.77× | ≈0.67× | -17.2% | -27.7% | 85.6 → 14.0 |
| diamonds | 0.80× | ≈0.81× | -15.1% | -21.4% | 28.6 → 19.0 |
| tree | 0.80× | 0.79× | -17.0% | -25.9% | 12.1 → 4.0 |
| avoidable | ≈0.87× | 0.85× | -17.7% | -18.8% | 7.0 → 1.0 |
| create | 0.25× | 0.12× | -71.1% | -83.3% | 31 567 → 14 024 |
| parallel | ≈1.00× | ≈1.00× |  |  | 23.0 → 8.0 |
| store | 0.35× | 0.35× | -45.0% | -82.2% | 17.0 → 4.0 |
| store-all | ≈0.83× | ≈0.83× | -15.8% | -19.7% | 27.0 → 15.0 |
| store-split | 0.52× | 0.53× | -9.5% | -73.5% | 11.0 → 4.0 |
| store-projections | ≈0.79× | 0.79× | -16.1% | -26.5% | 56.7 → 41.0 |
| store-create | 0.35× | 0.61× | -20.3% | -22.5% | 2 148 → 1 710 |
| cell | 0.66× | 0.66× | -8.5% | -47.2% | 18.0 → 4.0 |
| store-outputs | 0.35× | 0.34× | -48.6% | -84.2% | 17.0 → 4.0 |
| cell-outputs | 0.57× | 0.56× | -27.9% | -53.2% | 89.0 → 6.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| future::end_poll | -3.9% | -7.0% | broad |
| Place::read_or_panic | +3.9% | +15.0% | store-split |
| Node::read | -3.5% | -12.9% | store-split |
| lifecycle::end_first_poll | +3.4% | +6.2% | broad |
| ExtractIf::next | -3.1% | -11.7% | broad |
| RunFuture::poll_with | -2.8% | -5.2% | broad |
| Search::supported | -2.6% | -34.5% | deep |
| propagate::release_children | -2.3% | -16.8% | store |
| Subscribers::live | +2.2% | +8.1% | cell |
| Ports::stamp_for | -2.0% | -16.9% | tree |
| Node::run_here | +1.7% | +3.2% | broad |
| workloads::sum | +1.4% | +6.0% | diamonds |
| __memcpy_avx_unaligned_erms | -1.3% | -2.3% | broad |
| _int_free | -1.3% | -5.2% | store-outputs |
| SmallVec::retain | -1.1% | -4.0% | store-projections |

## Compiling node!

| form | check, ms | release build, ms | expands to, lines |
|---|---:|---:|---:|
| source | 1.04 → 1.20 | 8.39 → 1.60 | 40 → 40 |
| derived | 3.08 → 2.94 | 11.91 → 10.68 | 53 → 53 |
| derived-4 | 3.62 → 3.07 | 17.72 → 19.61 | 88 → 88 |
| options | 2.48 → 2.86 | 10.75 → 15.08 | 46 → 46 |
| async | 3.84 → 3.92 | 16.54 → 16.02 | 59 → 59 |
| generator | 4.35 → 3.81 | 19.85 → 17.97 | 58 → 58 |
| keyed | 3.58 → 3.12 | 13.54 → 16.50 | 74 → 74 |
| outputs | 7.64 → 6.46 | 26.34 → 23.16 | 147 → 147 |
| fields | 5.48 → 5.52 | 20.67 → 14.72 | 134 → 134 |
| source-host | 4.47 → 4.43 | 20.87 → 15.60 | 118 → 118 |
