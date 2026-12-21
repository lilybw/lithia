<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: parts-per-kind

Engine rc4/research/node-size/parts-per-kind at d5ca4732fa5071d548d3aece7c5f3e33147b2bcf, on cloud (x86_64, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39), system allocator, 2026-12-21 13:45 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- node! takes 1.56–8.33 ms to check an invocation; outputs costs most, its largest share in expand (2.87 ms).
- Bytes each kind of node keeps allocated while it lives, and in how many allocations: source 552 in 2, derived 1 128 in 7, rerun 1 128 in 7, effect 1 144 in 8, outputs 1 408 in 11, fields 2 888 in 15, keyed 1 068 in 7, created 1 400 in 9, async 912 in 3, writer 1 224 in 9.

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
| source: a source node of a value | 1.56 | 0.53 | 0.51 | 0.26 | 2.20 | 46 | 1 845 |
| derived: a derived node of one parent | 2.68 | 1.26 | 0.50 | 0.53 | 11.61 | 60 | 2 291 |
| derived-4: a derived node of four parents | 4.51 | 2.00 | 1.02 | 0.82 | 23.48 | 95 | 3 847 |
| options: a derived node with `equals` | 3.33 | 1.75 | 0.57 | 0.56 | 11.35 | 53 | 2 109 |
| async: an async derived node | 5.07 | 1.91 | 1.18 | 1.36 | 19.21 | 66 | 2 639 |
| generator: a generator | 4.64 | 1.50 | 1.08 | 1.42 | 25.38 | 65 | 2 610 |
| keyed: a keyed node made in a body | 3.70 | 1.71 | 0.80 | 0.63 | 18.33 | 80 | 3 413 |
| outputs: a derived node with two outputs it emits | 8.33 | 2.87 | 2.06 | 1.82 | 32.38 | 205 | 9 661 |
| fields: two source fields and a derived one | 8.22 | 2.93 | 2.35 | 1.41 | 17.67 | 302 | 12 810 |
| source-host: a source node with two outputs | 7.43 | 2.27 | 2.19 | 1.43 | 20.89 | 173 | 8 038 |

## What a node is made of

Sizes as rustc lays the types out, padding included; the stamp record at its smallest size. The heap is what one node of each kind keeps allocated once settled, from DHAT, by the line that asked for it; a handle's own bytes are its type's size.

| type | what | bytes | alignment | padding | largest fields |
|---|---:|---:|---:|---:|---:|
| Header | the record's header | 32 | 8 | 0 | state 8, queue_next 8, vtable 8, owner_id 8 |
| Lifetime: Sustainers | counts, support and disposal (Sustainers once renamed) | 96 | 8 | 2 | support 24, trial 16, writers 16, anchors 8 |
| Entry | one epoch's entry in the scheduling state | 80 | 8 | 6 | writers 24, waiting 16, newest 8, carry 8 |
| Release | a release one node hands another | 120 | 8 | 0 | children 40, writers 24, hold 16, from 8 |
| SubNodes: SubNodeRecord | the sub-node box: reads of parents' sub-nodes and outputs (Ports before 1.0.0-rc.4, SubNodeRecord since) | 48 | 8 | 0 | reads 32, outputs 16 |
| stamp record: Slots<[Atomic<Stamp>; 4]> | a plain node's stamp record, the smallest size | 72 | 8 | 1 | stamps 32, stabilized_error 16, watchers 16, stabilized_kind 4 |
| SourceNode<u64> | a source node's handle | 48 | 8 | 0 | node 48 |
| DerivedNode<u64> | a derived node's handle | 48 | 8 | 0 | node 48 |
| Accessor<u64> | a read-only handle | 48 | 8 | 0 | node 48 |
| Ref<u64> | a value read | 16 | 8 | 0 | repr 16 |
| HandleCount | a handle's share of its node's count | 24 | 8 | 7 | lease 16, internal 1 |

| kind | what | bytes | allocations | largest allocations |
|---|---:|---:|---:|---:|
| source | a source node of a u64, its handle kept | 552 | 2 | new<Node<u64, PlainSourceParts>> (sync.rs:427) 464; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| derived | a derived node of one parent, run once, its handle kept | 1 128 | 7 | new<Node<u64, DerivedParts>> (sync.rs:427) 784; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| rerun | a derived node of one parent, run again by a write to it, its handle kept | 1 128 | 7 | new<Node<u64, DerivedParts>> (sync.rs:427) 784; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| effect | an effect of one parent, run once and held by support | 1 144 | 8 | new<Node<(), DerivedParts>> (sync.rs:427) 784; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#13}> (sync.rs:427) 64 |
| outputs | a derived host-node with two outputs it emits, run once, kept | 1 408 | 11 | new<Node<(), DerivedParts>> (sync.rs:427) 784; new<OutputCell<u64>> (sync.rs:427) 192; new<Slots<[Atomic<Stamp>; 8]>> (sync.rs:427) 120; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| fields | a sub-graph of two source fields and a derived one, run once, kept | 2 888 | 15 | new<Node<u64, PlainSourceParts>> (sync.rs:427) 928; new<Node<u64, DerivedParts>> (sync.rs:427) 784; new<Node<(), PlainSourceParts>> (sync.rs:427) 464; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 352 |
| keyed | a keyed source created in a run, kept by its creator | 1 068 | 7.1 | new<Node<u64, PlainSourceParts>> (sync.rs:427) 464; new<Lineage> (sync.rs:427) 168; <KeyedSet>::insert (keyed.rs:150) 114; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| created | a derived node of one parent created in a run, run once, kept by its creator | 1 400 | 9 | new<Node<u64, DerivedParts>> (sync.rs:427) 784; new<Lineage> (sync.rs:427) 168; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| async | an async source block that has finished, its handle kept | 912 | 3 | new<Node<u64, AsyncSourceParts>> (sync.rs:427) 736; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
| writer | an effect of one parent whose body writes a source, run once, held by support | 1 224 | 9 | new<Node<(), DerivedParts>> (sync.rs:427) 784; new<{async_block#0}::{async_block#0}::{closure_env#8}> (sync.rs:427) 112; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<RunSchedule>::{closure#2}> (entries.rs:45) 88 |
