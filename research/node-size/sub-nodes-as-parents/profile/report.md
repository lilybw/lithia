<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: subnodes

Engine 67dd371 at 67dd37182a9acdebc14ba93bf38f859430206c96, on vm (x86_64, Linux-6.18.44-fc-v5705-x86_64-with-glibc2.39), system allocator, 2026-12-24 15:20 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- node! takes 1.60–13.33 ms to check an invocation; outputs costs most, its largest share in expand (4.67 ms).
- Bytes each kind of node keeps allocated while it lives, and in how many allocations: source 544 in 2, derived 1 072 in 6, rerun 1 072 in 6, effect 1 088 in 7, outputs 1 360 in 10, fields 2 768 in 13, keyed 1 007 in 5, created 1 296 in 7, async 896 in 3, writer 1 168 in 8.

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
| source: a source node of a value | 1.60 | 0.64 | 0.46 | 0.19 | 3.06 | 46 | 1 845 |
| derived: a derived node of one parent | 2.72 | 1.18 | 0.73 | 0.52 | 12.83 | 72 | 2 822 |
| derived-4: a derived node of four parents | 6.02 | 2.44 | 1.55 | 1.11 | 35.15 | 107 | 4 450 |
| options: a derived node with `equals` | 3.11 | 1.46 | 0.81 | 0.52 | 18.34 | 65 | 2 612 |
| async: an async derived node | 5.08 | 2.34 | 1.00 | 1.15 | 24.35 | 66 | 2 639 |
| keyed: a keyed node made in a body | 4.58 | 1.90 | 1.17 | 0.86 | 24.32 | 92 | 4 002 |
| outputs: a derived node with two outputs it emits | 13.33 | 4.67 | 4.22 | 2.37 | 35.27 | 222 | 10 675 |
| fields: two source fields and a derived one | 8.05 | 3.05 | 2.15 | 1.47 | 24.09 | 314 | 13 365 |
| source-host: a source node with two outputs | 7.59 | 2.02 | 2.72 | 1.50 | 23.87 | 173 | 8 089 |

## What a node is made of

Sizes as rustc lays the types out, padding included; the stamp record at its smallest size. The heap is what one node of each kind keeps allocated once settled, from DHAT, by the line that asked for it; a handle's own bytes are its type's size.

| type | what | bytes | alignment | padding | largest fields |
|---|---:|---:|---:|---:|---:|
| Lifetime: Sustainers | counts, support and disposal (Sustainers once renamed) | 96 | 8 | 2 | support 24, trial 16, writers 16, anchors 8 |
| Entry | one epoch's entry in the scheduling state | 80 | 8 | 6 | writers 24, waiting 16, newest 8, carry 8 |
| Release | a release one node hands another | 128 | 8 | 0 | readers 56, writers 24, from 16, epoch 8 |
| stamp record: Slots<[Atomic<Stamp>; 4]> | a plain node's stamp record, the smallest size | 72 | 8 | 2 | stamps 32, stabilized_error 16, watchers 16, stabilized_kind 4 |
| SourceHandle<u64> | a source node's handle (SourceNode before 1.0.0-rc.4) | 48 | 8 | 0 | node 48 |
| DerivedHandle<u64> | a derived node's handle (DerivedNode before 1.0.0-rc.4) | 48 | 8 | 0 | node 48 |
| Accessor<u64> | a read-only handle | 48 | 8 | 0 | node 48 |
| Ref<u64> | a value read | 16 | 8 | 0 | repr 16 |
| HandleCount | a handle's share of its node's count | 24 | 8 | 7 | lease 16, internal 1 |
| HeaderRecord<HeaderParts<Async, NoInputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 624 | 8 | 3 | parts 360, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, Inputs, NoOutputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 672 | 8 | 3 | parts 408, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, Inputs, Outputs, NotKeyed, PartPresent<WriteTargets>, PartPresent<RunSchedule>>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 696 | 8 | 3 | parts 432, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, Keyed, PartAbsent, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 456 | 8 | 3 | parts 192, lifetime 96, created 40, runtime 16 |
| HeaderRecord<HeaderParts<Sync, NoInputs, NoOutputs, NotKeyed, PartAbsent, PartAbsent>> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 384 | 8 | 3 | parts 120, lifetime 96, created 40, runtime 16 |
| HeaderRecord<dyn HeaderTail> | a header: the core every node has, and one kind's tail (none for dyn HeaderTail) | 264 | 8 | 3 | lifetime 96, created 40, runtime 16, stamps 16 |
| SchedRecord<PartAbsent> | scheduling state under the lock, and one kind's run part | 112 | 8 | 0 | subscribers 80, creations 8, waves 8, claim 8 |
| SchedRecord<PartPresent<RunSchedule>> | scheduling state under the lock, and one kind's run part | 312 | 8 | 0 | run_part 200, subscribers 80, creations 8, waves 8 |
| SchedRecord<dyn OptionalPart<RunSchedule>> | scheduling state under the lock, and one kind's run part | 112 | 8 | 0 | subscribers 80, creations 8, waves 8, claim 8 |
| RunSchedule | a part: the run state under the scheduling lock | 200 | 8 | 4 | run 80, handover 56, entries 24, rate 24 |
| AsyncBlock | a part: an async source block's run id and lease | 24 | 8 | 0 | lease 16, block_run 8 |
| CreatedInRun | a part: a node created in a run, its creator, lineage and holder | 40 | 8 | 0 | held_by 24, creator 8, lineage 8 |
| CreatorState | a part: a creator's generations, under its scheduling lock | 128 | 8 | 0 | generation 24, gated 24, suppress_in 24, keyed 24 |

