<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Candidates for round 1 of this hub (see [PROTOCOL.md](PROTOCOL.md)) at [`BASE`](BASE), rc.2's engine with
ports. They come from three surveys of `BASE`: the [profile](survey/profile.md) (instructions, time, tail
and allocations of every case, the new store cases included), the [code survey](survey/code.md) (the port
paths and what stores and multiple outputs need from the engine) and the [literature
survey](survey/literature.md) (how other libraries build stores and nodes with several outputs). O1–O10
were written against rc.2 before ports; each is re-checked here, and their numbers are `BASE`'s.

Each entry carries a proposed decision for the culling in phase 2; none is decided yet. The aim is what
lita needs from lithia: a cheaper run, cheaper creation and teardown, no allocations or long stalls on
the paths a control plane takes every frame, and, for rc.3's direction, stores and nodes with several
outputs that cost little more than the fields they change.

## What the surveys found

- **A run costs 4 150–4 950 instructions whatever the shape**, as in rc.2; the fast path's machinery is
  still the largest phase (23–33%) and moving data about two fifths. Ports cost nodes without them under
  1%.
- **A store write visits every reader of the store.** At 32 fields with 4 readers each, a write to one
  field costs 56 533 instructions against 31 155 for the same 4 runs from separate sources; each reader of
  an unchanged field costs about 218 instructions, and about 1 359 when a join anywhere below makes the
  region framed, plus about 1 300 for every node below that reader. The write's time grows by about 50 ns
  per field (1.2 µs at 1 field, 4.3 µs at 62), where Dioxus's store stays at 0.8–1.1 µs.
- **Ports already beat projections** (3.3× fewer instructions than a plain source with a node per field)
  and lose to separate sources by 1.8×.
- **A store write allocates and compares the whole value:** an `Arc` for any value over 32 bytes, a diff
  over every port, and a mutex for the reserved ports though a source's status cannot change.
- **Creation is where lithia is furthest behind:** 47.0 M instructions and 31.6 allocations per node in
  `create` (Sycamore 3, Leptos 10, Dioxus 16), 79% of it support sweeps; a store and its readers 17 000
  instructions and 17 allocations per node.
- **A write's tail is long where it visits many readers:** `store` p99 22.8 µs against a median of 8.8.
- **On this two-CPU machine, creation and wide writes get slower on the second CPU:** `create` 6.2 →
  14.0 ms, `store-all` 65 → 143 µs, `broad` 517 → 662 µs.
- **The node record is 984 bytes** (976 before ports).

## Summary

Engine, independent of any new API:

