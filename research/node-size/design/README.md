<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# The survey's patterns in perspective

Step 2: for each pattern [the survey](../survey/README.md) shows, how allocators, the literature and other
reactive engines meet it, each claim with its source and, for claims about the present, the date it was
read. The last section says what lithia's design rules out.

## A record just past a size class

The record's allocation is 1 040 bytes ([survey](../survey/README.md#the-record)).

- **glibc** keeps freed blocks of up to 1 032 requested bytes on 64-bit targets in a per-thread cache, which
  serves them back without the arena's lock; "the default (and maximum) value is 1032 bytes"
  (`glibc.malloc.tcache_max`). The cache holds 7 blocks of each size by default in glibc 2.41 and 16 in the
  current development manual (`glibc.malloc.tcache_count`). A larger request takes the arena's bins. Sources: the glibc manual, Memory Allocation
  Tunables, [2.41](https://www.sourceware.org/glibc/manual/2.41/html_node/Memory-Allocation-Tunables.html)
  and [trunk](https://snapshots.sourceware.org/glibc/trunk/latest/manual/html_node/Memory-Allocation-Tunables.html),
  read 2026-12-21. The machine of this round runs glibc 2.39: 7 blocks, 1 032 bytes.
- **mimalloc** rounds a request up to words, gives each size up to 8 words a class of its own and splits
  every doubling above into four classes by the top three bits, "~12.5% worst internal fragmentation"
  (`mi_bin` in mimalloc 2's [`page-queue.c`](https://chromium.googlesource.com/external/github.com/python/cpython/+/14cbd0e6afa98355bdc6749b8230fed4c9b21bd6/Objects/mimalloc/page-queue.c),
  as CPython vendors it, read 2026-12-21; mimalloc 1's said ~16% of the same formula). A request of 1 025 to 1 280 bytes takes the 1 280-byte class: 240 bytes of 1 040 are
  rounding. Chromium's PartitionAlloc, in its default distribution, keeps 1 024, 1 280 and 1 536 among its
  buckets too
  ([buckets.md](https://chromium.googlesource.com/chromium/src/+/HEAD/base/allocator/partition_allocator/buckets.md),
  read 2026-12-21).
- glibc adds 8 bytes of overhead to each chunk, and its smallest chunk on 64-bit targets is 32 bytes
  ("8-byte ptrs: 24/32 bytes (including, 4/8 overhead)", the header comment of
  [`malloc.c`](https://codebrowser.dev/glibc/glibc/malloc/malloc.c.html), read 2026-12-21), with chunk sizes
  in steps of 16 on x86-64. A node's allocations of 8 and 16 bytes each take 32 there, where mimalloc's
  exact small classes serve them at 8 and 16.
- So below 1 033 bytes the record would go through glibc's per-thread cache, and at 1 024 bytes or less it
  would take mimalloc's 1 024-byte class, saving 256 bytes a node there. With glibc the
  bytes saved are only those cut, rounded to 16. lithia doesn't choose the allocator (spec §15 measures
  both), so a change is worth most where it helps under both.

## Fields few nodes use, in every node

Of the header's 944 bytes, about 350 hold state that only creators, keyed nodes, writers, nodes with change
streams or async source blocks use ([survey](../survey/README.md#who-uses-what)).

- **Structure splitting.** Chilimbi, Davidson and Larus split classes into a hot part and a cold part reached
  through a reference, so more hot fields share a cache line, and reordered the fields of large C
  structures by how close in time they are used: 10-27% fewer cache misses and 6-18% faster on five Java
  programs, 2-3% on SQL Server's TPC-C from reordering five structures. "Cache-Conscious Structure
  Definition", PLDI 1999 ([PDF](https://ftp1.cs.wisc.edu/wwt/pldi99_cache_def.pdf)).
- **Reactive engines.** Vue 3.5's rewrite of its reactivity cut its memory use by 56% with no change in
  behaviour, by version counting and dependencies kept as doubly linked lists of link objects
  ([Vue 3.5 announcement](https://blog.vuejs.org/posts/vue-3-5), 2024-09-01). alien-signals, the engine
  Vue 3.6 builds on, keeps those links and makes no allocations on its hot paths
  ([overview](https://deepwiki.com/stackblitz/alien-signals), read 2026-12-21). Leptos's `ArcRwSignal`
  (reactive_graph 0.2.4) is two allocations, its value and its subscriber set, each an `Arc<RwLock<_>>`
  ([source](https://docs.rs/crate/reactive_graph/0.2.4/source/src/signal/arc_rw.rs), read 2026-12-21).
  These engines are single-threaded or keep far less per node: lithia's record holds its scheduling lock,
  epoch entries, support counts and stamps, which its thread-safe protocol needs (spec §7, §10, §11.4),
  so the lesson taken is the split, not their sizes.
- **What a split costs.** A cold part made at creation costs an allocation for each node that needs it; one
  made lazily needs a race-free first write (a `OnceLock` or a compare-and-swap), and every read of a moved
  field loads one more pointer. Chilimbi et al. split only fields their profiles showed cold, and so does
  this round: the survey's table of who uses each field is that profile.

## Two words where one would do

The header's pointer to the stamp record, and each sub-node read's, is an `Arc` of an unsized slice: two
words, the pointer and the slice's length.

- triomphe's `ThinArc<H, T>` "solves this by storing the length in the allocation itself", making the
  pointer one word, functionally `Arc<(H, [T])>`
  ([thin_arc.rs](https://docs.rs/crate/triomphe/0.1.15/source/src/thin_arc.rs), read 2026-12-21). servo_arc
  has the same type. The record already stores its slot count, `count`, in itself, so the length is there
  to recover.
- A handle's `HandleCount` is an `AtomicBool` and a `OnceLock<Arc<Lease>>`, 24 bytes with 7 of padding. A
  flag kept in the low bits of an aligned pointer is the usual way to make that one word; Rust 1.84
  (2025-01-09) stabilized the strict provenance API that lets such a pointer be built and taken apart in a
  way Miri can check ([LWN, 2025-01-10](https://lwn.net/Articles/1004656)). It needs `unsafe`.

## Hot atomics beside each other

The fields a read loads without a lock (`phase`, `version`, the value's word) and the fields writers take
(`write`, the scheduling lock's word) are a few dozen bytes apart in the header.

- crossbeam pads to 128 bytes on x86-64 because, "starting from Intel's Sandy Bridge, spatial prefetcher is
  now pulling pairs of 64-byte cache lines at a time"
  ([cache_padded.rs](https://docs.rs/crossbeam-utils/latest/src/crossbeam_utils/cache_padded.rs.html), read
  2026-12-21, citing Intel's optimization manual). Padding grows the record, against this round's goal; what
  fits the goal is ordering, so the fields a read loads share a line with each other and not with the lock
  words writers change, within the bytes the record has. On two cores the effect can't be seen
  ([PROTOCOL](../PROTOCOL.md#decision-rule)); it needs the many-core machine.

## What lithia's design rules out

- **A pool or arena of node records** shared by the process: no new global state (the protocol's
  boundaries). A pool per scope would not be global, but freeing would then depend on the scope, which
  spec §10 does not allow (a node is freed when nothing holds it).
- **Choosing the allocator.** The program chooses it; lithia is measured under glibc and mimalloc alike.
- **Fewer atomics by assuming one thread**, as the JavaScript engines do: lithia's reads take no lock and
  any thread may write (spec §6.1, §11.4), so the per-node atomics stay atomic.
- **Changing what a handle is.** Handles keep their public fields' types and stay `Send + Sync`; only their
  inside may change.
- **Records sized by what a body may do**, decided by restricting bodies: no constraints on `node!`. What
  the macro already knows without restricting anything (whether the node is a source, whether it is
  keyed, whether its body is synchronous) may choose a record's shape.
