<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# compile-time-parts: every part a call site or a creation decides, a type parameter

The bundle of the round's second experiment (protocol step 5), on top of
[`parts-per-kind`](../parts-per-kind/README.md). Everything needed to run it is in this file and the hub it
points to; the experiment's own README, on its branch, pre-registers and writes up.

| | |
|---|---|
| base | `6143495` ([`BASE`](../BASE)), `research-and-development` with inferred async bodies |
| parent | `parts-per-kind` (`44fb8d3`) with the base merged in: the branch's first commit |
| branch | `rc4/research/node-size/compile-time-parts`, from `44fb8d3` |
| folder | `research/node-size/compile-time-parts/` on that branch; this bundle is on the hub |
| instrument | the hub's profiling suite at `39a09f5`, frozen ([PROTOCOL](../PROTOCOL.md#instrument)) |
| status | approved; not started |

## The maintainer's direction (2026-12-21)

- Move as much as possible to compile time, whatever it costs in type parameters.
- The composition: **one type parameter per part**, each `PartPresent<T>` or `PartAbsent`, with defaults.
  `Node<K, …>` is the general parent of any node whatsoever; type aliases name the common cases, for
  concise code and shorter type names in errors.
- 784 bytes for a derived node is accepted; this experiment need not close the 16.
- The record-size test is re-enabled with glibc's cap: every kind's record allocation, the record and the
  `Arc`'s counts, at most 1 040 bytes.

## Hypothesis

Every part of a node's record that its `node!` call site decides, or its creation decides, can be a type
parameter of the record, so a part is present only in the records whose kind has it, inline, never boxed;
only parts that arise during a node's life stay boxed.

- **Expected**, against the parent (parts-per-kind with the base merged in):
  - every record about 40 bytes smaller: the two pointers its boxes leave (the keyed identity's and the
    creation part's, 16) and the chain roots' waves boxed (32 to 8);
  - a record without write targets 16 bytes smaller still, and the `sync_body` flag gone;
  - a plain source's record allocation about 424 bytes (mimalloc's 448-byte class, from 512), a derived
    node's about 728 (inside the 768-byte class);
  - a keyed source created in a run two allocations fewer (its two boxes inline), a derived node created in
    a run one fewer;
  - no kind keeps more bytes or allocations than in the parent.
- **Disproved** if a plain source's record allocation is not below 464 bytes, a derived node's is above 784,
  or any of the ten kinds keeps more bytes or more allocations than in the parent.
- `node!`'s compile time and the code size are reported, not judged: the maintainer accepts what type
  parameters cost.

## Which part goes where

| part | fields | class | decided by |
|---|---|---|---|
| code: a body and comparator behind their lock, or a comparator alone | `BodyAndComparator`, `ComparatorOnly` | a | the form |
| parents' edges | `parents`, `parent_ids`, `chain_root` | a | the form: derived forms |
| run state, under the scheduling lock | `RunSchedule` | a | the form: forms with a body |
| the fast path's hint | `heavy` (`SlowRunHint`); `sync_body` becomes the type's constant | a | sync or async: the form and the inferred-async rules (`expand/inferred.rs`), which already pick a creation function per body |
| write targets | `targets` (`WriteTargets`) | a | the captures the macro's analysis classifies as written; where that is known only once `Captured` is built, the creation chooses between two compiled variants, as for class b |
| an async source block | `block_run`, `lease` | a | the form |
| keyed identity | `key`, `inputs`, `reads_given`, `value_type` | a | the `{ key: … }` option, carried as a type through `Options` (`Options<K, NoKey>`, `Options<K, KeyGiven>`) into the creation functions |
| a host-node's outputs | the outputs list, now in the sub-node box | a | host forms (`expand/hosts.rs`); optional in this experiment, since the box also holds reads of parents' sub-nodes |
| created in a run | `creator`, `lineage`, `held_by`, `undecided` | b | whether a run is creating the node, at creation |
| the runtime | `runtime` (`Handle`) | b for plain sources (present when created inside a runtime); a, always present, for kinds with a body, which need one | at creation |
| a creator's generations | `CreatorState` | c | a run's first creation, gate or cut: boxed, as now |
| the writers of a target | `writers` | c | another node's creation: boxed, as now |
| the chain roots' waves | `waves`, `waves_floor` | c | a write going unframed: boxed when the first one does |
| change streams, a trial's claim | `changes`, `claim`, `trial` | c | a pointer each already; as now |

