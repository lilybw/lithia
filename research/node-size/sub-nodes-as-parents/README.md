<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# sub-nodes-as-parents: sub-nodes are nodes, and an emit is a write

The fourth experiment of the [node-size round](../README.md), on `rc4/research/node-size/sub-nodes-as-parents`, on
the adopted record (`rc4/refactor/node-record-syntax-parts`, `1d20236`). Its bundle is the hub's
`research/node-size/sub-nodes-as-parents/BUNDLE.md`, after the maintainer's direction of 2026-12-24: nodes are
nodes, and so are sub-nodes; every body is an async iterator, and an emit is a write.

| | |
|---|---|
| parent | `1d20236`, syntax-parts adopted: `Node<Chroma, Inputs, Outputs, Body<K>, Keyed>` |
| branch | `a7100ad` (sub-nodes as parents), `67dd371` (emits as writes), `e82f95b` (`research-and-development` with the killed-block fix merged), `d69faa1` (doc comments of two lines, explicit names) |
| instrument | the profiling suite on the adopted line (`27c4d30`), `run.py --engine 67dd371 --against 1d20236 --own-bench --stages layout,allocations,compile`, in [profile/](profile/) |

Of the bundle's four changes, the first two are built, each a step that compiled, passed `check.py` and was
committed with its spec, changelog rows, models and kept mutations. The third, the own value as an output, and
the fourth, which rests on it, are not built (below).

## Step 1: sub-nodes are parents (`a7100ad`)

Every node's sub-nodes are its own value (`SubNode::NODE`), its state, its error, and a host-node's outputs or the
parts a crate gives a node (`SubNode::part_at`). Each has a change stamp of its own and subscribers of its own. A
child's edge names the node and the sub-node it reads, as it names any parent:

- **Edges.** `Inputs` holds `edges: Box<[Edge]>`, each a parent id and a sub-node, sorted; an edge's index is its
  position, and the waiting set counts per edge. Reading three outputs of one host-node is three edges, reading a
  node's state an edge to that state. `Inputs::parents` keeps one strong reference per parent node, as before.
- **Subscribers.** A node's subscriber list holds one entry per edge, `(child, sub-node)`, in child id order; the
  subscribers of a sub-node are its entries. A write's release walks the entries of the sub-nodes it changed
  (`SubNodesChanged::Listed`), a run's release every entry (`SubNodesChanged::Every`); framing and releases carry
  `Readers`, `(child, sub-node)` pairs, and a child released on several edges runs once, as with several parents.
- **Stamps.** An edge takes its sub-node's change at release time (`change_for`, which was `stamp_for` over a
  mask), read from the releasing parent (`Header::sub_node_stamp`): a node's own value is stamped by its version,
  a host-node's by `Outputs::own`, an output by its cell, the state, the error and a crate's parts by the node's
  stamp record. A `Release` now holds its parent (`from: NodeRef`), whose stamps its edges read; `hold` is gone.
- **Keyed lookups** compare edges, which hold what a crate names for each dependency, so the refresh's separate
  check of a crate's masks went with `Keyed::reads_given`.

**Removed:** `SubNodeRecord` (the box of a child's read masks and a host-node's outputs), `Read`, `Reads`,
`ReadMasks`, `ParentRead`, `WHOLE`, `same_reads`, `read_masks`, `parent_ids` as a list, `outputs::{sub_node_of,
own_value, value_count}`, `Subscriber::reads`, `children_reading`, `Header::{changed_or_stabilized,
reads_given}`, and the 62-stamp limit with its sharing: outputs past the 60th shared one stamp, so their readers
ran for one another's changes. A node now takes any number of outputs, each with its own stamp (spec §3.7 rule
6), and a crate's diff tells up to 64 parts apart (was 62 sub-nodes beside the state and error stamps).

