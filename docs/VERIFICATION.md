<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Verification

How lithia is checked and where each check lives. [`CONTRIBUTING.md`](../CONTRIBUTING.md) has the
commands to run them, and [`known_bugs.md`](known_bugs.md) lists what they have not ruled out.

| Check | Where | Runs |
| --- | --- | --- |
| Validation cases A–CU (spec §13), K and O retired: one file per case, named for its letter and subject, but AH and CI, whose programs compile or fail to compile, CJ, whose named types span real modules and a library, and CM, a crate that names lithia-core `reactive` | `crates/validation/tests/validation`; `crates/validation/tests/compiles`, `compile_errors` and `named_types`; `crates/validation/renamed` | `ci.yml`, on every platform |
| Compile errors (spec §4.6), one case per row, grouped by what the error is about; `node!`'s expansions, one snapshot per body form | `crates/validation/tests/compile_errors`; `crates/macro/snapshots` | `ci.yml` |
| Compile errors of lithia without its features (spec §4.6), from a workspace of their own, where no other crate turns them on | `crates/validation/features-off` | `ci.yml` on Linux, `check.py` |
| Edge-case tests, one module per area, and the random differential test | `crates/test/tests/edge` | `ci.yml` |
| Loom models of the real engine, one module per area | `crates/test/tests/loom` | `ci.yml` at bound 3, `extended.yml` at bound 4 |
| TLA+ models of scheduling and lifetimes, each against its recorded state count | `docs/tla` | `ci.yml`: the quick tier on every push, the larger models to a depth bound; every model whole on pull requests but the largest, `MCCutKeyed`, which runs in `extended.yml` |
| Kept mutations, cargo-mutants | `.github/scripts/mutations.py`, `.github/scripts/mutants.py` | `extended.yml`; cargo-mutants by a manual run, in full or on given files; that each kept mutation still finds its code, `ci.yml` and `check.py`, that each new, changed or in a changed file compiles, `ci.yml` and `check.py full`, and that every one does, `extended.yml` |
| TLA+ spec mutations, each failing its own model | `.github/scripts/tla_mutations.py` | `extended.yml`, on pull requests, nightly and weekly; that each still finds its text, `ci.yml` and `check.py` |
| Stress runs of every test binary | `.github/scripts/stress.sh` | `extended.yml`, on Linux x86-64 and ARM and macOS |
| Miri | `extended.yml` | unit tests, validation cases and edge-case tests |
| Line, region and function coverage of the workspace's tests, with no threshold | `.github/scripts/coverage.py` | `extended.yml`; `compare.yml` at each release, for the README's badge |

## Random differential test

`random_graphs_settle_on_their_definition_and_free_everything` builds random graphs over a few
sources: sync, async, `batches: WHOLE`, creator, keyed-creator and writer nodes. Three lithia tasks write
at once. When everything has settled, the test checks that every node's last run, and every creator's
child, computed its definition from the current values. It then drops the handles of nodes nothing
depends on, checks that support keeps them running, and finally checks that every node and body is
freed. 24 graphs run by default; `LITHIA_RANDOM_SEEDS=<n>` runs more and `LITHIA_RANDOM_SEED=<seed>`
replays one.

## TLA+

[`docs/tla/README.md`](tla/README.md) describes the seven specifications, their properties and models, what
TLC found and how to run it. Each rule its mutation tables record is kept as code in
`.github/scripts/tla_mutations.py`, which applies it to a copy of `docs/tla`; `extended.yml` checks that
each still fails its own model.

- Models: 157, 79 of scheduling, one of an async source's block, 39 of outputs and the values handed over to be
  awaited, and 38 of lifetimes, 14 of those of the counted support the engine follows and the rest of the sweeps it
  replaced, each with its distinct states and depth in `docs/tla/models/counts.tsv` and a tier. The quick tier (147
  rows) checks the small models whole and every larger one to a depth bound; the 102 models of the ci tier hold 20.1
  million states in all; `extended.yml` runs the largest, `MCCutKeyed`.
- Termination and merged steps: each model checks termination without fairness, and `Scheduling.tla` takes three
  bookkeeping steps inside the step before them; both are described in `docs/tla/README.md` (Termination without
  fairness, Merged steps).
