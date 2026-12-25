<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# sub-nodes-as-parents: sub-nodes are nodes, an emit is a write, and the own value is an output

The fourth experiment of the [node-size round](../README.md), on `rc4/research/node-size/sub-nodes-as-parents`, on
the adopted record (`rc4/refactor/node-record-syntax-parts`, `1d20236`). Its bundle is the hub's
`research/node-size/sub-nodes-as-parents/BUNDLE.md`, after the maintainer's direction of 2026-12-24: nodes are
nodes, and so are sub-nodes; every body is an async iterator, and an emit is a write.

| | |
|---|---|
| parent | `1d20236`, syntax-parts adopted: `Node<Chroma, Inputs, Outputs, Body<K>, Keyed>` |
| branch | `a7100ad` (sub-nodes as parents), `67dd371` (emits as writes), `e82f95b` (`research-and-development` with the killed-block fix merged), `d69faa1` (doc comments of two lines, explicit names), `868a3a7` to `521889f` (the own value as an output), `98231bd` (the emit corrections merged), `792fbf2` (`rc4/fix/keyed-block-refresh` merged), `6f70179` (measured last) |
| instrument | the profiling suite on the adopted line (`27c4d30`), `run.py --engine 67dd371 --against 1d20236 --own-bench --stages layout,allocations,compile`, in [profile/](profile/) |

The bundle's four changes are built in three steps, each compiled, checked and committed with its spec, changelog
rows, models and kept mutations: sub-nodes as parents, emits as writes, and the own value as an output, which
carries the fourth, a run that publishes nothing.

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

The tables under Measurements are of `67dd371`, before these corrections; what differs with them is given after.

## Step 3: the own value is an output, and a run may publish nothing

`emit { node: v }` writes the node's own value, anywhere in any body of either chroma, with outputs or without, any
number of times, and beside outputs in one emit, which commits them together. A returned value is short for that emit
as the body's last act, so a body may do both: `{ emit { node: 1 }; work().await; 2 }` gives 1, then 2.

**How the two tails are typed.** The node's type `K` and the type `R` the body returns are apart, and only a body that
emits `node` takes this path; any other expands, and is typed, as before (no snapshot of an existing form changed, and
no test or case needed an annotation).

- `K` is held by a token bound before the body, `Out::<_>::node()`, as an output's is: every `emit { node: v }` writes
  through it, so the emits fix `K`, or the type written, `|x|: T`, or a typed field's does.
- The body is bound as its closure (a block as its future), so `R` is known where the body ends. A body that plainly
  returns nothing by its syntax (a statement, an `emit`, a `while`, an `if` without `else`, every arm of a `match`
  alike) ends with no item, and `K` may then stay open for an annotation outside to fix.
- Otherwise `R` and `K` are probed together through layered references, as comparators are: a body that returns nothing,
  `R = ()`, ends with no item and leaves `K` as open as the emits do; `R = K` ends with the value as the run's last
  item; and any other `R` fails the bound of `IsNodesValue`, whose message points at the value: "this body emits its
  node's value as `u32`, and returns `&str`". An `R` still open is "type annotations needed", never taken for `()`.
- Where the node's type is written, the value a body ends with is taken as that type first, as in a body without
  emits, so it coerces to it and a mismatch is rustc's, beside the type. So such a body returns nothing only by ending
  in no value: a call of a unit function there ends in `;`.
- `-> R` keeps Rust's reading: it types what the body returns, where `|x|: T` types the node.

**In the engine** every body's code gives its run's last item or none (`Option<K>`), a returned value as `Some`. An
emit's own value goes through `AnyNode::compare_own` and `land_own` under the same write lock as the outputs beside it,
compared first and landed after them, by the comparator the run started with, as a returned value is. `commit` is split
into its comparison and its landing for this, and is the one path every own item takes: `publish_host` and `land_own`,
its copy for host-nodes, are gone. Whether a body emits its node sits in its code's enum, whose padding holds it, so
no record grew. A block's own emits are items of its run, not writes, so they stop nothing; a write from outside does.

