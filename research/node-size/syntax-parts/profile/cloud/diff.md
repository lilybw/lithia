<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# branch against 526dc97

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
| source | 1.11 → 1.05 | 1.32 → 1.76 | 46 → 46 |
| derived | 3.01 → 2.21 | 10.90 → 9.19 | 72 → 72 |
| derived-4 | 4.23 → 3.36 | 24.00 → 19.07 | 107 → 107 |
| options | 3.34 → 2.50 | 12.71 → 10.57 | 65 → 65 |
| async | 4.39 → 3.19 | 17.90 → 13.89 | 66 → 66 |
| keyed | 4.11 → 3.07 | 18.06 → 14.02 | 92 → 92 |
| outputs | 8.36 → 6.67 | 27.20 → 22.25 | 220 → 220 |
| fields | 5.99 → 4.87 | 15.45 → 13.07 | 314 → 314 |
| source-host | 6.16 → 5.06 | 13.42 → 12.29 | 173 → 173 |

## Bytes

| type | bytes | padding | change |
|---|---:|---:|---:|
| Lifetime | 152 → 96 | 2 → 2 | -56 |
| Entry | 80 → 80 | 6 → 6 |  |
| Release | 120 → 120 | 0 → 0 |  |
| SubNodes | 48 → 48 | 0 → 0 |  |
| stamp record | 72 → 72 | 1 → 1 |  |
| SourceHandle<u64> | 48 → 48 | 0 → 0 |  |
| DerivedHandle<u64> | 48 → 48 | 0 → 0 |  |
| Accessor<u64> | 48 → 48 | 0 → 0 |  |
| Ref<u64> | 16 → 16 | 0 → 0 |  |
| HandleCount | 24 → 24 | 7 → 7 |  |
| ArcInner<Node<u64>> | 1 040 → — | 0 → — |  |
| Node<u64> | 1 024 → — | 0 → — |  |
| Header | 944 → — | 1 → — |  |
| Sched | 456 → — | 4 → — |  |
| HeaderRecord<HeaderParts<Async, NoInputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | — → 632 | — → 3 |  |
| HeaderRecord<HeaderParts<Sync, Inputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | — → 680 | — → 3 |  |
| HeaderRecord<HeaderParts<Sync, Inputs, Outputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | — → 680 | — → 3 |  |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, Keyed, PartAbsent, PartAbsent>> | — → 472 | — → 3 |  |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, NotKeyed, PartAbsent, PartAbsent>> | — → 392 | — → 3 |  |
| HeaderRecord<dyn HeaderTail> | — → 272 | — → 3 |  |
| SchedRecord<PartAbsent> | — → 112 | — → 0 |  |
| SchedRecord<PartPresent<RunSchedule>> | — → 312 | — → 0 |  |
| SchedRecord<dyn OptionalPart<RunSchedule>> | — → 112 | — → 0 |  |
| RunSchedule | — → 200 | — → 4 |  |
| AsyncBlock | — → 24 | — → 0 |  |
| CreatedInRun | — → 40 | — → 0 |  |
| CreatorState | — → 128 | — → 0 |  |

| kind | bytes | allocations | change |
|---|---:|---:|---:|
| source | 1 128 → 552 | 2 → 2 | -576 |
| derived | 1 384 → 1 120 | 7 → 7 | -264 |
| rerun | 1 384 → 1 120 | 7 → 7 | -264 |
| effect | 1 400 → 1 136 | 8 → 8 | -264 |
| outputs | 1 664 → 1 400 | 11 → 11 | -264 |
| fields | 4 872 → 2 880 | 15 → 15 | -1992 |
| keyed | 1 516 → 1 019 | 5.1 → 5.1 | -498 |
| created | 1 608 → 1 344 | 8 → 8 | -264 |
| async | 1 216 → 904 | 3 → 3 | -312 |
| writer | 1 480 → 1 216 | 9 → 9 | -264 |