- Mutations: 241 rules (S1–S100 but S9 and S56, L1–L38 but L24 and L25, A1–A7, E1–E103 but E76, E77 and E85), each
  failing its own model by a named property but S77 and S81, two stabilizations kept as rows a model cannot catch
  (README, Findings); 130 of the 157 models have at least one. The quick tier caught 70 of the first 78, as
  `docs/tla/README.md` records; `tla_mutations.py --tier quick` counts it anew.
- Not modelled: no model has a node's parents fail it while a cut rerun of it is seeded, so that what the rerun
  was to leave alone is then left to no run (`Decide` and `T_Start` empty it in `Scheduling.tla`) is checked
  by no model and no rule, only by the edge test of spec §7.4 and kept mutation K16. No node fails in
  `MCWaitingFramed`, the only model that checks `FlushWaitsForFirstPolls`, so that `flush` waits for the first poll of a
  node its parent fails is checked only by an edge test and kept mutation G79.

## Loom

Built with `RUSTFLAGS="--cfg lithia_loom"`, the engine swaps its mutexes, atomics, thread-locals, value
cells and version clock for loom's (`crates/lithia/src/engine/sync.rs`) and runs bodies on a small model
executor instead of tokio. The cfg is not called `loom` because tokio reacts to that name. Each model
runs the real engine: the main thread delivers batches and polls runs, worker threads poll runs beside
it, and the model checks the final values once everything settles. Lifetime models also check each
scope's live count.

- Models: 143, in `crates/test/tests/loom/`. Each one's doc comment says what it races and which case
  it covers.
- Paths: every model runs with the fast path and again with `LITHIA_LOOM_FAST_PATH=off`, which gives
  every ready run a task of its own.
- Lifetimes: no node may outlive an execution. Every scope's live count is zero at the end of each, or the model
  fails, so one whose nodes support themselves (spec §10.1, Case AW) disposes one of them.
- Bound: 3 in `ci.yml`, a minute or two on two threads, and 4 in `extended.yml`.
  `LOOM_MAX_PREEMPTIONS` sets it. A model that takes hours at 4 with the fast path off stays at 3 there
  (`check_slow_path_up_to`).
- Determinism: trials and rises walk in an order the graph fixes, support's one process-wide counter
  orders trials by age and only the order of ages is compared, and tokens that close together close in
  propagation window order. Models running side by side in one process therefore explore the same interleavings.
- Fences: loom treats `SeqCst` accesses as `AcqRel` but checks `SeqCst` fences, so the store-then-load
  handshakes between a count's change and the reads that decide whether to settle use fences (spec §10.1).
  Flicker suppression's handshake, a phase change against a stabilization's busy mark (spec §7.6), rests
  on the total order of its `SeqCst` accesses alone; `sync::seq_cst_handshake` stands for that order with
  a fence under loom only, so the models check the protocol without a fence on its fast path.
- Reference counts: loom does not see `Arc` counts, so a model that needs an order only they decide, such as
  the absorbed rise's, holds a thread there with a value whose `Drop` waits for a flag.
- Wakers: a pending task is parked until its waker moves it back to the queue. A thread waiting for a
  scope fails the model when every task stays parked while nothing else is under way, which is what a
  lost wakeup looks like.
- What loom sees: `crates/lithia/clippy.toml` forbids std's and parking_lot's locks, atomics and lazy
  cells outside `sync.rs`. A use loom need not see, such as an id counter, a diagnostics table or a
  handle's own flag, is allowed where it stands, with the reason beside it.
- Debug checks: every release of a scheduling lock checks its invariants (`SchedulingState::check`), and propagation window
  tokens dropped unclosed fail a debug build.
- Not modelled: reference counts (`Arc`, `Weak`) and tokio's internals. A race that lies entirely
  between two operations loom sees is collapsed. Every path that depends on a reference count is
  bracketed by locks or atomics loom does see, and stress runs check the rest. For example, the Case J
  model does not catch a run that closes its tokens while it still holds its node.

### Mutations applied by hand

Each of these made the named test fail. Newer mutations are kept as code (next section).

