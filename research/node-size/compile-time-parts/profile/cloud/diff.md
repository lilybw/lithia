<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# compile-time-parts against 4358f34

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
| source | 1.18 → 1.08 | 1.67 → 1.60 | 46 → 46 |
| derived | 2.26 → 2.23 | 8.06 → 9.59 | 72 → 72 |
| derived-4 | 3.41 → 3.50 | 16.22 → 18.13 | 107 → 107 |
| options | 2.49 → 2.60 | 10.15 → 11.28 | 65 → 65 |
| async | 3.21 → 3.27 | 12.23 → 13.57 | 66 → 66 |
| generator | 3.07 → 3.19 | 15.80 → 16.09 | 65 → 65 |
| keyed | 3.09 → 3.22 | 13.65 → 13.45 | 92 → 92 |
| outputs | 6.65 → 6.95 | 20.14 → 20.68 | 220 → 220 |
| fields | 4.81 → 5.04 | 12.03 → 12.96 | 314 → 314 |
| source-host | 5.09 → 5.17 | 12.91 → 13.12 | 173 → 173 |

## Bytes

| type | bytes | padding | change |
|---|---:|---:|---:|
| Lifetime | 96 → 96 | 2 → 2 |  |
| Entry | 80 → 80 | 6 → 6 |  |
| Release | 120 → 120 | 0 → 0 |  |
| SubNodes | 48 → 48 | 0 → 0 |  |
| stamp record | 72 → 72 | 1 → 1 |  |
| SourceNode<u64> | 48 → 48 | 0 → 0 |  |
| DerivedNode<u64> | 48 → 48 | 0 → 0 |  |
| Accessor<u64> | 48 → 48 | 0 → 0 |  |
| Ref<u64> | 16 → 16 | 0 → 0 |  |
| HandleCount | 24 → 24 | 7 → 7 |  |
| Typed<u64, ComparatorOnly<u64>> | 56 → 56 | 0 → 0 |  |
| Typed<u64, Mutex<BodyAndComparator<u64>>> | 80 → 80 | 0 → 0 |  |
| HeaderRecord<dyn HeaderTail> | 248 → 216 | 3 → 3 | -32 |
| SchedRecord<PartAbsent> | 136 → 112 | 0 → 0 | -24 |
| SchedRecord<PartPresent<RunSchedule>> | 336 → 312 | 0 → 0 | -24 |
| SchedRecord<dyn OptionalPart<RunSchedule>> | 136 → 112 | 0 → 0 | -24 |
| ParentEdges | 72 → 72 | 0 → 0 |  |
| RunSchedule | 200 → 200 | 4 → 4 |  |
| AsyncBlock | 24 → 24 | 0 → 0 |  |
| CreatedInRun | 48 → 48 | 7 → 7 |  |
| KeyedIdentity | 80 → 80 | 7 → 7 |  |
| CreatorState | 128 → 128 | 0 → 0 |  |
| ArcInner<Node<u64, AsyncSourceParts>> | 736 → — | 0 → — |  |
| ArcInner<Node<u64, DerivedParts>> | 784 → — | 0 → — |  |
| ArcInner<Node<u64, PlainSourceParts>> | 464 → — | 0 → — |  |
| Node<u64, AsyncSourceParts> | 720 → — | 0 → — |  |
| Node<u64, DerivedParts> | 768 → — | 0 → — |  |
| Node<u64, PlainSourceParts> | 448 → — | 0 → — |  |
| HeaderRecord<KindTail<AsyncSourceParts>> | 640 → — | 3 → — |  |
| HeaderRecord<KindTail<DerivedParts>> | 688 → — | 3 → — |  |
| HeaderRecord<KindTail<PlainSourceParts>> | 392 → — | 3 → — |  |
| KindTail<AsyncSourceParts> | 392 → — | 0 → — |  |
| KindTail<DerivedParts> | 440 → — | 0 → — |  |
| KindTail<PlainSourceParts> | 144 → — | 0 → — |  |
| BodyState | 24 → — | 6 → — |  |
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

| kind | bytes | allocations | change |
|---|---:|---:|---:|
| source | 552 → 496 | 2 → 2 | -56 |
| derived | 1 128 → 1 072 | 7 → 7 | -56 |
| rerun | 1 128 → 1 072 | 7 → 7 | -56 |
| effect | 1 144 → 1 088 | 8 → 8 | -56 |
| outputs | 1 408 → 1 352 | 11 → 11 | -56 |
| fields | 2 888 → 2 664 | 15 → 15 | -224 |
| keyed | 1 068 → 1 028 | 7.1 → 5.1 | -40 |
| created | 1 400 → 1 344 | 9 → 8 | -56 |
| async | 912 → 848 | 3 → 3 | -64 |
| writer | 1 224 → 1 184 | 9 → 9 | -40 |
