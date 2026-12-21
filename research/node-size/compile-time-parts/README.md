<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# compile-time-parts: every part a call site or a creation decides, a type parameter

The second experiment of the [node-size round](../README.md), on `rc4/research/node-size/compile-time-parts`,
on top of [parts-per-kind](../parts-per-kind/README.md). Its bundle is the hub's
`research/node-size/compile-time-parts/BUNDLE.md`; this file pre-registers the hypothesis, the design and the
guarantees before the engine changes (protocol step 6.1). The write-up follows below once the results exist.

| | |
|---|---|
| base | `6143495`, `research-and-development` with inferred async bodies |
| parent | `4358f34`: parts-per-kind (`44fb8d3`) with the base merged in; `check.py` passes on it (715 tests) |
| instrument | the hub's profiling suite at `39a09f5`, frozen |

## Hypothesis

Every part of a node's record that its `node!` call site decides, or its creation decides, can be a type
parameter of the record, so a part is present only in the records whose kind has it, inline, never boxed; only
parts that arise during a node's life stay boxed.

- **Expected**, against the parent: the keyed identity's and the creation part's pointers (16 bytes) leave every
  record, the chain roots' waves (32) become one pointer (8), the runtime handle (16) leaves the records of plain
  sources that do not need it, and the write targets (16) the records of nodes whose bodies write nothing. Each
  record's allocation, with the `Arc`'s counts:

  | record | parent | expected |
  |---|---:|---:|
  | a plain source of a `u64` (no runtime needed) | 464 | 408 (mimalloc's 448-byte class, from 512) |
  | a derived node, synchronous, writing nothing | 784 | 728 (inside the 768-byte class) |
  | a derived node whose body writes | 784 | 744 |
  | an async source block | 736 | 672 |

  A keyed source created in a run keeps two allocations fewer (its two boxes inline), a derived node created in a
  run one fewer; no kind keeps more bytes or more allocations than in the parent.
- **Disproved** if a plain source's record allocation is not below 464 bytes, a derived node's is above 784, or
  any of the layout stage's ten kinds keeps more bytes or more allocations than in the parent.
- `node!`'s compile time and the code size are reported, not judged.

## Design

### The record

```rust
pub(crate) struct Node<
    K: NodeValue,
    Code: CodePart<K>,
    Parents: OptionalPart<ParentEdges> = PartAbsent,
    Run: OptionalPart<RunSchedule> = PartAbsent,
    FastPathHint: OptionalPart<SlowRunHint> = PartAbsent,
    Writes: OptionalPart<WriteTargets> = PartAbsent,
    Block: OptionalPart<AsyncBlock> = PartAbsent,
    Keyed: OptionalPart<KeyedIdentity> = PartAbsent,
    InRun: OptionalPart<CreatedInRun> = PartAbsent,
    Runtime: OptionalPart<RuntimeHandle> = PartAbsent,
> {
    typed: Typed<K, Code>,
    header: HeaderRecord<KindTail<Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime>>,
}
```

The form's parameters first, a creation's last. `KindTail` holds the parts and ends, as in parts-per-kind, in the
scheduling lock, `Mutex<SchedRecord<Run>>`; `HeaderRecord<dyn HeaderTail>` and `SchedRecord<dyn
OptionalPart<RunSchedule>>` are how the engine reaches them, as before. `HeaderTail` gains one accessor per new
part, each constant per type behind its one vtable call: `keyed()`, `created_in_run()`, `write_targets()`,
`slow_run_hint()`, `body_is_sync()` (whether the fast path's hint is present: only a synchronous body runs on the
fast path, so `sync_body` becomes the type's constant), `runtime()` and `take_runtime()`. `Header`'s accessors
(`creator()`, `lineage()`, `holder()`, `key()`, `targets()`, `sync_body()`, …) keep their signatures.

| part | fields | class | decided by |
|---|---|---|---|
| `Code`: `Mutex<BodyAndComparator<K>>` or `ComparatorOnly<K>` | body, comparator | a | the form |
| `Parents`: `ParentEdges` | `parents`, `parent_ids`, `chain_root` | a | the form: derived forms |
| `Run`: `RunSchedule` | entries, run slot, handover, … | a | the form: forms with a body |
| `FastPathHint`: `SlowRunHint` | `heavy`; `sync_body` becomes its presence | a | sync or async: the creation function each form and the inferred-async rules call |
| `Writes`: `WriteTargets` (new, from `BodyState`) | `targets` | b | whether the captures recorded a node they may write, at creation |
| `Block`: `AsyncBlock` | `block_run`, `lease` | a | the form |
| `Keyed`: `KeyedIdentity` (inline) | `key`, `inputs`, `reads_given`, `value_type` | a | the `key` option, as the type of `Options<K, Key>` |
| `InRun`: `CreatedInRun` (inline) | `creator`, `lineage`, `held_by`, `undecided` | b | whether a run is creating the node |
| `Runtime`: `RuntimeHandle` (new, from the header) | `runtime` | b for plain sources, present for every kind with a body | at creation |

Boxed as before, since they arise during a node's life: the creator's generations (`CreatorState`), a target's
writers, and now the chain roots' waves (`waves`, `waves_floor`), boxed when a write first goes unframed there.
The change streams and a trial's claim stay pointers. `BodyState` goes: its three fields are the `Writes` and
`FastPathHint` parts and the type's constant.

### The aliases

```rust
type LockedBody<K> = Mutex<BodyAndComparator<K>>;
type PlainSourceRecord<K, Keyed = PartAbsent, InRun = PartAbsent, Runtime = PartAbsent> =
    Node<K, ComparatorOnly<K>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, Keyed, InRun, Runtime>;
type AsyncSourceRecord<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> =
    Node<K, LockedBody<K>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, Writes, PartPresent<AsyncBlock>,
         Keyed, InRun, PartPresent<RuntimeHandle>>;
type SyncDerivedRecord<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> =
    Node<K, LockedBody<K>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, Writes,
         PartAbsent, Keyed, InRun, PartPresent<RuntimeHandle>>;
type AsyncDerivedRecord<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> =
    Node<K, LockedBody<K>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartAbsent, Writes, PartAbsent,
         Keyed, InRun, PartPresent<RuntimeHandle>>;
```

Host-nodes keep their outputs in the sub-node box beside the reads of their parents' sub-nodes, which the bundle
leaves optional: a source host-node is a `PlainSourceRecord`, a derived one a `SyncDerivedRecord` or an
`AsyncDerivedRecord`, and `Node` has no `Outputs` parameter. The `-Record` suffix keeps the aliases apart from the
handles `SourceNode` and `DerivedNode`.

### How each parameter is picked

- **The form's** by the creation function the expansion calls: `source` and `source_host` a plain source;
  `source_async`, `source_gen` and `source_host_async` an async source; `derived` and `derived_host`, which the
  inferred-async rules call for a body whose value is no future, a synchronous derived node; `derived_async`,
  `derived_gen` and `derived_host_async` an asynchronous one. The macro's output does not change for these.
- **Keyed** by the type of the options: `Options<K, Key = NoKey>`, whose `keyed(…)` returns `Options<K, KeyGiven>`;
  the creation functions take `Options<K, Key>` with `Key: KeyOption`, whose `IdentityPart` is the record's `Keyed`
  parameter. The macro's output does not change: the options chain already ends in `.keyed(…)`, and a layer sees
  `Options<K>` as before. A reclaimed node is made typed through its own vtable (`AnyNode::into_typed_slot`),
  so reclaim names no record type.
- **Class b at creation**, among compiled variants, without a box: a plain source has four (in a run or not, with
  its runtime or not), a node with a body four (writing or not, in a run or not). Every variant is behind the same
  `Arc<dyn TypedNode<K>>`, so the handle's type does not depend on which was made.

Everything else stays as parts-per-kind built it: the header's unsized tail, the typed view, no `unsafe`, every
field's lock or atomicity, so no TLA+ model's state changes.

## Guarantees

Behaviour and the public API are the hard guards (the maintainer, 2026-12-21); the rest may be rewritten.

| must hold | checked by |
|---|---|
| the spec's stated behaviour | the validation cases (`cargo test -p lithia-validation`), the random differential test |
| the misuses spec §4.6 lists still fail to compile | the compile-error tests |
| nothing leaks | `live_nodes` in the validation cases |
| the public API | `tools/outline.py show … --pub` for lithia, lithia-macro and lithia-parsing against the base's, every change named (`lithia::__private` is the macro's own surface: `Options` gains its key's type there); `.github/scripts/access.py --check` |
| the record's size | the record-size test, re-enabled: every alias and class-b variant's record with the `Arc`'s counts at most 1 040 bytes, with `test-util` |
| stable Rust on the pinned toolchain; no `unsafe`; no new global state; no constraints on `node!`; one role per field | the build, `#![deny(unsafe_code)]`, review |

Loom and TLA+ models, unit and edge tests that reach the engine's insides, kept mutations and expansion snapshots
may be rewritten or, where they stop compiling, disabled; each is listed in the write-up.

## Measurement

From a checkout of the hub at its frozen instrument, under the machine's build lock, with a target directory of
the experiment's own: the parent with `run.py --engine 4358f34 --label parent --stages layout,allocations,compile
--cases create,store-create,create-writer,hub-drop,mesh-create`, then the branch with `--against 4358f34`,
published into `profile/cloud/`; the layout stage on each step that stands, and twice on the final commit.
