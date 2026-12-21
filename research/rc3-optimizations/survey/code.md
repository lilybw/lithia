<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Survey: the engine's sub-node paths at BASE

What a node with sub-nodes costs at `BASE` (`a1030a6`: rc.2's engine with sub-nodes, spec §7.6), what stores
and nodes with several outputs would need from the engine, and whether O1–O10 still describe the code.
The [profile](profile.md) and [HYPOTHESES.md](../HYPOTHESES.md) were written against rc.2's engine
before sub-nodes were merged, so none of their entries looks at sub-node paths.

## Summary

- **A reader of an unchanged sub-node is cheap only below a solo source.** A write to one sub-node of a
  62-store of sub-nodes costs 218 instructions per reader of another sub-node when the region is solo, and 1 359
  when a join anywhere below makes it framed, plus about 1 300 for every node below that reader: framing
  opens an entry in the whole region under every reader, and each settles unchanged. A framed write to
  one sub-node of 62 costs 100 k instructions, four times the solo write (24 k).
- **The filter is on the child's side, so a release still visits every child:** lock, `stamp_for`, an
  `Arc` upgrade and drop. Per-subscriber masks at the parent would skip readers of unchanged sub-nodes
  at writes, framed or not (C1).
- **A store write allocates and diffs the whole value.** Values over 32 bytes are never replaced in
  place, so each write allocates an `Arc`; the diff compares every sub-node (about 6.5 instructions each);
  telling the status stamps locks a mutex on every write although a plain source's status cannot
  change.
- **Creation:** a node with sub-nodes makes 3 more allocations, a partial reader 4, two of them temporary
  copies of its masks; a store with 62 sub-node readers costs 5.1% more instructions than a plain source with
  62 readers (8.1% at 8).
- **A plain reader of a node with sub-nodes reads every sub-node's stamp on every release**, 13.5
  instructions per sub-node, where the parent's version holds the same newest stamp.
- **Several outputs exist already:** a derived node with sub-nodes is one. Its readers are always framed
  with it, so readers of outputs that did not change cost the framed figure, which C1 cannot remove.
- **Plain nodes pay** 8 bytes per node and a load and branch at commits, at each child of a release
  and at every release site; the CHANGELOG measured 0.2–1.4% more instructions.
- **O1–O10:** the paths they name are unchanged except where sub-nodes touched them; the node is now 984
  bytes, and O8's per-node mark exists already for steps of at most 16 runs.

## Method

- **Code** read at `BASE`. The profile's engine commit is not in this clone; `9b82568`, the first parent
  of the merge that brought sub-nodes (`272cb36`), carries rc.2's engine before sub-nodes (its last engine commit
  is `7e82512`). Between it and `BASE` the engine changed only in the 17 files of sub-nodes and in
  `expand/made.rs` (`node!` calling a named function); `exec/`, `run/` and `lifetime/` are untouched.
- **Sizes** by `size_of` in a release test build of `lithia-core`, not committed.
- **Instructions** by a scratch benchmark, not committed: one write and one `flush` per iteration in a
  task started by `lithia::spawn` on a current-thread runtime, under callgrind; the difference between 20
  and 420 iterations, the lower of two runs at each, divided by 400, so set-up cancels out. Repeated
  cases agreed within 0.6%. glibc's allocator, rustc 1.97.0, a 2-vCPU KVM guest.
- **Shapes:** a store is a source `[u64; P]` with P sub-nodes, one per element, and a diff comparing element
  by element; each write changes element 0 through `update`. A sub-node reader reads one sub-node. "Solo" has no
  node with two parents below the store; "framed" adds one join of the readers of sub-nodes 0 and 1.
- **Allocations** by a counting global allocator in the same binary, run natively.
- Figures are marked *m* (measured here), *r* (the sub-nodes round, `research/ports/experiments`) or
  *d* (derived from those).

## 1. Sub-node paths at BASE

### 1.1 What a node with sub-nodes holds

