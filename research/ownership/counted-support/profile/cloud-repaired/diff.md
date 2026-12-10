<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# counted-repaired against ad56066

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| create | ≈1.04× | ≈1.00× | +0.1% | +0.0% | 15 087 → 15 086 |
| store-create | ≈0.94× | ≈1.00× | +0.4% | -0.0% | 2 255 → 2 255 |
| create-writer | ≈0.81× | ≈1.00× | +0.2% | -0.0% | 15 086 → 15 087 |
| write-loop | ≈1.07× | ≈1.28× | +5.4% | +10.0% | 83 092 → 85 092 |
| hub-drop | ≈1.05× | ≈0.97× | +0.2% | +0.0% | 132 297 → 132 296 |
| rerun-children | ≈1.01× | ≈1.11× | -0.1% | +1.9% | 102 303 → 102 303 |
| mesh-create | ≈1.08× | ≈0.99× | +9.6% | +21.4% | 5 769 → 5 625 |
| deep | ≈1.04× | ≈1.00× | -0.1% | +0.0% | 16.3 → 16.3 |
| broad | ≈1.04× | ≈0.99× | -0.1% | -0.0% | 85.6 → 85.3 |
| store | ≈1.02× | ≈1.07× | +0.1% | +0.0% | 17.0 → 17.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| lifecycle::end_first_poll | +2.3% | +6.2% | deep |
| future::end_poll | -2.2% | -5.9% | deep |
| HashMap::insert | +0.7% | +4.9% | store-create |
| support::rise | +0.5% | +3.3% | store-create |
| support::trials | +0.5% | +4.6% | store-create |
| support::keep_reached | -0.4% | -4.1% | store-create |
| RawTable::reserve_rehash | +0.2% | +1.2% | store-create |
| IntoIter::try_fold | +0.1% | +0.2% | rerun-children |
| op::run | -0.1% | -0.8% | write-loop |
| in_place_collect::from_iter_in_place | -0.1% | -0.2% | rerun-children |
| support::settle_now | +0.1% | +0.5% | store-create |
| _int_malloc | +0.1% | +0.4% | write-loop |
| op::settle_later'2 | -0.1% | -0.4% | store-create |
| IntoIter::drop | -0.1% | -0.2% | write-loop |
| ptr::drop_glue | +0.1% | +0.2% | write-loop |