## The record

```rust
/// Any node whatsoever: its value type and one parameter per part, each `PartPresent<_>` or `PartAbsent`.
pub(crate) struct Node<
    K: NodeValue,
    Code: CodePart<K>,
    Parents: OptionalPart<ParentEdges> = PartAbsent,
    Run: OptionalPart<RunSchedule> = PartAbsent,
    FastPathHint: OptionalPart<SlowRunHint> = PartAbsent,
    Writes: OptionalPart<WriteTargets> = PartAbsent,
    Block: OptionalPart<AsyncBlock> = PartAbsent,
    Keyed: OptionalPart<KeyedIdentity> = PartAbsent,
    Outputs: OptionalPart<HostOutputs> = PartAbsent,
    InRun: OptionalPart<CreatedInRun> = PartAbsent,
    Runtime: OptionalPart<RuntimeHandle> = PartAbsent,
> {
    typed: Typed<K, Code>,
    header: HeaderRecord<KindTail<Parents, Run, FastPathHint, Writes, Block, Keyed, Outputs, InRun, Runtime>>,
}
```

The parameters follow the classification's order: the form's first, a creation's last, so an alias leaves
the class-b ones open. Names are the round's rule: what each part is, in full.

The aliases for the kinds `node!` makes today, each with the parameters a call site or a creation still
picks:

```rust
type LockedBody<K> = Mutex<BodyAndComparator<K>>;
type PlainSource<K, Keyed = PartAbsent, InRun = PartAbsent, Runtime = PartPresent<RuntimeHandle>> =
    Node<K, ComparatorOnly<K>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, Keyed, PartAbsent, InRun, Runtime>;
type SourceHost<K, Keyed = PartAbsent, InRun = PartAbsent, Runtime = PartPresent<RuntimeHandle>> =
    Node<K, ComparatorOnly<K>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, Keyed,
         PartPresent<HostOutputs>, InRun, Runtime>;
type AsyncSource<K, Keyed = PartAbsent, InRun = PartAbsent> =
    Node<K, LockedBody<K>, PartAbsent, PartPresent<RunSchedule>, PartAbsent, PartAbsent, PartPresent<AsyncBlock>,
         Keyed, PartAbsent, InRun, PartPresent<RuntimeHandle>>;
type Derived<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> =
    Node<K, LockedBody<K>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartPresent<SlowRunHint>, Writes,
         PartAbsent, Keyed, PartAbsent, InRun, PartPresent<RuntimeHandle>>;
type DerivedAsync<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> =
    Node<K, LockedBody<K>, PartPresent<ParentEdges>, PartPresent<RunSchedule>, PartAbsent, Writes,
         PartAbsent, Keyed, PartAbsent, InRun, PartPresent<RuntimeHandle>>;
type DerivedHost<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> = /* Derived with Outputs */;
type DerivedHostAsync<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> = /* likewise */;
```

`KindTail` takes the same nine part parameters and ends, as in parts-per-kind, in the scheduling lock,
`Mutex<SchedRecord<Run>>`; the `impl` blocks over all of them are written once each, a `macro_rules!` may
spell the parameter list. Everything else stays as parts-per-kind built it: the header's unsized tail, the
typed view, no `unsafe`, every field's lock or atomicity unchanged.

### How each parameter is picked

- **The form's parameters** by the creation function the expansion calls: `source`, `source_async`,
  `derived`, `derived_async`, the host functions and the inferred-async entry points
  (`__lithia_derived`, `__lithia_derived_host` in `expand/inferred.rs`) each name their alias. The macro's
  output does not change for these.
- **Keyed** by the type of the options: `Options::new(shape)` is `Options<K, NoKey>` and the keyed path
  (`KeyArg`, `reclaim_derived`, `Keyed::derived`) makes `Options<K, KeyGiven>`; the creation functions take
  `O: OptionsKeyed` and pick `<O as OptionsKeyed>::Part`. Reclaim then knows at compile time which record
  types it may find and downcasts to them alone.
