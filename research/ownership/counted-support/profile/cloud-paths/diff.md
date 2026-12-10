<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# counted-paths against 4975979

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other. Blue cells lost instructions, red gained them, as a share of the base's total for that case.

| case | time, 1 CPU | time, 2 CPUs | instructions | locked | allocations |
|---|---:|---:|---:|---:|---:|
| create-writer | ≈1.03× | ≈1.29× | +0.0% | -0.0% | 15 087 → 15 086 |
| write-loop | ≈0.78× | ≈0.85× | -20.3% | -26.1% | 85 094 → 64 593 |
| mesh-create | ≈1.05× | ≈1.02× | -0.1% | -0.1% | 5 585 → 5 583 |
| store-create | ≈1.31× | ≈1.06× | -0.1% | +0.0% | 2 255 → 2 255 |

![Change in instructions by phase](charts/diff-phases.svg)

## Functions that moved most

| function | mean change | largest change | in |
|---|---:|---:|---:|
| support::trials | -0.5% | -2.1% | create-writer |
| _int_malloc | -0.5% | -2.0% | write-loop |
| _int_free | -0.4% | -1.7% | write-loop |
| support::rise | -0.3% | -1.1% | create-writer |
| HashMap::insert | -0.3% | -1.1% | create-writer |
| malloc | -0.3% | -1.0% | write-loop |
| support::spread | -0.2% | -0.9% | create-writer |
| free | -0.2% | -0.7% | write-loop |
| support::settle_one | -0.2% | -0.7% | write-loop |
| RawVecInner::finish_grow | -0.1% | -0.5% | write-loop |
| support::apply | -0.1% | -0.5% | write-loop |
| malloc_consolidate | -0.1% | -0.4% | write-loop |
| HashMap::insert | -0.1% | -0.4% | create-writer |
| realloc | -0.1% | -0.3% | create-writer |
| RawTable::reserve_rehash | -0.1% | -0.3% | create-writer |
