<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Written in step 3, each with its idea, evidence, expected effect and disproof, what it puts at risk, and
its cost; culled in step 4. The candidates below came from the post-rc.4 review (snapshot 538c0ab) and
wait for step 3's survey to confirm or drop them.

## Candidate: the record crosses the 1 KiB size class

- Idea: the node record is 1 032 B, 1 048 B with the `Arc`'s counts. That is past glibc's tcache limit
  (1 032 B) and inside mimalloc's 1 280-byte class, so about 230 B per node is lost to rounding. Many fields
  serve few nodes: in the header, keyed state (~56 B), `value_type: TypeId` (16 B, read only by keyed
  reclaim), lease, trial, `held_by`, writers, the `changes` channel and `block_run`; in `Sched`, the run slot
  and handover (~136 B, unused by sources) and ~250 B used only by creators and chain roots.
- Steps, cheapest first: (a) move `value_type` into `KeyedState` or store a `fn() -> TypeId`, and make
  `ChainRoot` an `Option<WeakNodeRef>` plus a flag, for the first 24 B; (b) a lazily boxed cold record for
  creator, keyed and trial state; (c) hot fields grouped by cache line, so a reader's `phase` load does not
  share a line with the scheduling lock's word.
- Expected: one size class lower in both allocators; fewer lines touched per create and free.
- Disproof: no change in create/free cost or bytes per node in the layout stage and DHAT, or the boxed
  cold record costs more on creator-heavy cases (`mesh-create`, keyed) than it saves elsewhere.
- Evidence to gather first: the profiling layout stage's sizes (struct sizes are hand-worked so far) and the
  baselines that match a node's real allocations.
- Puts at risk: the ignored record-size test, to be re-enabled with a 1 008-byte limit.

## Candidate: handles at 16 bytes

- Idea: a handle is 48-56 B: a `Place<K>` (24-32 B, an output place carries host and cell) plus a
  `HandleCount` (an `AtomicBool` and an `OnceLock<Arc<Lease>>`, 24 B). Make `HandleCount` one tagged word
  (0 outside, 1 internal, else a lease pointer with the low bit set) and an output place one `Arc` to a
  per-output record holding host and cell.
- Expected: about a third less memory for structures full of handles; cheaper clones.
- Disproof: no change in the memory of handle-heavy cases, or a slower read through the extra hop.
- Puts at risk: `Ref`'s size assertion's neighbours; add one for handles.