| id | hypothesis | sources | expected effect | risk | cost | proposed |
|---|---|---|---|---|---|---|
| O1 | No support sweep per handle dropped while a chain is built | profile 6, H13 | `create` −50–75% instructions; fewer of its 31.6 allocations per node | §10.1, Lifetimes TLA+ | medium | **go** |
| O2 | Bounded teardown: no sweep stalls the dropping thread for long | BENCHMARKS, `docs/design/freeing.md` | no drop over a set bound on the caller | §10.1, §10.3 | medium–large | *later*: after O1 |
| O3 | A synchronous body runs as a plain call, not a polled future | profile 2 | −20–30% instructions per run | §7.3, §11.4 step 4 | medium | **go** |
| O4 | Records by reference: fewer moves, copies and spills per run | profile 3 | −15–25% instructions per run | none intended | small–medium | **go** |
| O5 | Hot and cold halves of the node record | profile, code 1.1 | fewer cache lines per run; time at many cores | none | small–medium | *later*: after O3, O4 and O11 |
| O6 | A write from outside lithia allocates nothing | profile 10, code O6 | 7 allocations per outside write to 0; `avoidable` −10% | none intended | small–medium | **go** |
| O7 | Batches for writes from tasks lithia did not start | BENCHMARKS, H15 | such writes up to 7× cheaper | §6.2 (behaviour change) | small | *later*: an API decision |
| O8 | The heavy mark spreads steps of any size | code O8, rc.2's core sweep | heavy fan-outs at 4–16 CPUs back to rc.1's times | none (placement) | small | **go** |
| O9 | A height-ordered frontier where joins remain | profile, H11, code 2.3 | framed regions and nodes with several outputs no longer frame readers of unchanged ports | high: §7.2, Cases T, BV, N | large | *later* |
| O10 | Shared lines and token batches at many cores | H9, H12 | at many cores only | §11.4 steps 1 and 6 | medium + TLA+ | *later*: measure on many cores first |
| O11 | A write reaches only the readers of the ports it changed | profile 2–3, code C1, lit. L2–L3 | store write at 62 fields: −48% solo, −73% framed; flat in the field count | §7.2, §7.6, §11.4 steps 2 and 4, TLA+ | medium + TLA+ | **go** |
| O12 | Reserved ports told only where a status can change | code C2 | −100 instructions per store write; one lock fewer | §7.6 | small | **go** |
| O13 | A whole reader tests its parent's version, not every port | code C3 | −13.5 instructions per port per release | §7.6, §11.4 step 5 | small | **go** |
| O14 | Port records allocate once | code C4, C5, lit. L8 | node with ports −1 allocation, partial reader −2 to −3 | none | small | **go** |
| O15 | Values over 32 bytes replaced in place when unshared | code C6 | store writes allocate as plain writes do | §6.1, §10.3, §11.4 step 1 | small | **go** |
| O16 | Children lists sized once | code C9 | at most one allocation per release of a node with many children | none | small | **go** |
| O17 | Why a second CPU slows creation and wide writes here | profile 9 | an explanation, then a fix or O8 | none (measurement) | small | **go**: measurement only |

The design track, for rc.3's stores and nodes with several outputs (README, items 2 and 3). Each needs
an API the maintainer has not chosen yet, so each is an engine entry and its cost, measured with a
stand-in API through the access module:

| id | hypothesis | sources | expected effect | risk | cost | proposed |
|---|---|---|---|---|---|---|
| D1 | A port write names its ports: write sets instead of a whole-value diff | lit. L1, code C7 | a one-port write compares 1 port of N; k ports written from outside lithia one write instead of k | §6.4, §7.3 item 5, §7.6 | small in the engine, plus the macro | **go**: the entry the store API needs |
| D2 | One value or a cell per port, measured against the value's size | lit. L9, code C8, 2.2 | a decision: one value with `Arc` or `imbl` fields, or per-port cells | §5, §6.1, §11.4 step 5 | small to measure; large to build cells | **go**: measurement only |
| D3 | Several outputs as nodes fed by `emit`, ports underneath | lit. L6, code 2.3, [design/node.md](design/node.md) | a write of 1 output of 8 at half the cost of projections; one node instead of K + 1 | §3.6, §7.3 items 2–4, §9.1, §7.6 | medium in the macro, small in the engine on D1 | **go**: the API is decided (spec §16) |
| D4 | Nested fields flattened into the port set | lit. L4, code 2.7 | a nested read costs a flat one; no path tree at run time | §7.6 reads; README's "no reactive nested fields" | macro only | *later*: with the store syntax |
| D5 | Any number of outputs: a set that spills past one word | lit. L5, code C10, 2.6 | no change up to 64; linear in words above | §7.6, the access module's surface | small to medium | **go**: decided, no limit (spec §16) |
| D6 | A keyed node that dispatches by key | lit. L7 | a row edit or a selection change in a list of n rows: O(changed) instead of O(n) | §7.2, §10.1, Case N, TLA+ | large | *later*: the roadmap's keyed collection |

Proposed order:

1. **Wave 1, small and independent:** O12, O13, O14, O15 and O16 (ports and allocations, each in its own
   engine area, so they stack cleanly), O17 and D2 (measurement only).
