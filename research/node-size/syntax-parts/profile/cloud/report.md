<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: branch

Engine 25ddc3e at 25ddc3e5befdc7718ba8d5bb73e3951f5208274f, on vm (x86_64, Linux-6.18.44-fc-v5705-x86_64-with-glibc2.39), system allocator, 2026-12-24 01:14 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- node! takes 1.05–6.67 ms to check an invocation; outputs costs most, its largest share in expand (2.54 ms).
- Bytes each kind of node keeps allocated while it lives, and in how many allocations: source 552 in 2, derived 1 120 in 7, rerun 1 120 in 7, effect 1 136 in 8, outputs 1 400 in 11, fields 2 880 in 15, keyed 1 019 in 5, created 1 344 in 8, async 904 in 3, writer 1 216 in 9.

## Cases

| case | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|
| create |  |  |  |  |  |  |  |
| store-create |  |  |  |  |  |  |  |
| create-writer |  |  |  |  |  |  |  |
| hub-drop |  |  |  |  |  |  |  |
| mesh-create |  |  |  |  |  |  |  |

## Compiling node!

Per invocation, from a crate of many copies of each form against one without.

![Milliseconds to check one node! invocation](charts/compile.svg)

| form | check, ms | expand | type check | borrow check | release build, ms | expands to, lines | bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| source: a source node of a value | 1.05 | 0.42 | 0.34 | 0.16 | 1.76 | 46 | 1 845 |
| derived: a derived node of one parent | 2.21 | 0.97 | 0.57 | 0.42 | 9.19 | 72 | 2 822 |
| derived-4: a derived node of four parents | 3.36 | 1.64 | 0.77 | 0.60 | 19.07 | 107 | 4 450 |
| options: a derived node with `equals` | 2.50 | 1.20 | 0.64 | 0.46 | 10.57 | 65 | 2 612 |
| async: an async derived node | 3.19 | 1.37 | 0.69 | 0.87 | 13.89 | 66 | 2 639 |
| keyed: a keyed node made in a body | 3.07 | 1.35 | 0.80 | 0.59 | 14.02 | 92 | 4 002 |
| outputs: a derived node with two outputs it emits | 6.67 | 2.54 | 1.92 | 1.33 | 22.25 | 220 | 10 515 |
| fields: two source fields and a derived one | 4.87 | 1.86 | 1.48 | 0.85 | 13.07 | 314 | 13 365 |
| source-host: a source node with two outputs | 5.06 | 1.82 | 1.49 | 1.05 | 12.29 | 173 | 8 038 |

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
| HeaderRecord<HeaderParts<Async, NoInputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 632 | 8 | 3 | parts 360, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, Inputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 680 | 8 | 3 | parts 408, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, Inputs, Outputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 680 | 8 | 3 | parts 408, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, Keyed, PartAbsent, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 472 | 8 | 3 | parts 200, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, NotKeyed, PartAbsent, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 392 | 8 | 3 | parts 120, lifetime 96, created 40, runtime 16 |
| HeaderRecord<dyn HeaderTail> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 272 | 8 | 3 | lifetime 96, created 40, runtime 16, stamps 16 |
| SchedRecord<PartAbsent> | scheduling state under the lock, and one kind's run part | 112 | 8 | 0 | subscribers 80, creations 8, waves 8, claim 8 |
| SchedRecord<PartPresent<RunSchedule>> | scheduling state under the lock, and one kind's run part | 312 | 8 | 0 | run_part 200, subscribers 80, creations 8, waves 8 |
| SchedRecord<dyn OptionalPart<RunSchedule>> | scheduling state under the lock, and one kind's run part | 112 | 8 | 0 | subscribers 80, creations 8, waves 8, claim 8 |
| RunSchedule | a part: the run state under the scheduling lock | 200 | 8 | 4 | run 80, handover 56, entries 24, rate 24 |
| AsyncBlock | a part: an async source block's run id and lease | 24 | 8 | 0 | lease 16, block_run 8 |
| CreatedInRun | a part: a node created in a run, its creator, lineage and holder | 40 | 8 | 0 | held_by 24, creator 8, lineage 8 |
| CreatorState | a part: a creator's generations, under its scheduling lock | 128 | 8 | 0 | generation 24, gated 24, suppress_in 24, keyed 24 |

| kind | what | bytes | allocations | largest allocations |
|---|---:|---:|---:|---:|
| source | a source node of a u64, its handle kept | 552 | 2 | new<Node<Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>> (sync.rs:427) 464; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| derived | a derived node of one parent, run once, its handle kept | 1 120 | 7 | new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 776; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| rerun | a derived node of one parent, run again by a write to it, its handle kept | 1 120 | 7 | new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 776; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| effect | an effect of one parent, run once and held by support | 1 136 | 8 | new<Node<Sync, Inputs, NoOutputs, Body<()>, NotKeyed>> (sync.rs:427) 776; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#13}> (sync.rs:427) 64 |
| outputs | a derived host-node with two outputs it emits, run once, kept | 1 400 | 11 | new<Node<Sync, Inputs, Outputs, Body<()>, NotKeyed>> (sync.rs:427) 776; new<OutputCell<u64>> (sync.rs:427) 192; new<Slots<[Atomic<Stamp>; 8]>> (sync.rs:427) 120; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| fields | a sub-graph of two source fields and a derived one, run once, kept | 2 880 | 15 | new<Node<Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>> (sync.rs:427) 928; new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 776; new<Node<Sync, NoInputs, NoOutputs, NoBody<()>, NotKeyed>> (sync.rs:427) 464; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 352 |
| keyed | a keyed source created in a run, kept by its creator | 1 019 | 5.1 | new<Node<Sync, NoInputs, NoOutputs, NoBody<u64>, Keyed>> (sync.rs:427) 544; new<Lineage> (sync.rs:427) 168; <KeyedSet>::insert (keyed.rs:150) 113; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| created | a derived node of one parent created in a run, run once, kept by its creator | 1 344 | 8 | new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 776; new<Lineage> (sync.rs:427) 168; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| async | an async source block that has finished, its handle kept | 904 | 3 | new<Node<Async, NoInputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 728; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| writer | an effect of one parent whose body writes a source, run once, held by support | 1 216 | 9 | new<Node<Sync, Inputs, NoOutputs, Body<()>, NotKeyed>> (sync.rs:427) 776; new<{async_block#0}::{async_block#0}::{closure_env#8}> (sync.rs:427) 112; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
