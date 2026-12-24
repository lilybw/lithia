<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# syntax-parts: the record's parameters are the parts `node!` writes

The third experiment of the [node-size round](../README.md), on `rc4/research/node-size/syntax-parts`, on top of
[compile-time-parts](../compile-time-parts/README.md). Its bundle is the hub's
`research/node-size/syntax-parts/BUNDLE.md`; this file fixes the predictions before the engine changes (protocol
step 6.2). The write-up follows below once the results exist.

| | |
|---|---|
| base | `526dc97`, `rc4/feature/drop-yield`: `research-and-development` without `yield`, with `SourceHandle` and `DerivedHandle` |
| parent | `211c1cf`: compile-time-parts (`7c4c81e`) with the base merged in; `check.py` passes on it (771 tests) |
| instrument | the hub's profiling suite at `39a09f5`, with the base's two changes to it: `35e283c` (the layout stage and the write group find `SourceHandle` and `DerivedHandle`; the hold program no longer names the handle) and `27c4d30` (the compile stage drops the generator form, which `node!` no longer has) |

## The parent and the base

`run.py --engine 211c1cf --against 526dc97 --own-bench --label parent --stages layout,allocations,compile --cases
create,store-create,create-writer,hub-drop,mesh-create`, in [profile/parent](profile/parent/diff.md); lithia-bench's
`spec` table three times each, alternated, base first, in [profile/runtime](profile/runtime/).

- **Bytes:** the parent gives every kind compile-time-parts' bytes and allocations (the keyed kind 1 031 against
  1 028, its build-to-build spread), and the base every kind the round's base gives.
- **Code size**, `.text`: lithia-bench's runner 2 076 887 (base) → 2 434 007 (parent, +17.2%); the layout stage's
  `hold` program 1 164 462 → 1 301 982 (+11.8%).
- **`node!`'s compile time**, ms a unit, base → parent, to build in release: source 1.46 → 1.70, derived
  10.77 → 10.60, derived-4 24.53 → 19.14, options 13.42 → 11.49, async 17.87 → 13.55, keyed 17.84 → 14.09, outputs
  23.58 → 21.47, fields 13.82 → 13.12, source-host 13.47 → 13.81. The base ran second and slower in most forms, on a
  machine other work shares; these do not show the 10-19% compile-time-parts measured against its own parent.
- **Runtime**, the median of three runs each: the parent is slower beyond both engines' spreads in protocol
  overhead (528 → 590 ns a node run, +11.7%, spreads 2% and 1%) and in spawn overhead (505 → 550 ns, +8.9%, spreads
  16% and 8%), and faster in creation and letting go (−10% to −13%) and wide creation (−7%); the geometric mean of
  every figure is 0.98.

## Hypothesis

Each `node!` form compiles one record per value type and key, `Node<Chroma, Inputs, Outputs, Body<K>, Keyed>`,
so code size and build time return to within 5-10% of the base, and each kind's record keeps no more bytes than in
parts-per-kind.

The record as designed: the header's core gains the runtime (`Option<Handle>`, 16), what a node created in a run
keeps (creator, lineage, holding generation: 40) and, in its spare bytes, the undecided flag and the fast path's
hint, and loses `kind` and `is_unit`, so its core goes from 216 to 272 bytes. Its tail holds the inputs (72), the
key (80), the write targets of a node with a body (16), an async source's block (24) and the scheduling lock, whose
state ends in the run state of a node with a body (120 without, 320 with). The body slot holds the value, the
comparator and the code (80; 56 without a body).

