<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# counted against af703d4

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| create | 0.28× | 0.51× | -68.8% | -80.9% | 31 570 → 14 487 |
| store-create | ≈1.09× | ≈0.92× | -2.9% | -9.6% | 2 148 → 2 255 |
| create-writer | 0.29× | 0.48× | -68.7% | -80.9% | 30 570 → 15 087 |
| write-loop | ≈1.12× | ≈1.13× | +36.0% | +22.4% | 47 093 → 83 093 |
| hub-drop | ≈0.97× | ≈0.87× | -4.0% | -9.5% | 122 330 → 132 297 |
| rerun-children | ≈1.08× | ≈1.00× | +1.8% | +0.6% | 103 372 → 103 385 |
| mesh-create | 1.62× | ≈1.15× | +50.2% | +28.5% | 3 951 → 5 804 |
| deep | ≈0.99× | ≈0.97× | -0.6% | +0.0% | 16.3 → 16.3 |
| broad | ≈0.96× | ≈0.82× | -0.4% | +0.0% | 85.4 → 85.5 |
| store | ≈1.01× | ≈1.03× | -0.5% | -0.1% | 17.0 → 17.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| Search::supported | -8.2% | -34.6% | create-writer |
| support::trials | +2.7% | +21.1% | store-create |
| _int_malloc | -1.3% | -7.7% | create |
| support::apply | +0.9% | +3.3% | write-loop |
| op::run | +0.9% | +4.1% | write-loop |
| op::run_sweeps | -0.8% | -1.8% | write-loop |
| support::sweep | -0.8% | -1.6% | write-loop |
| support::settle_one | +0.7% | +2.8% | write-loop |
| Vec::retain | -0.7% | -2.4% | create-writer |
| support::keep_reached | +0.7% | +6.1% | store-create |
| Drain::drop | -0.6% | -2.8% | create-writer |
| Search::blocked | -0.5% | -2.4% | create-writer |
| support::spread | +0.3% | +2.7% | create |
| HashMap::insert | +0.3% | +2.0% | store-create |
| RawTable::reserve_rehash | +0.3% | +2.8% | store-create |
