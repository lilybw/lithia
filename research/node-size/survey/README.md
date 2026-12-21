<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Survey: where a node's bytes go

Step 1's profile of the base, `2571147`, by the [profiling suite](../../profiling/README.md) on the hub
([PROTOCOL](../PROTOCOL.md#instrument)): its layout stage for the types and the heap each kind of node
keeps, its allocations stage for what a creation allocates, kept and transient. On `cloud` (two shared
cores, glibc 2.39, rustc 1.97.0, the system allocator), 2026-12-21. Reports:
[profile/cloud](profile/cloud/report.md) and the base against itself, [profile/cloud-self](profile/cloud-self/diff.md).
Sizes are for 64-bit targets without `test-util`, which adds 8 bytes to the record (spec §15). The base then moved twice, to
`d9373ff` (renames) and to `6143495` (inferred async bodies), with the same sizes and bytes
([profile/cloud-renamed](profile/cloud-renamed/report.md), [profile/cloud-async](profile/cloud-async/report.md)),
which also hold the four kinds the stage gained afterwards (keyed and created in a run, async block, writer).

## The record

| type | bytes | padding | largest fields |
|---|---:|---:|---|
| `ArcInner<Node<u64>>` | 1 040 | 0 | the record 1 024, the `Arc`'s two counts 16 |
| `Node<u64>` | 1 024 | 0 | header 944, `code` 56 (body and comparator behind their lock), `value` 24 |
| `Header` | 944 | 1 | `sched` 464, `lifetime` 152, `keyed` 64, `parents` 32 |
| `Sched` | 456 | 4 | `run` 80, `subscribers` 80, `handover` 56, `entries` 24 |
| `Lifetime` | 152 | 2 | `writers` 32, `support` 24, `held_by` 24, `trial` 16 |
| `Entry` | 80 | 6 | `writers` 24, `waiting` 16 |
| `Release` | 120 | 0 | `children` 40, `writers` 24 |
| `SubNodeRecord` | 48 | 0 | the sub-node box |
| stamp record, `Slots<[Atomic<Stamp>; 4]>` | 72 | 1 | `stamps` 32, `told_error` 16, `watchers` 16 |
| `SourceNode<u64>`, `DerivedNode<u64>`, `Accessor<u64>` | 48 | 0 | the place 24, `HandleCount` 24 |
| `HandleCount` | 24 | 7 | `lease` 16 (`OnceLock<Arc<Lease>>`), `internal` 1 |
| `Ref<u64>` | 16 | 0 | |

The record is 16 bytes over 1 KiB, 24 with `test-util`. It was 1 048 with its counts at `7beba67`
(`docs/BENCHMARKS.md`); 8 bytes went since. Each struct pads a few bytes (1 in the header, 4 in `Sched`,
2 in `Lifetime`): the fields are already ordered well, so what can be won is in what the record holds,
not in how it is laid out, but for the locks' padding below.

Every `Mutex` is parking_lot's, one byte, but the field after it is 8-aligned, so each costs 8: the record
has eleven (`write`, `sched`, `parents`, `changes`, five in `lifetime`, `keyed.inputs`, `code`), about
80 bytes of lock words and the padding they force.

## Who uses what

Each field of the header by the nodes that use it. "Every node" means every kind the suite holds.

| group | fields | bytes | used by |
|---|---|---:|---|
| identity and options | `id`, `site`, `kind`, `is_unit`, `shape`, `diag`, `scope`, `runtime`, `writer`, `sync_body`, `heavy` | 57 | every node |
| state and the read path | `version`, `phase`, `error`, `runs`, `stamps`, `sub_nodes`, `write`, `streamed` | 62 | every node |
| edges to parents | `parents`, `parent_ids`, `chain_root` | 72 | nodes with parents; a source keeps them empty |
| scheduling, run state | `entries`, `run`, `handover`, `ran_at`, flags, `whole_deferred` | 178 | nodes with a body; `whole_deferred` only under `batches: WHOLE` |
| scheduling, children | `subscribers` (two inline) | 80 | nodes with children; an effect keeps it empty |
| scheduling, creations | `generation`, `keyed`, `holdover`, `root_lineage`, `gated` | 104 | nodes whose runs create nodes |
| scheduling, chain roots | `solo`, `waves`, `waves_floor` | 33 | the first node of a chain of single parents |
| scheduling, rare | `suppress_in` (cut writers), `claim` and `owed` (trial deletion) | 33 | a cut writer's rerun; a trial |
| scheduling, diagnostics | `rate` | 24 | every node that runs (the rerun-rate warning, spec §12) |
| scheduling, lock | the lock and its padding | 8 | every node |
| lifetime, counts | `anchors`, `captured`, `edges`, `blocked`, `flags`, `scoped`, `supportable`, `support` | 64 | every node |
| lifetime, rare | `writers` (written by a body), `trial`, `held_by` (created in a run), `lease` (async source block) | 88 | targets of writers; trials; creations; async source blocks |
| keyed | `keyed` (`key`, `inputs`, `undecided`, `reads_given`), `value_type` | 80 | keyed nodes; `undecided` every creation in a run |
| creation | `creator`, `lineage` | 16 | nodes created in a run |
| writing | `targets` | 16 | nodes whose bodies write others |
| async source block | `block_run` | 8 | `node!(async { … })` |
| change streams | `changes` | 16 | nodes with a `changes()` stream |

About 360 bytes of the header (the creation, rare, keyed, writing, block and stream groups) serve nodes that
are keyed, create, write, stream, run trials or own an async block; a plain derived node or source uses
none of them. Another 178 bytes of run state and 56 of `code` serve nothing in a source. The record's
other parts are used by every node.

## The heap each kind keeps

From the layout stage: one node of each kind, settled and alive, with its handle forgotten. The same in
both builds, to the byte.

| kind | bytes | allocations | where |
|---|---:|---:|---|
| a source | 1 128 | 2 | record 1 040, stamp record 88 |
| a derived node, run once | 1 384 | 7 | record 1 040, stamp record 88, entries buffer 88, body closure 64, sub-node box 48, parents 16, parent ids 8, its share of the parent's subscriber list 32 |
| the same, run again | 1 384 | 7 | as above |
| an effect held by support | 1 400 | 8 | as a derived node, and an `Arc<()>` for its value, 16 |
| a host-node with two outputs | 1 664 | 11 | record 1 040, two output cells 192, stamp record of 8 slots 120, entries 88, closure 72, sub-node box 48, output list 32, … |
| a sub-graph of three fields | 4 872 | 15 | four records 4 160, four stamp records 352, closure 112, entries 88, sub-node box 48, reads 48, … |

- The record is 74-92% of every kind's heap but the host-node's (62%).
- The body's closure holds what it captured: in the derived node, the parent's handle, 48 bytes, and the
  `Arc`'s counts. A handle's size reaches each node's heap through its captures.
- The entries buffer, 88 bytes, is one `(EpochId, Entry)` slot that a node keeps once it has been in an
  epoch, so its runs allocate none (rc.3 kept 512).
- One parent costs two allocations of 16 and 8 bytes, its handle and its id; glibc serves each from a
  32-byte chunk.
- An effect's value is `()`, which is not a word type, so it is held in an `Arc<()>` of 16 bytes.

### As the allocator serves them

The same allocations as glibc 2.39 and mimalloc would serve them (the rule in [PROTOCOL](../PROTOCOL.md#instrument)):

| kind | bytes asked | glibc | mimalloc |
|---|---:|---:|---:|
| a source | 1 128 | 1 152 (+2%) | 1 376 (+22%) |
| a derived node, run once | 1 384 | 1 488 (+8%) | 1 640 (+18%) |
| an effect | 1 400 | 1 520 (+9%) | 1 656 (+18%) |
| a host-node with two outputs | 1 664 | 1 824 (+10%) | 1 928 (+16%) |
| a sub-graph of three fields | 4 872 | 5 072 (+4%) | 5 872 (+21%) |

The record alone: glibc serves its 1 040 bytes from a 1 056-byte chunk, outside its per-thread cache
(1 032 at most); mimalloc from its 1 280-byte class. At 1 024 bytes or less it would take mimalloc's
1 024-byte class, 256 bytes less a node; at 1 032 or less it would go through glibc's cache. At 768 bytes
or less it would take mimalloc's 768-byte class, 512 less.

## What a creation allocates

From the allocations stage, per node, in the cases that create and free nodes:

| case | allocations a node | bytes a node | kept by the node | transient |
|---|---:|---:|---|---|
| `create` (a source and a chain of 1 000 derived nodes) | 13.0 | 1 793 | 7: as a derived node above, with the chain's closure | 6: support counting (`counts::apply`, 96 B), the operation's lists (`op::run`, 96 B; `keep_to_end`, 64 B), the end of the first run (`end_unsuperseded`, 64 B), `Change::finish`'s one-element list (16 B), the body boxed for its run (24 B) |
| `hub-drop` (10 000 handle-less watchers let go of) | 12.0 | 1 941 | 8, as an effect | 4, and the hub's list |
| `store-create` (a store of 32 fields, one node, and 128 readers) | 11.3 | 1 861 | | |

About 330 bytes and 6 allocations of each creation in `create` are transient, freed by the time the
creation settles; `Change::finish`'s is the one `docs/to_be_profiled.md` names.

## Times and noise

The times stage ran the same cases at 1 and 2 CPUs, three repeats ([cloud](profile/cloud/report.md)), and
the base against itself with five ([cloud-self](profile/cloud-self/diff.md)): every case within noise, as
it must be, with ratios 0.92-1.12. One engine's fastest-to-slowest range spans 20-140% of its median here,
and the medians of the two builds differ by up to 9% at 1 CPU, while their fastest repeats are within 2%.
Allocations and bytes per iteration are exact at 1 CPU but in `mesh-create` (5 436 to 5 453). The heap
per node and every type's size are exact.

## What the survey points at

1. The record's 16 bytes over 1 KiB cost 240 bytes a node under mimalloc and keep it out of glibc's
   per-thread cache. A few fields used by few nodes, such as `value_type`, and the stamp record's
   second word in the header, cover them.
2. About 360 bytes of the header serve keyed nodes, creators, writers, streams and async blocks; moved to a
   part made only for such nodes, a plain node's record would fall to about 670 bytes, under mimalloc's
   768-byte class.
3. A handle is 48 bytes and a body holds one for each captured dependency.
4. Each node's stamp record is 88 bytes and a second allocation; it and the entries buffer, the sub-node
   box and the parent lists make a derived node seven allocations.
5. Six transient allocations a creation.
6. On many cores, the memory each creation touches (about 1.8 KB in `create`) may be what creations wait
   for (spec §15); this machine can't tell.
