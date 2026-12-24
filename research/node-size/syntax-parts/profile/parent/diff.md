<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# parent against 526dc97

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
| source | 1.11 → 1.17 | 1.46 → 1.70 | 46 → 46 |
| derived | 3.11 → 2.40 | 10.77 → 10.60 | 72 → 72 |
| derived-4 | 4.24 → 3.71 | 24.53 → 19.14 | 107 → 107 |
| options | 3.50 → 2.63 | 13.42 → 11.49 | 65 → 65 |
| async | 4.53 → 3.33 | 17.87 → 13.55 | 66 → 66 |
| keyed | 4.24 → 3.22 | 17.84 → 14.09 | 92 → 92 |
| outputs | 8.03 → 7.39 | 23.58 → 21.47 | 220 → 220 |
| fields | 5.58 → 5.17 | 13.82 → 13.12 | 314 → 314 |
| source-host | 5.52 → 5.28 | 13.47 → 13.81 | 173 → 173 |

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
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 424 | — → 0 |  |
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 472 | — → 0 |  |
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>>> | — → 456 | — → 0 |  |
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartAbsent, PartPresent<RuntimeHandle>>> | — → 504 | — → 0 |  |
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 552 | — → 0 |  |
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>>> | — → 536 | — → 0 |  |
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>>> | — → 488 | — → 0 |  |
| ArcInner<Node<u64, ComparatorOnly<u64>>> | — → 408 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 672 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 720 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 688 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 736 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 728 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 776 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 744 | — → 0 |  |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 792 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 408 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 456 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>> | — → 440 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartAbsent, PartPresent<RuntimeHandle>> | — → 488 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 536 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>> | — → 520 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>> | — → 472 | — → 0 |  |
| Node<u64, ComparatorOnly<u64>> | — → 392 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 656 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 704 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 672 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 720 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 712 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 760 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 728 | — → 0 |  |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 776 | — → 0 |  |
| Typed<u64, ComparatorOnly<u64>> | — → 56 | — → 0 |  |
| Typed<u64, Mutex<BodyAndComparator<u64>>> | — → 80 | — → 0 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent>> | — → 336 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 352 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartAbsent>> | — → 384 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 400 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartAbsent, PartAbsent>> | — → 416 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartAbsent, PartPresent<RuntimeHandle>>> | — → 432 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>, PartAbsent>> | — → 464 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 480 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 576 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 624 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 592 | — → 3 |  |
| HeaderRecord<KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 640 | — → 3 |  |
| HeaderRecord<KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 632 | — → 3 |  |
| HeaderRecord<KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 680 | — → 3 |  |
| HeaderRecord<KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>>> | — → 648 | — → 3 |  |
| HeaderRecord<KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>>> | — → 696 | — → 3 |  |
| HeaderRecord<dyn HeaderTail> | — → 216 | — → 3 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent> | — → 120 | — → 0 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 136 | — → 0 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartAbsent> | — → 168 | — → 0 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 184 | — → 0 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartAbsent, PartAbsent> | — → 200 | — → 0 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartAbsent, PartPresent<RuntimeHandle>> | — → 216 | — → 0 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>, PartAbsent> | — → 248 | — → 0 |  |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 264 | — → 0 |  |
| KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 360 | — → 0 |  |
| KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 408 | — → 0 |  |
| KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 376 | — → 0 |  |
| KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 424 | — → 0 |  |
| KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 416 | — → 7 |  |
| KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 464 | — → 7 |  |
| KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartAbsent, PartPresent<RuntimeHandle>> | — → 432 | — → 7 |  |
| KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent, PartPresent<CreatedInRun>, PartPresent<RuntimeHandle>> | — → 480 | — → 7 |  |
| SchedRecord<PartAbsent> | — → 112 | — → 0 |  |
| SchedRecord<PartPresent<RunSchedule>> | — → 312 | — → 0 |  |
| SchedRecord<dyn OptionalPart<RunSchedule>> | — → 112 | — → 0 |  |
| ParentEdges | — → 72 | — → 0 |  |
| RunSchedule | — → 200 | — → 4 |  |
| AsyncBlock | — → 24 | — → 0 |  |
| CreatedInRun | — → 48 | — → 7 |  |
| KeyedIdentity | — → 80 | — → 7 |  |
| CreatorState | — → 128 | — → 0 |  |

| kind | bytes | allocations | change |
|---|---:|---:|---:|
| source | 1 128 → 496 | 2 → 2 | -632 |
| derived | 1 384 → 1 072 | 7 → 7 | -312 |
| rerun | 1 384 → 1 072 | 7 → 7 | -312 |
| effect | 1 400 → 1 088 | 8 → 8 | -312 |
| outputs | 1 664 → 1 352 | 11 → 11 | -312 |
| fields | 4 872 → 2 664 | 15 → 15 | -2208 |
| keyed | 1 516 → 1 031 | 5.1 → 5.1 | -485 |
| created | 1 608 → 1 344 | 8 → 8 | -264 |
| async | 1 216 → 848 | 3 → 3 | -368 |
| writer | 1 480 → 1 184 | 9 → 9 | -296 |
