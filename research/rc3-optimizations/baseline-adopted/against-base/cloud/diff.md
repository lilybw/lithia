<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# adopted against 8ecc78c

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | ≈0.79× | ≈0.77× | -17.6% | -20.0% | 16.3 → 1.0 |
| broad | 0.75× | ≈0.74× | -16.9% | -26.2% | 85.5 → 14.0 |
| diamonds | ≈0.82× | ≈0.80× | -14.7% | -20.0% | 28.6 → 19.0 |
| tree | 0.80× | ≈0.80× | -16.7% | -24.7% | 12.1 → 4.0 |
| avoidable | ≈0.86× | ≈0.85× | -18.0% | -17.8% | 7.0 → 1.0 |
| create | 0.25× | 0.18× | -71.0% | -83.2% | 31 569 → 14 024 |
| parallel | ≈0.99× | ≈0.94× |  |  | 23.0 → 8.0 |
| store | 0.32× | 0.33× | -44.5% | -82.1% | 17.0 → 4.0 |
| store-all | ≈0.83× | ≈0.89× | -15.5% | -18.1% | 27.0 → 15.0 |
| store-split | 0.49× | 0.48× | -9.1% | -73.5% | 11.0 → 4.0 |
| store-projections | 0.77× | ≈0.57× | -15.8% | -25.5% | 56.7 → 41.0 |
| store-create | 0.36× | ≈0.58× | -20.0% | -22.6% | 2 148 → 1 710 |
| cell | 0.67× | ≈0.61× | -8.8% | -47.2% | 18.0 → 4.0 |
| store-outputs | 0.32× | 0.31× | -49.1% | -84.2% | 17.0 → 4.0 |
| cell-outputs | 0.55× | 0.19× | -28.9% | -53.4% | 89.0 → 6.0 |
| write-loop | ≈0.62× | ≈0.52× | +5.7% | -8.9% | 47 093 → 55 533 |
| hub-drop | 0.45× | 0.39× | -15.6% | -17.6% | 122 330 → 130 074 |
| rerun-children | ≈0.81× | ≈0.72× | -5.5% | -0.1% | 103 372 → 100 081 |
| create-writer | 0.24× | 0.15× | -71.0% | -83.2% | 30 570 → 14 024 |
| mesh-create | ≈1.49× | ≈1.06× | +49.7% | +34.4% | 3 952 → 5 447 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| Search::supported | -4.3% | -34.5% | deep |
| future::end_poll | -3.1% | -7.0% | broad |
| Place::read_or_panic | +2.9% | +15.0% | store-split |
| lifecycle::end_first_poll | +2.7% | +6.2% | broad |
| Node::read | -2.6% | -13.0% | store-split |
| ExtractIf::next | -2.3% | -11.8% | broad |
| RunFuture::poll_with | -2.1% | -5.1% | broad |
| Subscribers::live | +1.8% | +8.0% | cell |
| propagate::release_children | -1.6% | -16.9% | store |
| support::trials | +1.6% | +27.9% | broad |
| Ports::stamp_for | -1.5% | -16.7% | tree |
| Node::run_here | +1.3% | +3.2% | broad |
| _int_malloc | -1.2% | -7.9% | hub-drop |
| __memcpy_avx_unaligned_erms | -1.1% | -2.3% | broad |
| workloads::sum | +1.0% | +6.0% | diamonds |