2. **Wave 1, medium:** O11 (with TLA+), O1 (with TLA+), O3, O4, O6 and O8; D1 on O15.
3. **Wave 2, on what wave 1 shows:** D3 on D1 and O11; O5 and O2; then O9 if framing has become the
   larger share, which O11 makes likelier for nodes with several outputs.
4. **The design track's API** is decided in [design/node.md](design/node.md) and spec §16 (2026-12-04):
   outputs are nodes fed by `emit`, fields see earlier fields, any number of outputs. D1, D3 and D5 build
   it; D2 is settled for outputs (each in an `Arc` of its own, so its handle is a `DerivedNode`).

## Entries

### O1: No support sweep per handle dropped while a chain is built

- **Idea:** when a node's last anchor falls and it has no anchored parent, support sweeps to decide
  whether anything still reaches it. Building a chain with `fold` drops the previous handle at every
  step, so every step sweeps up to 64 predecessors before giving up. Defer the decision (a sweep at the
  end of the operation or the batch, once for all handles that fell), or keep a cheaper sufficient test
  (a node whose creator's run or a newer node in the same operation still holds it).
- **Where the time goes at `BASE`:** 79.2% of `create`'s 47.0 M instructions per 1 000 nodes;
  `Search::supported` alone 17 M; 35% of `store-create`. `create` makes 31.6 allocations per node, much of
  it the sweep's lists growing; Sycamore makes 3. `lifetime/` is unchanged since rc.2 (code survey 4).
- **Expected effect:** `create` −50–75% instructions and fewer allocations per node; `store-create`
  −20–30%. Disproved if `create` falls by less than 30%.
- **Guarantees at risk:** §10.1 (support is exact: a node is let go exactly when no anchor reaches it),
  and the Lifetimes models' `LetGoSound` and `NoLeak`.
- **Cost:** medium, plus a Lifetimes.tla constant and models.
- **Why lita:** every graph edit and planner rebuild creates nodes.

### O2: Bounded teardown

- **Idea:** split sweeps that free many nodes into bounded slices that continue on lithia's drop
  threads, or hand the whole sweep over once it passes a bound.
- **Where the time goes:** letting go of 10 000 watchers of a hub takes 15–55 ms, varying between runs
  (`docs/BENCHMARKS.md`); `store-create`'s p99 is 1.9× its median at 1 CPU.
- **Guarantees at risk:** §10.1 (when a let-go node is freed), §10.3 (where drops run).
- **Cost:** medium to large. **Proposed:** later, after O1, which changes the sweeps first.

### O3: A synchronous body runs as a plain call

- **Idea:** a synchronous body cannot suspend, yet its run goes through `RunFuture::poll_with`,
  `end_poll`, the fast path's `run_as`, `pause` and `keep`, `context::entered` and a queue of weak node
  references. Give runs of synchronous bodies a direct path: start, call, end, in the writer's loop, with
  the future kept for async bodies and generators.
- **Where the time goes:** the fast path and run tasks phase is 23–33% of every synchronous case, poll
  scaffolding another 7–8%: about 1 300–1 700 instructions per run. The functions are where the code
  survey lists them; ports added only an inlined test of `tell`.
- **Expected effect:** −20–30% instructions per run on `deep`, `broad`, `diamonds`, `tree` and
  `store-all`. Disproved if `deep` falls by less than 10% per run.
- **Guarantees at risk:** §7.3 (a run superseded while its body runs still publishes nothing), §9.1 (a
  panicking body fails its node), §11.4 step 4 (which task polls a body).
- **Cost:** medium.

### O4: Records by reference

- **Idea:** pass releases, served entries and `Work`'s items by reference or index instead of moving
  them; size inline buffers so the common case neither spills nor copies; look at `drain_deferred` and
  `address_releases`, which clones the children list once per extra epoch, first.
- **Where the time goes:** collections and moves are 32–38% of every case, memcpy 2–5%; a `Release` is
  120 bytes.
- **Expected effect:** −15–25% instructions per run. Disproved if `deep` falls by less than 8%.
- **Guarantees at risk:** none intended; the loom models and kept mutations check it.
- **Cost:** small to medium, in many places.

### O5: Hot and cold halves of the node record

- **Idea:** a `u64` node is 984 bytes, 16 cache lines (`Header` 896, `Sched` 440). Put what a run touches
  together and box the rare state (keyed, generators, `WHOLE` waits, diagnostics, ports).
- **Expected effect:** small at 1 CPU; time at many cores and in graphs larger than the cache.
- **Guarantees at risk:** none. **Proposed:** later, after O3, O4 and O11, which change what a run touches.

### O6: A write from outside lithia allocates nothing

- **Idea:** find the 7 allocations of a detached write (a heap profile of `--bench allocs` names them)
  and keep them in reusable or inline storage.
- **Where the time goes:** 10.9% of `avoidable` is the allocator, about 1 080 instructions per write; 7.0
  allocations per detached write at `BASE`, a run on a chain 0.1.
- **Expected effect:** 0 allocations per outside write; `avoidable` −10%; no allocator call on a control
  thread's write. With O15 and O16, a store write allocates no more than a plain one.
- **Guarantees at risk:** none intended. **Cost:** small to medium.

### O7: Batches for writes from tasks lithia did not start

- **Idea:** writes from such tasks get one batch each; batch them at poll boundaries, or offer an
  explicit batch scope that a control thread can use.
- **Where the time goes:** 100 writes cost 99 µs as separate batches against 14 µs in one.
- **Guarantees at risk:** §6.2 (where batches end) for the first; none for an explicit scope.
- **Proposed:** later: an API decision for the maintainer (spec §17 asks it already), and close to the
  scheduled removal of `#[lithia::main]`.

### O8: The heavy mark spreads steps of any size

- **Idea:** rc.2's writer runs a step's runs itself until it measures one as heavy. A per-node mark of
  heavy runs exists already (`Heavy`, `exec/fast_path.rs:44-62`), but `pack` applies it only to steps of
  at most 16 runs (`PACK`), and `parallel` readies 64. Let the mark spread larger steps at once.
- **Where the time goes:** on rc.2's 16-core core sweep, fan-outs of heavy nodes are 4–18% slower than
  rc.1 at 4 to 16 CPUs, and `parallel` 15% at 8.
- **Expected effect:** those cases at or below rc.1's times; synchronous cases unchanged. Needs a
  machine with more than two cores to show.
- **Guarantees at risk:** none: placement only (§11.4 step 4). **Cost:** small.

### O9: A height-ordered frontier where joins remain

- **Idea:** heights at creation, a frontier ordered by height, join counters instead of framing walks,
  for the regions the walk cut-off still frames.
- **Where the time goes:** framing is 13% of `diamonds`, 17% of `tree`, 27% of `avoidable`. With ports it
  matters more: below a join, every reader of an unchanged port gets an entry that settles unchanged,
  about 1 359 instructions per reader and 1 300 per node below it, and a derived node with several
  outputs frames all its readers before its body decides which outputs change, which O11 cannot avoid.
- **Expected effect:** framing's share roughly halved; readers of unchanged outputs no longer framed.
- **Guarantees at risk:** high: §7.2's framing, Cases T, BV and N. **Cost:** large, with TLA+.
- **Proposed:** later, once O3, O4 and O11 have shrunk the rest.

### O10: Shared lines and token batches at many cores

- **Idea:** no writes to lines every run of a write shares; token changes batched per thread or walk.
- **Evidence:** rc.2's synchronous cases do not grow with cores on a 16-core machine; no measured problem.
- **Proposed:** later: measure on a many-core machine, or once lita writes from many threads at once.

### O11: A write reaches only the readers of the ports it changed

- **Idea:** a node with ports keeps each subscriber's read mask beside it (a variant of `Subscribers`, so
  nodes without ports keep theirs). A write gathers, frames and releases only the subscribers whose mask
  meets the ports the batch changed, or that read a reserved port the delivery told; framing and the
  release use the same list, so a counted release still reaches exactly the children its framing
  counted. A derived node's own releases filter the same way by its run's changed ports. A first step
  tests each subscriber's mask before upgrading it; a second keeps the subscribers grouped by mask, so
  a write never visits a reader of another port, which pays only with hundreds of readers per node.