**A run that emits nothing** completes: it ends `Pending`, clears an earlier error and changes nothing, so
`node!(|x| if x.get() > 3 { emit { node: *x.get() } })` is a filter. The engine already ended such a run so; the change
is that a body can now be one.

**A source host-node's own value** starts as an output does: with what the body emits where it does on every path, or
returns; else with `init`, which its options now take, or the type's default. During its creation run the own value
sits in an output's cell of its own, so its emits compare and land as an output's.

**An empty output list** is dropped as the input is parsed, so `node!(() async { … })` is `node!(async { … })`.

**Removed:** `publish_host`, `land_own` as a function of its own, the macro's `NoEmit`.

**TLA+:** an emitter may return a changed value after its emits, and may be an async source block, which a write
stops. With the corrections above, `MCEmitter` 53 525 → 170 153 states (depth 49 → 57), `MCEmitter/25` 24 465 → 37 735;
`MaxEpochs` went from 3 to 4 for the epochs that later item opens, and the old rule at 4 gives 53 525 again, so the
bound moves nothing. `MCEmitterTwice`, whose polls may now emit twice and return one more, 235 974 → 1 131 004 (depth
41 → 50, 12 minutes of one worker, the largest of the ci tier), `MCEmitterTwice/20` 23 222 → 35 162. New: `MCOwnFeed`, a
block that feeds its own node under a write, 33 343 states; `SupersededDiscarded` covers a stopped block's emits,
and mutation S86 undoes that.

## The two fix branches, merged

- **Emit corrections** (`98231bd`): the values one emit names, `node` among them, are all compared before any lands
  (kept mutation O9), each change's stamp noted; an emit of the own value ends a replacement run's protection once its
  poll has released, as an output's does.
- **`rc4/fix/keyed-block-refresh`** (`792fbf2`): a start takes its code, whether the body emits its own value, and its run
  id together under the code's lock. A block that feeds its own node lands no emit once a refresh has replaced it, but
  for the race `docs/known_bugs.md` names. Both branches made an empty output list no list; the parser's reading stays.
- A run superseded within its first poll now stabilizes nothing where the poll ended it, so E11 is live only where the
  poll suspended, and has a test of that.

## Spec

