<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# parts-per-kind: a record composed of the parts each kind of node needs

The first experiment of the [node-size round](../README.md), on `rc4/research/node-size/parts-per-kind`
from the base `d9373ff`. Its bundle is the hub's `research/node-size/parts-per-kind/README.md`; this file
pre-registers the hypothesis, the design and the guarantees before the engine changes (protocol step 6.1).
The write-up follows below once the results exist.

## Hypothesis

Hypothesis 3 of the round, as the maintainer widened it on 2026-12-21: a node's record can be built from a
core every node has and parts that only some kinds need, each part present only where the kind needs it:
chosen at compile time where the `node!` form decides it, taking no bytes where absent, and made when it
arises where only a run decides it. Each field has one role.

- **Expected:** a plain source's record allocation falls from 1 040 bytes to about 400 (mimalloc's 448-byte
  class or below), a plain derived node's to about 700 (the 768-byte class). No kind keeps more bytes than at
  the base. A keyed node, a node created in a run, a creator and a node that bodies write gain at most one
  allocation each, for the parts made when they arise.
- **Disproved** if a plain source's record allocation stays above 512 bytes, or a plain derived node's above
  768, or any of the ten kinds of the layout stage keeps more bytes than at the base.

## Design

The bundle's option A: a record generic over its parts, absent parts zero-sized, with the parts only a run
decides boxed as in B.

- **The kind as a type.** `Node<K, N: NodeKind>`, where `N` is one of three kinds the creation function
  names at compile time: a plain source (`node!(value)` and a source host-node), an async source block and a
  derived node. The expansion already calls one creation function per form (`expand/create.rs`,
  `expand/hosts.rs`), so the macro's output does not change. `NodeKind` names each part as an associated
  type, so a part is included or left out per kind by the type alone:
  - the code: the body and comparator behind their lock, or for a plain source the comparator alone;
  - the parents' edges (`parents`, `parent_ids`, `chain_root`), for derived nodes;
  - the body's own state (`targets`, `sync_body`, `heavy`), for nodes with a body;
  - the async block's run id and lease (`block_run`, `lease`), for async source blocks;
  - the run state under the scheduling lock (`entries`, `run`, `handover`, `ran_at`, `whole_deferred`,
    `rate`), for nodes with a body. A plain source never runs and is never framed or seeded (`write.rs`,
    `deliver.rs`), so its run part is zero-sized.
- **The header's unsized tail.** The header ends in the kind's parts: `HeaderRecord<T: ?Sized>`, whose last
  field holds the form's parts and the scheduling lock, `Mutex<SchedRecord<R>>`, whose state in turn ends in
  the run part `R`. `&HeaderRecord<KindParts<N>>` coerces to `&Header`, `HeaderRecord<dyn HeaderTail>`, and
  the scheduling state to `Sched`, `SchedRecord<dyn RunPart>`, so `AnyNode::header()` and `lock_sched()`
  keep their call sites; a part is reached through an accessor returning `Option<&Part>`, constant per
  type. No `unsafe`.
- **Typed handles.** `TypedNodeRef<K>` becomes `Arc<dyn TypedNode<K>>`, upcast to `NodeRef` where the
  engine erases it (trait upcasting, Rust 1.86); a handle reaches its value through the vtable. The run
  future stays generic over the value type alone and reaches a runnable node's value and code through one
  typed view all runnable kinds share. Keyed reclaim's downcast names the kinds it may find.
- **Parts decided at creation or by a run, boxed.** Made when they arise, each behind one pointer:
  - created in a run: `creator`, `lineage`, `held_by`, `undecided`, made at creation;
  - a keyed node's identity: `key`, `inputs`, `reads_given`, `value_type`, made at creation. The `key`
    option reaches the engine at run time, through `Options`, which keyed and unkeyed forms share; a type
    parameter for it would change every creation function the expansion calls, so this experiment boxes
    it and measures what the pointer costs;
  - a creator's generations: `generation`, `keyed`, `holdover`, `root_lineage`, `gated`, `suppress_in`,
    inside the scheduling state, made at the first creation or cut under the creator's lock;
  - the writers of a target, made when the first writer registers.
  The change streams' sender is a pointer already (16 bytes with its lock), and a trial's claim is one
  `Arc` in each of two places; boxing either saves nothing, so they stay.