| Mutation | Fails |
| --- | --- |
| Counting captured handles as outside handles | Case AS |
| Letting support flow from a target back to a writer that has parents | Case J |
| Taking any incoming edge as support instead of the least fixpoint | Case AS |
| Generations as anchors instead of creation edges | Case AX |
| Skipping a starting point that lost its support | Cases J, AK |
| Writer edges for read-only captures | Cases AK, AY |
| Classifying a captured container as read-only by method name | the `items.get(0)` edge test |
| Letting an `Accessor` to a plain source node anchor | Case AZ |
| Letting support reach or pass a scoped node without handles, or supporting what depends on one | Case AT |
| Leaving a scoped node in its run's generation | Case BA |
| Holding only nodes with a body in a generation | Case BC |
| Holding a scheduling lock while copying a parent list | the resilience-decision model deadlocks |
| Taking a moved handle's count down before the edges exist | the `move` model |
| Dropping a released generation, or the step's other strong references, after the step's spawns | the Case AO model |
| Releasing a superseded run's generation before it stops | the supersede model |
| Removing the `disposed` check | Case AR |
| Never seeding a held creation under a closed creator | the Case AR model |
| Every reclaim counting as changed | Case BD |
| Releasing the holdover when a superseded run stops | Case BI, the keyed supersede model |
| Reclaiming regardless of parents | Case BF |
| Releasing keyed nodes with the generation instead of holding them over | Case BD, the holdover edge test |
| Ignoring the value type | the two-value-types edge test |
| Keeping a reclaimed node whose write targets changed | the write-target edge test |
| Comparing an `Arc` whose target has no `PartialEq` as opaque | Case BK |
| Not seeding a refreshed node to rerun | Cases BD, BH |
| Disposal leaving the holdover | the mid-run disposal edge test; the keyed disposal model reports a causality violation |
| Not checking failed parents again at a run start | the one-parent creation model |
| Leaving the policies out of the reclaim conditions | Case BN |
| Keeping the first creation's comparator | Case BN |
| `settled` not following write edges, or writes without one | Case BW, the write edge tests |
| Ending a lease only when its node goes | Case BP, the finished-block edge test |
| Ending a lease only when its block is dropped | the disposed-block edge test |
| A leased handle's drop ignoring the end of its lease | the lease model |
| Not holding again when an anchor returns | Case BQ |
| No creator gate | Case BR, the keyed creator and superseded-creation models |
| Running a released child that nothing can reach | the superseded-creation model |
| A refresh rerun beside a held-back run that runs the new body | the keyed creator model |
| Superseding a replacement before its item | Case BS |
| Keeping a replacement protected after its item | the edge test of an emit ending a replacement's protection |
| Forcing a rerun on every recovery from failed parents | Case BT |
| One lineage for all of a site's creations in a run | the sibling lineage edge test |
| Node ids instead of lineages in writer sets | Case S |
| No cut rerun | Case BU |
| A cut rerun that writes what it wrote | the suppression edge test |
| A cut rerun's writes to leave alone read when the cut is decided | the edge test of a cut rerun and writes recorded after the cut |
| `batches: WHOLE` not waiting | Case BV |
| Drop batches that never hand their drops on | the 20 000-node chain test |
| A freed child left in its parent's subscribers | the unread-memo edge tests |
| No waker for a run's first poll of a future | Case BI |
| A node's entries kept out of propagation window order | the concurrent-writers edge test |
| A node written twice in one batch carrying its older stamp | the twice-written edge test |
| No delivery for a later poll's emits when the poll wrote nothing else | the edge test of a feed's later emits |
| Writes to an async source node not stopping its block | Case AQ |
| A run start that keeps `Failed` | the parent-recovery and panicking-comparator edge tests |
| The fast path keeping runs of another runtime | the runtime edge test of bodies on their own runtime |
| Runs left past a task's budget dropped instead of handed on | the wide fan-out and drop edge tests |
| A runner task dropped before its poll dropping its runs | the edge test of runs packed for a runtime that shuts down |
| Tokens of one propagation window closed together counted as one | the 20 000-node chain test |
| A parent framed again before its release arrived counted once | the two-writers model |
| A superseded run's published item not carried to its successor | the published-item model |

