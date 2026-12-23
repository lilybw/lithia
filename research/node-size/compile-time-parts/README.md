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

## The change

The record as built, on `rc4/research/node-size/compile-time-parts`, in four steps that each stood and were each
measured with the layout stage: the form's parameters and the aliases `5c2df08`, the key as a type `1544c3e`, the
parts a creation decides `cafa840`, the waves' box with the kept mutations that follow it `f2164d1`; measured at
`ea19f0d`, which rewraps doc comments only.

- **The record** is `Node<K, Code, Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime>`, each part
  parameter `PartPresent<_>` or `PartAbsent` with `PartAbsent` the default, as pre-registered (`engine/graph/node.rs`).
  `KindTail<Parents, …, Runtime>` holds the parts and ends in the scheduling lock. The `impl`s over every record
  (`AnyNode`, `TypedNode`, teardown's `Drop`, `AssembledRecord`) are written once each through
  `impl_for_every_record!`, which spells the parameter list and its bounds (`engine/graph/parts.rs`).
- **The aliases**, with the parameters left open that a creation picks:
  `PlainSourceRecord<K, Keyed, InRun, Runtime>`, `AsyncSourceRecord<K, Writes, Keyed, InRun>`,
  `SyncDerivedRecord<K, Writes, Keyed, InRun>`, `AsyncDerivedRecord<K, Writes, Keyed, InRun>`, beside
  `LockedBody<K>`; under `cfg(test)`, `WritingSourceRecord<K, InRun, Runtime>` for the tests' source with write
  targets.
- **The form's parameters**: each creation function names its form, `PlainSourceForm`, `AsyncSourceForm`,
  `SyncDerivedForm` or `AsyncDerivedForm`, whose `RecordOfForm::Record<Writes, Keyed, InRun, Runtime>` is its alias;
  a form ignores a part its records always or never have (a plain source's write targets, a body's runtime). The
  inferred-async rules pick sync or async as before, through `derived` and `derived_async`. The macro's output is
  unchanged.
- **Keyed** as `Options<K, Key = NoKey>`: `Options::keyed(…)` returns `Options<K, KeyGiven>`, and the creation functions
  take `Key: KeyOption`, whose `IdentityPart` is the record's `Keyed`. A reclaimed node is made typed through its
  own vtable, `AnyNode::into_typed_slot`, so reclaim names no record type.
- **The parts a creation decides**, among compiled variants, without a box (`expand/create.rs`, `assemble_variant`):
  whether the captures recorded a node the body may write, whether a run is creating the node, and whether it has
  a runtime. A plain source has four variants per key type, a node with a body four.
- **Moved out of every record:** `created` (8) and `keyed` (8), now inline parts; `runtime` (16), now a part every
  kind with a body has and a plain source only where it needs one; `targets` (16), now absent where nothing is
  written; `sync_body`, now whether the fast path's hint is present (`HeaderTail::body_is_sync`); `waves` and
  `waves_floor` (32), now `Option<Box<UnframedWaves>>` (8), boxed by the first write delivered unframed at a chain
  root. `BodyState` is gone.
- **Locks and atomicity** are as they were for every field, so no TLA+ model's state changes; no `unsafe`.

| part | bytes | plain source | async source block | sync derived | async derived |
|---|---:|:-:|:-:|:-:|:-:|
| the core (`HeaderRecord<dyn HeaderTail>`) | 216 (from 248) | yes | yes | yes | yes |
| the scheduling lock and its core state (`SchedRecord<PartAbsent>`) | 8 + 112 (from 136) | yes | yes | yes | yes |
| the value and the comparator (`Typed<K, ComparatorOnly<K>>`) | 56 | yes | | | |
| the value, the body and the comparator (`RunnableTyped<K>`) | 80 | | yes | yes | yes |
| the run state (`RunSchedule`) | 200 | | yes | yes | yes |
| the parents' edges (`ParentEdges`) | 72 | | | yes | yes |
| the async block (`AsyncBlock`) | 24 | | yes | | |
| the fast path's hint (`SlowRunHint`) | 1, with 7 of padding | | | yes | |
| the runtime (`RuntimeHandle`) | 16 | if it needs one | yes | yes | yes |
| the write targets (`WriteTargets`) | 16 | | if written | if written | if written |
| the keyed identity (`KeyedIdentity`) | 80 | if keyed | if keyed | if keyed | if keyed |
| created in a run (`CreatedInRun`) | 48 | if so | if so | if so | if so |
| **the record** (`Node<u64, …>`), no optional part | | **392** | **656** | **712** | **704** |

Sizes from the layout stage's type table, which lists every variant the probe and `hold` make
([profile/cloud](profile/cloud/diff.md)). The diff against the parent: 18 files, 751 lines in, 428 out, in
`crates/lithia`, and four kept mutations in `.github/scripts/mutations.py`.

**Deviations from the bundle:**

- **The write targets are chosen at creation for every form**, never folded as a type from the captures. A capture of
  any value but a handle records the handles inside it only as it is cloned, at run time (`expand/capture.rs`), so a
  fold could decide only for bodies that capture handles alone; it would spare compiled variants, not bytes, and
  needs the expansion to hand every creation function one more argument. Left for later, if code size matters.
- **No `Outputs` parameter**, which the bundle left optional: a host-node's outputs stay in the sub-node box beside the
  reads of its parents' sub-nodes, so there are no separate host aliases.
- **The aliases end in `-Record`** (`SyncDerivedRecord` for the bundle's `Derived`), apart from the handles
  `SourceNode` and `DerivedNode`; **`AsyncSourceRecord` has a `Writes` parameter**, since an async block may write
  the nodes it captures.
- **The runtime part holds `Option<Handle>`**, and **the keyed identity's key is `Option<Key>`**: teardown takes both
  to hand them to the drops it defers, and loom has no runtime. Each is the same size as without the `Option`.
- **Four types are `pub` in private modules**: `OptionalPart`, `PartPresent`, `PartAbsent` and `KeyedIdentity`. The
  creation functions of `__private` take `Key: KeyOption`, and Rust refuses a crate-private type as a public trait's
  associated type (E0446); nothing outside the crate can name them by path. The alternatives are an
  `#[allow(private_bounds)]` with public wrapper types, or keyed forms calling creation functions of their own, which
  changes the expansion.
- **Whether a part is present is a function**, `OptionalPart::is_present()`, not a constant: an associated constant would
  make `dyn OptionalPart<RunSchedule>`, which `Sched` is, impossible. Each form's kind is a constant of its form.

**Tried and left:** none.

## Results

From [profile/cloud](profile/cloud/diff.md) (`run.py --engine ea19f0d --against 4358f34 --stages
layout,allocations,compile`), whose parent repeats parts-per-kind's figures to the byte, and the layout stage again,
[profile/cloud-again](profile/cloud-again/report.md), which gives every kind the same bytes, allocations and sites
and every type the same size. Served bytes follow [the round's rule](../PROTOCOL.md#instrument), the growth of a
list another node holds counted as it is; the parent's match parts-per-kind's.

| kind | bytes: base → parent → branch | allocations | served by glibc, parent → branch | served by mimalloc |
|---|---:|---:|---:|---:|
| a source | 1 128 → 552 → 496 | 2 → 2 → 2 | 576 → 512 | 608 → 544 |
| a derived node, run once | 1 384 → 1 128 → 1 072 | 7 → 7 → 7 | 1 232 → 1 168 | 1 256 → 1 128 |
| the same, run again | 1 384 → 1 128 → 1 072 | 7 → 7 → 7 | 1 232 → 1 168 | 1 256 → 1 128 |
| an effect held by support | 1 400 → 1 144 → 1 088 | 8 → 8 → 8 | 1 264 → 1 200 | 1 272 → 1 144 |
| a host-node with two outputs | 1 664 → 1 408 → 1 352 | 11 → 11 → 11 | 1 568 → 1 504 | 1 544 → 1 416 |
| a sub-graph of three fields | 4 872 → 2 888 → 2 664 | 15 → 15 → 15 | 3 088 → 2 832 | 3 184 → 2 864 |
| a keyed source created in a run | 1 518 → 1 068 → 1 028 | 5.1 → 7.1 → 5.1 | 1 153 → 1 073 | 1 161 → 1 161 |
| a derived node created in a run | 1 608 → 1 400 → 1 344 | 8 → 9 → 8 | 1 528 → 1 448 | 1 552 → 1 504 |
| a finished async source block | 1 216 → 912 → 848 | 3 → 3 → 3 | 944 → 880 | 960 → 960 |
| an effect that writes a source | 1 480 → 1 224 → 1 184 | 9 → 9 → 9 | 1 360 → 1 312 | 1 352 → 1 224 |

The record's allocation, with the `Arc`'s counts:

| record | base | parent | branch | glibc chunk | mimalloc class |
|---|---:|---:|---:|---:|---:|
| a plain source (a sub-graph's sources and its record too) | 1 040 | 464 | 408 | 480 → 416 | 512 → 448 |
| an async source block | 1 040 | 736 | 672 | 752 → 688 | 768 → 768 |
| a derived node writing nothing (derived, effect, host-node) | 1 040 | 784 | 728 | 800 → 736 | 896 → 768 |
| a derived node that writes | 1 040 | 784 | 744 | 800 → 752 | 896 → 768 |
| a keyed source created in a run, its runtime (and two boxes in the parent) | 1 040 | 464 + 48 + 80 | 552 | 640 → 560 | 640 → 640 |
| a derived node created in a run (and a box in the parent) | 1 040 | 784 + 48 | 776 | 864 → 784 | 944 → 896 |

- Every kind keeps fewer bytes than in the parent, by 40 to 224, and none more allocations: a keyed source created in
  a run two fewer, its identity and its creation part inline, and a derived node created in a run one fewer, so
  every kind is back at the base's count. Each figure is the pre-registered one.
- Through the steps ([the layout stage at each](#the-steps)): the form's parameters took the async block's hint
  (−8, the async kind alone); the key as a type took the identity's pointer from every record (−8, and the keyed
  kind's box); the parts a creation decides took the creation part's pointer (−8), the runtime from plain sources
  that need none (−16) and the write targets from nodes that write nothing (−16); the waves' box took 24 from every
  record.
- No type grew. The record-size test holds every one of the 32 records a creation can make, every alias and
  variant, within 1 040 bytes with the `Arc`'s counts; the largest, a synchronous derived node keyed, created in a
  run and writing, comes by its parts' sizes to 872 bytes, 880 with `test-util`.

### The steps

| kind | parent | `5c2df08` | `1544c3e` | `cafa840` | `ea19f0d` |
|---|---:|---:|---:|---:|---:|
| a source | 552 | 552 | 544 | 520 | 496 |
| a derived node | 1 128 | 1 128 | 1 120 | 1 096 | 1 072 |
| a keyed source created in a run | 1 068 in 7.1 | 1 072 in 7.1 | 1 061 in 6.1 | 1 053 in 5.1 | 1 028 in 5.1 |
| a derived node created in a run | 1 400 in 9 | 1 400 in 9 | 1 392 in 9 | 1 368 in 8 | 1 344 in 8 |
| a finished async source block | 912 | 904 | 896 | 872 | 848 |
| an effect that writes a source | 1 224 | 1 224 | 1 216 | 1 208 | 1 184 |

The keyed kind's total moves by a few bytes with each build's code layout ([PROTOCOL](../PROTOCOL.md#decision-rule));
its record and sites are exact.

## Guard variables

- **Allocations per iteration**, at 1 CPU: `create` 13 026 and 13 026 (13.0 a node), `create-writer` the same,
  `store-create` 1 453 and 1 453, `hub-drop` 120 075 and 120 075 (12.0 a node), `mesh-create` 5 319 and 5 292, which
  moves with the order its trials run in. **Bytes per iteration:** `create` 1 538 545 → 1 482 489 (−3.6%),
  `store-create` 206 680 → 199 458 (−3.5%), `hub-drop` 16 848 296 → 16 288 240 (−3.3%), `mesh-create` 745 472 →
  741 886 (−0.5%).
- **`node!`'s compile time**, ms a unit, parent → branch, the fastest of the stage's repeats, the two engines measured
  in turn by one run: to check, source 1.18 → 1.08, derived 2.26 → 2.23, derived-4 3.41 → 3.50, options 2.49 → 2.60,
  async 3.21 → 3.27, generator 3.07 → 3.19, keyed 3.09 → 3.22, outputs 6.65 → 6.95, fields 4.81 → 5.04, source-host
  5.09 → 5.17; to build in release, 1.67 → 1.60, 8.06 → 9.59, 16.22 → 18.13, 10.15 → 11.28, 12.23 → 13.57,
  15.80 → 16.09, 13.65 → 13.45, 20.14 → 20.68, 12.03 → 12.96, 12.91 → 13.12. Checking is within a few percent;
  a release build of a derived form takes 10-19% longer, each form's first use compiling its four variants. The
  expansion is the same, line for line.
- **Code size:** lithia-bench's runner, `.text` 2 197 479 → 2 429 431 bytes (+10.6%; 2 059 511 at the base); the layout
  stage's `hold` program 1 182 350 → 1 299 438 (+9.9%). The first two steps made it smaller (1 171 950 after the
  key's step); the variants a creation picks from made it larger, each instantiated per value type and form.
- **Instructions:** not measured; the trace stage is optional in this round.

## Checks

- `check.py` on the measured engine: every step passes: fmt, clippy (all three), doc, test (716 passed, 0 failed,
  1 ignored: the size printer), features-off, tools, profiling, spec-refs, access, mutations, mypy.
- The validation cases, the compile-error tests and the edge tests pass, in `test`; the expansion snapshots are
  unchanged.
- The public outline of lithia, lithia-macro and lithia-parsing (`outline.py`'s public items in every file), against
  the base: every item users reach is as it was. What changed is the macro's own surface, `lithia::__private`, and
  what it reaches:
  - `Options<K>` is `Options<K, Key = NoKey>` (also at `lithia::options::Options`, hidden, which lita's access
    surface names as `Options<K>`, so its text and hash are unchanged); `keyed(…)` is on `Options<K>` alone and
    returns `Options<K, KeyGiven>`; `NoKey`, `KeyGiven` and `KeyOption` are new, hidden, not exported by name;
  - `source`, `source_async`, `source_gen`, `derived`, `derived_async`, `derived_gen`, `source_host`,
    `source_host_async`, `derived_host`, `derived_host_async` and the two `__lithia_derived` and
    `__lithia_derived_host` take `Options<K, Key>` with `Key: KeyOption`;
  - `OptionalPart`, `PartPresent`, `PartAbsent` and `KeyedIdentity` are `pub` in private modules (above);
  - beside these, `impl` lines of crate-private traits for crate-private types, as in parts-per-kind.
- `access.py --check` passes.
- Kept mutations rewritten for the moved code, each the same change: K3 (teardown, now inside
  `impl_for_every_record!`), W12, W16 and W17 (the waves' box). `mutations.py K3 W12 W16 W17 W18`: each is still
  caught.
- `check.py`'s loom steps, which the bundle did not require: clippy under `--cfg lithia_loom`, and the loom models with
  the fast path (88 passed) and without it (88 passed). Not run: `tlc.py` (no field changed its lock or atomicity, so
  no model's state did) and Miri, which wait for adoption.
- **Disabled:** nothing. **Rewritten:** `engine/graph/node.rs`'s record-size test, re-enabled over every alias and
  variant with the 1 040-byte cap, its size printer and its same-size test; `engine/graph/sched/tests.rs` (waves
  through `Sched::waves()`, a dangling `Weak<SyncDerivedRecord<u32>>`) and `engine/protocol/after_unlock.rs`'s test
  (the same `Weak`); the tests' writing source in `expand/create.rs` goes through `WritingSourceForm`.

## Conclusion

**The hypothesis holds as pre-registered.** A plain source's record allocation is 408 bytes (below 464; mimalloc's
448-byte class, from 512), a plain derived node's 728 (below 784; the 768-byte class, from 896), and every kind of the
ten keeps fewer bytes than in the parent and no more allocations: the keyed source created in a run two fewer and the
derived node created in a run one fewer, each back at the base's count. Every record figure is the one predicted.
Against the round's base, every kind is 16-56% smaller, and every record goes through glibc's per-thread cache.

**Verdict: adopt**, as the structure the round builds on, with parts-per-kind, which this branch contains. Behaviour
and the public API are unchanged; what the macro's surface gained is the key's type on `Options` and the creation
functions. The cost is in the build: lithia-bench's runner 10.6% more code and a derived form's release build
10-19% longer, from the four variants a creation picks among, per value type and form.

Left for later, none measured:

- hypothesis 2: `chain_root` as `Option<WeakNodeRef>` in `ParentEdges`, 8 bytes less in every derived node (720);
  `value_type` (16) is now in keyed records alone, and `into_typed_slot` already finds a node's value type through its
  vtable, so a keyed record could do without it;
- hypothesis 6, as it was: the parent list and its ids for one parent, and an effect's `Arc<()>`, are still a derived
  node's and an effect's allocations;
- the fast path's hint is one byte that costs a synchronous derived node 8, the tail's padding; the header core has 3
  bytes of padding it could sit in, at the price of a field the other kinds never use;
- the write targets folded as a type from the captures, where every capture is a handle, to spare compiled variants.

Open for the maintainer: whether the four part types `pub` in private modules are the way to let `KeyOption` name the
keyed identity's part, or an `#[allow(private_bounds)]` with public wrappers, or keyed creation functions of their
own; and whether the code size and release builds are worth the variants, or one creation-decided part should stay
boxed.