| part | where | size | allocations |
|---|---|---|---|
| `Header::ports`, a pointer every node has | `crates/lithia/src/graph/header.rs:72-74` | 8 bytes | none |
| `Ports` box: own versions, reads, `told` | `crates/lithia/src/graph/ports.rs:15-22` | 56 bytes (8 + 16 + 32) *m* | 1 |
| `PortVersions`, an `Arc` of a boxed slice | `graph/ports.rs:101-111` | 32 + 8·(P + 2) bytes; 512 at P = 62 | 2 |
| `Told`, behind a mutex, for the status stamps | `graph/ports.rs:25-28`, `:62-64` | in the box | none |
| a partial reader's `Read`: mask and `Arc` | `graph/ports.rs:48-51` | 16 bytes per parent, in a slice | 1 slice |
| the diff, a `fn` pointer in `Equals` | `crates/lithia/src/options.rs:105-110` | in `Equals` (24 bytes) | none |

A store with P sub-nodes thus holds 3 allocations beside its node, a partial reader 2. A reader without
sub-nodes of its own still gets the 56-byte box, 32 bytes of it a `told` slot it never uses. `PortVersions`
is reached through two pointers (`Read::versions`, then the slice), so every `newest` and `set` makes
one dependent load more than an `Arc<[Atomic<Stamp>]>` would.

`Node<u64>` is 984 bytes *m* (`Header` 896, `Sched` 440), 8 more than the profile's 976.

### 1.2 Per write

`Node::commit` (`crates/lithia/src/graph/node.rs:227-271`) does, for a node with sub-nodes:

1. `comparator()` takes the comparator's mutex and copies the diff (`node.rs:87-89`), as for any node
   with `equals`; then calls the diff on the old and new value (`node.rs:242`), which compares every
   sub-node. The caller has already cloned the whole value to change one sub-node (`update` or `modify`).
2. `replace` (`node.rs:277-294`): in place only if the value is unshared, at most 32 bytes
   (`IN_PLACE_LIMIT`, `node.rs:207`) and drops inline; otherwise a new `Arc`.
3. `stamp_version` (`node.rs:211-222`) stores the stamp in each changed sub-node's slot, a loop over set bits
   (`graph/ports.rs:133-137`), then the node's version.
4. At delivery, `deliver_framed` tells every written node's status stamps (`protocol/deliver.rs:94-97`).

| write to a store, no reader (*m*) | P = 4 | P = 8 | P = 62 |
|---|---:|---:|---:|
| with sub-nodes | 5 334 | 5 476 | 5 978 |
| the same array without sub-nodes (`PartialEq`) | 5 190 | 5 330 | 5 477 |
| allocations per write, either | 5 | 6 | 6 |

A plain `u64` source costs 5 140 per write and flush, with 5 allocations *m*. Sub-nodes add 144–146
instructions at P = 4–8 and 501 at 62 *d*: about 6.5 per sub-node for the diff and about 120 for telling
and the stamp. The round measured telling at about 100 per write *r*. Values over 32 bytes allocate on
every write (6 against 5); `[u64; 8]` against `[u64; 4]` costs 146 more, about 120 of it the `Arc`
*d*. A store whose fields own heap data (a `String`, a `Vec`) clones all of it for every write.

### 1.3 Per release and per reader

`release_children` (`crates/lithia/src/protocol/propagate.rs:96-163`) visits every child it was given,
locks it, finds the parent's index by binary search, and for a child with a `Ports` box calls
`Ports::stamp_for` (`graph/ports.rs:86-96`, `#[inline(never)]`): the newest stamp of the sub-nodes read,
capped at the release's carry, or none if older than the carry and no newer than the child's last run
start. The uncounted path then tests the child's version only for a non-empty stamp
(`propagate.rs:130-138`). The children come from `Subscribers::live` (`graph/sched.rs:623-639`), which
upgrades every weak reference, and go to `work.keep`, dropped after the step.

Framing (`propagate.rs:22-61`) opens an entry in every child of a written node and walks on below each
child that opened one; it knows nothing of sub-nodes. Below a framed write, a reader of an unchanged sub-node
therefore gets an entry, receives a release carrying nothing for it, settles unchanged and releases its
own children (`settle`, `propagate.rs:383-415`), and so on down its whole region.

| per write, P readers, sub-node 0 changes (*m*) | P = 8 | P = 62 | per reader of an unchanged sub-node *d* |
|---|---:|---:|---:|
| store, solo | 12 349 | 24 111 | 218 |
| store, framed by one join | 26 926 | 100 331 | 1 359 |
| store, solo, a chain of 3 under each reader | 25 250 | 39 413 | 262 |
| store, framed, a chain of 3 under each reader | 70 054 | 349 968 | 5 184 (about 1 300 a node) |
| derived node with P outputs, solo | 16 533 | 28 333 | 218 |
| derived node with P outputs, framed | 33 789 | 109 860 | 1 409 |

