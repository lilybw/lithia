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
