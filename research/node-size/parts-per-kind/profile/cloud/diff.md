<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# parts-per-kind against d9373ff

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed separately, so a change in the machine's load between them falls on one alone.

| case |
|---|
| create |
| store-create |
| create-writer |
| hub-drop |
| mesh-create |

## Compiling node!

| form | check, ms | release build, ms | expands to, lines |
|---|---:|---:|---:|
| source | 1.46 → 1.56 | 1.83 → 2.20 | 46 → 46 |
| derived | 3.92 → 2.68 | 15.70 → 11.61 | 60 → 60 |
| derived-4 | 4.58 → 4.51 | 38.66 → 23.48 | 95 → 95 |
| options | 4.45 → 3.33 | 21.71 → 11.35 | 53 → 53 |
| async | 6.19 → 5.07 | 24.40 → 19.21 | 66 → 66 |
| generator | 5.89 → 4.64 | 33.43 → 25.38 | 65 → 65 |
| keyed | 5.38 → 3.70 | 27.16 → 18.33 | 80 → 80 |
| outputs | 11.51 → 8.33 | 38.24 → 32.38 | 205 → 205 |
| fields | 7.97 → 8.22 | 22.26 → 17.67 | 302 → 302 |
| source-host | 10.14 → 7.43 | 19.26 → 20.89 | 173 → 173 |

## Bytes

| type | bytes | padding | change |
|---|---:|---:|---:|
| Header | 944 → 32 | 1 → 0 | -912 |
| Lifetime | 152 → 96 | 2 → 2 | -56 |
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
| source | 1 128 → 552 | 2 → 2 | -576 |
| derived | 1 384 → 1 128 | 7 → 7 | -256 |
| rerun | 1 384 → 1 128 | 7 → 7 | -256 |
| effect | 1 400 → 1 144 | 8 → 8 | -256 |
| outputs | 1 664 → 1 408 | 11 → 11 | -256 |
| fields | 4 872 → 2 888 | 15 → 15 | -1984 |
| keyed | 1 515 → 1 068 | 5.1 → 7.1 | -447 |
| created | 1 608 → 1 400 | 8 → 9 | -208 |
| async | 1 216 → 912 | 3 → 3 | -304 |
| writer | 1 480 → 1 224 | 9 → 9 | -256 |