These make nothing fail, and are harmless:

- Starting a `changes()` stream on a ghost without checking: the stream's first item finds the ghost
  and ends.
- Packing the share a task keeps into a runner task as well: the run goes to two tasks and still runs
  once, since a run takes its node's entries under the node's lock.
- A write's release reaching its node's subscribers at release time instead of those its framing
  walked: the two differ only for a node created between the two steps.

## Mutations

`.github/scripts/mutations.py` keeps each mutation as code, applies it to a copy of the workspace and runs
the test named for it, which must fail; `--list` names them. The copy stays beside its builds and takes from the
working tree only the files that differ, so a build of one mutation is never reused for the next run's.

`--check` only looks for each mutation's code, so a replacement that no longer compiles passes it. `--compiles`
makes each mutation and runs `cargo check` on the crates it edits, under its suite's cfg: the ids given, every one
with `--all`, as `extended.yml` does, which takes about 3 minutes on two cores, and else those in files that differ
from the merge base with `origin/research-and-development` and those new or changed in the script since it. A mutation of the macro or its parser whose expansion does not compile
shows only when its test is run.

- W1–W41, the protocol: W9 and W11–W15 the walk cut-off, W10 the one-step end, W16–W18 the pruning of an
  unframed write's waves, W19–W20 the changes a run absorbed, W21 a commit's stamp, W22 a node's reflow of
  itself, W23 a seed's hold on its entry, W24 the stabilized stamp a write's delivery carries, W25 an async
  source's run entering `Pending` as it takes its block, and W26–W37 the input that waits for a run which has released:
  when it settles, a run's own first poll, its rerun as the run emits or ends, the writers and reasons it keeps, a block
  a refresh stopped and a disposal; W38 `settled` and the rerun a cut writer is owed; W39–W41 the change such input keeps,
  and what it shares with other input of its scope.
- F1–F5 and F7, the fast path and the runs a `flush` keeps; B2, the entry
  added tokens join.
- S1–S9, counted support: a rise's settling, a writer's marks, candidates, scoped nodes, and the run a node support
  let go of declines (S5) and owes to what reaches it again (S6), once (S8); `settled` waiting for the task that ends
  a run (S7); and a body's capture of a reader, which does not keep the reader it was cloned from (S9). R1–R6, its
  fences, trials that meet, a rise's walk and the cascade marks that bound it.
- K1–K3, the wakes that end a stopped, retired or freed run, and K4–K10, K14 and K16–K22, async source blocks and
  cut reruns: a block a keyed refresh stopped, whose node stays `Pending`, one that started before its refresh was
  delivered, which block a write and a refresh replace, the block refused, which alone has a cut rerun (K14, K19, K21)
  and whose targets no later block leaves alone (K22), and none once the node's parents fail it (K16);
  Q1–Q3, the comparator a node takes by default; D1–D4, where drops run and the runtime they run in;
  D5–D27, what a disposal leaves: the last item each child still runs on, what is held for it and for how long
  (D16–D20), what that last run makes, replaces or refreshes (D22, D23, D25), the constants, with the keyed nodes they
  made (D12, D21, D24, D26, D27), a disposed host-node's outputs, and what its body gave them or was to.
- P1–P45, sub-nodes: the filtered releases, readers of some sub-nodes, the state and error their stamps
  tell apart, an error kept while a rerun is pending and cleared by a success, a state dependency that
  reads no value, plain nodes' stamps, readers that read what was stabilized, a stabilization's busy mark,
  its store before its stamp, the successes and shutdowns it stabilizes and the streams it wakes after the
  scheduling lock, a failure through the parents kept while its causes are the same, what it leaves a node owed (P30–P36, P44), what
  the node shows meanwhile (P37–P40) and as it ends (P42, P43, P45), a load's value while a later one is to come (P41), an
  output's first emit stabilized for the readers of its state, an output's own stamp and the changes a release brings its readers,
  the `Pending` a phase lets be stabilized, and flicker
  suppression's loom models: a stabilization under way marked busy until its stamp is set, and the state
  and error read under the stabilization lock.