§2 (change stamp), §3.1, §3.6 (now "Bodies, items and changes()", opening with the maintainer's sentence and the
async-iterator baseline and the filter case), §3.7 (intro, rules 2-7), §4.6 (the `yield` row's message), §4.7, §5,
§5.1, §6.1, §7.2 (framing and releasing by edge, the solo cut-off by edges), §7.3 items 1 and 4, §7.6 (rewritten:
sub-nodes are parents, edges, releases, state and error stamps, access), §8, §10.1 (keyed lookups compare edges),
§11.4 (the TLA+ sentence). Step 3: §1 (Explicit First, Shorthand Second), §2, §3.1, §3.2 (`init`), §3.6, §3.7 (forms,
rules 2 and 5), §4.4, §4.5, §4.6, §6.1, §7.3 item 1, §8, §11.4, §13 (Cases CS, a filter, and CT, a feed). CHANGELOG rows
with each; the PDF reprinted at each step.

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

**With step 3 and both fixes** (`6f70179`, [profile/step-3/diff.md](profile/step-3/diff.md), layout and allocations alone):
every kind keeps the bytes and allocations above, but a finished async source block 888 (−16 against `1d20236`), whose
run id went, and a keyed source created in a run 1 006 (−17). `Release` is 136 bytes, for the stamp a release brings its
changes after. The `hold` program's `.text` is 1 645 731, +2.3% against `1d20236`. The runner's code size, `node!`'s
compile time and the runtime are not measured at this head: they follow in the performance pass, against `526dc97` and
`1d20236`.

**Guard variables at `67dd371`** (they do not decide; maintainer, 2026-12-24):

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
- **Runtime:** not measured in this experiment; the performance pass measured it (below). Expected costs: a run's
  release builds `Readers` pairs and each edge reads its sub-node's stamp through its parent's header, and each emit
  takes its host-node's write lock where a poll took it once.

## Runtime, measured in the performance pass (2026-12-25)

The experiment's end before the simplification pass (`7387c22`) against its parent (`1d20236`) and the round's base
(`526dc97`), each on its own bench crate, by `docs/BENCHMARKS.md`'s method: the instructions of each row of
`cargo bench -p lithia-bench` run alone under callgrind, in millions, which no load on the machine moves, and the
medians of nine alternated timed runs, whose spread within one engine is 10 to 50%.

| row | `526dc97` | `1d20236` | `7387c22` | this experiment | syntax-parts and it |
|---|---:|---:|---:|---:|---:|
| spawn overhead | 95.4 | 104.7 | 109.5 | +4.6% | +14.8% |
| protocol overhead | 107.9 | 121.3 | 130.5 | +7.5% | +20.9% |
| framing and batching | 551.8 | 585.0 | 626.4 | +7.1% | +13.5% |
| clock contention (a write) | 489.7 | 502.6 | 546.1 | +8.7% | +11.5% |
| discarded values | 45.9 | 48.6 | 54.8 | +12.9% | +19.5% |
| drop churn | 179.2 | 181.7 | 182.0 | +0.1% | +1.5% |
| rebuilding children | 87.2 | 86.1 | 86.2 | +0.1% | −1.2% |
| keyed rows | 400.3 | 410.0 | 406.3 | −0.9% | +1.5% |
| creation and letting go | 541.0 | 541.7 | 538.0 | −0.7% | −0.6% |
| wide creation | 1 052.0 | 1 063.2 | 1 061.6 | −0.2% | +0.9% |
| last-handle drops | 315.3 | 351.6 | 352.5 | +0.3% | +11.8% |
| handles | 394.6 | 490.6 | 490.6 | 0.0% | +24.3% |

- **What it costs:** 5 to 9% more instructions where a change reaches readers, a run's release, a framing walk and a
  write, and 13% on the discarded-values row, whose writes each build the list of sub-nodes they changed and fold it
  into their batch's (`SubNodesChanged::union`). Creating, letting go and handles cost what they cost on `1d20236`.
  Allocations are the parent's: none a run, 2 a detached write, 9 a derived node.
- **In time**, a node run on the protocol row took 618, 647 and 724 ns on the three engines, a spawned run 560, 618
  and 619 ns and a write 473, 489 and 542 ns: the direction of the instructions, inside the spread.
- **What the simplification pass cost apart from it** (`7387c22` to `e057c35`): 20.4% on spawn, 17.0% on protocol and
  26.9% on framing, and two allocations a run, of which the performance pass took back 13.1%, 10.7% and 17.1% and
  both allocations (`docs/BENCHMARKS.md`).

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

- **Checks on the merged head** (`792fbf2`): `check.py full`, 823 tests, 0 failed, 1 ignored, and the loom models with the
  fast path and without it, 90 passed each; the TLC quick tier, 97 of 97; the `MCEmitter…` models and `MCOwnFeed` whole;
  `tla_mutations.py` S82–S86, all caught. Of the kept mutations whose code moved, W2, F1, K1–K12, E11 and W21 ran and were
  caught; K11's test catches it in 73 runs of 200, for a reason not found yet. The other E, all O, P and N86 ones are
  left to `extended.yml`, with every model whole, Miri and loom at bound 4.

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
5. **A completed run that emitted nothing leaves its node `Ready` with its `init`,** where an output not emitted yet
   reads `Pending`: the node's state is its runs' state.
6. **In a body of a written type** (`|x|: T`) that emits `node`, a unit call at the end needs its `;`, as the value a
   body ends with is taken as a `T` first.
7. **A write to the own value of a feed with outputs does not stop its block,** as §3.7 rule 4 has it for a host-node; a
   feed without outputs is stopped (§7.3 item 5). A test pins each.
8. **`emit { node }` where there is no body or no type for it:** `node!({ emit { node: 1 } })` is a compile error, as a
   source node's value is no body; so is one in a named sub-graph whose host-node's type is not written, and a named
   source host-node has no place to write one.
9. **`init` is an option of a source host-node** whose body emits `node`.
