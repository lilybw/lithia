<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# base-self against 6a232b3

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed together, each run of one followed by the same run of the other.

| case | time, 1 CPU | time, 2 CPUs | allocations |
|---|---:|---:|---:|
| create | ≈0.99× | ≈0.96× | 13 026 → 13 026 |
| store-create | ≈0.98× | ≈1.03× | 1 453 → 1 453 |
| mesh-create | ≈0.99× | ≈1.12× | 5 446 → 5 436 |
| hub-drop | ≈0.92× | ≈1.01× | 120 075 → 120 075 |

## Bytes

| type | bytes | padding | change |
|---|---:|---:|---:|
| ArcInner<Node<u64>> | 1 040 → 1 040 | 0 → 0 |  |
| Node<u64> | 1 024 → 1 024 | 0 → 0 |  |
| Header | 944 → 944 | 1 → 1 |  |
| Sched | 456 → 456 | 4 → 4 |  |
| Lifetime | 152 → 152 | 2 → 2 |  |
| Entry | 80 → 80 | 6 → 6 |  |
| Release | 120 → 120 | 0 → 0 |  |
| SubNodes | 48 → 48 | 0 → 0 |  |
| stamp record | 72 → 72 | 1 → 1 |  |
| SourceNode<u64> | 48 → 48 | 0 → 0 |  |
| DerivedNode<u64> | 48 → 48 | 0 → 0 |  |
| Accessor<u64> | 48 → 48 | 0 → 0 |  |
| Ref<u64> | 16 → 16 | 0 → 0 |  |
| HandleCount | 24 → 24 | 7 → 7 |  |

| kind | bytes | allocations | change |
|---|---:|---:|---:|
| source | 1 128 → 1 128 | 2 → 2 |  |
| derived | 1 384 → 1 384 | 7 → 7 |  |
| rerun | 1 384 → 1 384 | 7 → 7 |  |
| effect | 1 400 → 1 400 | 8 → 8 |  |
| outputs | 1 664 → 1 664 | 11 → 11 |  |
| fields | 4 872 → 4 872 | 15 → 15 |  |