A reader's run costs about 4 500 *m* (41 347 for eight plain readers, 5 140 for none). The round's 200
per unchanged reader *r* is the solo figure. Allocations per write at P = 62: 13 solo, 28 framed, 37
framed with chains *m*; at P = 8 the solo store makes 10. The three between 8 and 62 match
`Subscribers::live` growing its `SmallVec` by doubling (`sched.rs:624`, no reserve), which plain nodes
with many subscribers pay too. The framed extra come from buffers growing in the walk and the step;
they are not attributed here.

A plain reader (no `reads`) of a node with sub-nodes gets `Read { mask: all value ports }`
(`crates/lithia/src/expand/create.rs:200-209`), so that a stamp told on a status stamp reruns no reader
of the value. `newest` then loads every sub-node's slot on every release: one whole reader of a
62-store of sub-nodes costs 11 605 per write against 10 373 at 8 *m*; after the diff's share (the table in 1.2),
about 730 for 54 slots, 13.5 a slot *d*. The parent's version is by definition the newest of its value
sub-nodes' stamps (spec §7.6). The recovery test `parents_changed_since` (`propagate.rs:197-206`) does the
same per parent.

### 1.4 Telling the status stamps

`Header::tell` (`graph/header.rs:268-274`, inlined) is called where a node releases its children:
each write (`deliver.rs:96`), `settle` (`propagate.rs:404-408`), `close_served`
(`crates/lithia/src/protocol/lifecycle.rs:122`), `after_poll` (`:194`), `end_first_poll` (`:313`),
`finalize` (`:434`) and `abandon` (`:512`). For a node with sub-nodes it calls `tell_ports` out of line
(`header.rs:276-279`), which builds a `Told` from the phase word, cloning the failure's `Arc` while
failed (`header.rs:282-300`), locks `told`, compares, and on a change takes a fresh stamp and stores it in
the changed reserved slots (`graph/ports.rs:69-82`).

- A plain source node's status cannot change while it lives: it has no runs, no parents and no
  runtime to shut down, so it is `Ready` until disposal, which tells through `close_served`. Telling at
  each of its writes (`deliver.rs:96`) always finds nothing.
- The lock is taken whether or not any child reads a status stamp. Few readers will: the store case
  has none.
- At four sites (`settle`, `close_served`, `end_first_poll`, `finalize`) `told` is locked under the
  node's scheduling lock. It is a leaf lock, but spec §11.4 step 1 does not list it.

### 1.5 Creation and freeing

`new_node` (`create.rs:196-232`) builds the reads and the box. For a plain creation it scans every
parent's `ports` pointer (`create.rs:202`). For a partial reader it allocates four times: the `Vec`
copied in `Options::reads` (`options.rs:239-241`), the `merged` vector (`create.rs:212`), the slice of
`Read` (`create.rs:218-228`) and the box (`graph/ports.rs:64`); the first two are freed at once.

| created, flushed and dropped (*m*) | instructions | allocations |
|---|---:|---:|
| store with 8 sub-nodes and 8 sub-node readers | 129 890 (+8.1%) | 168.1 |
| `u64` source with 8 plain readers | 120 102 | 133.1 |
| store with 62 sub-nodes and 62 sub-node readers | 975 958 (+5.1%) | 1 066.9 |
| `u64` source with 62 plain readers | 928 186 | 816.0 |

The difference in allocations is exactly 3 per node with sub-nodes and 4 per partial reader *m*. Per
reader, sub-nodes add about 770 instructions at 62 and 1 200 at 8 *d*, the latter carrying the store's own
share. The round measured +6.6% at 64 *r*. Freeing adds one free per allocation that lives and an
`Arc` decrement of the parent's versions per partial reader; sweeps do no sub-node work.

Keyed reclaim (`create.rs:160-170`, `refresh`) adopts the new creation's diff but keeps the reclaimed
node's sub-node count and read masks, which are not part of its shape (spec §10.1, Keyed nodes). With
masks fixed per site this is harmless today; a store API that varies them per creation would need them in
the shape.