| kind | what | bytes | allocations | largest allocations |
|---|---:|---:|---:|---:|
| source | a source node of a u64, its handle kept | 544 | 2 | new<Node<Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>> (sync.rs:427) 456; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| derived | a derived node of one parent, run once, its handle kept | 1 072 | 6 | new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 768; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:46) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| rerun | a derived node of one parent, run again by a write to it, its handle kept | 1 072 | 6 | new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 768; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:46) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| effect | an effect of one parent, run once and held by support | 1 088 | 7 | new<Node<Sync, Inputs, NoOutputs, Body<()>, NotKeyed>> (sync.rs:427) 768; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:46) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; new<{async_block#0}::{async_block#0}::{closure_env#13}> (sync.rs:427) 64 |
| outputs | a derived host-node with two outputs it emits, run once, kept | 1 360 | 10 | new<Node<Sync, Inputs, Outputs, Body<()>, NotKeyed>> (sync.rs:427) 792; new<OutputCell<u64>> (sync.rs:427) 208; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:46) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| fields | a sub-graph of two source fields and a derived one, run once, kept | 2 768 | 13 | new<Node<Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>> (sync.rs:427) 912; new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 768; new<Node<Sync, NoInputs, NoOutputs, NoBody<()>, NotKeyed>> (sync.rs:427) 456; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 352 |
| keyed | a keyed source created in a run, kept by its creator | 1 007 | 5.1 | new<Node<Sync, NoInputs, NoOutputs, NoBody<u64>, Keyed>> (sync.rs:427) 528; new<Lineage> (sync.rs:427) 168; <KeyedSet>::insert (keyed.rs:149) 117; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| created | a derived node of one parent created in a run, run once, kept by its creator | 1 296 | 7 | new<Node<Sync, Inputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 768; new<Lineage> (sync.rs:427) 168; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:46) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| async | an async source block that has finished, its handle kept | 896 | 3 | new<Node<Async, NoInputs, NoOutputs, Body<u64>, NotKeyed>> (sync.rs:427) 720; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:46) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| writer | an effect of one parent whose body writes a source, run once, held by support | 1 168 | 8 | new<Node<Sync, Inputs, NoOutputs, Body<()>, NotKeyed>> (sync.rs:427) 768; new<{async_block#0}::{async_block#0}::{closure_env#8}> (sync.rs:427) 112; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:46) 88; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
