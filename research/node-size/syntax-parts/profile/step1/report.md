<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: step1

Engine b66836c at b66836ca855c41f231247e0a19b5f33d1350d2ca, on vm (x86_64, Linux-6.18.44-fc-v5705-x86_64-with-glibc2.39), system allocator, 2026-12-24 00:39 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- Bytes each kind of node keeps allocated while it lives, and in how many allocations: source 552 in 2, derived 1 112 in 7, rerun 1 112 in 7, effect 1 128 in 8, outputs 1 392 in 11, fields 2 872 in 15, keyed 1 021 in 5, created 1 336 in 8, async 888 in 3, writer 1 224 in 9. Each kind's record, with its Arc's counts: ComparatorOnly<u64>  PartAbsent  PartAbsent  PartAbsent  PartAbsent  PartAbsent  PartPresent<KeyedIdentity> 544, ComparatorOnly<u64> 464, Mutex<BodyAndComparator<u64>>  PartAbsent  PartPresent<RunSchedule>  PartAbsent  PartAbsent  PartPresent<AsyncBlock> 712, Mutex<BodyAndComparator<u64>>  PartAbsent  PartPresent<RunSchedule>  PartAbsent  PartPresent<WriteTargets>  PartPresent<AsyncBlock> 728, Mutex<BodyAndComparator<u64>>  PartPresent<ParentEdges>  PartPresent<RunSchedule>  PartPresent<SlowRunHint>  PartPresent<WriteTargets> 784, Mutex<BodyAndComparator<u64>>  PartPresent<ParentEdges>  PartPresent<RunSchedule>  PartPresent<SlowRunHint> 768 bytes.

## Cases

| case | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|
| create |  |  |  |  |  |  |  |

## What a node is made of

Sizes as rustc lays the types out, padding included; the stamp record at its smallest size. The heap is what one node of each kind keeps allocated once settled, from DHAT, by the line that asked for it; a handle's own bytes are its type's size.

| type | what | bytes | alignment | padding | largest fields |
|---|---:|---:|---:|---:|---:|
| Lifetime: Sustainers | counts, support and disposal (Sustainers once renamed) | 96 | 8 | 2 | support 24, trial 16, writers 16, anchors 8 |
| Entry | one epoch's entry in the scheduling state | 80 | 8 | 6 | writers 24, waiting 16, newest 8, carry 8 |
| Release | a release one node hands another | 120 | 8 | 0 | children 40, writers 24, hold 16, from 8 |
| SubNodes: SubNodeRecord | the sub-node box: reads of parents' sub-nodes and outputs (Ports before 1.0.0-rc.4, SubNodeRecord since) | 48 | 8 | 0 | reads 32, outputs 16 |
| stamp record: Slots<[Atomic<Stamp>; 4]> | a plain node's stamp record, the smallest size | 72 | 8 | 1 | stamps 32, stabilized_error 16, watchers 16, stabilized_kind 4 |
| SourceHandle<u64> | a source node's handle (SourceNode before 1.0.0-rc.4) | 48 | 8 | 0 | node 48 |
| DerivedHandle<u64> | a derived node's handle (DerivedNode before 1.0.0-rc.4) | 48 | 8 | 0 | node 48 |
| Accessor<u64> | a read-only handle | 48 | 8 | 0 | node 48 |
| Ref<u64> | a value read | 16 | 8 | 0 | repr 16 |
| HandleCount | a handle's share of its node's count | 24 | 8 | 7 | lease 16, internal 1 |
| ArcInner<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>>> | one kind's allocation: its record and the Arc's counts | 544 | 8 | 0 | data 528, strong 8, weak 8 |
| ArcInner<Node<u64, ComparatorOnly<u64>>> | one kind's allocation: its record and the Arc's counts | 464 | 8 | 0 | data 448, strong 8, weak 8 |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>>> | one kind's allocation: its record and the Arc's counts | 712 | 8 | 0 | data 696, strong 8, weak 8 |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>>> | one kind's allocation: its record and the Arc's counts | 728 | 8 | 0 | data 712, strong 8, weak 8 |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>>> | one kind's allocation: its record and the Arc's counts | 784 | 8 | 0 | data 768, strong 8, weak 8 |
| ArcInner<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>>> | one kind's allocation: its record and the Arc's counts | 768 | 8 | 0 | data 752, strong 8, weak 8 |
| Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>> | one kind's node record | 528 | 8 | 0 | header 472, typed 56 |
| Node<u64, ComparatorOnly<u64>> | one kind's node record | 448 | 8 | 0 | header 392, typed 56 |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>> | one kind's node record | 696 | 8 | 0 | header 616, typed 80 |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>> | one kind's node record | 712 | 8 | 0 | header 632, typed 80 |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>> | one kind's node record | 768 | 8 | 0 | header 688, typed 80 |
| Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>> | one kind's node record | 752 | 8 | 0 | header 672, typed 80 |
| Typed<u64, ComparatorOnly<u64>> | one kind's value and code | 56 | 8 | 0 | code 32, value 24 |
| Typed<u64, Mutex<BodyAndComparator<u64>>> | one kind's value and code | 80 | 8 | 0 | code 56, value 24 |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 392 | 8 | 2 | parts 120, lifetime 96, created 40, runtime 16 |
| HeaderRecord<KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 472 | 8 | 2 | parts 200, lifetime 96, created 40, runtime 16 |
| HeaderRecord<KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 616 | 8 | 2 | parts 344, lifetime 96, created 40, runtime 16 |
| HeaderRecord<KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 632 | 8 | 2 | parts 360, lifetime 96, created 40, runtime 16 |
| HeaderRecord<KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 672 | 8 | 2 | parts 400, lifetime 96, created 40, runtime 16 |
| HeaderRecord<KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 688 | 8 | 2 | parts 416, lifetime 96, created 40, runtime 16 |
| HeaderRecord<dyn HeaderTail> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 272 | 8 | 2 | lifetime 96, created 40, runtime 16, stamps 16 |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent> | the parts that end one kind's header, its scheduling lock last | 120 | 8 | 0 | sched 120, parents 0, fast_path_hint 0, writes 0 |
| KindTail<PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>> | the parts that end one kind's header, its scheduling lock last | 200 | 8 | 0 | sched 120, keyed 80, parents 0, fast_path_hint 0 |
| KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent> | the parts that end one kind's header, its scheduling lock last | 344 | 8 | 0 | sched 320, block 24, parents 0, fast_path_hint 0 |
| KindTail<PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartPresent<WriteTargets>, PartPresent<AsyncBlock>, PartAbsent> | the parts that end one kind's header, its scheduling lock last | 360 | 8 | 0 | sched 320, block 24, writes 16, parents 0 |
| KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent> | the parts that end one kind's header, its scheduling lock last | 400 | 8 | 7 | sched 320, parents 72, fast_path_hint 1, writes 0 |
| KindTail<PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent> | the parts that end one kind's header, its scheduling lock last | 416 | 8 | 7 | sched 320, parents 72, writes 16, fast_path_hint 1 |
| SchedRecord<PartAbsent> | scheduling state under the lock, and one kind's run part | 112 | 8 | 0 | subscribers 80, creations 8, waves 8, claim 8 |
| SchedRecord<PartPresent<RunSchedule>> | scheduling state under the lock, and one kind's run part | 312 | 8 | 0 | run_part 200, subscribers 80, creations 8, waves 8 |
| SchedRecord<dyn OptionalPart<RunSchedule>> | scheduling state under the lock, and one kind's run part | 112 | 8 | 0 | subscribers 80, creations 8, waves 8, claim 8 |
| ParentEdges | a part: the parents, their ids and the chain root | 72 | 8 | 0 | parents 32, chain_root 24, parent_ids 16 |
| RunSchedule | a part: the run state under the scheduling lock | 200 | 8 | 4 | run 80, handover 56, entries 24, rate 24 |
| AsyncBlock | a part: an async source block's run id and lease | 24 | 8 | 0 | lease 16, block_run 8 |
| CreatedInRun | a part: a node created in a run, its creator, lineage and holder | 40 | 8 | 0 | held_by 24, creator 8, lineage 8 |
| KeyedIdentity | a part: a keyed node's key, inputs and value type | 80 | 8 | 7 | inputs 32, key 24, value_type 16, reads_given 1 |
| CreatorState | a part: a creator's generations, under its scheduling lock | 128 | 8 | 0 | generation 24, gated 24, suppress_in 24, keyed 24 |