### 1.6 What plain nodes pay for sub-nodes

| where | what |
|---|---|
| `Header::ports` (`header.rs:74`) | 8 bytes a node (976 → 984) |
| `commit` (`node.rs:238-252`, `:216`) | `Equals::changed` returns a `PortSet`; a load and branch in `stamp_version` |
| `release_children` (`propagate.rs:112-115`) | a load and branch per child per release |
| `Header::tell` at seven sites | a load and branch per release, and per written node at delivery |
| `parents_changed_since` (`propagate.rs:199-203`) | a `map_or` per parent, at recovery only |
| `new_node` (`create.rs:202`) | a scan of the parents' `ports` pointers; `Options` carries `ports` and `reads` (112 bytes) |

The CHANGELOG records 0.2–1.4% more instructions on rc.2's compare cases. Each item is one load and a
predictable branch; the round traced the larger figures to layout (`frame_child` losing its inlining,
now `#[inline(always)]`). Nothing here is worth a hypothesis of its own; C1 moves no cost onto them.

## 2. What stores and multiple outputs need

The direction: a store is a node with many sub-nodes; source sub-nodes behave as source nodes, derived sub-nodes as
memos, with a hard boundary between a sub-node and its node; no derive macros (an inferred bundle is
fine), proposed syntax `node!(x: 0.0, y: 0.0)`.

### 2.1 Writing one sub-node

At `BASE` writing one sub-node means `store.update(|v| { let mut n = v.clone(); n.x = 1.0; n })`: a clone of
the whole value, a diff over all sub-nodes, an `Arc` for values over 32 bytes, telling, one stamp. A store
API can know which sub-node it writes, so the engine needs an entry that takes the changed set (or the sub-node)
and compares only that sub-node, by a per-sub-node comparator the bundle supplies (C7). With in-place replacement
for unshared values (C6), a write to one `f64` of a 62-field store would cost a plain source write plus a
copy of 496 bytes, about 60 instructions, and allocate nothing beyond what a plain write does *d*.

Writing several sub-nodes in one batch makes one commit per `update` today, each with its own clone; a
setter taking several sub-nodes at once, under one write lock, makes one.

### 2.2 Per-sub-node value cells or one value

| | one value (`BASE`) | one value, C6 + C7 | per-sub-node cells (C8) |
|---|---|---|---|
| write one `Copy` sub-node | clone S, diff P, `Arc` if S > 32, tell, stamp | copy S in place, compare 1, stamp 1 | compare 1, swap one cell, stamp 1 |
| write one sub-node of a store with heap fields | deep clone of every field | the same | that field only |
| read one sub-node | `Arc` clone of the value | the same | `Arc` clone of the cell |
| read several sub-nodes together | one consistent value | the same | one read per sub-node; may see one write's sub-nodes half applied |
| creation | 1 `Arc` | 1 `Arc` | P cells and up to P `Arc`s |
| engine | as is | a commit with a known changed set; the in-place bound | a sub-node commit path, cells in the node, the node's value a bundle of cells, `changes()` per sub-node |

For `Copy` fields the two designs differ on a write only by the copy (about 60 instructions at 496 bytes
*d*), and per-sub-node cells give up the consistent snapshot that one value gives a body reading several
sub-nodes. For fields that own heap data the clone dominates and per-sub-node cells win; `Arc` fields or
persistent collections (spec §6.1) close most of that gap inside one value. Per-sub-node cells also change
spec §5 ("every node always holds exactly one value") and §11.4 step 5 (a sub-node's stamp would follow its
own cell's swap, not the value's).

### 2.3 A derived node with several outputs

`Options::ports` on a derived node gives exactly this: one body, one value, a diff naming the outputs
that changed, readers filtered per output (edge test
`a_derived_node_with_ports_releases_only_changed_ports`). What it costs (1.3): readers of unchanged
outputs pay 218 instructions each when solo and 1 409 when framed, plus about 1 300 per node below. The
node is framed with its upstream write, before its body has decided which outputs change, so its readers
are framed whatever it returns; C1 helps only its unframed releases and the items of its later polls,
which are framed once their stamps are known. Stopping the framing walk at a node with sub-nodes would let a
join with another path from the same write run before this node's release reaches it, which breaks
glitch freedom (spec §7.2, Case B); only O9's frontier removes that walk.

