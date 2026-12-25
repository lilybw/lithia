<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# flat-record: the node record without nesting, and the ways to reach what every node shares

The fifth experiment of the node-size round, on `rc4/research/node-size/flat-record`, from `1ee8f99`, whose engine is
`57244f3`'s. The maintainer's direction of 2026-12-25: `node!`'s five parts and the state every node shares are fields
directly on `Node<Chroma, Inputs, Outputs, Body, Keyed>`, what nodes share as one plain struct per domain of
responsibility. The record before it is an alias, `HeaderRecord<HeaderParts<…>>`, nested so that an erased reference
reads the shared fields in place.

## Hypotheses

Written before anything was built, from the counts of `57244f3` and the engines before it: an indirect call costs
about 10 instructions, a node run on the protocol row about 6 000, and 17.1 indirect calls are left in it, none of
them for a shared field.

| form | node run (protocol, spawn, framing) | write (clock) | read, clone, drop (handles) | creation | bytes a node | `.text` |
|---|---|---|---|---|---|---|
| (a) flat, shared fields read in place | ±1% | ±1% | ±1% | ±1% | +0 to +16: a domain's loose bytes no longer fill another's padding | ±1% |
| (b) flat, one accessor call a domain | +5 to +8%: 24.9 `header()` calls a run before the header came first, and more now that a function reading two domains calls twice | +4 to +8% | +3 to +6% | +1 to +2% | as (a) | ±1% |
| (c) flat, one accessor call for all domains | +4 to +6% | +3 to +6% | +3 to +6% | +1% | as (a) | ±1% |
| (a) with a typed handle's value in place | 0 to −0.5% | −1% | −3 to −4%: one call a read | 0 | as (a) | −0.1% |
| (i) inlining hints on the hot path | −1 to −2% | −1% | 0 | 0 | 0 | +1% |
| (ii) a run path compiled per shape | −2 to −4%: about 10 of the 17 calls, and the branches on their answers | −1% | 0 | 0 | 0 | +5 to +10% in lithia |
| (iii) a run path compiled per node type | −5 to −8% | −3% | 0 | 0 | 0 | more than 10%, and in the user's crate |

## What was built

`Node` is a struct of its own (`crates/lithia/src/engine/graph/node.rs`), and the five parts keep one type parameter
each:

```rust
#[repr(C)]
pub(crate) struct Node<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> {
    pub(crate) identity: Identity,
    pub(crate) visible_state: VisibleState,
    pub(crate) scheduling: Scheduling,
    pub(crate) lifetime: Lifetime,
    pub(crate) diagnostics: Diagnostics,
    /// Its value and comparator, and the code it runs, if it has a body.
    pub(crate) body: Body,
    pub(crate) inputs: Inputs,
    pub(crate) outputs: Outputs,
    pub(crate) keyed: Keyed,
    pub(crate) write_targets: Body::WriteTargets,
    pub(crate) block: Chroma::Block<Inputs>,
}
```

- **Domains.** `Identity` (id, site, writer, scope, runtime, shape), `VisibleState` (version, stamps, error, changes,
  phase, streamed), `Scheduling` (current run, the scheduling lock and its state, write lock, last run was slow),
  `Lifetime` (counts, support, what a creating run left, undecided) and `Diagnostics` (warn first run, under way) as
  the maintainer proposed them; `diag` is written out. Each is in a file of its own with the methods that need it
  alone: `node.visible_state().is_ghost()`, `node.scheduling().lock()`, `node.lifetime().is_held()`. Functions that
  need one domain take it: support's counts and edges take `&Lifetime`, a run's control `&Identity`, `is_overtaken`
  and `is_heavy` `&Scheduling`. `CreatedInRun` stays a struct inside `Lifetime`, made whole at creation.
- **References.** `NodeRef` is `Arc<dyn AnyNode>` and a typed handle's `Arc<dyn TypedNode<K>>`; the traits are the
  node's own, so its parts' questions are asked of the node and no method is given the header beside the parts.
- **Creation** is one struct literal in `new_node`, a line a field; a part the node lacks is not made.
- **Removed**, and why none was required: `Header`, `HeaderRecord`, `HeaderParts`, `HeaderTail` and the forwarding
  methods between them, which the nesting needed; `HeaderInit`, `PartsMadeOf` and `assemble`, which carried a
  creation's values to it; `header()`, the node itself; `with_parts` and its unsafe cast, as a node now puts its own
  `Arc` into the typed slot; `Sustainers`, whose fields are `Lifetime`'s.