| kind | what | bytes | allocations | largest allocations |
|---|---:|---:|---:|---:|
| source | a source node of a u64, its handle kept | 552 | 2 | new<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 464; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| derived | a derived node of one parent, run once, its handle kept | 1 112 | 7 | new<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 768; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| rerun | a derived node of one parent, run again by a write to it, its handle kept | 1 112 | 7 | new<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 768; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| effect | an effect of one parent, run once and held by support | 1 128 | 8 | new<Node<(), Mutex<BodyAndComparator<()>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 768; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#13}> (sync.rs:427) 64 |
| outputs | a derived host-node with two outputs it emits, run once, kept | 1 392 | 11 | new<Node<(), Mutex<BodyAndComparator<()>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 768; new<OutputCell<u64>> (sync.rs:427) 192; new<Slots<[Atomic<Stamp>; 8]>> (sync.rs:427) 120; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| fields | a sub-graph of two source fields and a derived one, run once, kept | 2 872 | 15 | new<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 928; new<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 768; new<Node<(), ComparatorOnly<()>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 464; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 352 |
| keyed | a keyed source created in a run, kept by its creator | 1 021 | 5.1 | new<Node<u64, ComparatorOnly<u64>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartPresent<KeyedIdentity>>> (sync.rs:427) 544; new<Lineage> (sync.rs:427) 168; <KeyedSet>::insert (keyed.rs:150) 115; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| created | a derived node of one parent created in a run, run once, kept by its creator | 1 336 | 8 | new<Node<u64, Mutex<BodyAndComparator<u64>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartAbsent, PartAbsent, PartAbsent>> (sync.rs:427) 768; new<Lineage> (sync.rs:427) 168; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| async | an async source block that has finished, its handle kept | 888 | 3 | new<Node<u64, Mutex<BodyAndComparator<u64>>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>, PartAbsent>> (sync.rs:427) 712; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| writer | an effect of one parent whose body writes a source, run once, held by support | 1 224 | 9 | new<Node<(), Mutex<BodyAndComparator<()>>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, PartPresent<WriteTargets>, PartAbsent, PartAbsent>> (sync.rs:427) 784; new<{async_block#0}::{async_block#0}::{closure_env#8}> (sync.rs:427) 112; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