`emit(output, value)` from a body would be an item per call (spec §7.3): with one value each emit is a
commit of the whole value, or a cell swap with per-sub-node cells. Items before the first suspension release
together with the run's newest stamp, and readers filter by each output's stamp. Outputs share the node's
status; the status stamps already tell it to readers that ask.

### 2.4 Readers of one sub-node

A reader of one sub-node is a node with a 56-byte box, a 16-byte `Read` per parent, 2 live and 2 temporary
allocations at creation (C5), and 218 or 1 359 instructions per write to another sub-node of its parent
(1.3). Per-subscriber masks at the parent (C1) would bring the per-write figure close to a mask test.

### 2.5 Creating a node with P sub-nodes and R readers

About 3 allocations for the node, 4 per partial reader, and 5–8% more instructions than a plain source
with as many plain readers *m* (1.5). C4 and C5 remove 1 of the 3 and 2–3 of the 4.

### 2.6 The 62-sub-node limit

`Port(u8)` with `VALUES = 62` and the reserved `STATUS = 62` and `FAILURE = 63`
(`crates/lithia/src/access/ports.rs:13-19`); `PortSet(u64)` (`access/ports.rs:41`); `PortVersions::new`
asserts 1 to 62 (`graph/ports.rs:105-109`). The bits travel in the diff's return value, in each `Read`, in
`Options::reads` and in `Told::changed`.

| option | sub-nodes | cost |
|---|---:|---|
| `PortSet(u128)` | 126 | `Read` 24 bytes; two words per mask operation; the diff returns two registers, as does `Equals::changed` for every commit, plain nodes included |
| status stamps as two flags in `Read`, not mask bits | 64 | `Told::changed` and the reads change shape; same sizes |
| a mask that spills to the heap past 64, as `ParentMask` does (`graph/sets.rs:61-66`) | any | no cost below 64; not `Copy`, so the diff writes into `&mut`; an allocation per wide reader at creation |
| no engine change: several fields per sub-node, or nested stores | any | a reader of a shared sub-node reruns for its other fields |

Any of them changes the access module's surface and renames it (spec §7.6, Access). C10 leaves this
until a store needs more than 62 fields.

### 2.7 Nested sub-nodes

At `BASE` there are none: a field that is a struct is one sub-node, its diff decides, and a field holding a
handle to another node is a plain value; a reader depends on that node only if it lists it among its
dependencies (spec §4.1). Three ways on:

- **Flattened:** nested fields take indices in the parent's flat space; a reader of `a` reads the mask of
  `a`'s sub-nodes, a reader of `a.b` one bit. No engine change; the diff walks the nesting; 62 in all.
- **Nested nodes:** `a` is a store node of its own inside the parent's value. A change of `a.b` does not
  change the parent; a reader of `a.b` depends on the inner node, which must exist when the reader is
  created. Replacing `a` with a new node needs readers to follow it: dynamic dependencies, which spec §16
  ties to a dynamic topological order.
- **Two-level masks:** a group bit and an inner mask per group, in `Read` and in the versions; `newest`
  and `set` gain a level. Lifts the limit too.

Flattening costs the engine nothing and fits the "inferred bundle" decision.

### 2.8 Other needs

- **`changes()` per sub-node:** `Header::notify_changes` (`header.rs:325-334`) wakes a node's streams on
  every change; a stream of one sub-node would wake for every other sub-node's change and filter by its stamp.
- **Keyed stores:** sub-node count and read masks would join the shape (1.5).

## 3. Candidates

