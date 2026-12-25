<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# flat-record against 57244f3

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed separately, so a change in the machine's load between them falls on one alone.

| case |
|---|
| create |

## Compiling node!

| form | check, ms | release build, ms | expands to, lines |
|---|---:|---:|---:|
| source | 1.50 → 1.47 | 2.03 → 3.30 | 46 → 46 |
| derived | 3.73 → 3.43 | 12.56 → 15.46 | 72 → 72 |
| derived-4 | 5.31 → 4.09 | 23.01 → 30.65 | 108 → 108 |
| options | 3.63 → 3.60 | 14.68 → 15.41 | 65 → 65 |
| async | 5.17 → 4.83 | 20.28 → 21.17 | 66 → 66 |
| keyed | 4.67 → 4.31 | 23.77 → 22.35 | 93 → 93 |
| outputs | 10.16 → 9.45 | 33.79 → 31.12 | 222 → 222 |
| fields | 7.26 → 7.20 | 19.42 → 18.99 | 314 → 314 |
| source-host | 7.21 → 5.66 | 17.44 → 16.72 | 173 → 173 |

## Bytes

| type | bytes | padding | change |
|---|---:|---:|---:|
| Sched | 120 → 120 | 0 → 0 |  |
| Lifetime | 96 → 136 | 2 → 1 | +40 |
| Diagnostics | 2 → 2 | 0 → 0 |  |
| Entry | 80 → 80 | 6 → 6 |  |
| Release | 136 → 136 | 0 → 0 |  |
| stamp record | 72 → 72 | 2 → 2 |  |
| SourceHandle<u64> | 48 → 48 | 0 → 0 |  |
| DerivedHandle<u64> | 48 → 48 | 0 → 0 |  |
| Accessor<u64> | 48 → 48 | 0 → 0 |  |
| Ref<u64> | 16 → 16 | 0 → 0 |  |
| HandleCount | 24 → 24 | 7 → 7 |  |
| ParentEdges | 72 → 72 | 0 → 0 |  |
| RunSchedule | 200 → 200 | 4 → 4 |  |
| NamedOutputs | 24 → 24 | 0 → 0 |  |
| BodyAndValue<()> | 80 → 80 | 0 → 0 |  |
| BodyAndValue<u64> | 80 → 80 | 0 → 0 |  |
| AsyncBlock | 16 → 16 | 0 → 0 |  |
| CreatedInRun | 40 → 40 | 0 → 0 |  |
| KeyedIdentity | 72 → 72 | 0 → 0 |  |
| CreatorState | 144 → 144 | 0 → 0 |  |
| HeaderRecord<HeaderParts<Async, NoInputs, NoOutputs, BodyAndValue<u64>, NotKeyed>> | 504 → — | 3 → — |  |
| HeaderRecord<HeaderParts<Sync, InputEdges, NamedOutputs, BodyAndValue<()>, NotKeyed>> | 584 → — | 3 → — |  |
| HeaderRecord<HeaderParts<Sync, InputEdges, NoOutputs, BodyAndValue<()>, NotKeyed>> | 560 → — | 3 → — |  |
| HeaderRecord<HeaderParts<Sync, InputEdges, NoOutputs, BodyAndValue<u64>, NotKeyed>> | 560 → — | 3 → — |  |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, NoBody<()>, NotKeyed>> | 448 → — | 3 → — |  |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, NoBody<u64>, KeyAndCapturedInputs>> | 520 → — | 3 → — |  |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>> | 448 → — | 3 → — |  |
| HeaderRecord<dyn AnyNode> | 392 → — | 3 → — |  |
| HeaderRecord<dyn TypedNode<()>> | 392 → — | 3 → — |  |
| HeaderRecord<dyn TypedNode<Option<Arc<Failure>>>> | 392 → — | 3 → — |  |
| HeaderRecord<dyn TypedNode<State>> | 392 → — | 3 → — |  |
| HeaderRecord<dyn TypedNode<u64>> | 392 → — | 3 → — |  |
| Identity | — → 56 | — → 5 |  |
| VisibleState | — → 64 | — → 3 |  |
| Scheduling | — → 144 | — → 6 |  |
| Node<Async, NoInputs, NoOutputs, BodyAndValue<u64>, NotKeyed> | — → 520 | — → 6 |  |
| Node<Sync, InputEdges, NamedOutputs, BodyAndValue<()>, NotKeyed> | — → 600 | — → 6 |  |
| Node<Sync, InputEdges, NoOutputs, BodyAndValue<()>, NotKeyed> | — → 576 | — → 6 |  |
| Node<Sync, InputEdges, NoOutputs, BodyAndValue<u64>, NotKeyed> | — → 576 | — → 6 |  |
| Node<Sync, NoInputs, NoOutputs, NoBody<()>, NotKeyed> | — → 464 | — → 6 |  |
| Node<Sync, NoInputs, NoOutputs, NoBody<Option<Arc<Failure>>>, NotKeyed> | — → 464 | — → 6 |  |
| Node<Sync, NoInputs, NoOutputs, NoBody<State>, NotKeyed> | — → 464 | — → 6 |  |
| Node<Sync, NoInputs, NoOutputs, NoBody<u64>, KeyAndCapturedInputs> | — → 536 | — → 6 |  |
| Node<Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed> | — → 464 | — → 6 |  |

| kind | bytes | allocations | change |
|---|---:|---:|---:|
| source | 552 → 568 | 2 → 2 | +16 |
| derived | 1 080 → 1 096 | 7 → 7 | +16 |
| rerun | 1 080 → 1 096 | 7 → 7 | +16 |
| effect | 1 096 → 1 112 | 8 → 8 | +16 |
| outputs | 1 368 → 1 384 | 11 → 11 | +16 |
| fields | 2 800 → 2 864 | 14 → 14 | +64 |
| keyed | 1 014 → 1 030 | 5.1 → 5.1 | +15 |
| created | 1 304 → 1 320 | 8 → 8 | +16 |
| async | 896 → 912 | 4 → 4 | +16 |
| writer | 1 176 → 1 192 | 9 → 9 | +16 |
