<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# merged-1d20236 against 1d20236

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed separately, so a change in the machine's load between them falls on one alone.

| case |
|---|
| create |
| store-create |
| create-writer |
| hub-drop |
| mesh-create |

## Bytes

| type | bytes | padding | change |
|---|---:|---:|---:|
| Lifetime | 96 → 96 | 2 → 2 |  |
| Entry | 80 → 80 | 6 → 6 |  |
| Release | 120 → 136 | 0 → 0 | +16 |
| stamp record | 72 → 72 | 1 → 2 |  |
| SourceHandle<u64> | 48 → 48 | 0 → 0 |  |
| DerivedHandle<u64> | 48 → 48 | 0 → 0 |  |
| Accessor<u64> | 48 → 48 | 0 → 0 |  |
| Ref<u64> | 16 → 16 | 0 → 0 |  |
| HandleCount | 24 → 24 | 7 → 7 |  |
| HeaderRecord<HeaderParts<Async, NoInputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | 632 → 616 | 3 → 3 | -16 |
| HeaderRecord<HeaderParts<Sync, Inputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | 680 → 672 | 3 → 3 | -8 |
| HeaderRecord<HeaderParts<Sync, Inputs, Outputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | 680 → 696 | 3 → 3 | +16 |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, Keyed, PartAbsent, PartAbsent>> | 472 → 456 | 3 → 3 | -16 |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, NotKeyed, PartAbsent, PartAbsent>> | 392 → 384 | 3 → 3 | -8 |
| HeaderRecord<dyn HeaderTail> | 272 → 264 | 3 → 3 | -8 |
| SchedRecord<PartAbsent> | 112 → 112 | 0 → 0 |  |
| SchedRecord<PartPresent<RunSchedule>> | 312 → 312 | 0 → 0 |  |
| SchedRecord<dyn OptionalPart<RunSchedule>> | 112 → 112 | 0 → 0 |  |
| RunSchedule | 200 → 200 | 4 → 4 |  |
| AsyncBlock | 24 → 16 | 0 → 0 | -8 |
| CreatedInRun | 40 → 40 | 0 → 0 |  |
| CreatorState | 128 → 128 | 0 → 0 |  |
| SubNodes | 48 → — | 0 → — |  |

| kind | bytes | allocations | change |
|---|---:|---:|---:|
| source | 552 → 544 | 2 → 2 | -8 |
| derived | 1 120 → 1 072 | 7 → 6 | -48 |
| rerun | 1 120 → 1 072 | 7 → 6 | -48 |
| effect | 1 136 → 1 088 | 8 → 7 | -48 |
| outputs | 1 400 → 1 360 | 11 → 10 | -40 |
| fields | 2 880 → 2 768 | 15 → 13 | -112 |
| keyed | 1 023 → 1 006 | 5.1 → 5.1 | -17 |
| created | 1 344 → 1 296 | 8 → 7 | -48 |
| async | 904 → 888 | 3 → 3 | -16 |
| writer | 1 216 → 1 168 | 9 → 8 | -48 |
