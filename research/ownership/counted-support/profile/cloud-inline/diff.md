<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# counted-inline against af703d4

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| create | 0.28× | 0.15× | -69.1% | -81.5% | 31 568 → 15 087 |
| store-create | ≈0.37× | 0.64× | -8.4% | -14.6% | 2 148 → 2 255 |
| create-writer | 0.28× | 0.15× | -69.0% | -81.5% | 31 569 → 15 086 |
| write-loop | ≈0.83× | ≈0.56× | +33.6% | +20.4% | 47 093 → 83 092 |
| hub-drop | 0.50× | 0.43× | -9.7% | -15.0% | 122 330 → 132 296 |
| rerun-children | ≈1.01× | ≈0.88× | +1.1% | +0.5% | 103 372 → 102 303 |
| mesh-create | ≈1.53× | ≈0.95× | +50.3% | +28.3% | 3 962 → 5 742 |
| deep | ≈1.01× | ≈1.01× | -0.4% | +0.0% | 16.3 → 16.3 |
| broad | ≈1.02× | ≈0.99× | -0.3% | -0.0% | 85.4 → 85.4 |
| store | ≈0.99× | ≈1.01× | -0.1% | +0.0% | 17.0 → 17.0 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| Search::supported | -8.2% | -34.6% | create-writer |
| support::trials | +2.7% | +21.1% | store-create |
| _int_malloc | -1.4% | -7.6% | create |
| support::apply | +0.8% | +3.1% | write-loop |
| op::run | +0.8% | +4.1% | write-loop |
| Mutex::lock_contended | -0.8% | -3.6% | hub-drop |
| op::run_sweeps | -0.8% | -1.8% | write-loop |
| support::sweep | -0.8% | -1.6% | write-loop |
| support::settle_one | +0.7% | +2.8% | write-loop |
| Vec::retain | -0.7% | -2.4% | create-writer |
| support::keep_reached | +0.7% | +6.1% | store-create |
| DropBatch::drop | -0.6% | -1.1% | write-loop |
| Drain::drop | -0.6% | -2.8% | create-writer |
| drops::run_gathered | +0.6% | +1.2% | hub-drop |
| Search::blocked | -0.5% | -2.4% | create-writer |