- **Each field keeps its lock or atomicity**, so the TLA+ models stay valid as they are, and each keeps one
  role.

If A's compile time or code size proves too high (the compile stage measures both), or a mechanism fails,
the fallback is B for the same parts, measured against A.

## Guarantees

Behaviour and the public API are the hard guards (the maintainer, 2026-12-21); the rest may be rewritten.

| must hold | checked by |
|---|---|
| the spec's stated behaviour | the validation cases A–CL (`cargo test -p lithia-validation`), the random differential test |
| the misuses spec §4.6 lists still fail to compile | the compile-error tests |
| nothing leaks | `live_nodes` in the validation cases |
| the public API | `tools/outline.py show crates/lithia/src --pub` and the same for `crates/macro`, identical to the base's; `.github/scripts/access.py --check` |
| stable Rust on the pinned toolchain | the build |
| no new global state, no constraints on `node!`, the same rule on and off the fast path | review |
| no `unsafe` | `#![deny(unsafe_code)]` |
| one role per field | review |

Loom models, TLA+ models, unit and edge tests that reach the engine's insides, kept mutations and expansion
snapshots may be rewritten or, where they stop compiling, disabled; each is listed in the write-up.

## Measurement

From a checkout of the hub at its frozen instrument, under the machine's build lock:
`run.py --engine rc4/research/node-size/parts-per-kind --against d9373ff --stages layout,allocations,compile
--cases create,store-create,create-writer,hub-drop,mesh-create`, published into `profile/cloud/`, the layout
stage run twice on the final commit; the new types' sizes from `-Z print-type-sizes`.

## The change

The record as built, on `rc4/research/node-size/parts-per-kind`: the restructuring is `1de1403`, its
tests `0dd7bf6`, the kept mutations `d5ca473`; measured at `d5ca473`.

- **The kinds.** `engine/graph/parts.rs` names three kinds as types, each the creation function of its
  forms picks: `PlainSourceParts` (`node!(value)`, a source host-node), `AsyncSourceParts`
  (`node!(async { … })`, an async source host-node) and `DerivedParts` (every derived form, host-nodes
  included). `new_node`, `source_node` and `derived_node` in `expand/create.rs` became generic over the
  kind; `expand/hosts.rs` names it; the macro's output is unchanged.
- **The record.** `Node<K, P: PartsOfKind>` holds `typed: Typed<K, P::Code<K>>` (the value and the code)
  and `header: HeaderRecord<KindTail<P>>`. `HeaderRecord<T: ?Sized>` keeps the core every node has and ends
  in `parts: T`; `Header` is `HeaderRecord<dyn HeaderTail>`, which `AnyNode::header()` returns, so its 252
  call sites are as they were. `KindTail<P>` holds the parents' edges, the body's state and the async
  block's part, each `PartPresent<…>` or the zero-sized `PartAbsent`, and last the scheduling lock,
  `Mutex<SchedRecord<P::Run>>`. `SchedRecord<R: ?Sized>` ends in the run part; `Sched` is
  `SchedRecord<dyn OptionalPart<RunSchedule>>`, so `lock_sched()` keeps its sites too. The engine's `Mutex`
  takes an unsized value (`engine/sync.rs`), loom's too.
- **Reaching a part.** `Header` gives `parent_edges()`, `parent_ids()`, `chain_root()`, `targets()`,
  `sync_body()`, `block()`, `lock_parents()`, and for the boxed parts `creator()`, `lineage()`,
  `holder()`, `hold_in()`, `is_undecided()`, `set_undecided()`, `key()`, `reads_given()`; `Sched` gives
  `run_state()`, `run_state_mut()`, `run_slot()`, `handover()`, `has_entries()`, `creations_mut()` and
  `body_run_state()`, which code that only a node with a body reaches (framing, seeding, a run's start and
  end) uses. Each is constant per kind behind one vtable call; a plain source answers empty.