- **Write targets** by a type the expansion folds from its captures' classes, where the classes are types
  (the capture probes are autoref chains): each capture yields `Writes` or `ReadsOnly`, and a generic
  function combines them, so the creation function infers the part. Where a class is known only at run
  time, the creation chooses between the two compiled variants, as below.
- **Class b at creation**, among compiled variants, without a box:

  ```rust
  let node: TypedNodeRef<K> = match (context::creating_run(), Handle::try_current()) {
      (Some(_), Ok(handle)) => new_node::<PlainSource<K, Keyed, PartPresent<CreatedInRun>>>(…, handle),
      (None, Ok(handle)) => new_node::<PlainSource<K, Keyed>>(…, handle),
      (Some(_), Err(_)) => new_node::<PlainSource<K, Keyed, PartPresent<CreatedInRun>, PartAbsent>>(…),
      (None, Err(_)) => new_node::<PlainSource<K, Keyed, PartAbsent, PartAbsent>>(…),
  };
  ```

  Every variant is behind the same `Arc<dyn TypedNode<K>>`, so the handle's type does not depend on which
  was made. A plain source has four variants per value type and call site, a derived node two (a body needs
  a runtime, so its `Runtime` is always present).

### How the engine reaches the parts

As in parts-per-kind: the engine holds `Arc<dyn AnyNode>`, `header()` returns `HeaderRecord<dyn HeaderTail>`,
and a typed handle `Arc<dyn TypedNode<K>>`. `HeaderTail` gains one accessor per new part, each constant per
type behind its one vtable call: `keyed() -> Option<&KeyedIdentity>`, `created_in_run() ->
Option<&CreatedInRun>`, `write_targets() -> &[WeakNodeRef]` (empty when `Writes` is absent), `slow_run_hint() ->
Option<&SlowRunHint>`, `runtime() -> Option<&Handle>`, `outputs()`, and `body_is_sync() -> bool` for the
flag that becomes a constant. The boxed accessors parts-per-kind added (`creator()`, `lineage()`,
`holder()`, `key()`, …) keep their signatures and read the inline parts instead.

### Why not the other compositions

