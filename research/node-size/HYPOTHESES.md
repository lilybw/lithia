<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Step 3's hypotheses, from [the survey](survey/README.md) of the base `2571147` and the sources in
[design](design/README.md), each with its idea, evidence, expected effect and disproof, what it puts at risk
and its cost; then step 4's cull, as proposed and as [the maintainer decided it](#maintainers-decisions-2026-12-21).
Figures are bytes asked unless they say "served", which is as glibc 2.39
or mimalloc would serve them ([PROTOCOL](PROTOCOL.md#instrument)). The reference kinds are a source (1 128
bytes asked, 1 152 served by glibc, 1 376 by mimalloc) and a derived node run once (1 384, 1 488, 1 640).

The post-rc.4 review (snapshot `538c0ab`) left two candidates here. The survey refines the first into
hypotheses 1, 2, 3 and 7: the record is 1 040 bytes with its counts, not 1 048; the scheduling state's
creator-only part is 104 bytes and its rare parts 66, not about 250; and the run slot and handover turn out
to share nothing, so they can share their bytes (hypothesis 1), which the review did not see. The second
becomes hypothesis 5: a handle is 48 bytes, and the survey finds where that reaches a node's heap, its
body's captures.

## 1. The run slot and the handover share their bytes

- **Idea:** `Sched::run` (an `Option<RunSlot>`, 80 bytes) and `Sched::handover` (a `ServedList`, 56) are never
  both in use: `Sched::check` asserts "a handover beside a run in flight" never happens, and a run's start
  takes the handover as its served list (`lifecycle.rs`). One enum, idle with a handover or running with a
  slot, holds either in 80 bytes.
- **Evidence:** survey, [the record](survey/README.md#the-record) and [who uses what](survey/README.md#who-uses-what):
  run state is 178 of `Sched`'s 456 bytes. No literature needed: it is the standard use of an enum for
  states that exclude each other.
- **Expected effect:** every node 56 bytes less; the record 968, its allocation 984 (992 with `test-util`):
  under 1 024 in every build, so mimalloc's 1 024-byte class (256 bytes less a node served, 16% of a
  derived node) and glibc's per-thread cache (64 bytes less served). Instructions unchanged within 1%.
  **Disproved** if the layout stage shows the record's allocation above 1 024, or a run's instructions
  (`deep`, `broad`, `avoidable`, `store`, `cell-outputs`) rise by more than 1%.
- **At risk:** the scheduling lock's invariants (spec §11.4); the loom models and `Scheduling.tla` model
  the same states, which the enum can only restrict. The record-size test is re-enabled at 1 008 with it.
- **Cost:** small: `sched/mod.rs`, `run_slot.rs`, `lifecycle.rs`, `propagate.rs`, `teardown.rs`.

## 2. Fields that need no storage of their own

- **Idea:** two header fields keep what the record already knows. `value_type` (a `TypeId`, 16 bytes) is read
  only by a keyed reclaim's match (`reclaim.rs`), where the candidate's vtable gives it
  (`as_any().type_id()`). `chain_root` (24 bytes: `Own`, `Of(WeakNodeRef)`, `Joined`) becomes an
  `Option<WeakNodeRef>` (16), its two empty cases told apart by whether the node has parents.
- **Evidence:** survey, [who uses what](survey/README.md#who-uses-what) (the keyed and edge groups); the
  review's step (a), refined: the review moved `value_type` into the keyed state, which saves nothing while
  that state is inline.
- **Expected effect:** every node 24 bytes less. Alone, the record's allocation is 1 016 (1 024 with
  `test-util`), the same classes as hypothesis 1; with it, 960, headroom for fields later changes add
  (rc.3's own changes took the record past the test's 1 000 bytes, [README](README.md#why)). **Disproved** if
  the record shrinks by less than 24 bytes, or a keyed reclaim (lithia-bench's keyed-rows benchmark) takes
  more than 1% more instructions.
- **At risk:** keyed reclaim's identity (spec §10.1, Keyed nodes); unframed writes' chain roots (spec §7.2,
  Framing), whose tests and validation cases cover both empty cases.
- **Cost:** small: `header.rs`, `reclaim.rs`, `create.rs`.

## 3. A record composed of the parts each kind of node needs

As proposed, this hypothesis moved the header's rarely used fields into two boxed parts (about 250 bytes). The
maintainer widened it (2026-12-21): different headers for different kinds of node, built as a record composed
at compile time of the parts each kind needs.

- **Idea:** split the record into a core every node has (identity, state and the read path, its children,
  the counts that keep it alive, the scheduling lock) and parts, each present only in the kinds that need it.
  Parts the `node!` form decides are chosen at compile time and take no bytes where absent: a body and its
  run state (derived nodes, async blocks, a source with outputs; a plain source is never framed or seeded,
  `write.rs`), parents and their edges, a comparator, a keyed identity, the targets a body writes, an async
  block's run and lease, outputs. Parts only a run can decide (created in a run, a creator's generations,
  the writers of a target, change streams) are made when they arise, since deciding them at compile time
  would restrict bodies. Each field has one role.
- **Evidence:** survey, [who uses what](survey/README.md#who-uses-what): about 360 bytes of the header serve
  keyed nodes, creators, writers, streams and async blocks, and 178 of run state, 72 of parent edges and the
  body's 56 serve nothing in a plain source. Structure splitting by measured use (Chilimbi et al., PLDI
  1999); an ECS keeps entities with the same set of components together, one archetype for each
  combination ([design](design/README.md#fields-few-nodes-use-in-every-node); the bundle's sources).
- **Expected effect:** a plain source's record allocation about 400 bytes (mimalloc's 448-byte class or
  below, from 1 280), a plain derived node's about 700 (the 768-byte class); every kind keeps no more bytes
  than at the base, and a keyed node, a node created in a run, a creator or a writer target gains at most
  one allocation for the parts made when they arise. **Disproved** if a plain source's record allocation
  stays above 512 bytes or a plain derived node's above 768, or any kind keeps more bytes than at the base.
- **At risk:** nothing the maintainer guards beyond behaviour and the public API: a typed handle must reach
  its node's value without naming the parts, and the engine must reach every part through the nodes it
  holds type-erased. Loom and TLA+ models, tests and kept mutations may be rewritten to follow.
- **Cost:** large: the record, the header, the scheduling state, node creation and the macro's choice of
  parts; the [bundle](parts-per-kind/README.md) lays out the designs.

## 4. One word for the stamp record's pointer

- **Idea:** the header's `stamps` and each sub-node read's `versions` are `Arc`s of an unsized slice, two
  words each. The record stores its slot count already, so a thin pointer (as triomphe's `ThinArc`) needs
  one.
- **Evidence:** survey, [the record](survey/README.md#the-record) and the derived node's sub-node box (48
  bytes, one read); [design](design/README.md#two-words-where-one-would-do).
- **Expected effect:** 8 bytes less in every header and in each read: a source 8 bytes less, a derived node
  16 (the box 40 instead of 48). **Disproved** if a read of stamps (`SubNodeRecord::stamp_for`,
  `Slots::newest`) takes more instructions.
- **At risk:** `#![deny(unsafe_code)]` (a named exception, Miri) or a dependency whose counts loom does not
  see; stamps are read on every release (spec §7.6).
- **Cost:** medium.

## 5. Handles of 32, then 16 bytes

- **Idea:** a handle is a place (24 bytes: a node, or an output's host and cell) and a `HandleCount` (24: an
  `AtomicBool` and a `OnceLock<Arc<Lease>>`, 7 of them padding). (a) The count as one word, the flag in
  the low bit of the lease pointer: a handle of 32 bytes. (b) An output's place as one pointer to a record
  holding host and cell: 16 bytes.
- **Evidence:** survey, [the heap each kind keeps](survey/README.md#the-heap-each-kind-keeps): a derived
  node's body closure is 64 bytes, 48 of them its parent's handle; the sub-graph's is 112, two handles.
  Tagging an aligned pointer's low bits under the strict provenance API, stable since Rust 1.84
  ([design](design/README.md#two-words-where-one-would-do)).
- **Expected effect:** 16 bytes (a) or 32 (b) less per captured dependency in each body's closure: a
  derived node 1 368 or 1 352 bytes (1-2%); a structure of handles a third or two thirds smaller.
  **Disproved** if the heap of handle-heavy cases does not fall, or a handle's clone and drop (25 ns) or
  a read through an output's handle gets slower.
- **At risk:** `#![deny(unsafe_code)]` (a named exception, Miri); handles' public fields keep their types.
- **Cost:** medium (a), large (b).

## 6. Fewer allocations per node

- **Idea:** three allocations a node makes that inline storage or a word avoids: one parent kept inline in
  `parents` (a vector of one `NodeRef` today, 16 bytes on the heap), the parent ids inline for one parent (8
  on the heap), and `()` as a word type, so an effect's value needs no `Arc<()>` (16).
- **Evidence:** survey, [the heap each kind keeps](survey/README.md#the-heap-each-kind-keeps): a derived node
  is 7 allocations, an effect 8; glibc serves each request of 8 or 16 bytes from a 32-byte chunk
  ([design](design/README.md#a-record-just-past-a-size-class)).
- **Expected effect:** a derived node 5 allocations and 24 bytes less (64 less served by glibc), an effect 5
  and 40 less (96), a host-node and a sub-graph one less each; a creation 11 allocations in `create`
  instead of 13, and fewer instructions. **Disproved** if any kind keeps as many allocations, or the
  header grows by more than 8 bytes for the inline ids.
- **At risk:** disposal takes the parents (spec §10.5); reads of `()` values (`Ref<()>`).
- **Cost:** small: `create.rs`, `header.rs`, `word.rs`, disposal.

## 7. The fields a run reads on as few lines as possible

- **Idea:** order the header (`#[repr(C)]`) so that what a read and a run's start load (`phase`, `version`,
  `runs`, the value's word, `stamps`, `sub_nodes`) sits on one or two lines, apart from the lock words
  writers change.
- **Evidence:** the record spans 16 or 17 lines of 64 bytes; crossbeam's reason for 128-byte padding on x86-64
  ([design](design/README.md#hot-atomics-beside-each-other)); structure splitting's field reordering.
- **Expected effect:** fewer simulated L1 misses per run in graphs larger than the cache (`broad`, `tree`),
  no change in bytes; on many cores, reads that writers' lock words don't disturb. **Disproved** if
  callgrind's L1 misses per run do not fall.
- **At risk:** `repr(C)` gives up rustc's reordering, so the size must be kept by hand.
- **Cost:** medium.

## 8. One subscriber inline instead of two

- **Idea:** `Subscribers` keeps two children inline (80 bytes); keep one.
- **Evidence:** survey: an effect has no children, a chain's nodes one each; each inline slot is 32 bytes.
- **Expected effect:** every node 32 bytes less; a node with two or more children one allocation more, at its
  second child. **Disproved** if bytes fall by less than 32 or the set-up of `broad`, `diamonds` or `tree`
  allocates more than one more per node with two children.
- **At risk:** the guard on allocations per node created.
- **Cost:** small.

## 9. A smaller epoch entry

- **Idea:** `Entry` is 80 bytes, and every node that has been in an epoch keeps a buffer of one (88 bytes):
  its diagnostic `origin` and its inline writer set could go, to 64.
- **Evidence:** survey: the entries buffer, 88 bytes in every derived node.
- **Expected effect:** 16 bytes less a derived node. **Disproved** if a run's instructions rise.
- **At risk:** cut diagnostics (spec §7.4), and the entry is on every run's path.
- **Cost:** small to medium.

## 10. Fewer transient allocations a creation

- **Idea:** of a creation's 13 allocations in `create`, 6 are freed by the time it settles: support counting's
  list, the operation's lists, the end of the first run's list, `Change::finish`'s one-element list and
  the body boxed for its run. Reused buffers would spare them.
- **Evidence:** survey, [what a creation allocates](survey/README.md#what-a-creation-allocates);
  `docs/to_be_profiled.md` names `Change::finish`'s.
- **Expected effect:** a creation about 6 allocations and 330 bytes fewer; none in what a node keeps.
- **At risk:** the lifetime code and its models.
- **Cost:** medium.

## 11. The stamp record inside the record

- **Idea:** embed a plain node's 72-byte stamp record in its record, sparing an allocation and the `Arc`'s
  counts.
- **Evidence:** survey: every node's second allocation is its stamp record, 88 bytes.
- **Expected effect:** one allocation less a node, 16 bytes of counts; the record 72 bytes larger.
- **At risk:** children hold their parents' stamp records (spec §7.6) after the parent is disposed, so they
  would hold its whole record.
- **Cost:** large.

## 12. Test-only fields behind `test-util`

- **Idea:** keep fields only tests read out of release builds.
- **Evidence:** the record has two: `Sched::trace` and `Lifetime::counted`, both `#[cfg(feature =
  "test-util")]` already, so a release build pays nothing for them (8 bytes with the feature, spec §15).
- **Expected effect:** none in release builds.

## Cull (step 4), as proposed

The [maintainer's decisions](#maintainers-decisions-2026-12-21) below replace its waves.

Each hypothesis's worth if it succeeded and were adopted: the share of the goal variable it addresses
times the part it removes, against its cost and what it puts at risk. Derived node, run once:

| # | bytes asked | served, glibc | served, mimalloc | allocations | cost | decision |
|---|---:|---:|---:|---:|---|---|
| 1 | −56 (−4%) | −64, into the per-thread cache | −256 (−16%) | 0 | small | **go**, wave 1, experiment `record-under-1k` |
| 2 | −24 (−2%) | −32 | −256 alone, 0 after 1 | 0 | small | **go**, combined with 1 |
| 3 | ≈ −250 (−18%) | ≈ −256 alone, −336 with 1 and 2 | −384 alone, −512 with 1 and 2 (−31%) | +1 for keyed, created, writing and creating nodes | large | **go**, wave 2, experiment `cold-parts` |
| 4 | −16 (−1%) | −16 | −8 | 0 | medium, `unsafe` | later |
| 5 | −16 to −32 (−1-2%) | the same | the same | 0 | medium to large, `unsafe` | later |
| 6 | −24 (−2%) | −64 (−4%) | −24 | −2 | small | **go**, wave 1, experiment `fewer-allocations` |
| 7 | 0 | 0 | 0 | 0 | medium | later, after 3 |
| 8 | −32 (−2%) | −32 | 0 at any class within reach | +1 at a second child | small | later |
| 9 | −16 (−1%) | −16 | −16 | 0 | small to medium | dropped |
| 10 | 0 kept | | | −6 transient a creation | medium | dropped from this round |
| 11 | −16, record +72 | | | −1 | large | dropped |
| 12 | 0 | 0 | 0 | 0 | | dropped |

- **1 and 2** together take the record under both thresholds with room to spare, at small cost and no new
  allocation. They touch different code but share their effect, the class the record falls in, so they are
  one experiment, measured after each, which the layout stage's exact figures attribute (4.1).
- **3** is the round's largest saving, and the only one that reaches mimalloc's 768-byte class. Its worth
  depends on what 1 and 2 leave (the class it reaches), and its design on whether they were adopted, so it
  goes in the second wave (4.2), from the base, judged with wave 1's result. Its two parts share their
  effect and are one experiment, measured after each.
- **6** is independent of the others (other fields, other allocations) and cheap: wave 1, beside 1 and 2.
- **4** saves 8 or 16 bytes and needs `unsafe` or a dependency loom can't see into: later, worth trying only
  if, after the second wave, the record sits within 8 bytes of a class.
- **5** moves the goal variable by 1-2%; its larger effect is on structures users fill with handles, which
  this round does not measure, and it needs `unsafe`: later, for a round on handles.
- **7** moves no bytes and should order the fields that are left once 3 has moved the cold ones; its
  many-core effect needs the 16-core machine: later, after 3, judged by callgrind's L1 misses.
- **8** reaches no class boundary from any state the go hypotheses leave (960 and about 710 sit well inside
  the 1 024 and 768 classes): later, if one comes within 32 bytes.
- **9** saves 1% and touches every run's path and the cut diagnostics: dropped.
- **10** changes nothing a node keeps; it is creation cost, a guard variable here, and belongs to a round
  on creation, or to the one-line fix `docs/to_be_profiled.md` already names for `Change::finish`:
  dropped from this round.
- **11** would make a disposed parent's whole record outlive it in its children, and grows the record by
  72 bytes, which undoes 1: dropped.
- **12** has nothing left to do: both test-only fields are gated already: dropped.

Waves: the first runs `record-under-1k` (1, 2) and `fewer-allocations` (6) in parallel; the second runs
`cold-parts` (3) once the first has reported. The maintainer approves this cull before either starts; she
decided it with the changes below.

## Maintainer's decisions (2026-12-21)

The maintainer decided the cull with these changes, which replace the waves above:

| # | decision | reason |
|---|---|---|
| 1 | **dropped** | each field of the record has one role; the run slot and the handover sharing a field gives one field two |
| 3 | **go first**, widened to a record per kind, experiment [`parts-per-kind`](parts-per-kind/README.md) | different headers for different kinds, composed at compile time; this restructuring changes what every other hypothesis would touch, so it comes first |
| 2, 6 | **after 3**, if they still apply | `value_type`, `chain_root`, the parent lists and the effect's value may land in parts of their own, which would change or settle them |
| 4, 5, 7, 8 | later, as above | |
| 9-12 | dropped, as above | |

- This is not a performance round: the goal is the record's structure and the bytes each kind keeps, and
  performance gains are incidental. Many-core effects (hypothesis 7's, the memory a creation touches) are
  not a priority.
- Rewriting tests, loom and TLA+ models, kept mutations or internal tooling counts against no hypothesis;
  behaviour and the public API are the hard guards.

Later the same day, once [parts-per-kind](parts-per-kind/README.md) had reported (verdict combine):

| # | decision | reason |
|---|---|---|
| 3 | **accepted as parts-per-kind built it**, a derived node's record at 784 bytes; then **widened again**, experiment [`compile-time-parts`](compile-time-parts/BUNDLE.md) | as much as possible at compile time, whatever it costs in type parameters: one type parameter per part, present or absent, with defaults, `Node<K, …>` the general parent and type aliases for the common kinds; the parts a creation decides (created in a run, the runtime) chosen among compiled variants at creation; only parts that arise during a node's life boxed |
| 2 | after `compile-time-parts` | its `value_type` half is done (in the keyed identity); `chain_root` as an `Option` is in parts-per-kind's `ParentEdges` still |
| 6 | after `compile-time-parts` | the parent list, its ids and an effect's `Arc<()>` are as they were |

- The record-size test is re-enabled with glibc's cap: every kind's record allocation, with the `Arc`'s
  counts, at most 1 040 bytes, for now.