- **Typed handles.** `TypedNodeRef<K>` is `Arc<dyn TypedNode<K>>`, upcast to `NodeRef`; `TypedNode<K>`
  gives `value()` and `code()`. `commit`, `land_item`, `publish`, `publish_host` and `run_plain` became
  functions of a header and a value cell, generic over the value type alone; the run future reaches a
  runnable node's value and code through `AnyNode::typed_any()`, one `RunnableTyped<K>` both runnable kinds
  share. Keyed reclaim's downcast (`expand/keyed.rs`, `typed`) tries the three kinds. A handle is still
  48 bytes: `Place<K>` stays 24 with the fat pointer.
- **Parts made when they arise.** `created: Option<Box<CreatedInRun>>` (`creator`, `lineage`, `held_by`,
  `undecided`; 48 bytes), made for a node created in a run; `keyed: Option<Box<KeyedIdentity>>` (`key`,
  `inputs`, `reads_given`, `value_type`; 80), made for a keyed node; `creations: Option<Box<CreatorState>>`
  (`generation`, `keyed`, `holdover`, `root_lineage`, `gated`, `suppress_in`; 128), inside the scheduling
  state, made at the first creation, gate or cut; `Sustainers::writers`, `Mutex<Option<Box<Vec<_>>>>` (16
  bytes from 32), made when the first writer registers.
- **What did not move.** The change streams' sender (16 bytes with its lock) and a trial's claim (one `Arc`
  under each of two locks) are pointers already; the chain roots' `waves` (33 bytes) were not in the design.
- **Locks.** Every field kept its lock or atomicity, so no TLA+ model's state changes; no `unsafe`.

| part | bytes | plain source | async source block | derived node |
|---|---:|:-:|:-:|:-:|
| the core (`HeaderRecord<dyn HeaderTail>`) | 248 | yes | yes | yes |
| the scheduling lock and its core state (`SchedRecord<PartAbsent>`) | 8 + 136 | yes | yes | yes |
| the value and the comparator (`Typed<K, ComparatorOnly<K>>`) | 56 | yes | | |
| the value, the body and the comparator (`RunnableTyped<K>`) | 80 | | yes | yes |
| the run state (`RunSchedule`) | 200 | | yes | yes |
| the body's state (`BodyState`: `targets`, `sync_body`, `heavy`) | 24 | | yes | yes |
| the async block (`AsyncBlock`: `block_run`, `lease`) | 24 | | yes | |
| the parents' edges (`ParentEdges`) | 72 | | | yes |
| **the record** (`Node<u64, P>`) | | **448** | **720** | **768** |

