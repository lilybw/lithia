<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: base-renamed

Engine d9373ff at d9373ffcdead9cd1d633479c641e0620ce01c21f, on cloud (x86_64, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39), system allocator, 2026-12-21 11:47 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- Bytes each kind of node keeps allocated while it lives, and in how many allocations: source 1 128 in 2, derived 1 384 in 7, rerun 1 384 in 7, effect 1 400 in 8, outputs 1 664 in 11, fields 4 872 in 15, keyed 1 515 in 5, created 1 608 in 8, async 1 216 in 3, writer 1 480 in 9. A node's record, with its Arc's counts, is 1 040 bytes, 16 over 1 KiB.

## Cases

| case | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|
| create |  |  |  |  |  |  |  |
| store-create |  |  |  |  |  |  |  |
| create-writer |  |  |  |  |  |  |  |
| hub-drop |  |  |  |  |  |  |  |
| mesh-create |  |  |  |  |  |  |  |

## What a node is made of

Sizes as rustc lays the types out, padding included; the stamp record at its smallest size. The heap is what one node of each kind keeps allocated once settled, from DHAT, by the line that asked for it; a handle's own bytes are its type's size.

| type | what | bytes | alignment | padding | largest fields |
|---|---:|---:|---:|---:|---:|
| ArcInner<Node<u64>> | a node's allocation: its record and the Arc's counts | 1 040 | 8 | 0 | data 1024, strong 8, weak 8 |
| Node<u64> | the node record | 1 024 | 8 | 0 | header 944, code 56, value 24 |
| Header | the record's header | 944 | 8 | 1 | sched 464, lifetime 152, keyed 64, parents 32 |
| Sched | scheduling state, under the node's scheduling lock | 456 | 8 | 4 | run 80, subscribers 80, handover 56, entries 24 |
| Lifetime: Sustainers | counts, support and disposal (Sustainers once renamed) | 152 | 8 | 2 | writers 32, support 24, held_by 24, trial 16 |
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
| source | a source node of a u64, its handle kept | 1 128 | 2 | new<Node<u64>> (sync.rs:427) 1 040; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| derived | a derived node of one parent, run once, its handle kept | 1 384 | 7 | new<Node<u64>> (sync.rs:427) 1 040; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<Sched>::{closure#3}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| rerun | a derived node of one parent, run again by a write to it, its handle kept | 1 384 | 7 | new<Node<u64>> (sync.rs:427) 1 040; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<Sched>::{closure#3}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#11}> (sync.rs:427) 64 |
| effect | an effect of one parent, run once and held by support | 1 400 | 8 | new<Node<()>> (sync.rs:427) 1 040; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<Sched>::{closure#3}> (entries.rs:45) 88; new<{async_block#0}::{async_block#0}::{closure_env#13}> (sync.rs:427) 64 |
| outputs | a derived host-node with two outputs it emits, run once, kept | 1 664 | 11 | new<Node<()>> (sync.rs:427) 1 040; new<OutputCell<u64>> (sync.rs:427) 192; new<Slots<[Atomic<Stamp>; 8]>> (sync.rs:427) 120; <Entries>::get_or_insert_with<<Sched>::{closure#3}> (entries.rs:45) 88 |
| fields | a sub-graph of two source fields and a derived one, run once, kept | 4 872 | 15 | new<Node<u64>> (sync.rs:427) 3 120; new<Node<()>> (sync.rs:427) 1 040; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 352; new<{async_block#0}::{async_block#0}::{closure_env#21}> (sync.rs:427) 112 |
| keyed | a keyed source created in a run, kept by its creator | 1 515 | 5.1 | new<Node<u64>> (sync.rs:427) 1 040; new<Lineage> (sync.rs:427) 168; <KeyedSet>::insert (keyed.rs:150) 113; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88 |
| created | a derived node of one parent created in a run, run once, kept by its creator | 1 608 | 8 | new<Node<u64>> (sync.rs:427) 1 040; new<Lineage> (sync.rs:427) 168; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<Sched>::{closure#3}> (entries.rs:45) 88 |
| async | an async source block that has finished, its handle kept | 1 216 | 3 | new<Node<u64>> (sync.rs:427) 1 040; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<Sched>::{closure#3}> (entries.rs:45) 88 |
| writer | an effect of one parent whose body writes a source, run once, held by support | 1 480 | 9 | new<Node<()>> (sync.rs:427) 1 040; new<{async_block#0}::{async_block#0}::{closure_env#8}> (sync.rs:427) 112; new<Slots<[Atomic<Stamp>; 4]>> (sync.rs:427) 88; <Entries>::get_or_insert_with<<Sched>::{closure#3}> (entries.rs:45) 88 |