- N1–N126 but N61, and N131–N138, `node!` and named types:
  - N1–N2, what `node!` keeps of a value and its field paths; N3–N5, the reads it leaves undereferenced;
    N6, a field's value;
  - N7–N33, how sites are named and how the names and types written at them resolve: raw names, `cfg`
    alternatives and ordinals, a file's sites, where `types!()` stands, bindings, shadowing and scopes,
    and the types a named site's fields and leaves take;
  - N34–N50, the naming and types of named sites: a module's naming cost, one named `let` over several
    calls, imports in a function, an earlier field's sub-graph, `macro_rules!` bodies, included files,
    standalone doctests, `Display` of a host of `()`, other modules' named types, the depth reason, a
    `node!` of a typed value, the values' view and the names sites carry;
  - N51–N65, the views of named types: their fields in each view, their `Display`, the attributes each
    view carries, their link, their trait, the names they take, and the values, which hold `pub` sub-nodes
    alone;
  - N66–N72, the naming of a function's value by its return type and of a field written as a `node!`,
    what a site named like its module's alias is told, a trait impl's part of a node path, the
    ecosystem's hook on named types and the unlabelled derives no handle can have;
  - N73–N75, the reserved name `node`: a raw one, a host-node's one output written bare, and a named
    type's field refused for it, which is no source node;
  - N76–N81, everything about a node on its `node`: scoping in place, `modify`'s copy, a sub-graph's
    subtles, none of a host-node's methods beside it on a sub-graph or a named type, the set-only view's
    included, and the reads a capture's `node` takes;
  - N82–N83, a typed field's type given to its node's value ahead of the probes that read its kind;
  - N84–N86, which macros `node!` takes for its own and how the macros of a body's last loop and a `select!`'s
    arms are read; N87, hidden options written in code;
  - N88–N90, the cost of reading a file: its calls, its names and their bindings; N91–N94, doctests that wrap
    their own `fn main`, an included file's includer, a type named by a keyword and syn's reason for a file it
    cannot read; N95, the node path of the positional fallback;
  - N96–N99, the visibility of the glob that brings named types in, the read-only view's `Accessor` for a derived
    sub-node, the handles' views that deref to their nodes without `DerefMut`, and `set_values` in one batch;
  - N100–N102, an unnamed sub-graph's `Debug`, a keyed node whose crate gave masks and `Identified` sealed;
  - N103–N108 and N110, the bodies that are async without `async |…|`: an `.await` seen, one in a nested closure not, the
    macros that await, an async block as the body, parentheses that keep a future, the probe of a body's value, and
    an output's first value, compared with what the output held before;
  - N111–N114, what the captures read in macros: a `macro_rules!` expression's invisible group, a `let` in
    a macro's arguments bound inside them alone, a keyword before a call's path and `{self}` renamed in the
    strings it is captured from; N115–N116, an output's option written with `=` and a keyword-named module
    in `types!()`'s refusals;
  - N117–N119, a format string's place past a turbofish, a width or precision that names `self` and a
    macro's whole path; N120, a duplicate key warned once;
  - N121–N126, a function called through a `macro_rules!` expression, a macro's statements that start with
    a `let`, an item in a macro's arguments keeping its own `self`, the strings of a macro that formats
    nothing, a let-chain that opens a macro's arguments and a pattern of both literals that does not;
  - N131 and N132, what an async block reads, which its maker does not, and a field's own key;
  - N133–N136, two dependencies of one name, the options of an output without parentheses, an output that nothing
    gives a type and two loads made of the same;
  - N137 and N138, what an emit gives one output beside the load of another that names the same local.
- M1–M6, the reading of a manifest for the ecosystem's attributes.
- A1–A3, what the public API costs: a reader counted only once it is kept, polled or not, and the trace of a
  run's writes pruned by a floor.
- E1–E18 but E4, outputs, their streams and their emits, which commit together and end a run's protection once their poll
  has released, an item whose block is replaced while it is compared, and an output's streams ending with their
  sender's lock released, and a write letting go of its comparator and its value with the write lock released; O1–O9, a node's own value as its output `node`, runs that emit nothing and an empty output
  list; O10, a wake under its sender's lock; V1–V3, the word cell's count and fences.
