<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# p-vs-base against 8ecc78c

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | ≈0.96× | ≈0.74× | +0.3% | -0.0% | 16.3 → 16.3 |
| broad | ≈0.93× | ≈0.76× | -0.5% | -0.0% | 85.1 → 77.4 |
| diamonds | ≈0.89× | ≈1.34× | +0.4% | -0.0% | 28.6 → 28.6 |
| tree | ≈1.05× | ≈1.03× | +1.3% | +0.0% | 12.1 → 12.1 |
| avoidable | ≈1.00× | ≈1.01× | +1.0% | +0.0% | 7.0 → 7.0 |
| create | ≈0.99× | ≈1.02× | -5.5% | -0.1% | 31 570 → 31 569 |
| parallel | ≈0.98× | ≈1.04× |  |  | 23.0 → 19.0 |
| store | 0.81× | ≈0.60× | -36.4% | -39.0% | 17.0 → 12.0 |
| store-all | ≈1.10× | ≈0.91× | +0.2% | -0.1% | 27.0 → 27.0 |
| store-split | ≈0.95× | ≈1.02× | +1.3% | +0.1% | 11.0 → 11.0 |
| store-projections | ≈1.01× | ≈0.92× | -1.2% | +0.1% | 56.7 → 53.7 |
| store-create | ≈1.24× | ≈1.08× | +1.3% | +0.0% | 2 148 → 2 143 |
| cell | ≈1.03× | ≈1.02× | -0.6% | +0.2% | 18.0 → 13.0 |
| store-outputs | ≈0.50× | 0.65× | -42.6% | -39.6% | 17.0 → 12.0 |
| cell-outputs | ≈0.94× | ≈0.55× | +1.9% | -0.0% | 89.0 → 84.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| ExtractIf::next | -3.1% | -11.9% | broad |
| propagate::release_children | -2.3% | -17.0% | store |
| Ports::stamp_for | -2.1% | -16.7% | tree |
| ExtractIf::next | +1.4% | +10.6% | diamonds |
| SmallVec::retain | +1.2% | +4.2% | store-projections |
| SmallVec::retain | -1.1% | -4.0% | store-projections |
| ExtractIf::next | +0.9% | +5.6% | deep |
| deliver::deliver_framed | +0.3% | +2.0% | avoidable |
| deliver::upgrade_sorted | -0.3% | -1.6% | avoidable |
| Subscribers::live | +0.2% | +0.5% | avoidable |
| realloc | -0.2% | -0.8% | create |
| _int_malloc | -0.2% | -3.6% | avoidable |
| _int_realloc | -0.2% | -0.6% | create |
| SmallVec::try_grow | -0.2% | -0.6% | tree |
| Sched::prune_waves | -0.1% | -0.8% | diamonds |