- **Where the time goes:** in `store` the release visits all 128 readers: `Subscribers::live` upgrades
  each (6 837 instructions per write), `release_children` and `Ports::stamp_for` test each (17 685); about
  218 per reader of an unchanged port, 1 359 when framed, plus 1 300 per node below.
- **Expected effect:** a write to one port of 62 with a reader each: 24 k → about 12.5 k instructions
  solo, 100 k → about 27 k framed; `store` −35–45%; the `fields` series flat in the field count; the
  store's tail closer to `store-split`'s. Disproved if the framed store write falls by less than 50%.
- **Guarantees at risk:** §7.2 (a write frames its whole downstream region), §7.6 (filtered releases),
  §11.4 steps 2 and 4. TLA+: `PortsPrecise`, `AbsorbedReleased` and `ScopeConsistent` on the ports models
  with the filter moved to the parent; the loom ports model.
- **Cost:** medium, plus a change to the ports models.

### O12: Reserved ports told only where a status can change

- **Idea:** skip telling on a plain source node's writes, whose status is `Ready` until disposal; elsewhere
  compare the phase word with an atomic copy of the phase last told and lock only on a difference.
- **Evidence:** telling locks a mutex on every release of a node with ports, about 100 instructions per
  write; the store case has no reader of a reserved port.