**The access surface** (lita's, `__lita_access_15fc9ad9`, was `a9db1e1b`): `SubNode` names `NODE`, `STATE`,
`ERROR` or `part(i)` (was `value(i)`), with `PARTS = 64`; `SubNode::VALUES` and `SubNodeSet::{VALUES,
STATE_AND_ERROR, values}` are gone; `SubNodeSet` is a set of parts, what a diff names; `reads(options, &[&[SubNode]])`
takes a list of sub-nodes per dependency, each an edge (was one `SubNodeSet` per dependency). linbo's surface is
unchanged. Neither crate has code that uses the module yet.

**TLA+:** no count moves. The model keeps one wait per parent and releases a child's edges to one parent as one
release with the newest of their changes; the engine waits on and releases each edge apart, under the child's
lock. The entry waits on every edge, so no step decides it while some are released and others not, and the
releases only raise its newest change and add writers, which commute: a left mover, stated in `docs/tla/README.md`.

## Step 2: an emit is a write (`67dd371`)

- `emit { a: x, b: y }` lowers to one call, `__private::emit([emitted(out_a, x), emitted(out_b, y)])`, which commits
  every output it names under the host-node's write lock, each stamped under its cell's lock, and records the
  change on the run (`note_stamp`) as an item does. It is visible to every read at once: a synchronous body's emits
  one by one, an async body's before its next `.await`. Propagation is unchanged: the run's first poll releases
  its epochs with the poll's newest stamp, later polls deliver into child epochs.
- An emit from a run superseded already is refused when made (the run id and cancel check moved from the poll's
  end into the emit); one made before a panic stays, as a write does (Case AE). An emit is compared where it
  commits, so derived and source host-nodes compare alike, and an emit equal to its output's value is an item all
  the same: it ends `Pending`.
- An emit ended a replacement run's protection as it committed, which review found wrong: input that waited
  superseded the run in the middle of its poll, so it released nothing, and under input that never paused no
  reader ran. The protection ends in the lock section that releases a poll which emitted, after the release
  (`protection_ends`), so a run that took over lands and releases its whole poll (Corrections, below).
- A source host-node's creation run emits straight into its outputs' cells (`Sink::creation`), before the node
  exists.

**Removed:** the per-poll collection of emits (`Collected`, `Sink::take`, `recorded`), `OutputCell::unchanged_by`,
`AnyOutput::as_any`, `land_item` (now `land_outputs` and `land_own`), and the poll-end protection branch of
`after_poll`.

**TLA+:** the protection's end moved from a step of `T_Mark` of its own into `T_Poll`, and the `prot` field went.
`MCOutputsFeed` 600 984 → 597 654 (depth 49 → 48), `MCOutputsFeed/25` 46 254 → 60 155: its one block has no parents
and no key, so nothing ever replaces a run there, and only the step went, which every suspending poll that emitted
took between its delivery and its release. `MCEmitter` 53 593 → 52 469 states (depth 50 → 49), `MCEmitter/25` 22 039 →
24 301, by that step too and by runs that handed their epochs over instead of releasing them, the fault above;
its counts since the correction are below.

## Corrections after review

Review of steps 1 and 2 found five faults, each fixed on `rc4/research/node-size/emit-review-fixes` with a test that
failed first (`crates/test/tests/edge/emits.rs`, Case BS):

1. Input that waited for a run that took over superseded it at its first emit: readers starved and `flush` waited
   under input that never paused, and the run's later emits and its value were refused. It is superseded after the
   release of the poll that emitted (kept mutations E1, E8, E10).
2. A run superseded in its first poll handed over its item's stamp and dropped the stamp of the state the poll had
   stabilized, so a reader of the state could stay on `Pending`. The newer goes over (E11).
3. A release dropped the change of a poll's first emit for a child whose run in flight had read it, as the release
   carries the last emit's stamp: the child settled beside that run. A release now says after which stamp it
   brings the changes (`Release::since`, `Carry::since`, from `RunControl::polled_at`), so the child joins its run; a
   change from before the release is dropped still (P29, P4). `Release` holds one stamp more, and a run's control one.
4. A source host-node made inside an `update`, `modify` or `equals` closure panicked at its body's first emit (E12).
5. A comparator that panicked at an emit's second output left the first landed, neither noted nor announced. All are
   compared before any lands (E13).

**TLA+:** the protection ends in `T_Mark`'s release, `MCEmitter` 53 525 states (depth 49), `MCEmitter/25` 24 465;
`MCOutputsFeed` keeps 597 654, which shows its count had moved with the removed step alone. New: `MCEmitterTwice`
(235 974 states), whose polls emit twice, with `EmitsReachReaders` for fault 3, and `MCEmitterStarved` (791 452 states), under
three writes, with `EmittedPollReleases` for fault 1. Undoing each fix fails its property (S85, S84).

The measurements below are of `67dd371`, before these corrections.

## Spec

§2 (change stamp), §3.1, §3.6 (now "Bodies, items and changes()", opening with the maintainer's sentence and the
async-iterator baseline and the filter case), §3.7 (intro, rules 2-7), §4.6 (the `yield` row's message), §4.7, §5,
§5.1, §6.1, §7.2 (framing and releasing by edge, the solo cut-off by edges), §7.3 items 1 and 4, §7.6 (rewritten:
sub-nodes are parents, edges, releases, state and error stamps, access), §8, §10.1 (keyed lookups compare edges),
§11.4 (the TLA+ sentence). Four CHANGELOG rows; the PDF reprinted at each step.

## Measurements

From [profile/diff.md](profile/diff.md): `run.py --engine 67dd371 --against 1d20236 --own-bench --label subnodes
--stages layout,allocations,compile --cases create,store-create,create-writer,hub-drop,mesh-create`, with the suite
as it stands on the adopted line (`research/profiling` at `27c4d30`, the hub's frozen suite with the two changes
syntax-parts named); the hub's own suite at `28269d3` still compiles the generator form `node!` no longer has.

| kind (bytes kept, allocations) | syntax-parts (`1d20236`) | branch | change |
|---|---:|---:|---:|
| a source | 552 (2) | **544** (2) | −8 |
| a derived node, run once | 1 120 (7) | **1 072** (6) | −48, one allocation fewer |
| the same, run again | 1 120 (7) | **1 072** (6) | −48, one fewer |
| an effect held by support | 1 136 (8) | **1 088** (7) | −48, one fewer |
| a host-node with two outputs | 1 400 (11) | **1 360** (10) | −40, one fewer |
| a sub-graph of three fields | 2 880 (15) | **2 768** (13) | −112, two fewer |
| a keyed source created in a run | 1 023 (5.1) | **1 007** (5.1) | −16 |
| a derived node created in a run | 1 344 (8) | **1 296** (7) | −48, one fewer |
| a finished async source block | 904 (3) | **896** (3) | −8 |
| an effect that writes a source | 1 216 (9) | **1 168** (8) | −48, one fewer |

Every kind keeps fewer bytes, and every node with inputs one allocation fewer: the box of what a child read of its
parents (40 bytes, or more with a parent of sub-nodes) is gone, and the header lost its pointer (8). The edges take
the place of the parent id list at the same 16 bytes. A host-node's header gains its `Outputs` part (`own` and the
cells, 24) where the box held the cells. `Release` grows from 120 to 128 bytes, as it holds its parent.

| record, with the `Arc`'s counts | syntax-parts | branch | glibc chunk | mimalloc class |
|---|---:|---:|---:|---:|
| a plain source | 464 | **456** | 464 | 512 |
| an async source block | 728 | **720** | 736 | 768 |
| a derived node, any chroma, writing or not | 776 | **768** | 784 | **768** (was 896) |
| a derived host-node | 776 | **792** | 800 | 896 |
| a keyed source | 544 | **528** | 544 | 640 |

A derived node now fits mimalloc's 768-byte class, the 8 bytes syntax-parts left as a candidate.

**Guard variables** (they do not decide; maintainer, 2026-12-24):

- **Code size,** `.text`: lithia-bench's runner 2 795 262 → 2 789 762 (−0.2%); the layout stage's `hold` program
  1 608 059 → 1 628 111 (+1.2%). Against the base, by syntax-parts' own figures (runner −0.7%, `hold` +1.7%), about
  −0.9% and +2.9%: within the threshold.
- **`node!`'s compile time,** ms a unit, parent → branch, one run each on a machine other work shares: to check,
  source 1.12 → 1.60, derived 3.17 → 2.72, derived-4 5.33 → 6.02, options 4.77 → 3.11, async 4.54 → 5.08, keyed 5.00 →
  4.58, outputs 11.44 → 13.33, fields 8.41 → 8.05, source-host 8.56 → 7.59; to build in release, 2.32 → 3.06, 16.01 →
  12.83, 32.97 → 35.15, 17.02 → 18.34, 22.58 → 24.35, 21.11 → 24.32, 36.74 → 35.27, 22.10 → 24.09, 19.65 → 23.87.
  Moves both ways, up to ±30%, in forms whose expansion is the same line for line (only `outputs` grew, 220 → 222
  lines, the emit's one call): the spread of single runs here, not a trend; repeated runs would be needed to read
  a 5-10% move.
- **Runtime:** not measured yet (lithia-bench's `spec` table, alternated with the parent, is the next step). Expected costs: a run's release builds `Readers` pairs and each edge reads its sub-node's stamp through its
  parent's header, and each emit takes its host-node's write lock where a poll took it once.

## Bars

- **Behaviour:** each change has a test that fails without it. Step 1: `every_output_has_a_change_stamp_of_its_own_
  however_many_there_are` (outputs past the 60th), `every_part_of_a_node_has_a_change_stamp_of_its_own_up_to_the_
  sixty_fourth` (64 parts, two edges to one parent running once), unit tests of edges and subscribers. Step 2:
  `an_emit_commits_when_made_so_a_write_after_it_is_kept` (the old `an_emit_replaces_a_write_made_before_its_poll_
  ended`, reversed), `a_synchronous_bodys_emits_are_visible_one_by_one`, `an_emit_before_a_panic_lands_as_a_write_
  does`, `an_emit_from_a_superseded_run_is_refused_when_made`. Kept mutations: P28 (new: an output's readers taking
  the host's version), P1-P6, P12-P14, P22, P23, I7, N101, W3, W9, W21 followed to the new code (P13 to a new unit
  test); E1, E5 (new rule: a superseded run's emit refused), E8 follow the emit; I8 is folded into the lookup's
  edges, E4 retired with the per-poll comparison it covered. Every one changed is caught.
- **Validation and compile-error cases:** all hold. Case CG changed as the change means it to: its body panics
  before its emits, which would otherwise land before the panic; the `yield` compile error's message now says
  emits are writes, and the access snapshot's stale-hash message names the new hash.
- **Public API:** the public outline of lithia and lithia-macro is the parent's, line for line; `access.py --check`
  passes. The hidden macro surface changed: `__private::emit` takes `[Emitted; N]`, `emitted` and `Emitted` are
  new, `layer_reads` returns `Option<Vec<Vec<SubNode>>>`, `reclaim_derived` takes `Option<&[Vec<SubNode>]>`.
- **Checks:** `check.py` at each step (775 tests at the end, 0 failed, 1 ignored); `check.py full` on `67dd371`:
  clippy under `--cfg lithia_loom`, and the loom models with the fast path and without it, 87 passed each; the TLC
  quick tier, 94 of 94 models; `MCEmitter` and `MCOutputsFeed` whole, recorded. Not run: the other `ci` and
  `extended` models whole (the quick tier holds their depth-bounded rows, and step 1 moves no count), Miri.

## Decisions for the maintainer

1. **Where the outputs' stamps and subscribers live.** The bundle puts a host's stamps and subscribers in its
   `Outputs`. Outputs' cells and stamps are there (`Outputs { own, cells }`, each cell with its stamp), but every
   sub-node's subscribers share the node's one subscriber list, each entry naming its sub-node, under the
   scheduling lock that framing walks them under; and a crate's parts, which nodes without outputs have (Case BX),
   keep their stamps in the node's stamp record. A list per sub-node would cost every node two more lists for its
   state and error. Taken as the simpler, more consistent one.
2. **A crate's parts stay a 64-bit set:** a diff names the parts that differ as a `SubNodeSet`, so a node a crate
   gives parts has at most 64 of them; outputs have no limit.
3. **An emit equal to its output's value ends `Pending`,** as every item does; a derived host-node's equal emit
   used to be left out before it landed, so it did not.
4. **The model's edges:** the TLA+ spec keeps one wait per parent, by the left-mover argument above, instead of
   modelling edges one by one; its counts did not move for step 1.

## Not built: the own value as an output (change 3) and the empty run (change 4)

Left for the next step, with the design worked out:

- Every body's code returns `Option<K>`: `Some(v)` for the shorthand, a returned value as the last emit; `None`
  where a run emits nothing. `RunState::Item` already ends with `Poll::Ready(None)` for a run with no item, and
  `end_unsuperseded` already completes such a run (clears `Pending` and its error), so change 4 follows from it.
- `emit { node: v }` lands the own value through a type-erased `AnyNode::land_own_any`, beside the outputs,
  under the same write lock; it is allowed in any body, outputs or not.
- `node!` takes a body containing `emit { node: … }` as one that returns nothing: its closure ends in
  `__private::nothing(__lithia_node_out)`, whose `Out<K>` ties the node's type to the emits'; a body with both
  explicit node emits and a returned value is rustc's mismatched-types error. A body without them returns its
  value as now, so an effect still publishes `()` each run.
- The own value takes `init` and "no value yet" as an output does, and the spec's §1 gains the "explicit first,
  shorthand second" bullet with it.
- A run superseded or killed is not a completed one, as `research-and-development`'s killed-block fix states
  (`end_unsuperseded`, K4); a run that ends without emitting is.
- `node!(() async { … })`, an empty output list, has no outputs and is the same node as without the list.