- One associated-type bundle (`PartsOfKind`, parts-per-kind's): each new combination needs a marker type
  and an `impl`, and the parts a creation decides need a bundle per variant; the maintainer chose parameters.
- A type-level list (cons-lists with a `Has<Part, Index>` selector, as frunk does, Rust having no variadic
  generics): flexible, but its errors name nested list types, the opposite of the aliases' purpose.
- A parts type generated per call site by the macro: a type per call site, the most code, and the engine
  still needs the same erasure.

## Guarantees and boundaries

As for parts-per-kind ([its bundle](../parts-per-kind/BUNDLE.md#guarantees-and-boundaries)): behaviour and the
public API are the hard guards (the validation cases A–CN, the compile-error tests, `live_nodes`, the public
outline of lithia, lithia-macro and lithia-parsing against the base's, `access.py --check`); stable Rust; no
new global state; no constraints on `node!`; no `unsafe`; one role per field. `lithia::__private` is the
macro's own surface, generated against and versioned with lithia: its items (`Options`, the creation
functions) may change with the expansion, and the outline diff names each such change. Loom and TLA+
models, tests that reach the engine's insides, kept mutations and expansion snapshots may be rewritten or
disabled, each listed.

**Added for this experiment:** the record-size test is re-enabled: for every alias and every class-b
variant, `size_of::<Node<…>>()` plus the `Arc`'s two counts is at most 1 040 bytes, with `test-util`.

## How it is measured

From a checkout of the hub (the instrument is not on the branch), under the machine's build lock, with a
target directory of the experiment's own:

```sh
python3 research/profiling/run.py --engine PARENT --label parent --stages layout,allocations,compile \
  --cases create,store-create,create-writer,hub-drop,mesh-create --machine cloud --lock CPU_LOCK
python3 research/profiling/run.py --engine rc4/research/node-size/compile-time-parts --against PARENT \
  --stages layout,allocations,compile --cases create,store-create,create-writer,hub-drop,mesh-create \
  --machine cloud --lock CPU_LOCK --label compile-time-parts --publish OUT
```

where `PARENT` is the branch's first commit, the merge. Copy `OUT` into the folder's `profile/cloud/`; run
the layout stage twice on the final commit. The suite's type table now lists every `ArcInner<Node<u64, …>>`,
`Node<u64, …>`, `HeaderRecord<…>`, `KindTail<…>` and `SchedRecord<…>` it finds, and the parts by name, so
each alias's record appears under its full type; the heap table's `new<Node<…>>` lines give each kind's
record allocation too. The keyed kind moves by a few bytes between any two builds whatever they change (its creator's keyed
set is a `BTreeMap` of hashes that include the call site's address; [PROTOCOL](../PROTOCOL.md#decision-rule)),
so compare its record and its sites, not its total to the byte. Against the round's base, the diff of the parent's profile with
[cloud-async](../survey/profile/cloud-async/report.md) gives the round's view.

## The baseline

The base `6143495`, from [survey/profile/cloud-async](../survey/profile/cloud-async/report.md), and the
parent as [parts-per-kind measured it](../parts-per-kind/README.md#results) on `d9373ff`, which the first
measurement above repeats on the merge:

| kind | base: bytes, allocations | parts-per-kind: bytes, allocations | its record's allocation |
|---|---:|---:|---:|
| a source | 1 128, 2 | 552, 2 | 464 |
| a derived node, run once | 1 384, 7 | 1 128, 7 | 784 |
| the same, run again | 1 384, 7 | 1 128, 7 | 784 |
| an effect held by support | 1 400, 8 | 1 144, 8 | 784 |
| a host-node with two outputs | 1 664, 11 | 1 408, 11 | 784 |
| a sub-graph of three fields | 4 872, 15 | 2 888, 15 | 3 × 464 and 784 |
| a keyed source created in a run | 1 515, 5.1 | 1 068, 7.1 | 464 |
| a derived node created in a run | 1 608, 8 | 1 400, 9 | 784 |
| a finished async source block | 1 216, 3 | 912, 3 | 736 |
| an effect that writes a source | 1 480, 9 | 1 224, 9 | 784 |

## Procedure (protocol step 6)

1. Branch `rc4/research/node-size/compile-time-parts` from `44fb8d3`; merge `6143495` into it (the merge is
   clean as text, and the creation functions inferred async bodies call kept their signatures on
   parts-per-kind); run `check.py` on the merge and measure it as the parent.
2. Pre-register: commit the folder's README (this hypothesis, the record and aliases as you will build them,
   the guarantees) before changing the engine.
3. Build it in steps that stand, each committed and measured with the layout stage: the class-a parameters
   and the aliases; keyed as a type through `Options`; the class-b variants at creation; the waves' box.
4. Run the checks (`check.py`, the validation cases, the public outline diff, `access.py --check`, the
   record-size test); measure.
5. Write up and commit.

Stop and report early if a step shows the hypothesis disproved or a design that cannot keep behaviour or the
public API. What is found outside the experiment goes into the report, not the branch.

## Files

- **Owned:** `crates/lithia/src/**`, `crates/macro/**` and `crates/parsing/**` where the expansion must carry
  the keyed type or the write classes, the tests and models it rewrites or disables (`crates/test/**`,
  `docs/tla/**`, `.github/scripts/mutations.py`, `.cargo/mutants.toml`), the expansion snapshots, and
  `research/node-size/compile-time-parts/`.
- **Not owned:** `research/profiling/`, `crates/bench/`, `crates/compare/`, `crates/validation/`, the spec and
  `CHANGELOG.md`, and every other folder of the round.

## Shared resources

One build or measurement at a time on the machine, under its build lock (`flock`), the suite's `--lock` on
its CPU lock, and a target directory of the experiment's own; two shared cores; large outputs deleted once
done.

## The write-up

In the folder's README, after the pre-registered part: the record as built (the parameters, the aliases,
which kinds and variants exist); each kind's bytes and allocations against the parent and the base, with
each record's allocation and its glibc and mimalloc classes, quoting `profile/`; the type table's rows for
every alias and variant; `node!`'s compile time and expansion size and the runner's code size against the
parent; the checks run, and every test, model and kept mutation rewritten or disabled; the `__private`
items that changed; and a verdict, with what is left for hypotheses 2 and 6.