- **Expected effect:** −100 instructions per store write, −90 per release of a derived node with ports;
  one lock fewer under the scheduling lock.
- **Guarantees at risk:** §7.6 (every release carries a told change); the TLA+ `Tell` covers more sites
  than the engine's, so dropping one that never finds a change keeps the models; the lock-free check
  needs a loom model. **Cost:** small.

### O13: A whole reader tests its parent's version, not every port

- **Idea:** a reader without `reads` of a node with ports reads every value port, and `stamp_for` and
  `parents_changed_since` load each port's stamp to find the newest, which is the parent's version.
  Mark such a read and take the version.
- **Evidence:** 13.5 instructions per port per release; 730 per write for one whole reader of a 62-port
  store.
- **Expected effect:** that cost to a constant; −6% on such a write at 62 ports.
- **Guarantees at risk:** §7.6 (the version is the newest value port's stamp), §11.4 step 5 (port stamps
  land before the version). **Cost:** small.

### O14: Port records allocate once

- **Idea:** the port stamps in one `Arc<[Atomic<Stamp>]>` instead of an `Arc` of a boxed slice; a
  reader's box without the 32-byte slot only a node with ports uses; partial readers built without the
  two temporary copies of their masks.
- **Evidence:** a node with ports makes 3 extra allocations, a partial reader 4, two of them freed at
  once; a store with 62 readers costs 5.1% more instructions to create than a plain source with 62
  readers, 8.1% at 8.
- **Expected effect:** −1 allocation per node with ports, −2 to −3 per partial reader, −1 dependent load
  per reader per release, −32 bytes per reader; `store-create` −3–5%. Disproved if `store-create` moves
  by less than 2%.
- **Guarantees at risk:** none. **Cost:** small.

### O15: Values over 32 bytes replaced in place when unshared

- **Idea:** a write replaces its value in place only if it is unshared, at most 32 bytes and drops
  inline (`IN_PLACE_LIMIT`); a larger unshared value gets a new `Arc`. Move it into its `Arc` instead,
  for nodes with ports at least.
- **Evidence:** a `[u64; 8]` store write allocates once more than a `[u64; 4]` one, about 120
  instructions; every store of more than four `u64` fields allocates on every write.
- **Expected effect:** store writes allocate as plain writes do; plain nodes with large values gain too.
- **Guarantees at risk:** §6.1 (values never mutated where readers can see them: only when no reader
  holds the `Arc`), §11.4 step 1 (the value cell's lock is held for the move), §10.3 (only values that
  drop inline). **Cost:** small.