| record, with the `Arc`'s counts | parts-per-kind | compile-time-parts | predicted | glibc chunk | mimalloc class |
|---|---:|---:|---:|---:|---:|
| a plain source of a `u64` (a sub-graph's sources and its record too) | 464 | 408 | **464** | 480 | 512 |
| an async source block | 736 | 672 | **728** | 736 | 768 |
| a derived node, synchronous or async, writing or not (derived, effect, host-node, writer) | 784 | 728-744 | **776** | 784 | 896 |
| a keyed source created in a run | 464 + 48 + 80 | 552 | **544** | 560 | 640 |
| a derived node created in a run | 784 + 48 | 776 | **776** | 784 | 896 |

Each kind of the layout stage, bytes kept (allocations): source 552 (2), derived and rerun 1 120 (7), effect
1 136 (8), outputs 1 400 (11), fields 2 888 (15), keyed 1 020 ± 5 (5.1), created 1 344 (8), async 904 (3), writer
1 216 (9). Against parts-per-kind every kind is the same or smaller (source and fields the same, the rest 8 to 48
bytes smaller); against compile-time-parts every kind but the keyed one and the created one is larger, by the 16
bytes of a plain source's runtime and the 40 of the creation fields every node now has, less the 8 a synchronous
derived node's hint took.

- **Disproved** if any kind keeps more bytes or allocations than in parts-per-kind, if a record's allocation
  differs from the predicted figure without its cause found and named, or if lithia-bench's runner's `.text` or a
  form's release build is more than 10% above the base's.
- **Runtime** is held to the significance threshold: no row of lithia-bench slower than the base by more than 10%
  beyond what the same engine's repeats show.

Boxing what a node created in a run keeps would take its 40 bytes from every record (a plain source 424, a derived
node 736) at one allocation more for each node created in a run; that is named here as the candidate the bundle
asks for, and not built.

## The change

On `rc4/research/node-size/syntax-parts`, in three steps that each stood, passed `check.py` and were measured with the
layout stage: the fields every node has (`b66836c`), the parameters with the body slot, the fields that follow them
and the removal of `Kind`, `is_unit` and the aliases (`05cd87d`), and what the record no longer needs (`25ddc3e`);
`2385d82` moves the tests' dangling reference where the unit tests built under loom reach it.
Against the parent: 31 files of `crates/lithia`, 943 lines in, 981 out, and four kept mutations followed to their
moved lines.

### The record

```rust
pub(crate) struct Node<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> {
    pub(crate) body: Body,
    pub(crate) header: HeaderRecord<HeaderParts<Chroma, Inputs, Outputs, Keyed, Body::WriteTargets, Body::RunState>>,
}
```

Each creation function names its record's parameters, as its syntax does: `source` makes `Node<chroma::Sync,
NoInputs, NoOutputs, NoBody<K>, Key::RecordPart>`, `source_async` `Node<chroma::Async, NoInputs, NoOutputs, Body<K>,
…>`, `derived` and `derived_async` `Node<chroma::Sync | chroma::Async, Inputs, NoOutputs, Body<K>, …>`, and the four
host-node forms the same with `Outputs`. One record per form, value type and key; no variants.

| parameter | holds | bytes | why it is there |
|---|---|---:|---|
| `Chroma`: `chroma::Sync`, `chroma::Async` | nothing; `SYNC`, and with the inputs the block part | 0 | whether a run may take the fast path (`Header::sync_body`), and an async source's block |
| `Inputs`: `Inputs`, `NoInputs` | the parents, their ids, the chain root | 72 | `|a, b|`; inputs make a node derived |
| `Outputs`: `Outputs`, `NoOutputs` | nothing yet: the sub-node record holds the outputs | 0 | outputs make a host-node (`Header::has_outputs`); sub-nodes-as-parents gives the part its stamps and subscribers |
| `Body`: `Body<K>`, `NoBody<K>` | the value, the comparator, and for `Body<K>` the code | 80, 56 | the value type is the body's; no body makes a plain source |
| `Keyed`: `Keyed`, `NotKeyed` | the key, what the body last captured, whether reads were given, the value type | 80 | `.keyed(…)` |

| field | of | bytes | why |
|---|---|---:|---|
| `runtime: Option<Handle>` | every header | 16 | runs and deferred drops; empty for a plain source that needs none and under loom |
| `created: CreatedInRun` (creator, lineage, holding generation) | every header, inline | 40 | what a node created in a run keeps; empty otherwise |
| `undecided`, `last_run_was_slow` | every header, in its spare bytes | 0 | the creator's decision; the fast path's hint, set for a synchronous body alone |
| `writers` | every header's `Sustainers` | 8 | as before: boxed, made by the first writer |
| `write_targets: Body::WriteTargets` | a node with a body | 16 | only a body writes |
| `block: Chroma::Block<Inputs>` | an async source (`chroma::Async` and `NoInputs`) | 24 | its run id and its captures' lease |
| `sched: Mutex<SchedRecord<Body::RunState>>` | every node, its run state for a node with a body | 120, 320 | the scheduling lock; only a body runs |

What a node is, is asked of the record's constants through the tail's vtable, which the engine already called:
`Header::has_body`, `is_derived` (inputs), `is_async_source` (the block), `has_outputs` and `sync_body`, and
`AnyNode::is_effect` (`TypeId` of the body's value type against `()`), the one question that needs the value type.

### Removed as not required

- **`Kind` and `is_unit`**, which restated the parameters. A keyed lookup compared kinds; it no longer does, since its
  site decides every part of the node it may reclaim (`reclaim`), and a source's lookup is told to compare values by
  its caller.
- **The per-kind aliases, the forms and the variants:** `PlainSourceRecord`, `AsyncSourceRecord`, `SyncDerivedRecord`,
  `AsyncDerivedRecord`, `LockedBody`, the tests' `WritingSourceRecord` and `RunningSourceRecord`, `RecordOfForm` with
  its forms and `record_of_form!`, `AssembledRecord`, `assemble_variant` and its variants, and `impl_for_every_record!`:
  each `impl` over the record is written once with its five parameters. No alias is left that names a kind; `Header`
  and `Sched` stay, the type-erased views every engine function takes.
- **The parts a creation decided:** `RuntimeHandle`, the `SlowRunHint` part and the `CreatedInRun` part, now fields;
  the tests' hook that made a source keep a creation, since every node keeps one.
- **`Typed`, `RunnableTyped`, `CodePart`, `ComparatorOnly`:** the body slot is `Body<K>` or `NoBody<K>`, which a run
  reaches through `typed_any`. `KindTail` is `HeaderParts`, `ParentEdges` is `Inputs`, `KeyedIdentity` is `Keyed`
  (its `inputs` field `captured`), the code enum `BodyCode`; the outputs list's alias is `OutputCells` and the key a
  creation is given `GivenKey`, to free the syntax's names. `PartPresent` and `PartAbsent` are crate-private again.
- **Kept:** `OptionalPart`, which each present-or-absent parameter implements, a part that holds itself being present
  by its type, and which the three fields that follow the parameters use with `PartPresent` and `PartAbsent`;
  `CreatedInRun` as one struct, the candidate for boxing; `PartsMadeOf`.

### Deviations from the bundle

- **Steps:** the parameters, the body slot, the fields that follow them and the removal of `Kind`, `is_unit` and the
  aliases are one step: the record's constants are what replace `Kind`, and they have users only once it goes. The
  fields every node has came first, since they take three of compile-time-parts' parameters on their own.
- **The run state does not split by chroma:** `RunSchedule` has no field that runs of one chroma alone use (a run of
  either can be superseded, protected or handed epochs); the per-run state already split with `yield`'s removal.
- **`Outputs` holds nothing** while the sub-node record holds the outputs, as the bundle leaves it.
- **The tests' node with a body and no code** (`node_with_body_and_no_code`) stands in for the sources with a run state
  or write targets that the unit tests of the run protocol and of support's counts made: it is made in a frame whose
  batch is dropped, so its first run is never delivered, and a node needs its runtime only if it has code to run.
- **Three items are `pub` in private modules:** `OptionalPart`, `Keyed`, `NotKeyed`, which `KeyOption::RecordPart`,
  of the macro's surface, names (compile-time-parts had four).
- **The instrument's type table** does not find the new record types, whose names do not begin `Node<u64, …`; each
  record's size is read from the heap stage's sites and the size printer (`record_sizes`), which agree.

## Results

From [profile/cloud](profile/cloud/diff.md) (`run.py --engine 25ddc3e --against 526dc97 --own-bench --stages
layout,allocations,compile`) and the layout stage again, [profile/cloud-again](profile/cloud-again/report.md), which
gives every kind the same bytes and allocations; each step's layout in `profile/step1` and `profile/step2`.

| kind | base | parts-per-kind | compile-time-parts | parent | branch | allocations |
|---|---:|---:|---:|---:|---:|---:|
| a source | 1 128 | 552 | 496 | 496 | **552** | 2 |
| a derived node, run once | 1 384 | 1 128 | 1 072 | 1 072 | **1 120** | 7 |
| the same, run again | 1 384 | 1 128 | 1 072 | 1 072 | **1 120** | 7 |
| an effect held by support | 1 400 | 1 144 | 1 088 | 1 088 | **1 136** | 8 |
| a host-node with two outputs | 1 664 | 1 408 | 1 352 | 1 352 | **1 400** | 11 |
| a sub-graph of three fields | 4 872 | 2 888 | 2 664 | 2 664 | **2 880** | 15 |
| a keyed source created in a run | 1 516 | 1 068 (7.1) | 1 028 | 1 031 | **1 019** | 5.1 |
| a derived node created in a run | 1 608 | 1 400 (9) | 1 344 | 1 344 | **1 344** | 8 |
| a finished async source block | 1 216 | 912 | 848 | 848 | **904** | 3 |
| an effect that writes a source | 1 480 | 1 224 | 1 184 | 1 184 | **1 216** | 9 |

| record, with the `Arc`'s counts | parts-per-kind | compile-time-parts | branch | glibc chunk | mimalloc class |
|---|---:|---:|---:|---:|---:|
| a plain source | 464 | 408 | 464 | 480 | 512 |
| an async source block | 736 | 672 | 728 | 736 | 768 |
| a derived node, any chroma, writing or not | 784 | 728-744 | 776 | 784 | 896 |
| a keyed source created in a run | 464 + 48 + 80 | 552 | 544 | 560 | 640 |
| a derived node created in a run | 784 + 48 | 776 | 776 | 784 | 896 |

- Every figure is the predicted one but the sub-graph's, 2 880 for a predicted 2 888: it holds three plain records
  and a derived one, not four plain ones as the prediction counted. Against parts-per-kind every kind keeps the same
  bytes or fewer (the source the same, the rest 8 to 56 fewer) in as many allocations or fewer; against
  compile-time-parts a plain source's record is 56 bytes larger (its runtime, 16, and the creation fields, 40), a
  node with a body's 32 to 56 (the creation fields and the write targets, less the hint's 8).
- Through the steps: the fields every node has, `b66836c`: a source 552, a derived node 1 112, an async block 888, the
  keyed kind 1 021, the writer 1 224; the parameters, `05cd87d`: as the branch, the write targets now in every node
  with a body (+8 for a derived node, +16 for an async block) and the hint gone from the tail (−8 for a synchronous
  derived node).
- The record-size test holds the sixteen records the forms make (four forms, with and without outputs and a key) to
  1 040 bytes; the largest, a keyed derived node, is 856 bytes, 864 with `test-util`.

## Guard variables

- **Code size,** `.text`: lithia-bench's runner 2 076 887 (base) → 2 061 991 (−0.7%; the parent +17.2%, after the
  fields every node has +2.6%); the `hold` program 1 164 462 → 1 183 710 (+1.7%; the parent +11.8%).
- **`node!`'s compile time,** ms a unit, base → branch, measured in turn by one run: to check, source 1.11 → 1.05,
  derived 3.01 → 2.21, derived-4 4.23 → 3.36, options 3.34 → 2.50, async 4.39 → 3.19, keyed 4.11 → 3.07, outputs
  8.36 → 6.67, fields 5.99 → 4.87, source-host 6.16 → 5.06; to build in release, source 1.32 → 1.76 (+33%), derived
  10.90 → 9.19, derived-4 24.00 → 19.07, options 12.71 → 10.57, async 17.90 → 13.89, keyed 18.06 → 14.02, outputs
  27.20 → 22.25, fields 15.45 → 13.07, source-host 13.42 → 12.29. Every form but one checks and builds faster than
  the base; the source form's release build takes 0.44 ms a unit more, as it did in the parent (+0.24) and in
  parts-per-kind (+0.37) against their bases: it has since the record went per kind, and its cause is not found. The
  expansion is the same, line for line.
- **Runtime,** lithia-bench's `spec` table, the median of three runs each, alternated, base first
  ([profile/runtime](profile/runtime/), `base-b*` and `branch-*`): beyond both engines' spreads, protocol overhead
  496 → 564 ns a node run (**+13.7%**, spreads 3% and 5%; the parent +11.7%), spawn overhead 481 → 525 ns (+9.1%),
  last-handle drops 119 → 130 ns (+9.2%, +7.4% on two threads), fan-in contention 2.08 → 2.24 µs a write (+7.7%);
  faster, creation and letting go −7% to −9% and wide creation −9%; the rest within their spreads. The geometric
  mean of every figure is 1.045. The slowdowns were in the parent already: every read of the scheduling lock, the
  parents' ids or the write targets goes through the tail's vtable since parts-per-kind made the tail unsized.
- **Allocations per iteration,** base → branch (from the stage's DHAT runs): `create` 13 026 and 13 026,
  `create-writer` the same, `store-create` 1 453 and 1 453, `hub-drop` 120 075 and 120 075, `mesh-create` 5 136 →
  5 420 (the parent 5 157; it moves with the order its trials run in). **Bytes per iteration:** `create` 1 795 119 →
  1 530 543 (−14.7%; the parent 1 482 487), `store-create` 240 026 → 205 656, `hub-drop` 19 408 878 → 16 768 296.

## Checks

- `check.py` on each step and on the measured engine: fmt, clippy (all three), doc, test (771 passed, 0 failed, 1
  ignored: the size printer), features-off, tools, profiling, spec-refs, access, mutations, mypy.
- The validation cases, the compile-error tests, the edge tests and `live_nodes` pass in `test`; the expansion
  snapshots are unchanged.
- The public outline of lithia, lithia-macro and lithia-parsing against the base: every item users reach is as it
  was. The macro's own surface changed as in compile-time-parts: `Options<K, Key = NoKey>`, `keyed(…)` returning
  `Options<K, KeyGiven>`, the creation functions taking `Key: KeyOption`; `KeyOption`'s associated type is
  `RecordPart: OptionalPart<Keyed> + Sync`; `OptionalPart`, `Keyed` and `NotKeyed` are `pub` in private modules.
  `access.py --check` passes.
- `check.py full`: clippy under `--cfg lithia_loom`, and the loom models with the fast path (87 passed) and without it
  (87 passed; the base retired one with `yield`). Not run: `tlc.py`, since no field changed its lock or atomicity, and
  Miri, which wait for adoption.
- Kept mutations followed to their moved lines, each the same change: K3, W22, W25, E5; `mutations.py K3 W22 W25 E5`:
  each is still caught.
- **Disabled:** nothing. **Rewritten:** the record-size test, over every form's record with and without outputs and a
  key, its size printer and its same-size test; the unit tests that made a source with a run state or write targets,
  or a source keeping a creation; a dangling `Weak` is `node::dangling()`.

## Conclusion

**The hypothesis holds on bytes and code size, and is disproved on one clause of build time.** Each form compiles
one record per value type and key: lithia-bench's runner is 0.7% smaller than the base's and the `hold` program 1.7%
larger, where the parent was 17.2% and 11.8% larger; eight forms of nine check and build faster than the base. Every
record and every kind of the ten keeps the bytes predicted (the sub-graph 8 fewer) and no more than in parts-per-kind,
in as many allocations as compile-time-parts. The source form's release build is 0.44 ms a unit (+33%) above the
base's, over the 10% the hypothesis allowed, as it has been since the record went per kind.

Against the significance threshold: code size and build time hold but for the source form; runtime does not hold
for protocol overhead, +13.7% beyond both engines' spreads, which the parent showed too (+11.7%), with spawn
overhead, last-handle drops and fan-in 7-9% slower. These are parts-per-kind's unsized tail, which syntax-parts
keeps, and not adoptable without the maintainer's word.

**Verdict: adopt the record's structure**, the round's third step, on her word on the runtime; the record is the
clearest so far (five parameters, each a part of the syntax, no kind stored, no alias for a kind, one record a form)
and keeps parts-per-kind's bytes or fewer.

Left for later, none measured:

- **Boxing what a node created in a run keeps:** 40 bytes from every record (a plain source 424, a derived node 736,
  into mimalloc's 768-byte class from 896), one allocation more for each node created in a run; the undecided flag
  stays in the header's spare bytes.
- **The protocol's reads through the tail's vtable:** the scheduling lock, the parents' ids and the write targets at
  fixed offsets, the lock in the header's core and only the run state behind it, would take the indirect calls out of
  every run; to be measured under callgrind first.
- **A derived node is 8 bytes over mimalloc's 768-byte class:** `chain_root` as an `Option<WeakNodeRef>` (hypothesis
  2), or the write targets as one pointer, would bring it under.
- **The code typed by its chroma and inputs:** `BodyCode`'s three variants restate the parameters; a code type per
  chroma would take the enum and its match out of a run's start.
- `Keyed::value_type` (16): `into_typed_slot` finds a node's value type through its vtable already.
