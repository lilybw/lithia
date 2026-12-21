<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# parts-per-kind: a record composed of the parts each kind of node needs

The bundle of the round's first experiment (protocol step 5): everything needed to run it from this file
and the hub it points to. It is [hypothesis 3](../HYPOTHESES.md#3-a-record-composed-of-the-parts-each-kind-of-node-needs),
widened by the maintainer on 2026-12-21 ([README](../README.md#the-maintainers-decisions-2026-12-21)).

| | |
|---|---|
| base | `d9373ff` ([`BASE`](../BASE)) |
| branch | `rc4/research/node-size/parts-per-kind`, from the base |
| folder | `research/node-size/parts-per-kind/`, on that branch; this file is on the hub |
| instrument | the hub's profiling suite at `24c1392`, frozen ([PROTOCOL](../PROTOCOL.md#instrument)) |
| status | done: verdict combine, written up in [README.md](README.md); this bundle was the folder's README until the folder came onto the hub |

## Hypothesis

A node's record can be built from a core every node has and parts that only some kinds need, each part
present only where the kind needs it: chosen at compile time where the `node!` form decides it, taking no
bytes where absent, and made when it arises where only a run decides it. Each field has one role.

- **Expected:** a plain source's record allocation falls from 1 040 bytes to about 400 (mimalloc's 448-byte
  class or below, from its 1 280), a plain derived node's to about 700 (the 768-byte class). No kind keeps
  more bytes than at the base. A keyed node, a node created in a run, a creator and a node that bodies
  write gain at most one allocation each, for the parts made when they arise.
- **Disproved** if a plain source's record allocation stays above 512 bytes, or a plain derived node's above
  768, or any of the ten kinds keeps more bytes than at the base.
- **Sought:** the structure the rest of the round builds on. Hypotheses 2 (`value_type`, `chain_root`) and 6
  (the parent lists, the effect's value) are taken up on top of it, if it leaves them anything to do.

## Where the bytes are now

From the [survey](../survey/README.md#who-uses-what) of the base: the header's 944 bytes by the nodes that use
them.

| group | bytes | decided by | used by |
|---|---:|---|---|
| identity, options, state and the read path | 101 | — | every node: the core |
| children (`subscribers`) and chain roots (`waves`) | 113 | — | every node that may have children: the core |
| the counts that keep it alive (`Sustainers` but its rare fields) | 64 | — | every node: the core |
| the scheduling lock and its flags | 16 | — | every node: the core |
| run state: `entries`, `run`, `handover`, `ran_at`, `rate`, `whole_deferred`, `runtime`, `sync_body`, `heavy` | about 220 | the form | nodes with a body: derived nodes, async blocks, a source with outputs; a plain source is never framed or seeded (`write.rs`, `announce`) |
| the body and comparator (`code`, outside the header) | 56 | the form; the comparator by the value type and the options | a body: nodes with one; a comparator: values with `PartialEq` (spec §6.4) unless `no_equals`, or given `equals` |
| parents: `parents`, `parent_ids`, `chain_root` | 72 | the form | nodes with parents |
| keyed identity: `keyed` but `undecided`, `value_type` | 79 | the `key` option | keyed nodes |
| targets a body writes: `targets` | 16 | the body's captures, at creation | writers |
| an async block: `block_run`, `lease` | 24 | the form | `node!(async { … })` |
| created in a run: `creator`, `lineage`, `held_by`, `undecided` | 41 | whether a run is creating it, at creation | nodes created in a run |
| a creator's generations: `generation`, `keyed`, `holdover`, `root_lineage`, `gated`, `suppress_in` | 128 | the body, at run time | nodes whose runs create nodes, or cut writers |
| the writers of a target: `writers` | 32 | other nodes' creation, at run time | nodes that bodies write |
| change streams: `changes` | 16 | a `changes()` call, at run time | nodes with a stream |
| trial deletion: `trial`, `claim`, `owed` | 25 | a trial, at run time | nodes a trial claims |

The form decides more than the table's "the form" rows suggest: the expansion calls one creation function
per form (`expand/create.rs`: `source`, `source_async`, `source_gen`, `derived`, `derived_async`,
`derived_gen`; `expand/keyed.rs` for keyed forms; `expand/hosts.rs` for outputs), so each can build its own
record type without the macro itself changing. What a run decides (whether a body creates nodes, whether
others write a node, whether a stream is opened) cannot be decided at compile time without restricting
bodies, which lithia's boundaries rule out.

## Design space

What the engine must keep working, whatever the design:

- The engine holds nodes type-erased, as `NodeRef = Arc<dyn AnyNode>`, and reaches their common state
  through `AnyNode::header() -> &Header`: 252 sites in 35 files, and `lock_sched()` 53 sites in 19. The fields
  that would move are read at few sites each (`keyed` 30, `generation` 9, `holdover` 8, `targets` 8,
  `held_by` 8, `writers` 3, `run` 41, `handover` 17).
- Handles hold their node typed, as `TypedNodeRef<K> = Arc<Node<K>>`, to read and write its value: 26 sites
  in 8 files, among them `Place`, `NodeOf`, the run future and keyed reclaim's downcast
  (`expand/keyed.rs`, `typed`). A handle may not name a node's parts, since its type is public.
- The run state lives under the scheduling lock, with the rest of `Sched`, and the protocol takes it from
  `&Header`.

The options, each judged on what it does to the engine; rewriting tests and models counts against none of
them (the maintainer's rule):

| | A. a record generic over its parts | B. one header, a box per part | C. an enum of per-kind headers | D. one allocation with a table of parts | E. a record type per call site |
|---|---|---|---|---|---|
| shape | `Node<K, P: Parts>`: a core, the value, and `P`, the kind's parts, each absent one zero-sized | today's header with `Option<Box<Part>>` per part, made at creation or when the part arises | `enum` of `SourceHeader`, `DerivedHeader`, …, or one record type per kind | the core followed by only the present parts, found by offsets the core keeps | the macro writes a struct for each `node!` |
| bytes for an absent part | 0 | 8, its pointer | inline: the largest variant's; boxed: as B | 0 | 0 |
| allocations | none more for what the form decides | one more per part present | inline none; boxed as B | none more, runtime parts known at creation included | none more |
| how the engine reaches a part | `AnyNode` accessors returning `Option<&Part>`, constant per type; the core through `header()` as now | through the header's pointer | a `match` on the kind, or per-type accessors | offsets in the core, `unsafe` | as A |
| run state under the scheduling lock | in the header's last field, unsized: `Header<R: ?Sized>` with `sched: Mutex<Sched<R>>`, `&Header<R>` coercing to `&Header<dyn RunPart>`, so `header()` and `lock_sched()` keep their sites | a box inside `Sched`, a pointer's load on every run | as A or B | as D | as A |
| typed handles | `Arc<dyn TypedNode<K>>`, upcast to `NodeRef` (trait upcasting, Rust 1.86); a read calls through the vtable | unchanged | as A | a thin pointer and its own counts, `unsafe` | as A |
| `unsafe` | none | none | none | layout and counting by hand | none |
| loom | the same locks and atomics in other places | unchanged, or a lazily set pointer that loom must see | as A or B | counts loom cannot see unless built on `engine::sync` | as A |
| TLA+ | unaffected while each field keeps its lock | unaffected | unaffected | unaffected | unaffected |
| compile time, code size | `AnyNode` and the run future instantiated per value type and parts: more instantiations, bounded if protocol code stays non-generic | as today | hand-written combinations of kind, keyed, writer, async and outputs | as today | one type per call site: the most |
| one role per field | yes | yes | yes | yes | yes |
| different headers per kind | yes, composed by the compiler | no: one header with optional parts | yes, written by hand | yes, laid out at run time | yes, per call site |

- **A** gives each kind its own record with no bytes or allocations for what it lacks, and keeps the engine's
  erasure as it is. The mechanisms it needs were checked on the pinned toolchain (1.97, standalone
  programs), none with `unsafe`: an `Arc<Node<u64, P>>` becomes an `Arc<dyn TypedNode<u64>>` and that an
  `Arc<dyn AnyNode>`; a struct whose last field is generic coerces to the same struct with an unsized last
  field, reached through a vtable while the fields before it stay at fixed places; a `&Header<R>` whose
  last field is `Mutex<Sched<R>>` coerces to `&Header<dyn RunPart>`, its lock taken and its run state
  reached as `Option<&mut RunState>` (a source's `NoRun` part answers `None`); an absent part is zero
  bytes. The lock check used std's `Mutex`; parking_lot's takes an unsized value the same way, and loom's,
  under `lithia_loom`, is to be confirmed. Its costs: an `AnyNode` vtable and run future per value type
  and parts, and a vtable call to reach a typed handle's value where today it is a field.
- **B** is the smallest change, but it is today's header with pointers in it: every absent part costs 8
  bytes, every present one an allocation, and a derived node's run state, read on every run, would sit
  behind a pointer. It does not give different headers per kind.
- **C**, inline, saves nothing (an enum is as large as its largest variant); boxed, it is B; written as one
  record type per kind, it is A without the compiler composing the combinations.
- **D** is the most compact, one allocation even for parts known only at creation, but lays out and counts
  memory by hand, which `#![deny(unsafe_code)]` and Miri would have to admit, and loom would not see.
- **E** specializes furthest and pays for it in compile time and code size, with the engine's erasure as
  in A.
- ECS engines meet the same pattern with archetypes, "collections of entities that have the same set of
  components", one per combination, each stored in tables ([bevy_ecs](https://docs.rs/bevy/*/bevy/ecs/archetype/index.html),
  0.20.1, read 2026-12-21). A world's tables are shared storage: in lithia that would be a pool of records,
  new global state, and a node is freed when nothing holds it (spec §10). A keeps the idea, a type per
  combination of parts, and leaves each node its own allocation.

**Recommended to prototype first: A**, with the parts only a run decides made as in B. It is the only option
that composes per-kind records at compile time with zero-sized absent parts, no extra allocation and no
`unsafe`, which is what the maintainer asked for, and the header's unsized last field lets the 252 `header()`
sites and the 53 `lock_sched()` sites stay as they are. The parts a run decides (created in a run, a
creator's generations, the writers of a target, change streams, a trial's claim) stay boxed because no
compile-time choice can know them without restricting bodies. If A's compile time or code size proves too
high (the compile stage measures both), B for the same parts is the fallback to measure against.

### Steps for A, each measured with the layout stage

1. **The core and the form's parts outside the lock.** `Node<K, P>` with the parents part, the body part,
   the comparator, the keyed part, the targets, the async block's part and outputs in `P`; the core header
   as today less those fields. Typed handles and the run future move to `Arc<dyn TypedNode<K>>` or to an
   unsized-tail record; keyed reclaim's downcast names the parts it creates.
2. **The run part under the lock.** The header's last field, `sched: Mutex<Sched<R>>` with the run state in
   `R`, zero-sized for a plain source; `header()` returns `&Header<dyn RunPart>`, and the run state is reached
   through one method of `RunPart` returning `Option<&mut RunState>`.
3. **The parts a run decides.** Boxes made when they arise: the part of a node created in a run, a creator's
   generations inside `Sched`, the writers of a target, change streams.

Every field keeps the lock or atomicity it has today, so the TLA+ models stay valid as they are; an
experiment may still change a field's lock where the structure needs it, rewriting the models that follow.

## Guarantees and boundaries

The maintainer's rule (2026-12-21): **behaviour and the public API are the hard guards**; the rest may be
rewritten.

| must hold | checked by |
|---|---|
| the spec's stated behaviour | the validation cases A–CL (`cargo test -p lithia-validation`), the random differential test |
| the misuses spec §4.6 lists still fail to compile | the compile-error tests |
| nothing leaks | `live_nodes` in the validation cases |
| the public API | `python3 tools/outline.py show crates/lithia/src --pub` and the same for `crates/macro`, identical to the base's; `python3 .github/scripts/access.py --check` |
| stable Rust on the pinned toolchain | the build |
| no new global state, no constraints on `node!`, the same rule on and off the fast path | review |
| `unsafe` only by named exception with its reason (A needs none) | `#![deny(unsafe_code)]`; Miri at adoption |
| one role per field | review |

Free to rewrite, and counting against no design: loom models, TLA+ models and their counts, unit and edge
tests that reach the engine's insides, kept mutations, mutants exclusions, expansion snapshots and internal
tooling, but not the instrument. Those that no longer compile against the new structure may be disabled in
the experiment, each listed in the write-up; they are rewritten for adoption (step 9), where the full
verification runs.

Checks the experiment runs: `python3 .github/scripts/check.py` with the disabled tests listed, the
validation cases, the public outline diff and `access.py --check`. `check.py full` (loom) and
`tlc.py --tier quick` are not required here; they run at adoption, after their rewriting.

## How it is measured

From a checkout of the hub (the instrument is not on the experiment's branch), under the machine's build
lock:

```sh
flock BUILD_LOCK env RUSTUP_TOOLCHAIN=stable CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=OWN_TARGET \
  python3 research/profiling/run.py --engine rc4/research/node-size/parts-per-kind --against d9373ff \
    --stages layout,allocations,compile --cases create,store-create,create-writer,hub-drop,mesh-create \
    --machine cloud --lock CPU_LOCK --label parts-per-kind --publish OUT
```

then copy `OUT` into `research/node-size/parts-per-kind/profile/cloud/` on the experiment's branch. The trace
and times stages may be added; their figures are incidental.

- **Bytes per kind** are the layout stage's heap table: ten kinds, each one node's bytes and allocations by
  the line that asked. It does not depend on what the types are called.
- **The record's allocation per kind** is that table's `new<Node<…>>` line in each kind's sites, whatever
  the record's parts are. The class each falls in follows [the protocol's rule](../PROTOCOL.md#instrument).
- **Type sizes:** the stage's type table finds `Node<u64>` and `Header` by name and may miss the new types;
  the write-up gives the new core's and each part's size from `-Z print-type-sizes` (the layout stage's
  probe crate under `target/profiling/work/layout/probe`, `cargo rustc -p lithia-core --lib --
  -Zprint-type-sizes` with `RUSTC_BOOTSTRAP=1`), as supporting figures.
- **Exactness:** the figures have no noise; run the layout stage twice on the final commit and quote both.

## The baseline

From the survey of `2571147` ([profile/cloud](../survey/profile/cloud/report.md),
[cloud-self](../survey/profile/cloud-self/diff.md)); `d9373ff` only renamed identifiers, so its sizes are
the same ([README](../README.md#the-maintainers-decisions-2026-12-21)). The layout stage's run on `d9373ff`,
which also measures the four kinds added at `24c1392`, is still to be taken, and the experiment's own
`--against d9373ff` runs measure the base again in any case.

| kind | bytes | allocations | the record's allocation | served by glibc | served by mimalloc |
|---|---:|---:|---:|---:|---:|
| a source | 1 128 | 2 | 1 040 | 1 152 | 1 376 |
| a derived node, run once | 1 384 | 7 | 1 040 | 1 488 | 1 640 |
| the same, run again | 1 384 | 7 | 1 040 | 1 488 | 1 640 |
| an effect held by support | 1 400 | 8 | 1 040 | 1 520 | 1 656 |
| a host-node with two outputs | 1 664 | 11 | 1 040 | 1 824 | 1 928 |
| a sub-graph of three fields | 4 872 | 15 | 4 × 1 040 | 5 072 | 5 872 |
| a keyed source created in a run; a derived node created in a run; a finished async block; a writer | to be measured on `d9373ff` | | | | |

Per node created and freed (allocations stage): `create` 13.0 allocations and 1 793 bytes, `hub-drop` 12.0
and 1 941, `store-create` 11.3 and 1 861.

## Procedure (protocol step 6)

1. Branch `rc4/research/node-size/parts-per-kind` from `d9373ff`, in a working copy of its own.
2. Pre-register: commit `research/node-size/parts-per-kind/README.md` on the branch with the hypothesis
   above, the design chosen (A unless the reasons above say otherwise) and the guarantees, before changing
   the engine.
3. Change the engine and, where needed, the macro; never the instrument, `crates/bench`, `crates/compare` or
   `crates/validation`. Commit at every step that stands.
4. Run the checks above; measure after each of A's steps, from the hub's checkout.
5. Write up and commit.

Stop and report early if a step shows the hypothesis disproved (a plain source's record above 512 bytes
after steps 1 and 2), or if a design proves unable to keep behaviour or the public API. What is found
outside the experiment (a bug in the base, a new hypothesis) goes into the report, not the branch.

## Files

- **Owned:** `crates/lithia/src/**`, `crates/macro/**` and `crates/parsing/**` where the expansion must
  change, the tests and models it rewrites or disables (`crates/test/**`, `docs/tla/**`,
  `.github/scripts/mutations.py`, `.cargo/mutants.toml`), and `research/node-size/parts-per-kind/`.
- **Not owned:** `research/profiling/` (the instrument), `crates/bench/`, `crates/compare/`,
  `crates/validation/`, the spec and `CHANGELOG.md` (which follow at adoption), and every other folder of
  the round.

## Shared resources

- One build or measurement at a time on the machine, under its build lock (`flock`), with the suite's
  `--lock` on its CPU lock, and a target directory of the experiment's own (`CARGO_TARGET_DIR`; the
  suite builds under the checkout's `target/profiling`, which may point at it).
- Two cores, shared: keep runs short, and delete large outputs once they are no longer needed.

## The write-up

In `research/node-size/parts-per-kind/README.md`, after the pre-registered part:

- **The change:** the record's structure as built: the core, each part, and which kinds have which; the
  design chosen and any tried and left, with why; the diff against the base summarized by file.
- **Results:** each kind's bytes and allocations against the base, and its record's allocation with the
  glibc and mimalloc classes it falls in, quoting `profile/cloud/`; the new types' sizes; the layout
  stage's second run.
- **Guard variables:** allocations per node created, `node!`'s compile time and expansion size, and
  instructions if the trace stage ran, each against the base.
- **Checks:** what ran and passed; every test, model and kept mutation disabled or rewritten, by name.
- **Conclusion:** a verdict (adopt, reject, combine, within noise, unsound, awaiting), and what it leaves
  for hypotheses 2 and 6.