### O16: Children lists sized once

- **Idea:** `Subscribers::live` gathers a release's children into a `SmallVec` that grows by doubling;
  reserve the subscriber count first.
- **Evidence:** 10 allocations per store write with 8 readers, 13 with 62, the same release otherwise; a
  hub of 1 000 grows its list about nine times per release (`broad` makes 85 allocations per write).
- **Expected effect:** at most one allocation per release of a node with more than two live
  subscribers, nodes without ports included. **Guarantees at risk:** none. **Cost:** small.

### O17: Why a second CPU slows creation and wide writes here

- **Idea:** measure before changing anything. On this two-vCPU machine, `create` takes 6.2 ms at 1 CPU
  and 14.0 ms at 2, `store-create` 0.56 and 1.09 ms, `store-all` 65 and 143 µs, `broad` 517 and 662 µs,
  with the same allocations. Count hand-offs and drop-thread work per iteration at 1 and 2 CPUs (the
  scheduling round's `handoffs.py`), and repeat on a machine with real cores, to tell lithia's placement
  from a guest's two vCPUs sharing one core.
- **Expected effect:** a cause and, if it is lithia's, a hypothesis for wave 2 or a scope for O8.
- **Guarantees at risk:** none: measurement only. **Cost:** small.

## The design track

What the surveys recommend for stores and several outputs, as recommendations, not decisions: keep one
value with a stamp per port (spec §7.6), which is the only family surveyed that gives a reader of several
ports a consistent value without per-read lookups or first-use allocations; give it what the per-key
families have, a write that reaches only the readers of the ports it changed (O11) and a write that names
its ports (D1); and build several outputs as ports with partial items (D3), not as projection nodes or as
several nodes, which no surveyed system keeps consistent.

### D1: A port write names its ports

- **Idea:** a port write (`pos.x.set(v)`), a draft of several ports, and an item that emits some ports
  each carry the set of ports written. The commit compares only those, each with its own `PartialEq`, and
  stamps the changed ones; the node's diff serves whole-value writes only. The engine takes a port set
  beside the value at commit; the macro generates a comparator per port.
- **Evidence:** at `BASE` a one-field write clones the whole value and diffs every port, about 6.5
  instructions a port (370 at 62); Solid 2.0's setter visits O(written) nodes; salsa's input setter stamps
  its field without comparing. Several port writes from a task lithia did not start are one batch each
  today, 7 allocations apiece.
- **Expected effect:** with O15, a one-port write of a store of `Copy` fields costs a plain write plus a
  copy of the value; a draft of k ports is one write. Disproved if a one-port write of a 62-port store
  saves less than 300 instructions.
- **Guarantees at risk:** §6.4 (an equal write is no run, now per port), §7.3 item 5, §7.6.
- **Cost:** small in the engine; the API is the maintainer's.

### D2: One value or a cell per port

- **Idea:** measure a one-port write against the value's size (8 bytes, 1 KiB, a 10 000-element `Vec` in
  one port), with D1 and O15, to decide between one value (heap fields as `Arc` or `imbl`, by convention)
  and a value cell per port.
- **Evidence:** one value keeps a reader of several ports consistent; cells cost P allocations at creation
  and break spec §5's one value per node; a store with heap fields clones them all on every write today.
- **Expected effect:** a decision with numbers. Spec §6.1 recommends `im`, which has had no release since
  2022-04; `imbl` is its maintained fork.
- **Guarantees at risk:** none while measuring. **Cost:** small.

### D3: Several outputs as ports with partial items

- **Idea:** a derived node's body names its outputs and emits some of them per item (`emit`); an item is
  a write set over the previous value (D1); outputs not emitted keep their values, and their readers do
  not run. It replaces a projection node per output, and gives lithion's `cell!` its outputs without a
  second macro.