### Reading a shared field of a type-erased node

`shared_fields!` lists the five fields again, with their types, and gives `dyn AnyNode` a method for each. The struct
is plain Rust, so an error in it is rustc's, at the field. Three ways were built from one source, by changing the
macro's arm:

- **(a) in place.** The record is `repr(C)`, so its fields stand in the order written, and none before the parts
  depends on a parameter. The method adds the field's offset to the node's address.
- **(b) one call a domain,** a trait method each, without unsafe code.
- **(c) one call for all domains,** which returns a struct of five references, as flat fields have no one struct to
  borrow without unsafe code. Functions given a node and reading two domains or more hold what one call returned.

**What must hold for (a),** and what holds it:

1. *A `dyn AnyNode` is a `Node`.* `AnyNode` needs a trait only `node.rs` can name, which `Node` alone implements.
2. *Every `Node` holds the field at the offset.* `repr(C)` gives it; `behind_a_handle`, through which every node is
   made, asserts it for each instantiation at compile time, and the value's place in the body too.
3. *The field is of the type read.* The macro takes a reference to the field as that type.
4. *A `dyn TypedNode<K>`'s value is a `K`.* `TypedNode<K>` is implemented with `K` the body's value type alone.
5. *Every record read erased passed the compile-time assertion.* `behind_a_handle`, which makes it, is the one place a
   record goes behind an `Arc`.

Each was tried: without `repr(C)`, with a part ahead of the shared fields, and with the value behind the code in one
body, the build fails with "lithia: `identity` stands elsewhere in some nodes" and its like; a domain given another's
name is a type error at the macro. The reference reaches no byte outside the field, so padding and the fields beside
it are never aliased. `an_erased_node_reads_the_fields_its_record_holds` makes a record of seven shapes with values of
four sizes, one aligned to 64 bytes, and reads and writes them erased; it needs no runtime, so Miri can run it. The
crate has two unsafe blocks, as before.

## Forms measured

Instructions under callgrind, all engines built at one path. A row is `cargo bench -p lithia-bench`'s, run alone. An
operation is the difference of two counts on one thread, exact to the instruction: a node run is of two parents, in a
chain, or one of 100 children; a string run is in a chain of `String` nodes. Two builds of the base, one of them run twice, moved
protocol, clock, handles, last-handle and discarded by 0.1% or less, spawn by 0.2%, rebuilding and drop churn by
0.6%, creation by 0.5%, keyed by 1.9%, wide creation by 1.2%, framing by 2.2% and fan-in, on four workers, by 3.7%;
against a build of the same engine at a third path, protocol moved by 1.7% and framing by 5.3%.

| row, millions | `57244f3` | (a) in place | (a), value too | (b) a call a domain | (c) one call for all |
|---|---:|---:|---:|---:|---:|
| spawn | 108.0 | −0.8% | −1.0% | +4.1% | +8.7% |
| framing | 627.8 | +2.5% | −1.6% | +11.5% | +23.3% |
| fan-in | 256.2 | −3.9% | −0.2% | −2.2% | +4.0% |
| clock | 579.8 | −1.0% | −1.4% | +0.3% | +3.9% |
| protocol | 121.7 | +0.7% | +0.4% | +7.8% | +12.8% |
| drop churn | 182.9 | −1.6% | −1.1% | +2.6% | +5.8% |
| handles | 472.6 | −5.5% | −8.0% | +0.8% | +24.5% |
| creation | 548.5 | +0.4% | −0.4% | +3.2% | +5.5% |
| rebuilding | 86.3 | +1.4% | +0.1% | +5.1% | +7.5% |
| last handle | 335.1 | −0.7% | −0.7% | +11.6% | +20.6% |
| keyed | 406.5 | −0.5% | −0.9% | +3.0% | +5.1% |
| discarded | 55.6 | −2.7% | −3.7% | +1.8% | +9.9% |
| wide creation | 1 065.9 | +0.6% | +0.1% | +2.4% | +6.0% |

