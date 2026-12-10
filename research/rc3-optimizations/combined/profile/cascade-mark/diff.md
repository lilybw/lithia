<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# cascade-mark against c02e6b4

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| write-loop | ≈0.98× | ≈0.97× | -0.6% | -1.7% | 56 033 → 55 533 |
| hub-drop | ≈0.98× | ≈1.04× | +0.3% | -0.0% | 130 074 → 130 074 |
| mesh-create | ≈0.94× | ≈0.97× | -6.8% | -10.8% | 5 537 → 5 458 |
| create-writer | ≈1.01× | ≈0.99× | +0.3% | +0.0% | 14 024 → 14 024 |
| rerun-children | ≈1.02× | ≈0.99× | +0.2% | -0.0% | 100 081 → 100 081 |
| deep | ≈1.01× | ≈1.00× | +0.5% | +0.0% | 1.0 → 1.0 |
| broad | ≈1.03× | ≈0.96× | +0.6% | +0.0% | 14.0 → 14.0 |
| store | ≈0.98× | ≈0.96× | -0.0% | -0.1% | 4.0 → 4.0 |
| create | ≈1.00× | ≈1.03× | +0.3% | -0.0% | 14 024 → 14 024 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| HashMap::contains_key | -0.6% | -5.5% | hub-drop |
| support::rise | -0.6% | -5.1% | hub-drop |
| support::trials | +0.6% | +5.1% | hub-drop |
| ptr::drop_glue | -0.3% | -0.7% | rerun-children |
| Drain::drop | +0.3% | +0.7% | rerun-children |
| IntoIter::try_fold | -0.1% | -0.2% | rerun-children |
| Entries::take_where | +0.1% | +0.4% | broad |
| in_place_collect::from_iter_in_place | +0.1% | +0.2% | rerun-children |
| support::apply | +0.1% | +0.2% | write-loop |
| Subscribers::live | -0.1% | -0.4% | mesh-create |
| sched::merge_served | +0.1% | +0.2% | deep |
| propagate::release_children | +0.0% | +0.1% | deep |
| Vec::from_iter | +0.0% | +0.1% | write-loop |
| lifecycle::start_run | -0.0% | -0.1% | broad |
| SmallVec::drop | -0.0% | -0.1% | mesh-create |
