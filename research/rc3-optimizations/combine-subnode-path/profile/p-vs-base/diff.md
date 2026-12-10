<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# p-vs-base against 8ecc78cd6517

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | ≈1.33× | ≈1.01× | +0.1% | -2.4% | 16.3 → 16.3 |
| broad | ≈0.88× | ≈1.26× | +0.1% | +0.2% | 85.5 → 85.4 |
| diamonds | ≈1.04× | ≈1.26× | -0.0% | -0.0% | 28.6 → 28.6 |
| tree | ≈1.11× | ≈1.29× | +0.9% | -2.6% | 12.1 → 12.1 |
| avoidable | ≈1.01× | ≈1.33× | +0.4% | -0.1% | 7.0 → 7.0 |
| create | ≈0.98× | ≈0.99× | -5.6% | -0.3% | 31 570 → 31 570 |
| parallel | ≈0.99× | ≈1.00× |  |  | 23.0 → 23.0 |
| store | 0.50× | ≈0.72× | -38.6% | -39.4% | 17.0 → 12.0 |
| store-all | ≈0.85× | ≈0.89× | +0.4% | +0.1% | 27.0 → 27.0 |
| store-split | ≈1.26× | ≈1.01× | -0.1% | -0.1% | 11.0 → 11.0 |
| store-projections | ≈0.97× | ≈1.02× | +0.1% | +0.0% | 56.7 → 56.7 |
| store-create | ≈1.29× | ≈1.22× | +1.3% | +0.0% | 2 148 → 2 148 |
| cell | ≈0.98× | ≈0.99× | -0.5% | -0.7% | 18.0 → 18.0 |
| store-outputs | 0.63× | ≈0.63× | -41.4% | -39.2% | 17.0 → 12.0 |
| cell-outputs | ≈1.04× | ≈1.02× | +0.9% | +0.0% | 89.0 → 89.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| ExtractIf::next | -3.1% | -11.5% | broad |
| propagate::release_children | -2.3% | -16.5% | store |
| Ports::stamp_for | -2.0% | -16.9% | tree |
| ExtractIf::next | +1.4% | +10.5% | diamonds |
| SmallVec::retain | +1.1% | +4.1% | store-projections |
| SmallVec::retain | -1.1% | -4.0% | store-projections |
| ExtractIf::next | +0.9% | +5.5% | deep |
| deliver::deliver_framed | +0.3% | +2.1% | avoidable |
| _int_malloc | -0.3% | -3.7% | avoidable |
| deliver::upgrade_sorted | -0.3% | -1.6% | avoidable |
| Mutex::lock_contended | -0.2% | -1.2% | store |
| Sched::prune_waves | -0.1% | -0.8% | diamonds |
| realloc | -0.1% | -0.7% | create |
| deliver::deliver_outside_deferred | -0.1% | -0.5% | avoidable |
| SmallVec::try_grow | -0.1% | -0.6% | tree |