| operation: instructions (indirect calls) | `57244f3` | (a) in place | (a), value too | (b) | (c) |
|---|---:|---:|---:|---:|---:|
| a node run, two parents | 5 946 (17.3) | +0.7% (17.3) | +0.5% (15.3) | +7.2% (75.8) | +13.9% (56.6) |
| a node run, chain | 4 544 (12.1) | −0.7% (12.1) | −1.0% (11.1) | +5.3% (53.4) | +10.2% (38.4) |
| a node run, fan-out | 4 492 (12.1) | −0.5% (12.1) | −0.7% (11.1) | +6.8% (57.6) | +12.0% (42.4) |
| a string node run, chain | 4 905 (12.1) | −1.3% (12.1) | −0.8% (11.1) | +4.2% (53.4) | +9.0% (38.4) |
| a write nothing reads | 4 134 (8) | −1.1% (8) | −1.3% (6) | +0.1% (19) | +3.7% (20) |
| a read | 81 (1) | −7.4% (1) | −14.8% (0) | −2.5% (2) | +11.1% (2) |
| a handle's clone and drop | 183 (0) | −13.7% (0) | −13.7% (0) | +2.2% (2) | +14.8% (2) |
| a source made and freed | 3 570 (4) | −5.2% (4) | −5.2% (4) | −1.4% (27) | −0.4% (15) |
| a derived node made, run once and freed | 14 599 (18) | −0.5% (18) | −0.5% (17) | +3.5% (117) | +6.2% (75) |

| | `57244f3` | (a) in place | (a), value too | (b) | (c) |
|---|---:|---:|---:|---:|---:|
| `.text`, `spec` bench | 1 926 718 | −3.4% | −3.5% | −2.7% | −2.7% |
| `.text`, runner | 2 120 823 | −3.8% | −7.3% | −3.2% | −3.1% |
| lithia-core's release build, s | 14.3, 11.7 | 10.4, 10.8 | 9.8, 9.8 | 11.7, 11.0 | 10.8, 10.9 |
| unsafe blocks | 2 | 2 | 2 | 1 | 1 |

By domain, (b)'s calls: a node run of two parents makes 20.4 to its visible state, 18.7 to its identity, 13.2 to its
scheduling, 4.1 to its lifetime and 2.0 to its diagnostics; a write 4, 4, 3, 0 and 0; a read one, to the phase; a
clone and drop two, to the anchors; a source made and freed 19 to its lifetime, 3 to its visible state and one to its
scheduling; a derived node made, run and freed 36 to its lifetime, 27 to its identity, 18 to its visible state and 16
to its scheduling. A call costs 6 to 7 instructions, not 10. (c) makes fewer calls and loses more: each writes five
references to memory for the one or two read.

**Bytes.** The domains cost 16 bytes a node: a domain's loose bytes no longer fill another's gap, 8 of them for
`Diagnostics`' two flags alone. No order of the fields gives them back, as every other field is a multiple of 8.

| record with the `Arc`'s counts | `57244f3` | flat | glibc chunk | mimalloc class |
|---|---:|---:|---:|---:|
| a plain source | 464 | 480 | 480 → 496 | 512 |
| an async source block | 520 | 536 | 528 → 544 | 640 |
| a derived node | 576 | 592 | 592 → 608 | 640 |

| what one node keeps, bytes (allocations) | `57244f3` | flat |
|---|---:|---:|
| a source | 552 (2) | 568 (2) |
| a derived node, run once or again | 1 080 (7) | 1 096 (7) |
| an effect held by support | 1 096 (8) | 1 112 (8) |
| a host-node with two outputs | 1 368 (11) | 1 384 (11) |
| a sub-graph of three fields, four nodes | 2 800 (14) | 2 864 (14) |
| a keyed source created in a run | 1 013 (5.1) | 1 030 (5.1) |
| a derived node created in a run | 1 304 (8) | 1 320 (8) |
| a finished async source block | 896 (4) | 912 (4) |
| an effect that writes a source | 1 176 (9) | 1 192 (9) |