| id | hypothesis | expected effect | risk | cost | proposed |
|---|---|---|---|---|---|
| C1 | Readers of changed sub-nodes only, at the parent | store write, P = 62: solo −48%, framed −73%, framed with chains −80% | §7.2, §7.6, TLA+ | medium + TLA+ | **go** |
| C2 | Telling only where a status can change | −100 instructions per store write | §7.6 | small | **go** |
| C3 | Whole readers test the parent's version | −13.5 instructions per sub-node per release per whole reader | §7.6, §11.4 step 5 | small | **go** |
| C4 | Sub-node versions in one allocation; a smaller box for readers | −1 allocation per node with sub-nodes; −32 bytes per reader | none | small | **go** |
| C5 | Partial readers allocate once | −2 to −3 of 4 allocations per partial reader | none | small | **go** |
| C6 | Values over 32 bytes replaced in place when unshared | −1 allocation and about −120 instructions per such write | §6.1, §11.4 step 1 | small | **go** |
| C7 | A sub-node write names its sub-node | −6.5 instructions per sub-node per write | §6.4, §7.6 | medium | *later*: with the store API |
| C8 | Per-sub-node value cells | writes independent of the value's size | §5, §11.4 step 5, §3.6 | large | *later*: measured against C6 + C7 |
| C9 | Children lists sized once | −(log2 R − 1) allocations per release of R > 2 children | none | small | **go** |
| C10 | More than 62 sub-nodes | none until a store needs it | §7.6, Access | medium | *later* |

The proposals are recommendations for the culling, as in HYPOTHESES.md.

### C1: Readers of changed sub-nodes only, at the parent

- **Idea:** a node with sub-nodes keeps each subscriber's read mask beside it (a third `Subscribers`
  variant, so plain nodes keep theirs). At a write, `written_children` (`deliver.rs:58-65`) gathers only
  the subscribers whose mask meets the sub-nodes this batch changed (those stamped at or after the batch's
  oldest write to the node, which `upgrade_sorted`, `deliver.rs:21-35`, would keep beside the newest),
  or that read a status stamp the delivery told. Framing and the release use that same list, so a
  counted release still reaches exactly the children its framing counted (spec §11.4 step 4). An
  uncounted release from a derived node with sub-nodes filters the same way with its run's changed sub-nodes.
- **Evidence:** 1.3: 218 instructions per reader of an unchanged sub-node solo, 1 359 framed, about 1 300 per
  node below it; 13 against 28 allocations per write, solo against framed.
- **Expected effect** *d*: a write to one sub-node of 62, one reader each: 24.1 k → about 12.5 k solo,
  100 k → about 27 k framed, 350 k → about 70 k framed with chains; framed allocations from 28 toward
  the solo store's 13. Plain nodes: none (the pointer is loaded at delivery already). Disproved if the
  framed store write falls by less than 50%.