- G1–G102 but G10, G24, G29, G31, G53, G64, G77, G78, G81 and G82, loads and the outputs they are for, lettered apart from the L of the lifetime specs:
  - G1–G5, G11, G15, G19, G28, G30 and G101, a load beside what drops it: a write, a disposal, a shutdown or a
    later run, the wake its task is owed and the locks it is dropped and awaited under;
  - G8, G9, G34, G35, G39 and G98, the `Pending` it leaves on its node, whose it is and who sees it;
  - G6, G7, G13, G16, G17, G26, G27, G32, G70 and G74–G76, what a write, an emit and a run's end replace, as the block, its body,
    the load's own code or code outside brings it;
  - G12, G14 and G33, the load that waits behind another; G20 and G21, the writers a value lands with, which end a loop;
  - G18, G22, G23, G25, G54, G58, G59, G79, G80 and G83, failures: an output's own, a parent's, a body's panic, that of a
    run already superseded, a first poll beside a failure, and two failures that meet;
  - G37, G38, G40, G41, G55–G57, G60–G63, G65–G67, G69, G71 and G72, the windows that wait for a load's first poll:
    which are held for it, what lets go of them as it is dropped or replaced, the readers and nodes that come and go
    meanwhile, and the windows of what its code writes;
  - G36, G42, G43, G52 and G68, what a load's code creates, reaches or hands out and who holds it;
  - G44–G51, G84, G85 and G87, an output as a node of its own: its disposal, its support, its host-node's disposal, its
    reflow and its scope;
  - G88–G94, G99, G100 and G102, what the maker of a keyed source node gives, compared with what it gave last: a load made from
    a node's value, or through a local, which that node's change starts again, a load given again, which goes on as the newer run's, one it
    gives no more, and one from outside, which stays;
  - G95, a store, which settles once what its fields load has landed;
  - G96 and G97, a field whose record lies apart from its host-node's, which fails as its `resilience` says;
  - G73 and G86, the hold a load's task has on its node, which `settled` waits for.
- I1–I7, the standard traits and the keyed lookup: outputs' own ids and the keyed change detectors that compare them, a
  `Ref` built from a primitive, sites' equality, a stream's end, the order of an operator's operands, and what a
  lookup and a refresh compare of the sub-nodes a node reads.
- T1–T8, the entry attributes: the batched task they wrap a body in, the tokio a bare one reaches and a
  bare test's threaded runtime, their errors for tokio's attribute beside them and for arguments
  written as their own, and a test's timer, which keeps no thread after the test ends.

Two survive. F5 is equivalent to the original: it runs the kept share once either way. W3 was, while a
write's release reached every reader: it releases a write to the readers the node has at release time, not
those its framing counted, and since a write frames and releases only the readers of the sub-nodes it
changed (spec §7.6), the test of a write that does not wait for a reader of another sub-node catches it. R6, a mark lifted while a node below it lags, survives because a rise's walk
crosses what lags below the marks it meets, so only a lift through a node below, on a third thread, meets
such a mark; the TLA+ model catches it (L34).

### cargo-mutants

`extended.yml` runs cargo-mutants on a manual run, over `crates/lithia` in 16 shards, each taking every
16th mutant; the weekly run leaves it out while the engine is still changing. It runs the tests of `lithia-core`, `lithia-validation` and `lithia-test`, but
not the compile-fail cases, and lists the mutants they leave alive. `.cargo/mutants.toml` leaves out the
mutants reviewed as unable to change what lithia does, one pattern each, under its reason:

- compiled only for loom: the model executor and the loom twins in `sync.rs` and the fast path;
- the fast path's routing, which only chooses where a ready run is polled; the loom models check both routes;
- hash quality, buffers kept for reuse, token merging, duplicate spawns, and hints that only skip work;
- debug builds' invariant checks, the clean-up of a node being freed, and the safety nets for a
  protocol step a panic leaves undrained;
- internal ids' formatting, and replacements that compute the same value;
- a `Setter`'s capture hooks, failure records read only while their bit is set, unread-memo checks
  that find what they would anyway, a run's own waker, and `settled`'s trace pruning and wake-ups.