The heap is the suite's layout stage (`run.py --engine a021209 --against 57244f3 --own-bench --stages layout,compile
--cases create`, [flat-record/diff.md](flat-record/diff.md)). Every kind rises by 16 bytes, 1.3 to 2.9%, which this experiment names and weighs: it buys the
domains their own structs. No record leaves its mimalloc class or glibc's cached requests, and each moves up one of
glibc's 16-byte chunks.

Allocations are the parent's everywhere: none a run, 3 a detached write, 10 a derived node, 2 a plain source.

## Which fields an operation reaches

Reads and writes of memory in the node's record, by DHAT's count of each byte's accesses (a change in place, as a
lock's or a count's, is two), on the flat record. A run's include those made to a node as another's parent or child;
the last two columns include making and freeing it.

| field | node run | fan-out run | string run | write | read | clone, drop | a source | a derived node |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **`scheduling`** | **105** | **56** | **63** | **19** | 0 | 0 | **51** | **126** |
| · state (lock, entries, slot, subscribers) | 92 | 44 | 51 | 11 | | | 48 | 111 |
| · current_run | 6 | 6 | 6 | 3 | | | 1 | 7 |
| · write_lock | 5 | 5 | 5 | 5 | | | 1 | 6 |
| · last_run_was_slow | 2 | 1 | 1 | | | | 1 | 2 |
| **`visible_state`** | **26** | **19** | **21** | **14** | **1** | 0 | **18** | **49** |
| · phase | 20 | 15 | 16 | 5 | 1 | | 5 | 23 |
| · version | 4 | 2 | 3 | 1 | | | 1 | 2 |
| · stamps | 1 | 1 | 1 | | | | 5 | 11 |
| · streamed | 1 | 1 | 1 | 1 | | | 1 | 1 |
| · error | | | | 7 | | | 3 | 3 |
| · changes | | | | | | | 3 | 9 |
| **`identity`** | **19** | **14** | **10** | **4** | 0 | 0 | **12** | **35** |
| · id | 7 | 5 | 2 | 2 | | | 1 | 12 |
| · runtime | 5 | 4 | 3 | 1 | | | 6 | 10 |
| · shape | 3 | 3 | 3 | | | | 1 | 5 |
| · writer | 2 | 1 | 1 | | | | 1 | 1 |
| · scope | 1 | 1 | 1 | | | | 2 | 3 |
| · site | | | | 1 | | | 1 | 4 |
| **`lifetime`** | **4** | **4** | **4** | 0 | 0 | **6** | **48** | **85** |
| · created | 4 | 4 | 4 | | | | 7 | 11 |
| · anchors | | | | | | 6 | 7 | 8 |
| · support, its edges, flags, trial and scope | | | | | | | 27 | 57 |
| · captured, supportable, undecided, writers | | | | | | | 7 | 9 |
| **`diagnostics`** | **2** | **2** | **2** | 0 | 0 | 0 | **3** | **6** |
| **`body`** | **35** | **26** | **41** | **18** | **4** | 0 | **18** | **46** |
| · value | 18 | 10 | 25 | 10 | 4 | | 9 | 13 |
| · code | 16 | 16 | 16 | 8 | | | 9 | 33 |
| **`inputs`** | **8** | **2** | **2** | | | | | **26** |
| the `Arc`'s two counts | 45 | 25 | 25 | 19 | 0 | 6 | 20 | 82 |

A run works on the scheduling state and the phase; the lifetime, a third of the shared bytes, is reached by creation,
freeing and handles alone. The `Arc`'s counts take more accesses of a run than every shared field but the scheduling
state: some 12 to 22 changes a run, each a locked instruction.

## The questions about a node's type

What is left of indirect calls, on the flat record with the value in place: 15.3 a node run of two parents, 11.1 in a
chain, 6 a write. Of a chain's 11.1, 4 ask for a part it lacks (its block or outputs: `is_async_source` at the start
and as a parent releases it, `sub_node_stamp` and `stamp_value` for a host-node's outputs), 3 a yes or no
(`body_is_sync` as it is dispatched, `has_outputs` as it is polled and as its value lands), one its inputs
(`edge_index`), and 3 are the run itself: `run_here`, `body_as_any`, `while_code_is_held`. At 6 to 7 instructions
each, the yes-or-no questions cost some 20 instructions a run and all eight questions some 50, of 4 500: 0.5% and
1.2%. No kind is stored.

## How far inlining goes

Asked beyond the forms: how much the compiler can inline, whatever the macro must expand to. Each is on top of the
flat record with the value in place, whose figures are the first column. "Adopted" are the hints this branch ends
with.

| | flat | (i) hints, all 62 | (i) hints, adopted | (ii) by shape | (iii) by node type | (iii) and its children | all of them |
|---|---:|---:|---:|---:|---:|---:|---:|
| spawn, M | 106.9 | −10.8% | **−6.7%** | −2.9% | −1.6% | +0.1% | −13.2% |
| framing | 618.0 | −7.8% | **−5.8%** | +2.8% | −1.9% | +0.1% | −10.1% |
| clock | 571.9 | +0.4% | **+0.6%** | +0.5% | +0.3% | +0.2% | +0.3% |
| protocol | 122.1 | −10.9% | **−6.1%** | −2.5% | −3.5% | +0.3% | −12.0% |
| handles | 434.6 | −5.1% | **−5.1%** | 0.0% | 0.0% | 0.0% | 0.0% |
| creation | 546.4 | −3.2% | **−2.7%** | −1.2% | −0.2% | −0.3% | −5.0% |
| last handle | 332.7 | 0.0% | **0.0%** | −0.3% | −0.3% | −0.3% | 0.0% |
| a node run, two parents | 5 976 | −11.2% | **−6.5%** | −2.4% | −2.3% | −0.6% | −12.0% |
| a node run, chain | 4 500 | −12.1% | **−7.7%** | −3.5% | −1.7% | +0.9% | −14.8% |
| a node run, fan-out | 4 462 | −12.0% | **−7.9%** | −3.6% | −2.0% | +0.3% | −14.5% |
| a string node run | 4 865 | −12.6% | **−8.1%** | −3.2% | −3.8% | +0.2% | −13.2% |
| a write | 4 079 | −2.1% | **+0.1%** | +0.1% | −0.4% | −0.5% | −0.7% |
| indirect calls a chain's run | 11.1 | 11.1 | **11.1** | 5.1 | 5.1 | 4.1 | 4.1 |
| `.text`, `spec` bench | 1 859 854 | +10.1% | **+1.4%** | +2.9% | +4.5% | +4.6% | +15.4% |
| `.text`, runner | 1 965 575 | +17.4% | **+1.2%** | +7.3% | +1.9% | +7.9% | +27.0% |
| lithia-core's release build, s | 9.8, 9.8 | 11.9, 11.8 | **9.9, 10.2** | 11.3, 12.6 | 10.7, 10.8 | 16.0, 11.6 | 17.9, 15.2 |
| 120 nodes of 61 value types: release build, s | 38.6 | 53.7 | **38.3** | 44.8 | 52.9 | not measured | 62.9 |
| the same: `.text` | 4 101 534 | +29.1% | **+1.4%** | +11.8% | +17.0% | not measured | +51.3% |

- **(i) Hints** give what the types do not: 11 to 13% a run with 62 functions marked. By kind, on a chain's run:
  - *across the border*, −2.9%: `#[inline]` on 26 small functions that code compiled for each value type calls in
    lithia, a run's control, the phase and the stamps; without it, and without link-time optimization, each is a call;
  - *the steps of a run*, −3.8%: `#[inline(always)]` on 15 such as `end_unsuperseded`, `decide` and `take_where`. Not
    all have one caller: `decide`, `end_unsuperseded`, `parent_failures`, `merge_served` and
    `whole_propagation_windows_wait` have two or more, each of which gets the body;
  - *beside the body*, −1.4%: `#[inline(always)]` on `land`, `compare`, `returned` and others generic over the value
    type. For each value type they cost 8 to 21% more compile time and 5% more `.text`, so they are left out;
  - *the rest*: `release_children`, the tokens' `append`, the drains, each with several callers. That is where `.text`
    goes.

  Adopted are the first two, on a commit of their own. `end_first_poll` keeps its call: inlined, it puts the whole end
  of a run beside every body (+16% `.text` in the user's crate with the three first kinds, against +7% without it).
- **(ii) A run path compiled per shape.** Five parts of two forms each are 32 shapes; `node!` makes 16: four without a
  body (no inputs, not async; with or without outputs, a key), four async source blocks and eight derived nodes.
  Sixteen are never made: inputs or `async` without a body, and a synchronous body without inputs. A run asks about
  neither its key nor its value type's shape, so a synchronous run needs two copies, plain and host. They take six of
  a chain's 11 calls and 2.4 to 3.6% of a run.
- **(iii) A run path compiled per node type** takes the same six, and 1.7 to 3.8%, with 17% more `.text` and 37% more
  build time in the user's crate. Releasing each child through its own type as well takes one more call and nothing
  else.
- Neither (ii) nor (iii) wins 5% on any row, so they stop here, on `rc4/research/node-size/flat-record-typed-runs`,
  with forms (b) and (c). All together win 1 to 3% a run over all the hints alone, for 17% more build time in the
  user's crate. Erasure is not what costs a run: calls that never went through a vtable are.
- **The program's profile** does as much: with `lto = "fat"`, a node run costs 7 to 9% fewer instructions on the flat
  record without hints, a write 14% and a clone and drop 16%, and with every hint 15 to 18% a run.

### The record's share and the hints'

The three first kinds of hint on the nested record of `57244f3`, and on the engine before the round, `526dc97`:

| operation: instructions | `526dc97` | with hints | `57244f3` | with hints | flat | with hints | flat, adopted hints |
|---|---:|---:|---:|---:|---:|---:|---:|
| a node run, two parents | 5 270 | −7.6% | 5 946 | −5.4% | 5 976 | −6.7% | 5 588 |
| a node run, chain | 3 922 | −7.7% | 4 544 | −8.4% | 4 500 | −9.0% | 4 153 |
| a node run, fan-out | 3 905 | −8.5% | 4 492 | −8.5% | 4 462 | −9.9% | 4 108 |
| a string node run | 4 288 | −9.3% | 4 905 | −9.6% | 4 865 | −10.5% | 4 469 |
| a write | 3 452 | −2.7% | 4 134 | −0.2% | 4 079 | +0.1% | 4 084 |
| a read | 68 | 0 | 81 | 0 | 69 | 0 | 69 |
| a clone and drop | 142 | 0 | 183 | 0 | 158 | 0 | 158 |
| a source made and freed | 4 808 | +0.3% | 3 570 | 0 | 3 384 | −0.1% | 3 380 |

The two shares add up and do not depend on each other. **The record's** is reads (−15%), clones (−14%), sources (−5%),
`.text` (−3.5% and −7.3%) and what a user's build costs: 120 nodes of 61 value types take 4 494 622 bytes and 47.5 s
on `57244f3`, 4 101 534 and 38.6 s flat, −9% of `.text` and 9 to 19% less time in three measurements, since a node's
own type is all its vtables are made for. It moves no run by more than 1%. **The hints'** is the runs, on any record:
the engine before the round gains as much from them, so they close none of the distance to it.

Compile time, CPU seconds of rustc on that crate alone, engines in turn while other work shared the machine, the least
of the rounds: 67.3 on `57244f3` and 72.8 with three kinds of hint, 61.5 flat, 63.0 with the steps' hints, 63.9 with
the adopted ones (+4%) and 66.3 with three kinds (+8%; +21% and +17% in two other rounds). lithia-core's own build
takes 15.2 to 15.5 s of CPU nested, 14.8 flat, 15.5 with the steps' hints and 15.4 with three kinds, so it moves by
less than 5%. By the suite's compile stage (one round, whose spread is some 15%), `node!`'s forms with three kinds of
hint against `57244f3` took 3.3 ms a unit for 2.0 (a plain source), 15.5 for 12.6 and 30.7 for 23.0 (derived nodes of
one and of four parents), and within 8% for the other six; it was not run with the adopted hints alone.

### What is left on a write

The clock row, writes nothing reads, stays 17% over `526dc97` (575 against 490 M), and neither the record nor the
hints touch it: a write there costs 3 452 instructions and here 4 085. By function, grouped, the 633 are:

- about 200, the step's list of work: `drain_returning_tokens` walks and drops ten lists for a write that filled two
  (`AfterUnlock`'s drop, `deliver_returning_guard_token` and the lists' own drops included);
- about 130, sub-nodes: a write lists the sub-nodes it changed and `stamp_version` stamps each, where it set a mask;
- 70 in `deliver_framed`, which carries those lists, 65 for the waves of unframed writes, and 45 for the tokens'
  lists;
- 35, the comparator's lock and clone, which a node without a body reaches by a call;
- the rest in changes of under 30 each.

The first two are what a pass over writes would start from: a drain that returns at once when a step gathered nothing
took 4.3% off a write when it was measured (`docs/BENCHMARKS.md`), and a list of one sub-node is what most writes
make.

### Against `526dc97`

With the record and the adopted hints, a node run stands 4 to 6% over the engine before the round (it stood 13 to 16%
over it on `57244f3`), a write 18%, a read 1.5% (19%), a clone and drop 11% (29%); a source made and freed costs 30%
fewer, a derived node 2% fewer. By row, in millions: spawn 99.7 against 95.4, protocol 114.7 against 107.9, framing
582 against 552, clock 575 against 490, handles 413 against 395, last handle 333 against 315, discarded 52.9 against
45.9, creation 532 against 541.

## Against the hypotheses

(a) held but for handles, which it was not to move: a clone and drop lost 14% and a source 5%. Bytes: +16, the end of
the range. `.text` fell where ±1% was foreseen. (b) held: +4 to +7% a run foreseen 5 to 8, and more than foreseen on a
last-handle drop, +12%. (c) was wrong: it was to lose less than (b) and lost twice as much. The value in place gave
2.5% on handles of the 3 to 4 foreseen, 8% of a read. (i) was wrong by a factor of six: 1 to 2% was foreseen, 11 to
13% came, and 6 to 8% of it is adopted. (ii) held, and (iii), foreseen at 5 to 8%, gave 2 to 4.

## Bars

- **Behaviour.** `check.py full` on `a021209`, the record with three kinds of hint: 829 tests, 0 failed, 1 ignored;
  the loom models with the fast path and without it, 91 passed each; clippy under `--cfg lithia_loom`. `check.py` on
  the head, which takes eight of those hints away again. No test but those of the record's own functions changed, and
  one was added, for the in-place reads.
- **Kept mutations.** The 41 whose code or place moved were followed to it and each was run: 40 caught, and R6 not, as
  its entry expects. Nine replacements no longer compiled, which `--check` cannot see: those of P28, W3, K8, E6, E10,
  I1, I2, P3 and P15. Each is repaired and caught, and `mutations.py --compiles` now builds the replacements.
- **The public API** is the parent's: only items private to the crate changed, `access.py --check` passes and no
  expansion of `node!` changed (the suite counts the same lines for every form).
- **Bytes:** +16 a node of every kind, named above; allocations unchanged.
- **Unsafe code:** two blocks, as before.
- **One role a field, no stored kind, one type parameter a part:** kept.
- **Significance:** against `57244f3`, runs −6 to −9%, handles −13%, no row up; `.text` −2.1% (`spec`), −6.2% (runner)
  and −7.5% (the crate of 61 value types); build time −5 to −19% for that crate and within 5% for lithia-core.
- **Not checked:** Miri, for want of a nightly toolchain here; the TLC models, as `docs/tla` changed only in names, in
  its README and in comments of `Scheduling.tla`; loom at four preemptions; times, which spread too far on this machine
  to decide anything; the line-numbered exclusions of `.cargo/mutants.toml` that matched nothing before this record,
  which wait for the next mutant run.

## Questions for the maintainer

1. **`node.lifetime().anchors` or `node.lifetime.anchors`?** The accessors are methods, so the two ways could be
   compared from one source. In place, a `Deref` from an erased node to a struct of the five would read as fields, at
   the same cost and with one more struct that mirrors the record's start. The methods are the simpler; taken.
2. **`body` comes before `inputs` and `outputs`** in the struct, out of `node!`'s order, as its value is read in place
   and must stand before anything that depends on a part.
3. **`Diagnostics` costs 8 bytes a node for two flags.** They could move to the domains they follow (whether a run got
   under way to `Scheduling`), which would give the 8 back and leave four domains.
4. **The adopted hints** are a commit apart, and the ones left out are listed above with what each costs.
5. **`landing.rs`, `chain.rs`:** comparing and landing a value, and chains of single parents, left `node.rs` and
   `header.rs` for files of their own.
6. **A counting of references:** 22 changes of an `Arc`'s counts a node run of two parents. Of what the profile shows,
   it is the largest cost that is neither the record's nor the inliner's, and wants a round of its own.