- **Guarantees at risk:** §7.2 (the whole downstream region is framed), §7.6 (Filtered releases: a
  skipped child no longer takes an older change of its sub-nodes it has not seen in this release; that
  change's own release still reaches it), §11.4 steps 2 and 4. TLA+: `PortsPrecise`, `AbsorbedReleased`,
  `ScopeConsistent` on the sub-nodes models, with the filter at the parent for writes; the loom sub-nodes model.
- **Cost:** medium, plus a TLA+ change to the sub-nodes models.

### C2: Telling only where a status can change

- **Idea:** skip `tell` for a plain source node's writes (`deliver.rs:96`), whose status is `Ready` until
  disposal; elsewhere, compare the phase word with an atomic copy of the phase last told and lock `told`
  only when they differ or the node is failed.
- **Evidence:** 1.4; about 100 instructions per write *r*, about 120 with the stamp *d*.
- **Expected effect** *d*: −100 instructions per write to a source store; −90 per release of a node
  with sub-nodes elsewhere; one lock fewer under the scheduling lock.
- **Guarantees at risk:** §7.6 (Status stamps: every release carries a told change). The TLA+ `Tell(n)`
  is a superset of the engine's sites, so dropping a site that never finds a change keeps the models;
  the lock-free check needs a loom model.
- **Cost:** small.

### C3: Whole readers test the parent's version

- **Idea:** mark a `Read` that covers every sub-node and no reserved one, and take the parent's
  version for its newest stamp in `stamp_for` and `parents_changed_since`, instead of loading P slots.
- **Evidence:** 1.3: 13.5 instructions per sub-node per release; 730 per write for one whole reader of a
  62-store of sub-nodes.
- **Expected effect:** that cost to a constant; −6% on the whole-reader store write at P = 62 *d*.
- **Guarantees at risk:** §7.6 (the version is the newest sub-node's stamp) and §11.4 step 5 (sub-node
  stamps land before the version). A torn read now raises nothing; the cap at the release's stamp stays.
- **Cost:** small.

### C4: Sub-node versions in one allocation, a smaller box for readers

- **Idea:** `Arc<[Atomic<Stamp>]>` instead of an `Arc` of a boxed slice (`graph/ports.rs:101`), and a
  reader's box without the 32-byte `told` slot.
- **Evidence:** 1.1, 1.5: 3 allocations per node with sub-nodes; two dependent loads per `newest`.
- **Expected effect:** −1 allocation per node with sub-nodes; −1 load per reader per release; −32 bytes per
  partial reader.
- **Guarantees at risk:** none. **Cost:** small.

### C5: Partial readers allocate once

- **Idea:** no `to_vec` in `Options::reads` (`options.rs:240`) and no `merged` vector (`create.rs:212`):
  merge the masks into the slice of `Read` as it is built; keep one or two parents' reads inline in the
  box.
- **Evidence:** 1.5: 4 allocations per partial reader, 2 of them freed at once.
- **Expected effect:** 4 → 1 or 2 allocations; about half of the 770–1 200 instructions sub-nodes add per
  reader created *d*. Disproved if creation of the 62-reader store moves by less than 2%.
- **Guarantees at risk:** none. **Cost:** small.

### C6: Values over 32 bytes replaced in place when unshared

- **Idea:** raise `IN_PLACE_LIMIT` (`node.rs:207`), for nodes with sub-nodes at least, so an unshared value
  is moved into its `Arc` instead of a new one.
- **Evidence:** 1.2: one allocation per write above 32 bytes, about 120 instructions.
- **Expected effect:** store writes allocate as plain writes do; no allocator call per frame for a
  store. Plain nodes with values over 32 bytes gain the same.
- **Guarantees at risk:** §6.1 (values never mutated where readers can see them: still only when no
  reader holds the `Arc`), §11.4 step 1 (the value cell's lock is held for the move, longer for large
  values), §10.3 (only values that drop inline).
- **Cost:** small.

### C7: A sub-node write names its sub-node

- **Idea:** an engine entry that commits with a known changed set and compares only those sub-nodes, by
  per-sub-node comparators the store's bundle provides; the store API's `set` on a sub-node uses it.
- **Evidence:** 1.2: the diff is about 6.5 instructions per sub-node per write, 370 at P = 62, and the
  caller clones the whole value to change one field.
- **Expected effect:** with C6, a write to one `Copy` sub-node costs a plain write plus the value's copy.
- **Guarantees at risk:** §6.4 and §7.6 (the diff decides equality; an equal sub-node write must stay no
  write). **Cost:** medium, and it needs the store API.

### C8: Per-sub-node value cells

- **Idea:** the proposal on the table: each sub-node its own cell; a sub-node write swaps one cell and stamps
  one sub-node; the node's value is a bundle of cells.
- **Evidence:** 2.2.
- **Expected effect:** writes independent of the store's size and of its other fields' heap data;
  creation up to P more allocations; reading several sub-nodes loses the consistent snapshot.
- **Guarantees at risk:** §5 and §5.2 (one value per node), §6.1, §11.4 step 5, §3.6 (`changes()`).
- **Cost:** large. Proposed for the design track, measured against C6 + C7 on stores with `Copy`
  fields and with heap fields.

### C9: Children lists sized once

- **Idea:** `Subscribers::live` (`sched.rs:623-639`) reserves the subscriber count before upgrading.
- **Evidence:** 1.3: 10 allocations per write with 8 readers, 13 with 62, the same release otherwise;
  a hub with 1 000 subscribers grows its list about nine times per release *d*.
- **Expected effect:** at most one allocation per release of a node with more than two live
  subscribers; plain nodes too (`broad`).
- **Guarantees at risk:** none. **Cost:** small.

### C10: More than 62 sub-nodes

- **Idea and costs:** 2.6. **Proposed:** later, until a store needs more than 62 fields; flattened
  nesting (2.7) makes it come sooner.

## 5. Outputs at rc.3's BASE

Added on 2026-12-05, when the round was reset at rc.3's engine; read with the [profile](profile.md).

- **Where an output lives.** A host-node's `Node<K>` holds its own value and `outputs`, one
  `OutputCell<T>` per output (`graph/outputs.rs`): the value in an `ArcCell<T>`, its comparator, its change
  sender, whether it has been emitted. Sub-node 0 is the host-node's own value and sub-node i+1 output i
  (`port_of`); outputs past the 60th share sub-node 61.
- **A handle to an output.** Every handle holds a `Place<K>` (`place.rs`): a node, or a host-node and an
  output's cell. Reads, writes and streams match on it; lifetimes go to the host-node. `get()` calls
  `Place::read_or_panic`, not inlined, then `Node::read` (R2). A dependency's `NodeHandle` carries the
  output's index, and `new_node` turns it into a read mask: the output's sub-node and the status stamps, or
  the own sub-node for a dependency on the host-node itself (R4).
- **An emit.** `emit(Out<T>, T)` pushes an `Arc<dyn Any>` into the thread's innermost sink, which the run
  future enters around each poll of a host-node's body; at the poll's end `publish_host` lands the emits
  under the write lock: each cell downcasts, unwraps, boxes again and compares (`OutputCell::land`), then
  the own value, then one stamp for every changed sub-node (`Node::land_item`). A poll that suspends with
  emits publishes them as a later item of an async body (R1, R5).
- **A write of a source output.** `place::write_output` lands the value in its cell under the host-node's
  write lock and stamps its sub-node, without advancing the host-node's runs, so its body is never superseded;
  the write is delivered as any source write, framing every child of the host-node (O11).
- **The record.** `outputs: Box<[Arc<dyn AnyOutput>]>` is a fat pointer in every node, 16 bytes (R3).

## 4. O1–O10 at BASE

The engine between the profile and `BASE` changed only for sub-nodes and `node!` calling a named
function (Method), so the profile's functions and phases stand; the CHANGELOG puts the plain cases
0.2–1.4% higher. Checked against the code:

| id | at `BASE` | evidence |
|---|---|---|
| O1 | confirmed | `lifetime/` unchanged; `Search::supported` `crates/lithia/src/lifetime/support.rs:473`, `blocked` `:544`, `predecessors` `:401`. Sub-nodes add no sweep work, only 3–4 allocations per node with sub-nodes or partial reader (1.5). `allocs`: 9.2 allocations per derived node created *m* |
| O2 | confirmed, not remeasured | sweeps and teardown unchanged |
| O3 | confirmed | `RunFuture::poll_with` `crates/lithia/src/run/future.rs:128`, `end_poll` `:271`, `prepare` `:69`, `ended_control` `:116`; `Open::run_as` `crates/lithia/src/exec/fast_path.rs:138`, `pause` `:348`, `Paused`'s drop `:359`, `dispatch` `:468`, `keep` `:500`, the `VecDeque<WeakNodeRef>` `:89`; `context::entered` `crates/lithia/src/context.rs:123`; `run_here` `graph/node.rs:144`. Unchanged; sub-nodes add an inlined `tell` test in `after_poll` and `end_first_poll` |
| O4 | confirmed | `drain_deferred` `crates/lithia/src/protocol/work.rs:194`; `Release` 120 bytes *m*, unchanged by sub-nodes (the rejected `parent-filter` would have grown it). Add C9, and `address_releases` cloning the children list once per extra epoch (`lifecycle.rs:138-147`) |
| O5 | figure stale | `Node<u64>` 984 bytes, `Header` 896, `Sched` 440 *m*: +8 for `Header::ports`; still 16 cache lines. A node with sub-nodes reaches its versions through 2 more pointers (C4) |
| O6 | confirmed | 7.0 allocations per detached write, chain 0.1 per run *m* (`cargo bench --bench allocs`); a value over 32 bytes adds one per write (C6) |
| O7 | unchanged | an API decision |
| O8 | partly stale | the per-node mark exists: `Heavy` (`exec/fast_path.rs:44-62`), timed at `:177-192`, read in `pack` (`:527-529`), but it spreads at once only steps of at most `PACK` = 16 runs (`:42`). `parallel` readies 64. Re-scope O8 to steps over 16 runs, or to why the mark does not apply there |
| O9 | confirmed, wider | `deliver_framed` `protocol/deliver.rs:79`, with sub-nodes' telling loop at `:94-97`. Framed regions under a store include every reader of every sub-node and their regions (1.3); C1 narrows them for writes, but not under derived nodes with sub-nodes, which only O9 reaches |
| O10 | unchanged | no change to tokens or shared lines |
