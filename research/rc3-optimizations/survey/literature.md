<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Stores and multi-output nodes in other libraries

Phase 1's survey for the design track of this round ([README](../README.md), items 2 and 3): how other
reactive systems give fields their own reactivity and one computation several outputs, and what each
way costs per write, per reader, per node created and in memory. Read from documentation and source
on 2026-12-04; the versions are in the first table. It continues the sub-nodes round's
[survey](../../ports/survey/literature.md), which compared two families for lithia's sub-nodes; this one
covers stores, collections and multiple outputs, and ends with candidate hypotheses L1–L9.

## Summary

- **Four mechanisms cover every store surveyed.** (1) A subscription record per key behind a proxy
  (Solid, Vue, Svelte 5, MobX, deepSignal); (2) one value with a trigger per field path (Leptos,
  Dioxus 0.7); (3) a projection node per field with an equality cutoff (NgRx, Angular, Jotai,
  reselect, Sycamore, Incremental); (4) one value with a version per field (salsa, Glimmer's tags,
  Bevy, and lithia's sub-nodes). Collections add a fifth: diffs as values with per-key dispatch
  (Incr_map, Reflex, futures-signals, Solid 2.0's projections).
- **What an unaffected reader costs is what separates them.** In (1) and (2) a write never visits a
  reader of another field; in (3) every projection reruns; in lithia's sub-nodes every child of the node
  is framed and released and settles unchanged, about 200 instructions each against about 4 000 for
  a run (sub-nodes round, `versions`).
- **The per-key families pay at read and at first use instead:** a hash or dictionary lookup per read,
  and an allocation for the key's record and for each subscription the first time a field is read.
  Leptos takes a store-wide write lock for every field lookup. lithia's sub-nodes allocate only at
  creation and compute what a child reads at compile time, from its dependency list.
- **Every system that keeps several outputs consistent commits them at once:** one value
  (Incremental's tuples, salsa's tracked structs, lithia's sub-nodes), one flush (Solid 2.0's projections),
  one frame (Reflex) or one timestamp (timely). Rx's `partition`, two filters over one source, keeps
  nothing consistent. Writes from one body to several lithia nodes would be Rx's case.
- **Partial writes are cheapest as write sets.** Solid 2.0's setter records the keys it wrote and
  visits O(written) nodes at commit; salsa's input setter stamps its one field without comparing.
  Whole-value diffs (Leptos' `Patch`, salsa's tracked structs, lithia's diff) compare every field.
- **Collections are never fields.** Everyone treats them apart: per-index records plus a length or
  iteration record (Solid, Vue, Svelte), keyed paths (Leptos), positional paths that an insertion
  dirties to the end (Dioxus), atoms per item that copy the array on every item write (Jotai), or
  diffs dispatched per key in O(changes · log readers) (Incr_map's `Lookup`, Reflex's `fan`).
- **No surveyed store limits its fields, and none keeps a reader's fields as a bitset.** They pay a
  hash map per object or per path instead (Dioxus' path keys are `u16`). lithia's 62-sub-node bitset
  makes a reader's test one mask, and its stamps already have any length: only the mask is bounded.
- **Present state.** Solid 2.0.0 was released on 2026-11-17 (2.0.4 current); Vue 3.6, reworked on
  alien-signals, is at RC 18; MobX 7 removed every non-proxy path; Recoil's repository is archived,
  last pushed on 2025-01-01; the `im` crate has had no release since 2022-04, `imbl` is its maintained
  fork.

## Versions checked

| library | version | published | state on 2026-12-04 |
| --- | --- | --- | --- |
| Solid (`solid-js`, `@solidjs/signals`) | 2.0.4; 1.9.20 | 2026-11-25; 2026-11-19 | 2.0 released 2026-11-17 (beta 2026-03, RC 2026-08) |
| Vue (`@vue/reactivity`) | 3.5.47; 3.6.0-rc.18 | 2026-12-03; 2026-12-04 | 3.6 in RC, "based on alien-signals" |
| MobX | 7.1.8 | 2026-11-26 | 7.0.0 2026-07-30: proxies only |
| Svelte | 5.60.2 | 2026-12-04 | maintained |
| Preact signals, deepSignal | 1.14.5; 1.6.0 | 2026-10-27; 2025-01-13 | deepSignal quiet since 2025-01 |
| Angular, NgRx signals | 22.3.2; 22.0.1 | 2026-12-01; 2026-09-10 | maintained |
| Jotai, jotai-optics | 3.1.0; 0.4.0 | 2026-12-01; 2024-05-21 | maintained |
| Recoil | 0.7.7 | 2023-03-01 | archived (last push 2025-01-01), "not actively maintained" |
| reselect | 5.3.0 | 2026-08-22 | maintained |
| Leptos `reactive_stores` | 0.4.4 (0.5.0-rc1) | 2026-09-26 | Leptos 0.8.23, 0.9 in RC |
| Dioxus `dioxus-stores` | 0.7.10 (0.8.0-alpha.4) | 2026-07-30 | maintained |
| Sycamore `sycamore-reactive` | 0.9.4 (0.10.0-beta.1) | 2026-10-06 | no store type in either |
| salsa | 0.28.7 | 2026-11-28 | maintained |
| Incremental, Incr_map (OCaml) | v0.17.0 | — | latest on ocaml.org |
| timely, differential-dataflow | 0.32.0; 0.26.1 | 2026-11-05; 2026-11-22 | maintained |
| futures-signals | 0.3.34 | 2024-07-26 | quiet since 2024 |
| adapton (crate) | 0.3.31 | 2019-12-22 | unmaintained |
| im; imbl | 15.1.0; 7.0.2 | 2022-04-29; 2026-09-09 | `im` unmaintained; `imbl` maintained |

## lithia's reference costs

From the [profile](profile.md) and the sub-nodes round's
[`versions`](../../ports/experiments/versions.md): a run costs 4 100–4 900 instructions; a node record
is 984 bytes; creating a node costs about 47 000 instructions (79% of them support sweeps, O1) and 9.2
allocations; a read about 19 ns and a handle clone about 20 ns (spec §15). A node with sub-nodes pays
about 9 instructions per sub-node stamped at a commit, about 200 per child reading only unchanged sub-nodes,
8 bytes in its header, a 24-byte box and an `Arc` of 32 + 8 bytes per sub-node; a child reading some
sub-nodes of a parent pays a 24-byte box and 16 bytes per such parent. Anything a `Release` carries for
sub-nodes costs every plain release 1.2–3% ([`parent-filter`](../../ports/experiments/parent-filter.md)).

## 1. A subscription record per key, behind a proxy

**Solid 1.x, Solid 2.0, Vue 3, Svelte 5, MobX 7, deepSignal.** The store looks like a plain object;
a proxy's `get` trap finds or creates a record for the key and subscribes the running computation to
it; `set` finds the record, compares and notifies its subscribers. Nested objects are wrapped when
read.

- **Solid 1.x** keeps the records in a hidden `$NODE` dictionary on the raw object, one internal
  signal per key, plus `$SELF` for key iteration and `$HAS` for `in`. The setter takes a path,
  `setStore("users", 3, "name", v)`, with filters and ranges in the path, and mutates the raw object
  in place; `setProperty` creates a key's signal on write even if nothing ever read it.
- **Solid 2.0** rebuilt stores on its new core. A setter takes a draft, `setStore(s => { s.x = 1 })`;
  each trap write records its key in the setter's write set (`wk`), the committed backing is
  copy-on-write ("a user object is shared until the first write privatizes it and its ancestor
  chain"), and the flush commits it, visiting "O(written) nodes instead of every subscription on the
  record". Leaf records are created only for keys read under tracking or written, and the source
  states its contracts as "lazy nodes; one literal per node; O(written) per setter; … zero allocation
  for adopted-but-unread objects". Structural readers (keys, iteration, `length`, `deep`) subscribe
  to a container record, value readers never do.
- **Vue 3** keeps `targetMap: WeakMap<object, Map<key, Dep>>`. `track` creates the `Dep` and a
  `Link` per (dep, subscriber) on first tracked read, eight fields each in 3.5; `trigger` notifies
  the key's `Dep`, plus `ITERATE_KEY` on additions and deletions and `ARRAY_ITERATE_KEY` and `length`
  for arrays. A write to an untracked key allocates nothing. 3.5's refactor reported "-56%" memory and
  tracking of large deep arrays "up to 10x faster in some cases"; 3.6 keeps the per-key `Dep` and
  rebuilds the propagation "based on alien-signals" (`link`, `propagate`, `checkDirty`).
- **Svelte 5** `$state` gives each proxy a `Map<key, Source>` and a `version` source for structural
  changes; a source is created on the first read or write of a key, nested plain objects and arrays
  are proxied as they are read or written. `$state.raw` turns this off for values that are only
  reassigned, which the docs recommend for "large arrays and objects that you weren't planning to
  mutate anyway".
- **MobX 7** creates one `ObservableValue` per property when the object is made observable, and its
  default deep enhancer turns nested plain objects, arrays, maps and sets observable as they are
  assigned, initial values included. Each observable keeps a `Set` of observers.
- **deepSignal** (on Preact signals) creates a signal per key on first read and returns the signal
  itself for `store.$key`: a field handle that is an ordinary signal.

Costs. *Field write:* a dictionary or map lookup, a comparison, the key's subscribers notified;
structural writes also notify the iteration record. *Unaffected reader:* never visited. *Field
reader:* a trap and a lookup per read; the first tracked read allocates the key's record and an edge
per subscriber (Preact: an edge node of seven references and a version per source and target).
*Creation:* O(1) for the lazy ones, O(fields) for MobX. *Memory:* a record per key read or written and
an edge per subscription, held for as long as anything reads it.

## 2. One value, a trigger per field path

**Leptos `reactive_stores` 0.4, Dioxus 0.7 stores.** Both derive a `Store` trait on a declared
struct, generating an accessor per field, and keep the value whole: Leptos in an `Arc<RwLock<T>>`,
Dioxus in its signal storage, both mutated in place under a write guard.

- **Leptos** keeps `TriggerMap(FxHashMap<StorePath, StoreFieldTrigger>)`, a `StorePath` being a
  `Vec` of segments and a trigger a pair `this`/`children` of `ArcTrigger`s, created on first use.
  A tracked read builds the path, takes the map's write lock, and tracks the field's `this` and
  `children` and every ancestor's `this`. A write collects the field's two triggers and every
  ancestor's `children` into a `Vec` and notifies them when the guard drops, root first: "Updating a
  field will notify its parents and children, but not its siblings." `#[derive(Patch)]` adds
  `patch(new)`, which compares field by field and notifies only the changed paths; keyed collections
  map each key to a stable path segment (`KeyMap`), so a reordered row keeps its triggers.
- **Dioxus** keeps a tree of `SelectorNode`s, each a `HashMap<ReactiveContext, depth>` of
  subscribers and a `HashMap<u16, SelectorNode>` of children. A write marks the node, every
  descendant (collecting their paths into a `Vec` of boxed slices) and the deep subscribers of every
  ancestor; an insertion into a `Vec` dirties every index after it.

Costs. *Field write:* depth + 1 hash lookups under a store-wide lock (Leptos) or a tree walk (Dioxus),
a `Vec` allocated per write, the descendants visited. *Unaffected reader:* siblings untouched;
readers of an ancestor rerun on any descendant's write. *Field reader:* a path built and hashed per
tracked read, under the write lock in Leptos. *Creation:* O(1). *Memory:* a map entry and two
triggers per path read (Leptos), a node with two maps per path (Dioxus). Both put a lock or a map
operation on every read and write: the cost a multi-threaded engine notices first.

## 3. A projection per field, with an equality cutoff

**NgRx `signalState`, Angular `computed` and Signal Forms, Jotai, reselect, Recoil, Sycamore,
Incremental.** The state is one immutable value in one signal; a field is a derived node that reads
the whole value, extracts the field and stops propagation when it is equal.

- **NgRx** `toDeepSignal` defines `computed(() => target()[prop])` on a property's first access, so
  each field read becomes a lazy, memoized projection; `patchState` writes a new root object.
  Angular's `computed` is lazy and memoized, compares with `Object.is` unless given `equal`, and
  `linkedSignal` adds a writable signal reset by a computation. Signal Forms builds a field tree over
  a model signal; field writes "automatically propagate to the model signal" and "shallow-copies
  parent objects on update".
- **Jotai.** `focusAtom` (jotai-optics) is a derived atom reading through an optic and writing back
  through it into the base atom. `selectAtom` is a derived atom with an `equalityFn`, "provided as an
  escape hatch"; "the selector function runs whenever the original atom changes". `splitAtom` gives
  an atom per item, but an item write copies the whole array and every item atom finds its index with
  `indexOf`, so a write is O(n) and reading all items O(n²).
- **reselect** runs a selector's input selectors on every call and its result function only when an
  input changed by reference; immutable updates with structural sharing make unchanged slices
  reference-equal. **Recoil**'s `atomFamily` was an atom per parameter, with selectors on top.
- **Sycamore** has no store type in 0.9.4 or 0.10.0-beta.1: `ReadSignal::map` and `create_selector`
  (a memo with an equality) do the projecting, and `map_keyed` the lists.
- **Incremental** cuts off every node by default with `phys_equal`; `map fst` and `map snd` over a
  tuple node are its projections.

Costs. *Field write:* one root write, then every live projection reruns (eagerly, or when next read
for Angular's and NgRx's lazy ones). *Unaffected reader:* one projection run and comparison each: in
lithia, a run of about 4 000 instructions. *Field reader:* reads its own node. *Creation and memory:*
a full node per projected field. In the sub-nodes round, a projection per sub-node cost 283 448 instructions
per write of 1 of 64 sub-nodes against 25 683 with sub-nodes, and creating and dropping a node with its
readers about twice as much.

## 4. One value, a version per field

**salsa, Glimmer, Bevy, lithia's sub-nodes.** The value stays whole; each field keeps the revision of its
last change, and a reader compares the revisions of the fields it read against the time it last ran.

- **salsa 0.28.** Input structs: "Dependencies are recorded per field. If a query reads only
  `file.text(db)`, changing another field does not invalidate that query. A setter always records its
  field as changed; Salsa does not compare the old and new values first." `set_field` stamps the
  field's revision and mutates the tuple in place, under the `&mut` database no reader can hold.
  Tracked structs, the outputs of a tracked function: on re-execution "Salsa compares the old and
  new field values with `PartialEq` … Only queries that read a changed tracked field are
  invalidated"; each keeps an `AtomicRevision` per tracked field, and a read reports the dependency
  (field ingredient, id) with that field's revision.
- **Glimmer (Ember)** gives every tracked property a tag holding the global revision of its last
  change; a computation's validity is the largest revision among the tags it read, "combine[d] … by
  just returning the largest validation ticket". lithia's `stamp_for`, the newest stamp among the sub-nodes
  a child reads, is the same combination. **Bevy** keeps a change tick per component (sub-nodes survey).
- **lithia** (spec §7.6) is the push form: a diff names the changed sub-nodes, each takes the commit's
  stamp, and every child is framed and released as before, taking only the newest stamp of the sub-nodes
  it reads.

Costs. *Field write:* the diff (O(fields) comparisons) or, with a setter, none; a stamp per changed
field. *Unaffected reader:* nothing at write time in the pull systems, which check stamps when a
result is next demanded; about 200 instructions per child in lithia's push. *Field reader:* reads the
whole value; its dependency is a (field, id) pair recorded at read (salsa) or a mask fixed at creation
(lithia). *Creation and memory:* 8 bytes per field; no allocation after creation. Several fields
read together are consistent by construction, since they come from one value.

## 5. Diffs as values, dispatched by key

For collections, the cheap systems pass the change, not the value.

- **Incr_map** keeps incremental maps whose operations do work "proportional to the amount of work
  done on the input", from `Map.symmetric_diff` of the old and new maps. `Lookup` serves many
  per-key readers of one map: "Each update should cost O(symdiff(n) + m * log k)", m the changed
  keys and k the lookups, against O(k · log n) for one `Incr.map (Map.find key)` per reader.
  `unordered_fold` takes `add` and `remove`; `unzip_mapi` and `partition_mapi` give two maps from one.
- **Reflex.** `fan` and `EventSelector` split one event into keyed events, "much more efficient than
  filtering for each key"; an `Incremental` carries patches (`PatchMap`) so "only parts of it can be
  patched … to make small changes to large values".
- **futures-signals** streams a `MutableVec`'s changes as `VecDiff` (`InsertAt`, `UpdateAt`,
  `RemoveAt`, `Move`, `Push`, …), which `map` and `filter` apply in O(1) per change.
- **Signia** (tldraw) lets a computed return its diff with `withDiff` and readers ask `getDiffSince`,
  getting `RESET_VALUE` when the bounded history no longer covers their epoch.
- **Solid 2.0's `createProjection(fn, seed, { key })`** runs one function on a draft and reconciles
  the result by key: "surviving items keep their proxy identity — only added/removed items are
  created/disposed". It replaced `createSelector`, which on every change compared each subscribed
  key (O(keys)); a projection's selection pays "two visits per select, not a full scan".

## 6. The families side by side

N fields, R readers of the node, d path depth, m changed keys, k keyed readers.

| family | field write | unaffected reader | field reader | creation | memory per field | consistent multi-field read |
| --- | --- | --- | --- | --- | --- | --- |
| 1. record per key (Solid, Vue, Svelte, MobX) | lookup, compare, notify the key's readers | 0 | trap + lookup; first read allocates | O(1) lazy, O(N) MobX | record + edge per reader | for fields written in one batch |
| 2. trigger per path (Leptos, Dioxus) | d + 1 lookups under a lock, a `Vec` | 0 for siblings; ancestors' readers rerun | path built and hashed | O(1) | map entry + 2 triggers | yes (one value) |
| 3. projection (NgRx, Jotai, Incremental) | one write + R projection runs | one run each | own node | a node per field | a node | yes |
| 4. version per field, pull (salsa, Glimmer) | stamp (+ diff) | 0 at write | dependency recorded | 8 B per field | 8 B | yes |
| 4. version per field, push (lithia sub-nodes) | diff + ~9 instr per stamp | ~200 instr each | mask fixed at creation | +6.6% at 64 sub-nodes | 8 B + 16 B per partial parent | yes |
| 5. keyed diffs (Incr_map `Lookup`, `fan`) | diff of m keys | O(log k) per changed key, 0 per reader | per-key node | O(1) | per key read | yes |

**Benchmarks.** None found separates these mechanisms. js-framework-benchmark's *partial update*
(every 10th row of 10 000) and *select row* are the closest to a field write and to keyed dispatch,
but each framework's entry chooses its own mechanism, so its results compare frameworks, not
mechanisms. Vue 3.5's figures above are the only published ones that measure a store mechanism
against its predecessor; the sub-nodes round's tables are lithia's own, and the hypotheses below are to be
measured the same way.

**Tail latency.** Families 1 and 2 allocate on the first read or write of a field and grow hash maps
as fields are read; a frame that first touches a field pays an allocation, and a map that rehashes
pays a spike. Family 4 allocates once, at creation. Families 1 and 2 also take a lookup per read,
where lithia's explicit dependencies remove per-read tracking altogether.

## 7. Collections

| system | a row write | an insertion | rows as readers |
| --- | --- | --- | --- |
| Solid 1/2, Vue, Svelte | per-index record; `length`/iteration record on structural change | later indices notified | `mapArray`/`For` keyed by identity |
| Leptos | keyed subfield, path segment stable per key | a write notifies the field; `patch` diffs by key | `iter_keyed`, keyed paths |
| Dioxus | positional path | every later index dirtied | per-index store |
| Jotai `splitAtom` | whole array copied, O(n) | new atoms for new keys | `indexOf` per item read |
| Incr_map, Reflex | diff, O(m log k) dispatch | diff | `Lookup.find`, `select` |
| futures-signals | `UpdateAt` | `InsertAt` | `VecDiff` consumers |
| lithia today | the list node's value replaced | same | keyed child nodes (`key`): a rerun probes every row's captures (spec §16) |

## 8. Copy-on-write and structural sharing

Values that readers may hold are never mutated in place unless the writer excludes readers. salsa and
Leptos mutate in place, under `&mut` database or a write lock that blocks readers. Solid 2.0 copies
on write, the written object and its ancestors once per batch; Signal Forms and NgRx shallow-copy the
parents; Jotai's `splitAtom` copies the whole array. lithia replaces values (spec §6.1), so a partial
write clones the product of its sub-nodes. For large fields, persistent collections share structure:
`imbl` clones by bumping a count, updates in O(log n), and updates in place when it is the sole owner,
"about an order of magnitude faster". Spec §6.1 names the `im` crate, which has had no release since
2022-04; `imbl` is the maintained fork. `Arc<T>`'s `PartialEq` holds two `Arc`s of one allocation
"always equal" when `T: Eq`, so a sub-node holding an unchanged `Arc` compares by its pointer, as
Incremental's default `phys_equal` cutoff does.

## 9. Multiple outputs

| system | several outputs of one computation | consistency between outputs | unaffected output's readers |
| --- | --- | --- | --- |
| Incremental | a tuple node and `map fst`/`map snd`; "`map2` … creates a single node, whereas `both` … two" | one stabilization in height order | a projection node rerun and cut off |
| Incr_map | `unzip_mapi`, `partition_mapi`: two maps from one | one stabilization | diff-driven |
| salsa | a tracked function's tracked structs, "outputs owned by their producing query"; accumulators | one revision; per-field revisions | not invalidated |
| timely | operators with several outputs (`new_output`, `partition`, `ok_err`), a connection summary per input and output | timestamps and frontiers: progress tracking | no data, frontier progress only |
| Rx | `partition`: `filter(p)` and `filter(not p)`, each subscribing to the source | none: a join sees intermediate states | its filter runs |
| Reflex | `fan`/`EventSelector`; `splitDynPure` over a pair | one frame: events are simultaneous | not woken (`fan`) |
| Solid 2.0 | `createProjection`: one function, many keyed leaves | one flush commits all | not visited (O(written)) |
| Adapton | one value per thunk; several outputs as a tuple and projections | demand-driven repair | dirtied, repaired on demand |
| lithia sub-nodes | a derived node's value is the product of its sub-nodes | one run, one value, one release | framed, ~200 instr, settled |

Three lessons hold across them. Outputs are consistent only where one commit publishes them all: no
surveyed system makes several independent nodes consistent after the fact, which is why the sub-nodes
round rejected a node per sub-node. Where the outputs are fixed, a value with per-output versions or a
tuple with projections suffices; where they are many and dynamic, a keyed dispatch (`fan`, `Lookup`,
projections) replaces the projections. And timely's connection summary, which input may affect which
output, is the only way any of them frames less than everything below a multi-output operator: it
is declared, and wrong declarations are wrong results.

## 10. What this means for lithia

| option | field write | unaffected reader | creation and memory | consistent outputs | verdict |
| --- | --- | --- | --- | --- | --- |
| A. one value, diff, stamp per sub-node (spec §7.6) | value cloned, diff over N sub-nodes, ~9 per stamp | ~200 instr | +8 B per node, 32 + 8N B, 16 B per partial parent | by construction | today's base |
| A + write sets (L1) + framing by sub-node (L2) | value cloned, written sub-nodes compared | a mask test, or nothing (L3) | as A | as A | recommended |
| B. a node per sub-node | one node written | 0 | N nodes of 984 B, N creations | no: needs a commit of several nodes | rejected in the sub-nodes round |
| C. a projection per sub-node | a write and N runs | a run, ~4 000 instr | twice A's | yes | the fallback and baseline |
| D. subscriber lists per sub-node in one node | as A | 0 | a list per sub-node | as A | L3, only if L2 leaves a measurable rest |

The verdicts are this survey's recommendations for the culling; none is decided.

- **Per-sub-node cells or one value.** Keeping one value (families 2 and 4) is what makes a reader of
  several sub-nodes, or of the whole node, consistent without extra work, and family 4 is the only one
  without per-read lookups or first-use allocations. It is lithia's already; what it lacks is family
  1's zero cost for unaffected readers, which L2 and L3 add without giving up the single value.
- **Partial writes.** `pos.x.set(v)` is a write of the node, a run by spec §7.3 item 5: it clones the
  value with one sub-node replaced under the write lock, so concurrent sub-node writes serialize like `update`
  and lose nothing. The write knows its sub-node, so it needs no diff (salsa's setter), and compares only
  that sub-node (Solid 2.0's write set): L1. Several sub-nodes in one draft make one write and one release,
  where several `set`s from a task lithia did not start make one batch each (spec §6.2). For small
  `Copy` sub-nodes the clone is a copy of the struct; large sub-nodes want `imbl` or `Arc` fields (L9).
- **Nested sub-nodes.** Leptos and Dioxus pay a path tree, hashing and an ancestor walk per read and
  write for nesting. With a bitset, a nested literal can be flattened at compile time: each leaf a
  sub-node, an inner field's handle reading the mask of its leaves, a whole-field write stamping them
  (L4). It covers only what `node!` declares; a field of a type declared elsewhere stays one opaque
  sub-node, since there is no derive to see inside it.
- **Collections.** Rows cannot be sub-nodes: sub-nodes are fixed at creation. A list stays one sub-node (cheap
  with `imbl`; every reader reruns), or rows are keyed child nodes (spec §10.1; a node each), or a
  keyed node dispatches per key as Incr_map's `Lookup` and Reflex's `fan` do (L7), which is the
  roadmap's keyed collection (spec §16) seen from the reader's side.
- **The 62-sub-node limit.** Only the mask is bounded: `PortVersions` already holds any number of stamps.
  A set that is one `u64` up to 62 sub-nodes and spills to a boxed bitset above keeps today's cost where
  it is now (L5); flattening nested literals (L4) makes the limit count leaves, so the two go together.
  Grouping several fields on one bit is the lossy alternative: sound, since a reader then reruns
  too often and never too rarely.
- **Multiple outputs.** A derived node with sub-nodes is already a glitch-free multi-output node: one run,
  one value, one release, a reader per sub-node (spec §7.6's joins). What is missing is a body that
  publishes some outputs and keeps the rest (`emit`), an item that is a write set (L6). A failed node
  fails all its outputs through the status stamps, which is lithion's D5 as it stands. Writes from a
  body to several nodes stay what they are, separate writes (spec §7.4).
- **The sub-node handle.** Elsewhere a field handle is a path and a store reference (Leptos' `Field`,
  arena-backed and `Copy`), a lens type (Dioxus' `Store<T, Lens>`), an ordinary signal (deepSignal's
  `$key`), or a getter on a `Copy` id (salsa). In lithia, `node.x` as a dependency is resolved by the
  macro to a mask, at no runtime cost; as a value it is either a node handle and a sub-node index, cloned
  as a handle (about 20 ns, anchoring the node, spec §10.1), or a borrowed view that cannot outlive
  the node. An inferred, unnameable bundle type is Rust's closure precedent: usable where it is
  inferred, passed on through generics or `impl Trait`.

## 11. Candidate hypotheses

### L1: Write sets for partial writes

- **Idea:** a sub-node write (`pos.x.set(v)`), a draft of several sub-nodes, and an item that emits some
  sub-nodes each record the sub-nodes written; the commit compares only those, with each sub-node's own
  `PartialEq`, and stamps the changed ones. The node's diff is used only for whole-value writes.
- **Evidence:** Solid 2.0's setter visits "O(written) nodes"; salsa's input setter stamps its field
  without comparing; Leptos' field writer notifies only its path, its `patch` compares every field.
- **Expected effect:** a one-sub-node write compares one sub-node instead of N, a small saving per write
  (N − 1 comparisons); the main effect is that a write of k sub-nodes from outside lithia becomes one
  detached write instead of k (7 allocations each, profile finding 10), and no store needs a
  hand-written diff.
- **Guarantees at risk:** §6.4 (an equal write is no run, now per sub-node), §7.3 item 5, §7.6.
- **Cost:** small: the macro generates a comparator per sub-node; the engine takes a sub-node set beside the
  value at commit.

### L2: Framing and releases filtered by sub-node for source writes

- **Idea:** a write to a source node with sub-nodes knows its changed sub-nodes before it is delivered. Frame,
  and release, only the children that read one of them or the whole node; the rest are not downstream
  of this write at all.
- **Evidence:** per child reading only unchanged sub-nodes about 200 instructions; a write of 1 of 64
  sub-nodes with a reader each cost 25 683 instructions, about half of it those 63 readers (`versions`).
  Families 1 and 2 never visit them; Incr_map's `Lookup` costs O(m log k), not O(k).
- **Expected effect:** that case about −50%; for a store with R readers of other sub-nodes, −200 · R
  instructions per write, and `flush` no longer counts tokens for them. Little for derived nodes, whose
  children are framed before their run decides what changes, and less below solo sources, whose
  outside writes are not framed today. Disproved if the 1-of-64 case falls by less than 30%.
- **Guarantees at risk:** §7.2 (framing and counting: a child left unframed must never wait on the
  release, and an uncounted release must not reach it), §7.6, §11.4 steps 2, 4 and 6, Case N (a node
  linked mid-propagation frames the write again); the TLA+ Sub-nodes models, `PortsPrecise`.
- **Cost:** medium, with TLA+: a mask test per child in the framing walk and the release.

### L3: Children grouped by the sub-nodes they read

- **Idea:** after L2, a node with sub-nodes keeps its children grouped by read mask, or a list per sub-node,
  so framing and releases visit only readers of changed sub-nodes, not every child with a mask test.
- **Evidence:** Vue's `Dep` per key, Solid's leaves, Leptos' triggers, Dioxus' selector tree: an
  unaffected reader costs nothing.
- **Expected effect:** O(readers of changed sub-nodes) instead of O(children) per write; measurable only
  with hundreds of readers per node. Disproved if L2's residual per-child test is under 2% of a
  one-sub-node write at 1 000 readers.
- **Guarantees at risk:** §5 (weak subscriber lists), §7.2 and §11.4 step 4 (a counted release
  reaches exactly the children its framing counted).
- **Cost:** medium; memory per (sub-node, child). *Proposed:* later, after L2.

### L4: Nested sub-nodes flattened into the bitset

- **Idea:** `node!(pos: (x: 0.0, y: 0.0), vel: …)` gives each leaf a sub-node; `pos` as a dependency reads
  the mask of its leaves; a write of `pos` stamps those of its leaves that changed. No path tree at run
  time.
- **Evidence:** Leptos and Dioxus pay hashing, locks and ancestor walks per read and write for nesting;
  Glimmer combines tags by maximum, as `stamp_for` already does over any mask.
- **Expected effect:** a nested read costs what a flat one does; no allocation; leaves count against
  the sub-node limit.
- **Guarantees at risk:** §7.6 (reads); §6.4 (equality per leaf); README's "no reactive nested fields".
- **Cost:** macro work only; the engine is unchanged. Depends on L5 for deep literals.

### L5: More than 62 sub-nodes through a set that spills

- **Idea:** keep `PortSet` one `u64` while a node has at most 62 sub-nodes; above that, a boxed
  bitset in the child's read and in the diff's result. Nothing new in `Release`.
- **Evidence:** the stamps array is already unbounded (`PortVersions`); other libraries have no limit
  but pay a hash map per object or path; anything added to `Release` cost plain nodes 1.2–3%.
- **Expected effect:** no change at or below 62 sub-nodes (one branch on the representation, to be
  measured within ±0.5%); linear in words above.
- **Guarantees at risk:** §7.6 ("1 to 62 sub-nodes"); the status stamps' indices; the access
  module's surface (spec §7.6, the hash).
- **Cost:** small to medium.

### L6: Multi-output nodes as sub-nodes with partial items

- **Idea:** a derived node's body names its outputs and emits some of them per item (`emit`); an item
  is a write set over the previous value (L1); unemitted outputs keep their values and their readers do
  not run. It replaces a projection node per output.
- **Evidence:** in the sub-nodes round, a node of 8 sub-nodes with 4 readers each cost 29 516 instructions per
  write of 1 sub-node against 64 477 with projections, and 142 641 against 183 604 when all 8 changed.
  Solid 2.0's projections, salsa's tracked structs and Incremental's tuples keep outputs consistent by
  one commit; Rx's `partition` shows what separate outputs lose.
- **Expected effect:** −50% per write when one output of 8 changes, −20% when all do; one node instead
  of K + 1.
- **Guarantees at risk:** §7.3 items 2–4 (a partial item publishes as one item; a superseded run
  publishes nothing), §3.6 (a `yield` of a partial item), §9.1 (a panic fails every output), §6.4, §7.6.
- **Cost:** medium in the macro, small in the engine on top of L1. Disproved if a one-output write
  of a node of 8 with readers costs more than 60% of the same outputs as projections.

### L7: A keyed node that dispatches by key

- **Idea:** a node whose value is a keyed collection and whose diff names changed keys; readers made
  with a key register under it, and a write frames and releases only the readers of changed keys, in
  O(m log k).
- **Evidence:** Incr_map's `Lookup` (O(symdiff + m log k) against O(k log n)); Reflex's `fan`; Solid
  2.0's projection against its old `createSelector` (two visits per selection against a scan of every
  subscribed key); Jotai's `splitAtom` and Dioxus' positional paths as the costs to avoid. lithia's
  keyed children probe every row's captures on a list's rerun (spec §16).
- **Expected effect:** a selection change or a row edit in a list of n rows: O(1) plus the affected
  rows, instead of O(n) probes or n reader releases.
- **Guarantees at risk:** §7.2 (framing and counting with reads that change with the key set), §10.1
  (keyed nodes, holdover), Case N; TLA+.
- **Cost:** large; it is the roadmap's keyed collection. *Proposed:* later, after L1, L2 and L6.

### L8: A node with sub-nodes in fewer allocations

- **Idea:** keep a node's sub-node stamps and its `told` record inline in the node's allocation instead of a
  24-byte box and an `Arc`, and a child's read masks inline with its parent list; readers reach the
  stamps through the parent they already hold.
- **Evidence:** creation +6.6% at 64 sub-nodes (`versions`); 9.2 allocations per node (spec §15); Solid
  2.0 found its target construction "the #2 store cost" in a creation profile and pre-shapes it.
- **Expected effect:** −2 allocations per node with sub-nodes and −1 per partial reader; lita creates
  such nodes at every graph edit. Reaching the stamps through the parent adds a dependent load per
  filtered release, the kind of cost `parent-filter` paid in the drain: measure both.
- **Guarantees at risk:** none intended; the node's size (the record crossed glibc's 1 024-byte
  boundary once, `versions`), O5's layout.
- **Cost:** small to medium; with O1 and O5.

### L9: Partial writes of large values

- **Idea:** first measure a one-sub-node write against the value's size (8 bytes, 1 KiB, a 10 000-element
  `Vec` per sub-node). If the clone shows, compare two remedies: `Arc` or `imbl` fields by convention
  (documentation, and `imbl` in place of `im` in spec §6.1), or one value cell per sub-node, read together
  under the node's lock.
- **Evidence:** spec §6.1 (`modify` clones); Solid 2.0's copy-on-write of only the written path;
  `imbl`'s O(1) clone and O(log n) update.
- **Expected effect:** none for small `Copy` sub-nodes; O(size of the sub-node) instead of O(size of the value)
  for large ones.
- **Guarantees at risk:** §5 (one value cell), §6.1 (values replaced, never mutated), §11.4 step 5
  (the stamp after the value); per-sub-node cells risk torn reads across sub-nodes.
- **Cost:** measuring is small; per-sub-node cells large. *Proposed:* measure only, then decide.

## Sources

- Solid 2.0 `createStore`: https://docs.solidjs.com/v2/reference/stores/create-store
- Solid 2.0 `createProjection`: https://docs.solidjs.com/v2/reference/stores/create-projection
- Solid 2.0 cheatsheet: https://cdn.jsdelivr.net/npm/solid-js@2.0.4/CHEATSHEET.md
- Solid 2.0 store source: https://cdn.jsdelivr.net/npm/@solidjs/signals@2.0.4/dist/observe/store/store.js
- Solid 1.x store source: https://cdn.jsdelivr.net/npm/solid-js@1.9.20/store/dist/store.js
- Solid 1.x `createSelector`: https://cdn.jsdelivr.net/npm/solid-js@1.9.20/dist/solid.js
- Solid 2.0 releases: https://github.com/solidjs/solid/releases/tag/v2.0.0-beta.0
- Stores vs projections, design notes: https://hackmd.io/@0u1u3zEAQAO0iYWVAStEvw/r14wNoTBll
- Vue 3.5 announcement: https://blog.vuejs.org/posts/vue-3-5
- Vue 3.6.0-rc.1 release notes: https://newreleases.io/project/github/vuejs/core/release/v3.6.0-rc.1
- Vue reactivity source: https://cdn.jsdelivr.net/npm/@vue/reactivity@3.5.47/dist/reactivity.esm-bundler.js
- Svelte `$state`: https://svelte.dev/docs/svelte/$state
- Svelte proxy source: https://cdn.jsdelivr.net/npm/svelte@5.60.2/src/internal/client/proxy.js
- MobX observable objects: https://cdn.jsdelivr.net/npm/mobx@7.1.8/src/types/observableobject.ts
- MobX changelog (7.0.0): https://cdn.jsdelivr.net/npm/mobx@7.1.8/CHANGELOG.md
- Preact signals core: https://cdn.jsdelivr.net/npm/@preact/signals-core@1.14.5/src/index.ts
- deepSignal: https://cdn.jsdelivr.net/npm/deepsignal@1.6.0/core/src/index.ts
- Angular signals: https://angular.dev/guide/signals
- Angular `linkedSignal`: https://angular.dev/guide/signals/linked-signal
- Angular Signal Forms models: https://angular.dev/guide/forms/signals/models
- NgRx signals source: https://cdn.jsdelivr.net/npm/@ngrx/signals@22.0.1/fesm2022/ngrx-signals.mjs
- Jotai `selectAtom`: https://jotai.org/docs/utilities/select
- Jotai large objects: https://jotai.org/docs/recipes/large-objects
- Jotai `splitAtom` source: https://cdn.jsdelivr.net/npm/jotai@3.1.0/dist/vanilla/utils/splitAtom.js
- jotai-optics `focusAtom`: https://cdn.jsdelivr.net/npm/jotai-optics@0.4.0/dist/focusAtom.js
- Recoil maintenance: https://github.com/facebookexperimental/Recoil/issues/2288
- Recoil archive status: https://awesome.ecosyste.ms/projects/github.com%2Ffacebookexperimental%2FRecoil
- reselect README: https://unpkg.com/reselect@5.3.0/README.md
- Leptos `reactive_stores`: https://docs.rs/crate/reactive_stores/0.4.4/source/src/lib.rs
- Leptos store fields: https://docs.rs/crate/reactive_stores/0.4.4/source/src/store_field.rs
- Leptos `Patch`: https://docs.rs/crate/reactive_stores/0.4.4/source/src/patch.rs
- Dioxus stores: https://docs.rs/crate/dioxus-stores/0.7.10/source/README.md
- Dioxus subscriptions: https://docs.rs/crate/dioxus-stores/0.7.10/source/src/subscriptions.rs
- Sycamore memos: https://docs.rs/crate/sycamore-reactive/0.10.0-beta.1/source/src/memos.rs
- salsa crate documentation: https://docs.rs/crate/salsa/0.28.7/source/src/lib.rs
- salsa tracked structs: https://docs.rs/crate/salsa/0.28.7/source/src/tracked_struct.rs
- salsa inputs: https://docs.rs/crate/salsa/0.28.7/source/src/input.rs
- Glimmer validators: https://github.com/g13013/glimmer/blob/master/guides/05-validators.md
- Incremental: https://ocaml.org/p/incremental/v0.17.0/doc/incremental/Incremental/index.html
- Incr_map interface: https://ocaml.org/p/incr_map/v0.17.0/src/incr_map/incr_map_intf.ml.html
- Incr_map `Lookup`: https://ocaml.org/p/incr_map/v0.17.0/incr_map/Incr_map/Lookup/index.html
- Reflex.Class: https://hackage.haskell.org/package/reflex/docs/Reflex-Class.html
- futures-signals `VecDiff`: https://docs.rs/crate/futures-signals/0.3.34/source/src/signal_vec.rs
- Signia/tldraw `withDiff`: https://tldraw.dev/reference/state/withDiff
- tldraw `Signal.getDiffSince`: https://tldraw.dev/reference/state/Signal
- timely operator builder: https://docs.rs/crate/timely/0.32.0/source/src/dataflow/operators/generic/builder_rc.rs
- RxJS `partition`: https://cdn.jsdelivr.net/npm/rxjs@7.8.2/src/internal/observable/partition.ts
- Adapton (PLDI 2014): https://people.mpi-sws.org/~hammer/adapton-pldi2014.pdf
- imbl: https://docs.rs/imbl/=7.0.2/
- Rust `Arc` (`PartialEq`): https://doc.rust-lang.org/std/sync/struct.Arc.html
- js-framework-benchmark: https://cdn.jsdelivr.net/gh/krausest/js-framework-benchmark@master/README.md
- lithia sub-nodes round, survey and experiments: [survey](../../ports/survey/literature.md),
  [`versions`](../../ports/experiments/versions.md), [`parent-filter`](../../ports/experiments/parent-filter.md)
- Versions and dates: the npm registry (registry.npmjs.org) and crates.io's API, read on 2026-12-04.
