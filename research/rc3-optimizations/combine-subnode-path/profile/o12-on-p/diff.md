<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# o12-on-p against 104dfa3723f94244c67701e0859f4e2e2e618469

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | ≈1.00× | ≈0.79× | -0.2% | -2.2% | 16.3 → 16.3 |
| broad | ≈1.21× | ≈0.96× | -0.2% | +0.2% | 85.5 → 85.3 |
| diamonds | ≈1.28× | ≈1.01× | -0.2% | +1.9% | 28.6 → 28.6 |
| tree | ≈1.17× | ≈1.03× | -0.2% | +0.7% | 12.1 → 12.1 |
| avoidable | ≈0.72× | ≈1.34× | -0.7% | +1.8% | 7.0 → 7.0 |
| create | ≈1.29× | ≈0.91× | -0.3% | +0.0% | 32 566 → 31 568 |
| parallel | ≈0.97× | ≈1.05× |  |  | 23.0 → 23.0 |
| store | ≈0.83× | ≈1.50× | -1.0% | -0.2% | 12.0 → 12.0 |
| store-all | ≈0.91× | ≈0.86× | -0.1% | +2.0% | 27.0 → 27.0 |
| store-split | ≈1.06× | ≈1.01× | +2.2% | +1.3% | 11.0 → 11.0 |
| store-projections | ≈0.80× | ≈0.95× | -0.0% | +1.7% | 56.6 → 56.6 |
| store-create | ≈1.06× | ≈1.20× | +0.6% | +0.8% | 2 148 → 2 148 |
| cell | ≈1.01× | ≈1.03× | -1.4% | -9.5% | 18.0 → 18.0 |
| store-outputs | ≈1.01× | ≈1.08× | -0.8% | +0.1% | 12.0 → 12.0 |
| cell-outputs | ≈1.02× | ≈0.45× | -0.4% | +0.2% | 89.0 → 89.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| in_place_collect::from_iter_in_place | -0.2% | -1.3% | broad |
| deliver::upgrade_nodes | +0.2% | +0.9% | diamonds |
| RunControl::set_scope | -0.1% | -0.2% | broad |
| Mutex::lock_contended | +0.0% | +1.8% | avoidable |
| Ports::tell | -0.0% | -0.2% | tree |
| deliver::deliver_framed | -0.0% | -0.1% | avoidable |
| Header::unsubscribe | -0.0% | -0.1% | broad |
| syscall | +0.0% | +0.2% | deep |
| teardown::detach | +0.0% | +0.1% | broad |
| future::end_poll | +0.0% | +0.0% | broad |
| Condvar::wait_optional_timeout | +0.0% | +0.2% | tree |
| _int_malloc | -0.0% | +0.3% | store-create |
| dragon::format_exact | +0.0% | +0.1% | deep |
| alloc_perturb | +0.0% | +0.1% | deep |
| propagate::whole_epochs_wait | -0.0% | -0.1% | create |