- **Evidence:** `cell` at `BASE` (a derived node with 32 outputs as ports, one changing per write, 4
  readers each) costs 63 287 instructions; a store of 32 fields with a projection node per field costs
  188 229 for the same readers' runs (`store-projections`); the ports round measured 29 516 against 64 477
  at 8 outputs. Readers of unchanged outputs are still framed with the node (code
  survey 2.3), which only O9 removes.
- **Expected effect:** a write of 1 output of 8 at half the cost of projections, −20% when all change;
  one node instead of K + 1. Disproved if it costs more than 60% of projections.
- **Guarantees at risk:** §7.3 items 2–4 (a partial item publishes as one item; a superseded run publishes
  nothing), §3.6 (a `yield` of a partial item), §9.1 (a panic fails every output), §6.4, §7.6.
- **Cost:** medium in the macro, small in the engine on D1.

### D4: Nested fields flattened into the port set

- **Idea:** `node!(pos: (x: 0.0, y: 0.0), vel: …)` gives each leaf a port; `pos` as a dependency reads the
  mask of its leaves; a write of `pos` stamps those that changed. A field of a type declared elsewhere
  stays one port, since there is no derive to see inside it.
- **Evidence:** Leptos and Dioxus pay a path tree, hashing and an ancestor walk per read and write for
  nesting; `stamp_for` already takes the newest stamp over any mask.
- **Expected effect:** a nested read costs what a flat one does; leaves count against the port limit.
- **Proposed:** later: it is part of the store syntax, whose open questions the maintainer has.

### D5: More than 62 value ports

- **Idea:** `PortSet` stays one `u64` up to 62 value ports and spills to a boxed bitset above, in a reader's
  `Read` and the diff's result; nothing new in `Release`, whose every byte costs plain nodes (the ports
  round's rejected `parent-filter`: +1.2–3%). The stamps already have any length.
- **Options:** a `u128` set (126 ports; two words in every commit's result, plain nodes included);
  reserved ports as flags (64); or grouping fields on one port (lossy but sound).
- **Proposed:** later, when a store needs more than 62 fields; D4 brings that sooner.

### D6: A keyed node that dispatches by key

- **Idea:** a node whose value is a keyed collection and whose diff names changed keys; readers made with
  a key register under it, and a write reaches only the readers of changed keys, in O(m log k).
- **Evidence:** Incr_map's `Lookup`, Reflex's `fan`, Solid 2.0's projections; lithia's keyed children
  probe every row's captures when a list's creator reruns (spec §16).
- **Proposed:** later: it is the roadmap's keyed collection, after D1, O11 and D3.

### Choices the design track needs from the maintainer

These are open; the surveys' recommendations are marked as such where they make one.

1. **What a port is to its user:** a node handle and an index, cloned like a handle and anchoring the
   node, or a view borrowed from the node. A dependency on `node.x` resolves to a mask in the macro
   either way, at no cost when it runs.
2. **The store syntax's open questions** (asked on 2026-12-03): closures as port values, async ports,
   options after ports, shorthand fields, more than 62 ports.
3. **How a body names and emits outputs** (D3), and whether a failed output fails the node (it does
   today, through the reserved ports).
4. **Nested fields** (D4) and **collections**, which no surveyed store treats as fields: one port, keyed
   child nodes, or D6.

## Also found

Not experiments; each is small and goes with the work it touches.

- **Spec §11.4 step 1 does not list the reserved ports' `told` lock,** which four sites take under the
  node's scheduling lock (code survey 1.4). A leaf lock, but the lock order should name it.
- **A keyed node reclaimed with a store's API would keep its old port count and read masks,** which are
  not part of its shape (spec §10.1); harmless while masks are fixed per site (code survey 1.5).
- **Spec §6.1 names the `im` crate,** unmaintained since 2022-04; `imbl` is the maintained fork.
- **The harness's store cases are lithia's own idiom against each library's:** Leptos's and Dioxus's
  stores indexed by field, Sycamore's selectors. No published benchmark separates these mechanisms
  (literature survey 6), so these are the only figures that compare them.