Sizes from `-Z print-type-sizes` in the layout stage's probe crate, without `test-util`, which adds 8 bytes
to every kind (the core state's `trace`). From every kind's record, `keyed` (64 bytes), `value_type` (16),
`creator` (16), `lineage` (8), `held_by` (24), the creator's six fields (128) and half of `writers` (16) left
for boxes: 272 bytes for three pointers. A plain source's leaves out, beside them, the run state, the
parents' edges, the body's state, the async block's part and the body's slot (24).

The diff against the base: 37 files, 1 626 lines in, 896 out, in `crates/lithia` and
`.github/scripts/mutations.py`; most of it in `engine/graph/{node,header,parts}.rs`, `engine/graph/sched/`,
`engine/run/future.rs`, `expand/create.rs` and the protocol's sites of the run state
(`engine/protocol/{lifecycle,propagate,link,after_unlock}.rs`), and 168 lines of tests.

**Tried and left:** none. **Deviations from the bundle:** A's three steps landed as one commit and were
measured once, at the end: on a machine whose build lock other work held for most of the day, three
measurements of intermediate records would have cost two more hours; each part's bytes are in the table
above, from the same build. The keyed identity is boxed at creation rather than a type parameter, as
pre-registered. Nothing else.

## Results

From [profile/cloud](profile/cloud/diff.md) (`run.py --engine rc4/research/node-size/parts-per-kind
--against d9373ff --stages layout,allocations,compile`, at `d5ca473`), and the layout stage again,
[profile/cloud-again](profile/cloud-again/report.md), which gives every kind the same bytes, allocations
and sites, to the byte. Served bytes follow [the round's rule](../PROTOCOL.md#instrument); the base's
match the survey's.

| kind | bytes, base → branch | allocations | served by glibc | served by mimalloc |
|---|---:|---:|---:|---:|
| a source | 1 128 → 552 (−51%) | 2 → 2 | 1 152 → 576 | 1 376 → 608 |
| a derived node, run once | 1 384 → 1 128 (−18%) | 7 → 7 | 1 488 → 1 232 | 1 640 → 1 256 |
| the same, run again | 1 384 → 1 128 (−18%) | 7 → 7 | 1 488 → 1 232 | 1 640 → 1 256 |
| an effect held by support | 1 400 → 1 144 (−18%) | 8 → 8 | 1 520 → 1 264 | 1 656 → 1 272 |
| a host-node with two outputs | 1 664 → 1 408 (−15%) | 11 → 11 | 1 824 → 1 568 | 1 928 → 1 544 |
| a sub-graph of three fields | 4 872 → 2 888 (−41%) | 15 → 15 | 5 072 → 3 088 | 5 872 → 3 184 |
| a keyed source created in a run | 1 515 → 1 068 (−29%) | 5.1 → 7.1 | 1 569 → 1 153 | 1 801 → 1 161 |
| a derived node created in a run | 1 608 → 1 400 (−13%) | 8 → 9 | 1 720 → 1 528 | 1 888 → 1 552 |
| a finished async source block | 1 216 → 912 (−25%) | 3 → 3 | 1 248 → 944 | 1 472 → 960 |
| an effect that writes a source | 1 480 → 1 224 (−17%) | 9 → 9 | 1 616 → 1 360 | 1 736 → 1 352 |

The record's allocation, with the `Arc`'s counts:

| record | base | branch | glibc chunk | mimalloc class |
|---|---:|---:|---:|---:|
| a plain source (and a source host-node, a sub-graph's sources and its record) | 1 040 | 464 | 1 056 → 480, into the per-thread cache | 1 280 → 512 |
| an async source block | 1 040 | 736 | 1 056 → 752, into the per-thread cache | 1 280 → 768 |
| a derived node (effects, host-nodes, writers, nodes created in a run) | 1 040 | 784 | 1 056 → 800, into the per-thread cache | 1 280 → 896 |

- Every kind keeps fewer bytes than at the base. A node created in a run makes one allocation more, its
  `CreatedInRun` (48 bytes); a keyed source created in a run two, that and its `KeyedIdentity` (80); every
  other kind the same number.
- The handles, the entry, the release, the sub-node box and the stamp record keep their sizes; no type grew.
- The stage's type table finds types by name, and the frozen suite's names miss the new records: its
  `Header` row now matches tokio's task header (32 bytes), and `Node<u64>` and `Sched` find nothing. The
  record's figures above come from the heap table's `new<Node<…>>` lines and from `-Z print-type-sizes`.

## Guard variables

- **Allocations per iteration**, exact at 1 CPU: `create` 13 026 and 13 026 (13.0 a node), `create-writer`
  the same, `store-create` 1 453 and 1 453, `hub-drop` 120 075 and 120 075 (12.0 a node), `mesh-create`
  5 207 and 5 198, within the 0.3% its trial order moves it by. **Bytes per iteration:** `create`
  1 795 119 → 1 538 545 (−14%, 1 793 → 1 537 a node), `store-create` 240 022 → 206 682 (−14%), `hub-drop`
  19 408 872 → 16 848 296 (−13%), `mesh-create` 749 425 → 735 132 (−2%).
- **`node!`'s compile time**, ms a unit, base → branch, the fastest of the stage's repeats, each engine
  measured once: to check, source 1.46 → 1.56, derived 3.92 → 2.68, derived-4 4.58 → 4.51, options
  4.45 → 3.33, async 6.19 → 5.07, generator 5.89 → 4.64, keyed 5.38 → 3.70, outputs 11.51 → 8.33, fields
  7.97 → 8.22, source-host 10.14 → 7.43; to build in release, 1.83 → 2.20, 15.70 → 11.61, 38.66 → 23.48,
  21.71 → 11.35, 24.40 → 19.21, 33.43 → 25.38, 27.16 → 18.33, 38.24 → 32.38, 22.26 → 17.67,
  19.26 → 20.89. The base ran after the branch on a machine other work shares, and is slower in most forms
  by more than the branch could change them; these say only that no form got markedly slower. The
  expansion is the same, line for line.
- **Code size:** lithia-bench's runner, `.text` 2 059 511 → 2 197 479 bytes (+6.7%), from the `AnyNode`
  and `TypedNode` vtables and creation functions instantiated per value type and kind; the layout stage's
  `hold` program, 1 167 246 → 1 182 398 (+1.3%).
- **Instructions:** not measured; the trace stage is optional in this round.

## Checks

- `check.py` on the measured engine (`d5ca473`, checked at `83b5c66`): every step passes: fmt, clippy (all
  four), doc, test (703 passed, 0 failed, 2 ignored: the record-size test and the size printer),
  features-off, tools, profiling, spec-refs, access, mutations, mypy. Its mutations step had found eleven
  kept mutations stale at `0dd7bf6`, their lines moved; `d5ca473` rewrote them.
- The validation cases (99), the compile-error tests and the edge tests (290) pass.
- The public outline of lithia, lithia-macro and lithia-parsing (`outline.py show … --pub`, every folder)
  is the base's in every `pub` item; it differs only in `impl` lines of crate-private traits for
  crate-private types. `access.py --check` passes.
- Kept mutations rewritten for the moved lines, each the same change: W4, P11, E2, E5, I7, N101 (edge
  tests), K3, W6, W13, W19, W21 (loom tests). `mutations.py W4 P11 E2 E5 I7 N101`: each is still caught.
  The loom ones wait for adoption, with `check.py full`.
- Not run, as the bundle allows: `check.py full` (loom), `tlc.py --tier quick`, Miri.
- **Disabled:** nothing. **Rewritten:** `engine/graph/sched/tests.rs` (a scheduling state with a run part
  on its own, `Box<Sched>`; run state and creator state through their accessors), `engine/lifetime/support/
  tests.rs` (the boxed writers and holder), `engine/run/future.rs`'s test (the body through `code()`), and
  `engine/graph/node.rs`'s record-size tests, per kind. Three tests of a generation's members need a node
  that keeps its creation part without a runtime: `expand/create.rs` makes one under `cfg(test)`
  (`source_as_creation`, a thread-local flag).

## Conclusion

**The hypothesis is disproved as pre-registered**, by 16 bytes: a plain derived node's record allocation is
784 bytes, above the 768 the disproof names (mimalloc's 896-byte class, from 1 280). The other conditions
hold: a plain source's allocation is 464 bytes (≤ 512; mimalloc's 512-byte class, not the 448 expected),
and no kind keeps more bytes than at the base. Under glibc every record now goes through the per-thread
cache (≤ 1 032 bytes), which none did.

**Verdict: combine.** The structure does what the maintainer asked of it, a record per kind composed at
compile time with absent parts taking no bytes, behaviour and the public API unchanged, and every kind 13-51%
smaller, so it is the base the rest of the round builds on; its derived node reaches the 768-byte class only
with 16 more bytes from another change. On top of it, the candidates, none measured:

- hypothesis 2's `chain_root` as `Option<WeakNodeRef>` (now in `ParentEdges`, −8 for derived nodes); its
  `value_type` half is done here, in the keyed identity;
- the two creation boxes as one, made for a node created in a run or keyed (−8 in every record, one
  allocation fewer for a keyed node created in a run);
- the chain roots' waves (`waves`, `waves_floor`: 32 bytes in every record) boxed when a write first goes
  unframed there: −24 in every kind, a plain source 424 (440 with its counts, mimalloc's 448-byte class) and
  a derived node 744 (760, the 768-byte class); a source written unframed makes one allocation more;
- hypothesis 6 (the parent lists, the effect's value) still applies as it was: the parent list, its ids and an
  effect's `Arc<()>` are unchanged here.