The first run, on ec53abb, left 406 of 1 584 mutants alive and 37 timed out; the review of 2026-11-27 left 160
surviving and found a `&'static` dependency of a `move` body flagged as moved into it. The rc.3 run (2026-12-11
and 12, cargo-mutants 27.1.0) went by file, and `support.rs`, `sched.rs` and `run/future.rs` by line range,
because a whole file outran the runners' time limit and, before `LITHIA_MUTANTS_MEMORY_GB` capped a run's
memory, a mutant could exhaust a runner. Survivors by file or range, with how many of them new tests
caught, how many are left out as provably equivalent and how many `known_bugs.md` lists: drops.rs and op.rs 32 (13, 0, 19); sub_nodes.rs, outputs.rs and access 24 (17, 7, 0); create.rs,
node.rs and sync.rs 33 (6, 23, 4); run/future.rs 8 (0, 5, 3); support.rs lines 1-249 29 (20, 3, 6), 250-374 24
(22, 1, 1), 375-499 15 (12, 3, 0), 500-749 48 (46, 2, 0), 750 on 26 (18, 5, 3); sched.rs lines 1-459 19
(19, 0, 0), 460 on 18 (15, 3, 0): 276 in all, 188 caught, 52 left out, 36 listed. Timeouts are
hangs the tests catch (a seqlock `load`, `begin` or `store_then` that spins, a create or node path that never
ends a run, a `wait_flagged` that waits for ever). A second run confirmed every range.

The run of 2026-12-21 (a07bcef, after the engine and api re-layout; cargo-mutants 27.1.0) tested about 2 960 mutants
and left 355 alive, 340 distinct, and timed out 236, which are hangs the tests catch. New tests caught 139 of the
340, 115 are left out in `.cargo/mutants.toml`, and 86 are alive, listed in `known_bugs.md`: the fast path's loom
twins and routing, `|` against `^` on distinct flag bits in the status words, the stabilized word, a decision's
mask and an entry's flags, buffer and prune hints, and guards whose other side already holds. The pins of the
exclusions that the re-layout had moved were found again, and 48 patterns of functions that no longer exist were
dropped. One bug came out of it: a key a run created twice at one site was reported twice.

## Stress

`.github/scripts/stress.sh <release runs> <debug runs> <one-core runs>` runs every test binary that
many times, in release, in debug and pinned to one core (Linux only), and keeps the output of every
failed run. A failure in a test listed in `.github/scripts/known-flaky.txt`, each described in
`known_bugs.md`, is reported without failing the run. `extended.yml` runs it 200, 100 and 100 times. On Linux
each run may use 8 GB, so a test that runs away fails by itself, with its output kept.

## Miri

`extended.yml` runs the unit tests and validation cases under Miri, and the edge-case tests in three
shards by module (`.github/scripts/miri-shards.py` lists them from the test files), with isolation and leak
checks off for tokio's threads. Several tests stage races with sleeps, which Miri's slowness can reorder,
so the job fails only on undefined behaviour or on an operation Miri cannot run. In the last full run (27ba2d1) every shard finished within two hours, with
no undefined behaviour. Only the rerun-rate test failed: Miri cannot run a node 50 000 times a second.

## Coverage

`.github/scripts/coverage.py` runs the workspace's tests (`cargo test --workspace --features
lithia-bench/counters`, compile-fail cases included) under
[cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and reports the line, region and function
coverage of lithia's own crates, `lithia-core`, `lithia-macro`, `lithia-parsing` and `lithia-ecosystem`.
The validation cases, test helpers and benchmarks (`lithia-validation`, `lithia-test`, `lithia-bench`) run
but are left out of the report. `lithia-macro`, `lithia-parsing` and `lithia-ecosystem` run inside rustc as
it expands `node!` in the crates under test, and cargo-llvm-cov counts those expansions as well as their
own unit tests. Doctests, which cargo-llvm-cov measures only on nightly, do not count, nor do the loom
models and Miri, which run in jobs of their own. `extended.yml`'s coverage job shows each crate's figures
in its run summary; the README's badge is the total line coverage, which `compare.yml` measures the same
way at each release and keeps on the `stats` branch with the other badges.
