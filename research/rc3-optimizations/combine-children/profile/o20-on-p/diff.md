<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# o20-on-p against ac657d4

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | ≈0.98× | ≈0.94× | -0.4% | +0.0% | 16.3 → 16.3 |
| broad | ≈1.22× | ≈0.81× | -0.6% | +0.0% | 77.6 → 77.4 |
| diamonds | ≈0.98× | ≈0.98× | -0.5% | +0.0% | 28.6 → 28.6 |
| tree | ≈0.78× | ≈0.94× | -0.6% | -0.1% | 12.1 → 12.1 |
| avoidable | ≈1.17× | ≈0.99× | +0.2% | +0.1% | 7.0 → 7.0 |
| create | ≈0.72× | ≈1.06× | -0.3% | +0.1% | 31 567 → 31 567 |
| parallel | ≈0.99× | ≈0.98× |  |  | 19.0 → 19.0 |
| store | ≈0.92× | ≈1.00× | -2.3% | +0.4% | 12.0 → 12.0 |
| store-all | ≈1.00× | ≈1.19× | -0.5% | +0.0% | 27.0 → 27.0 |
| store-split | ≈1.07× | ≈1.02× | -0.9% | -0.1% | 11.0 → 11.0 |
| store-projections | ≈0.97× | ≈1.01× | -0.8% | -0.1% | 53.7 → 53.7 |
| store-create | ≈0.91× | ≈1.00× | -3.5% | -0.3% | 2 143 → 2 124 |
| cell | ≈1.01× | ≈0.97× | -2.1% | +0.3% | 13.0 → 13.0 |
| store-outputs | ≈1.25× | ≈1.41× | -5.4% | -0.6% | 12.0 → 12.0 |
| cell-outputs | ≈0.99× | ≈0.40× | -2.1% | -0.2% | 84.0 → 84.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| Subscribers::live | +2.0% | +8.1% | cell |
| ExtractIf::next | -1.4% | -10.8% | diamonds |
| ExtractIf::next | -1.4% | -8.9% | deep |
| SmallVec::retain | -1.2% | -4.2% | store-projections |
| Sched::children_reading | +0.9% | +5.8% | broad |
| in_place_collect::from_iter_in_place | -0.2% | -1.3% | broad |
| deliver::upgrade_nodes | +0.2% | +0.9% | diamonds |
| Mutex::lock_contended | -0.1% | -1.8% | store-all |
| deliver::deliver_framed | -0.1% | -0.4% | avoidable |
| Vec::extend_trusted | +0.1% | +0.5% | broad |
| Subscribers::insert | -0.1% | -0.7% | broad |
| future::end_poll | -0.1% | -0.1% | broad |
| backtrace::__rust_begin_short_backtrace | -0.0% | -0.5% | broad |
| pool::work | +0.0% | +0.5% | broad |
| _int_malloc | +0.0% | +0.4% | store-projections |
