<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# r4-on-o12 against 46249af12d88cdfedc404ed48c408676632c1cbe

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| deep | ≈1.00× | ≈1.09× | +0.0% | +0.3% | 16.3 → 16.3 |
| broad | ≈0.97× | ≈1.07× | -0.0% | +2.2% | 85.5 → 85.4 |
| diamonds | ≈0.97× | ≈0.77× | -0.0% | +2.5% | 28.6 → 28.6 |
| tree | ≈0.77× | ≈1.09× | -0.0% | +0.2% | 12.1 → 12.1 |
| avoidable | ≈1.00× | ≈1.03× | +0.5% | +2.9% | 7.0 → 7.0 |
| create | ≈1.13× | ≈1.07× | -0.2% | +0.2% | 31 570 → 31 568 |
| parallel | ≈1.03× | ≈0.94× |  |  | 23.0 → 23.0 |
| store | ≈0.99× | ≈1.30× | -2.8% | -0.2% | 12.0 → 12.0 |
| store-all | ≈0.95× | ≈1.00× | -0.0% | +1.9% | 27.0 → 27.0 |
| store-split | ≈1.00× | ≈1.16× | -0.4% | +0.6% | 11.0 → 11.0 |
| store-projections | ≈1.00× | ≈1.01× | +0.0% | +6.6% | 56.7 → 56.7 |
| store-create | ≈0.86× | ≈1.22× | +0.2% | +0.0% | 2 148 → 2 148 |
| cell | ≈1.02× | ≈0.87× | +0.6% | +12.4% | 18.0 → 18.0 |
| store-outputs | ≈0.99× | ≈1.03× | +1.1% | +0.9% | 12.0 → 12.0 |
| cell-outputs | ≈0.93× | ≈1.78× | -2.9% | +8.6% | 89.0 → 89.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| Mutex::lock_contended | -0.1% | -2.5% | diamonds |
| Ports::stamp_for | -0.1% | -2.2% | avoidable |
| _int_malloc | +0.0% | +0.3% | create |
| _int_free_merge_chunk | -0.0% | -0.1% | avoidable |
| Condvar::wait_optional_timeout | -0.0% | -0.2% | diamonds |
| malloc_consolidate | -0.0% | -0.1% | broad |
| clock_gettime@@GLIBC_2.17 | +0.0% | +0.1% | store-split |
| RunFuture::drop | +0.0% | +0.1% | avoidable |
| PortVersions::set | +0.0% | +0.0% | broad |
| syscall | -0.0% | -0.2% | deep |
| __memcpy_avx_unaligned_erms | +0.0% | +0.1% | avoidable |
| Timespec::now | -0.0% | -0.1% | create |
| malloc | -0.0% | -0.0% | create |
| _int_free | -0.0% | +0.1% | tree |
| Condvar::notify_one | -0.0% | -0.0% | diamonds |
