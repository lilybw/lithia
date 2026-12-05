<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Candidates for round 1 of this hub (see [PROTOCOL.md](PROTOCOL.md)) at [`BASE`](BASE), 1.0.0-rc.3's engine
with outputs and fields (spec §3.7). The round was prepared once at rc.2's engine with sub-nodes (`a1030a6`); that
preparation, O1–O17 and the design track D1–D6, is in this file's history at `7a1b649`. rc.3 has since built
the design track's API, so this reset re-checks every entry against the [profile](survey/profile.md) of the
new `BASE` and adds R1–R6, what rc.3 itself costs. The code and literature surveys of the first preparation
([code](survey/code.md), [literature](survey/literature.md)) still hold for what they cover; the code survey
gains a section on outputs.

Culled by the maintainer on 2026-12-05: every entry as proposed. O8 and O17 need real cores, so they are
measured on her machine. O18–O21 came after the cull, from the [hotspots](survey/hotspots.md) survey,
which adds cycles, locked instructions, allocation sites and kernel time to the profile; she took all four on 2026-12-05. The aim stays what
lita needs from lithia: a cheaper run, cheaper creation and teardown, no allocations or long stalls on the
paths a control plane takes every frame, and outputs that cost little more than the values they change.

## What the profile found

- **rc.3 costs 0.9–5.9% more instructions than rc.2** on every case rc.2 had, and 0–6% more time, within
  noise: a read goes through a `Place` that is not inlined (about 11 instructions more per read), and the
  node record grew by a fat pointer, which sends its allocation down glibc's slower path (`create` +5.9%,
  all of it in the allocator).
- **A source output costs what a sub-node did:** `store-outputs` 61 705 instructions and 9.0 µs against
  `store`'s 57 960 and 8.9 µs, 17 allocations each. A write still visits every reader of the host-node,
  and an output's reader tests three stamps (its sub-node's and the two status stamps) where a sub-node's reader tests one.
- **Emitting costs about 790 instructions an output:** `cell-outputs`, which emits all 32 outputs per run,
  costs 92 261 instructions, 12.8 µs and 89 allocations against `cell`'s 65 809, 10.3 µs and 18. Each emit
  boxes its value twice and allocates before its comparator finds it equal.
- **The rest is rc.2's:** a run costs 4 250–5 000 instructions; the fast path's machinery is 23–33% of
  synchronous cases; `create` is 79% support sweeps and 31.6 allocations per node.

## Summary

Costs rc.3 added, from this profile:

| id | hypothesis | sources | expected effect | risk | cost | decided |
|---|---|---|---|---|---|---|
| R1 | An emit allocates once, and only for a value that changed | profile 3 | `cell-outputs` −15–20 k instructions, 89 → about 25 allocations | §3.7 rules 2–3, §11.4 step 5 | small | **go** |
| R2 | Reads inline through the place | profile 1 | about 11 instructions per read back; `store-split` −1.5 k | none | small | **go** |
| R3 | The node record keeps rc.2's size | profile 1 | `create` back to rc.2 (−5%), 0 allocations more | none | small | **go** |
| R4 | An output's reader tests its sub-node and one told stamp | profile 2 | `stamp_for` 84 → about 60 per reader of an output | §7.6 status stamps | small | **go** |
| R5 | An output's change wakes streams only where one exists | profile 3 | one lock per changed output fewer | §3.7 rule 1 | small | **go** |
| R6 | Outputs past the 60th get sub-nodes of their own | spec §3.7 rule 6, old D5 | a write of one of 100 outputs reruns only its readers | §7.6, §11.4 | small to medium | *later*: when a node needs it |

Engine, carried over from the first preparation (their entries below; numbers are rc.2's, within 6% of
rc.3's):

| id | hypothesis | sources | expected effect | risk | cost | decided |
|---|---|---|---|---|---|---|
| O1 | No support sweep per handle dropped while a chain is built | profile 5, H13 | `create` −50–75% instructions; fewer of its 31.6 allocations per node | §10.1, Lifetimes TLA+ | medium | **go** |
| O2 | Bounded teardown: no sweep stalls the dropping thread for long | BENCHMARKS, `docs/design/freeing.md` | no drop over a set bound on the caller | §10.1, §10.3 | medium–large | *later*: after O1 |
| O3 | A synchronous body runs as a plain call, not a polled future | profile 5 | −20–30% instructions per run | §7.3, §11.4 step 4 | medium | **go** |
| O4 | Records by reference: fewer moves, copies and spills per run | profile 5 | −15–25% instructions per run | none intended | small–medium | **go** |
| O5 | Hot and cold halves of the node record | profile, code 1.1 | fewer cache lines per run; time at many cores | none | small–medium | *later*: after O3, O4, O11 and R3 |
| O6 | A write from outside lithia allocates nothing | first profile 10 | 7 allocations per outside write to 0; `avoidable` −10% | none intended | small–medium | **go** |
| O7 | Batches for writes from tasks lithia did not start | BENCHMARKS, H15 | such writes up to 7× cheaper | §6.2 (behaviour change) | small | *later*: an API decision |
| O8 | The heavy mark spreads steps of any size | code O8, rc.2's core sweep | heavy fan-outs at 4–16 CPUs back to rc.1's times | none (placement) | small | **go** |
| O9 | A height-ordered frontier where joins remain | H11, code 2.3 | framed regions and host-nodes no longer frame readers of unchanged sub-nodes | high: §7.2, Cases T, BV, N | large | *later* |
| O10 | Shared lines and token batches at many cores | H9, H12 | at many cores only | §11.4 steps 1 and 6 | medium + TLA+ | *later*: measure on many cores first |
| O11 | A write reaches only the readers of the sub-nodes it changed | profile 2, 4 | `store` and `store-outputs` −35–45%; flat in the sub-node count | §7.2, §7.6, §11.4 steps 2 and 4, TLA+ | medium + TLA+ | **go** |
| O12 | Status stamps told only where a status can change | code C2 | −100 instructions per store write; one lock fewer | §7.6 | small | **go** |
| O13 | A whole reader tests its parent's version, not every sub-node | code C3 | −13.5 instructions per sub-node per release | §7.6, §11.4 step 5 | small | **go** |
| O14 | Sub-node records allocate once | code C4, C5, lit. L8 | node with sub-nodes −1 allocation, partial reader −2 to −3 | none | small | **go** |
| O15 | Values over 32 bytes replaced in place when unshared | code C6 | store writes allocate as plain writes do | §6.1, §10.3, §11.4 step 1 | small | **go** |
| O16 | Children lists sized once | code C9 | at most one allocation per release of a node with many children | none | small | **go** |
| O17 | Why a second CPU slows creation and wide writes here | first profile 9 | an explanation, then a fix or O8 | none (measurement) | small | **go**: measurement only |
| O18 | Freeing nodes wakes a drop thread once per operation, and the pool grows only with idle cores | hotspots | `store-create` −30% time (its kernel share); no thread switch per node freed | §10.3 | small | **go** |
| O19 | Reads without a lock round trip | hotspots | a third of locked instructions; `store-split`, `store` and every reader cheaper | §6.1, §11.4 step 1 | medium | **go** |
| O20 | Subscribers in a list pruned lazily, not a sorted map walked per release | hotspots | `store` −10%; every release of a node with many readers | none intended | small | **go** |
| O21 | Token lists that never spill to the heap | hotspots | `broad` 85 → about 35 allocations per write, `deep` 16 → 8 | §11.4 step 6 | small | **go** |
| O22 | A node's body type-erased early, so the engine's generic code is compiled once | profile report (compile) | release build 6–25 ms an invocation down by half | none (compile time only) | medium | *proposed* |

The first preparation's design track is settled by rc.3: outputs are cells of their own beside the host-node's
value, each `emit` and each write of an output names its sub-node (D1 and D2 for outputs), and several outputs are
sub-nodes with partial items (D3). D1 stays open only for a whole-value write through the access module's diff,
which lithia's own API no longer makes. D4 and D6 carry over as *later*; D5 is now R6.

Order:

1. **Wave 1, small and independent:** R1–R5 (each in its own file: `graph/outputs.rs`, `place.rs`,
   `graph/node.rs`, `graph/ports.rs`), O12–O16, and O17 (measurement only).
2. **Wave 1, medium:** O11 (with TLA+; it now serves outputs as much as sub-nodes), O1 (with TLA+), O3, O4, O6
   and O8.
3. **Wave 2, on what wave 1 shows:** O5 and O2; then O9 if framing has become the larger share, which O11
   makes likelier for host-nodes.

## Entries

### R1: An emit allocates once, and only for a value that changed

- **Idea:** an emit boxes its value in an `Arc<dyn Any>`, which landing downcasts, unwraps and boxes again
  in an `Arc<T>`, and an output's comparator then finds most emits equal and drops the new box. Land the
  first box as it is (`Arc::downcast` gives the `Arc<T>`), and compare before boxing: the sink can hold
  the host-node's outputs, so `emit` compares with the output's current value and records only a change;
  an equal emit then costs a compare.
- **Evidence:** `cell-outputs` spends 25 241 instructions in `outputs: emit and land` for 32 emits, 31 of
  them equal, and allocates 89 times against `cell`'s 18 (profile 3).
- **Expected effect:** `cell-outputs` −15–20 k instructions, about 25 allocations; it then costs less than
  `cell`, which clones and diffs the whole 256-byte value. Disproved if it saves less than 10 k.
- **Guarantees at risk:** §3.7 rule 3 (an equal emit changes nothing) and rule 5 (pending until emitted a
  different value): comparing at the emit compares against the value the poll sees, which a write may
  replace before the poll ends, so the land must still compare or recheck under the write lock; §11.4 step 5.
- **Cost:** small.

### R2: Reads inline through the place

- **Idea:** `Place::read_or_panic` and `Place::read` are small matches over a node or an output; mark
  them `#[inline]` so `get()` costs what rc.2's did, and keep the output arm out of line.
- **Evidence:** in `store`, `Place::read_or_panic` (2 560) and `Node::read` (4 224) for 128 reads against
  rc.2's 5 412; most of `store-split`'s +1 659 (profile 1).
- **Expected effect:** about 11 instructions per read back; `store-split` −1.5 k, `store` and `cell` −1.4 k.
  Disproved if `store-split` falls by less than 1 k.
- **Guarantees at risk:** none. **Cost:** small.

### R3: The node record keeps rc.2's size

- **Idea:** `outputs: Box<[Arc<dyn AnyOutput>]>` is a fat pointer in every node; hold it behind a thin
  `Option<Box<Outputs>>`, or in the record's cold half with the sub-node records, so a node without outputs
  pays at most one word.
- **Evidence:** `create` +2.8 M instructions per 1 000 nodes, all in the allocator (`_int_malloc` +1.70 M,
  `malloc_consolidate` +0.40 M) with the same allocation count (profile 1).
- **Expected effect:** `create` and `store-create` back to rc.2's counts. Disproved if `create` stays more
  than 2% above rc.2.
- **Guarantees at risk:** none. **Cost:** small; O5 later moves more of the record.

### R4: An output's reader tests its sub-node and one told stamp

- **Idea:** a dependency on an output reads its sub-node and both status stamps, so `stamp_for` takes the
  newest of three stamps per release; keep the newest reserved stamp in one atomic beside the sub-nodes, so
  a reader of one sub-node loads two words. With O12 the reserved stamps rarely move at all.
- **Evidence:** `Ports::stamp_for` 10 752 in `store-outputs` against 7 168 in `store`, 84 per child against
  56 (profile 2).
- **Expected effect:** about −25 instructions per reader of an output on every release of its host-node.
  Disproved if `store-outputs` falls by less than 2 k.
- **Guarantees at risk:** §7.6 (a told status reaches readers of the status stamps), the TLA+
  `OutputsFail` property. **Cost:** small.

### R5: An output's change wakes streams only where one exists

- **Idea:** each changed output locks its change sender to find no stream; keep a flag set when a stream
  subscribes, as the header's `streamed` does for a node.
- **Evidence:** one lock and unlock per changed output per item (profile 3); small in `cell-outputs`,
  larger when many outputs change.
- **Expected effect:** −30–40 instructions per changed output. **Guarantees at risk:** §3.7 rule 1 (an
  output is a stream of items); a stream that subscribes while an item lands must not miss it.
- **Cost:** small.

### R6: Outputs past the 60th get sub-nodes of their own

- **Idea:** a host-node has at most 62 sub-nodes, so outputs past the 60th share the last, and their
  readers run when another of them changes (spec §3.7 rule 6). Give `PortVersions` and a reader's `Read`
  a spill past one word (the first preparation's D5): the stamps already have any length, and only a
  reader of a spilled sub-node pays.
- **Expected effect:** a write of one of 100 outputs reruns only that output's readers.
- **Guarantees at risk:** §7.6, the access module's surface (`PortSet` is `u64`). **Cost:** small to
  medium. **Proposed:** later, when a host-node needs more than 60 outputs.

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
  survey lists them; sub-nodes added only an inlined test of `tell`.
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
  together and box the rare state (keyed, generators, `WHOLE` waits, diagnostics, sub-nodes).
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
- **Where the time goes:** framing is 13% of `diamonds`, 17% of `tree`, 27% of `avoidable`. With sub-nodes it
  matters more: below a join, every reader of an unchanged sub-node gets an entry that settles unchanged,
  about 1 359 instructions per reader and 1 300 per node below it, and a derived node with several
  outputs frames all its readers before its body decides which outputs change, which O11 cannot avoid.
- **Expected effect:** framing's share roughly halved; readers of unchanged outputs no longer framed.
- **Guarantees at risk:** high: §7.2's framing, Cases T, BV and N. **Cost:** large, with TLA+.
- **Proposed:** later, once O3, O4 and O11 have shrunk the rest.

### O10: Shared lines and token batches at many cores

- **Idea:** no writes to lines every run of a write shares; token changes batched per thread or walk.
- **Evidence:** rc.2's synchronous cases do not grow with cores on a 16-core machine; no measured problem.
- **Proposed:** later: measure on a many-core machine, or once lita writes from many threads at once.

### O11: A write reaches only the readers of the sub-nodes it changed

- **Idea:** a node with sub-nodes keeps each subscriber's read mask beside it (a variant of `Subscribers`, so
  nodes without sub-nodes keep theirs). A write gathers, frames and releases only the subscribers whose mask
  meets the sub-nodes the batch changed, or that read a status stamp the delivery told; framing and the
  release use the same list, so a counted release still reaches exactly the children its framing
  counted. A derived node's own releases filter the same way by its run's changed sub-nodes. A first step
  tests each subscriber's mask before upgrading it; a second keeps the subscribers grouped by mask, so
  a write never visits a reader of another sub-node, which pays only with hundreds of readers per node.
- **Where the time goes:** in `store` the release visits all 128 readers: `Subscribers::live` upgrades
  each (6 837 instructions per write), `release_children` and `Ports::stamp_for` test each (17 685); about
  218 per reader of an unchanged sub-node, 1 359 when framed, plus 1 300 per node below.
- **Expected effect:** a write to one sub-node of 62 with a reader each: 24 k → about 12.5 k instructions
  solo, 100 k → about 27 k framed; `store` −35–45%; the `fields` series flat in the field count; the
  store's tail closer to `store-split`'s. Disproved if the framed store write falls by less than 50%.
- **Guarantees at risk:** §7.2 (a write frames its whole downstream region), §7.6 (filtered releases),
  §11.4 steps 2 and 4. TLA+: `PortsPrecise`, `AbsorbedReleased` and `ScopeConsistent` on the sub-nodes models
  with the filter moved to the parent; the loom sub-nodes model.
- **Cost:** medium, plus a change to the sub-nodes models.

### O12: Status stamps told only where a status can change

- **Idea:** skip telling on a plain source node's writes, whose status is `Ready` until disposal; elsewhere
  compare the phase word with an atomic copy of the phase last told and lock only on a difference.
- **Evidence:** telling locks a mutex on every release of a node with sub-nodes, about 100 instructions per
  write; the store case has no reader of a status stamp.
- **Expected effect:** −100 instructions per store write, −90 per release of a derived node with sub-nodes;
  one lock fewer under the scheduling lock.
- **Guarantees at risk:** §7.6 (every release carries a told change); the TLA+ `Tell` covers more sites
  than the engine's, so dropping one that never finds a change keeps the models; the lock-free check
  needs a loom model. **Cost:** small.

### O13: A whole reader tests its parent's version, not every sub-node

- **Idea:** a reader without `reads` of a node with sub-nodes reads every sub-node, and `stamp_for` and
  `parents_changed_since` load each sub-node's stamp to find the newest, which is the parent's version.
  Mark such a read and take the version.
- **Evidence:** 13.5 instructions per sub-node per release; 730 per write for one whole reader of a 62-sub-node
  store.
- **Expected effect:** that cost to a constant; −6% on such a write at 62 sub-nodes.
- **Guarantees at risk:** §7.6 (the version is the newest sub-node's stamp), §11.4 step 5 (sub-node stamps
  land before the version). **Cost:** small.

### O14: Sub-node records allocate once

- **Idea:** the sub-node stamps in one `Arc<[Atomic<Stamp>]>` instead of an `Arc` of a boxed slice; a
  reader's box without the 32-byte slot only a node with sub-nodes uses; partial readers built without the
  two temporary copies of their masks.
- **Evidence:** a node with sub-nodes makes 3 extra allocations, a partial reader 4, two of them freed at
  once; a store with 62 readers costs 5.1% more instructions to create than a plain source with 62
  readers, 8.1% at 8.
- **Expected effect:** −1 allocation per node with sub-nodes, −2 to −3 per partial reader, −1 dependent load
  per reader per release, −32 bytes per reader; `store-create` −3–5%. Disproved if `store-create` moves
  by less than 2%.
- **Guarantees at risk:** none. **Cost:** small.

### O15: Values over 32 bytes replaced in place when unshared

- **Idea:** a write replaces its value in place only if it is unshared, at most 32 bytes and drops
  inline (`IN_PLACE_LIMIT`); a larger unshared value gets a new `Arc`. Move it into its `Arc` instead,
  for nodes with sub-nodes at least.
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
  subscribers, nodes without sub-nodes included. **Guarantees at risk:** none. **Cost:** small.

### O17: Why a second CPU slows creation and wide writes here

- **Idea:** measure before changing anything. On this two-vCPU machine, `create` takes 6.2 ms at 1 CPU
  and 14.0 ms at 2, `store-create` 0.56 and 1.09 ms, `store-all` 65 and 143 µs, `broad` 517 and 662 µs,
  with the same allocations. Count hand-offs and drop-thread work per iteration at 1 and 2 CPUs (the
  scheduling round's `handoffs.py`), and repeat on a machine with real cores, to tell lithia's placement
  from a guest's two vCPUs sharing one core.
- **Expected effect:** a cause and, if it is lithia's, a hypothesis for wave 2 or a scope for O8.
- **Guarantees at risk:** none: measurement only. **Cost:** small.

### O18: Freeing nodes wakes a drop thread once per operation

- **Idea:** the nodes `store-create` lets go seem to reach lithia's drop pool a parcel at a time, each waking
  a drop thread; the experiment first finds where they are posted, then gathers an operation's parcels and
  wakes once, as `create`'s single sweep appears to.
  The watcher adds a thread when the queue stalls for 10 ms; on a machine whose cores are all busy that only
  adds threads that cannot run. Add threads only while a core is idle, or cap them at the cores the process
  may use.
- **Evidence:** `store-create` at one CPU spends 208 of 682 µs of CPU per iteration in the kernel, with about
  405 thread switches; six drop threads switched about 380 000 times each. `create`, which frees its 1 000
  nodes in one sweep, switches three times (hotspots).
- **Expected effect:** `store-create` −25–30% at one CPU, no thread switch per node freed. Disproved if its
  kernel time stays above 10%.
- **Guarantees at risk:** §10.3 (where and when drops run; a drop that blocks holds up no later drop).
- **Cost:** small.

### O19: Reads without a lock round trip

- **Idea:** `Node::read` takes and releases the value cell's lock and clones the value's `Arc`; reads are the
  largest source of locked instructions. Candidates, measured against each other: a value of at most eight
  bytes that is `Copy` held in an atomic word (one load per read, no `Arc`); a read inside a body that borrows
  under the run's own guarantees instead of cloning; an epoch-based cell whose readers take no lock.
- **Evidence:** `Node::read` 17.7% of locked instructions on average and `Node::commit` 11.5%; value storage
  and equality 31.7% of locked instructions against 9.4% of instructions (hotspots).
- **Expected effect:** up to four locked instructions fewer per read; `store-split` −10%, `store` and `cell` −5%;
  more at many cores, where the cell's line moves between them. Disproved if `store-split` falls by less
  than 5%.
- **Guarantees at risk:** §6.1 (every read sees the newest committed value), §11.4 step 1 (the value cell's
  lock in the lock order), §10.5 (reads of ghosts). **Cost:** medium.

### O20: Subscribers in a list pruned lazily

- **Idea:** a node's subscribers are a `BTreeMap` by id, and each release walks it with `extract_if` to drop
  dead entries; keep them in a vector, with removals marked and the vector compacted when marks pass a share,
  so a release walks a dense list. O11 and O16 change the same walk.
- **Evidence:** the map's `extract_if` 3.1% of instructions on average, 11.6% of `store`; the `live` filter
  another 1.1% (hotspots).
- **Expected effect:** `store` −10%, `store-projections` −5%. Disproved if `store` falls by less than 5%.
- **Guarantees at risk:** none intended; unsubscribing must stay cheap when many children go at once, which
  is why the map replaced a vector (BENCHMARKS, freeing many children). **Cost:** small.

### O21: Token lists that never spill to the heap

- **Idea:** the fast path gathers the epoch tokens its runs close in a `SmallVec` of two (`Held::append`),
  which spills about nine times per write of `deep` and 51 times per write of `broad`. Keep a spare buffer
  per thread, as runs reuse their records, or size the inline space to what a step closes.
- **Evidence:** `Held::append` (`graph/epoch.rs:152`) is 59% of `broad`'s 85 allocations per write and half
  of `deep`'s 16 (hotspots).
- **Expected effect:** `broad` 85 → about 35 allocations per write, `deep` 16 → about 8; a few hundred
  instructions per write. Disproved if allocations fall by less than 40% on `broad`.
- **Guarantees at risk:** §11.4 step 6 (closes coalesced per epoch). **Cost:** small.

### O22: A node's body type-erased early

- **Idea:** each `node!` body is a closure of its own type, so the engine's generic code (run futures,
  nodes, commits) is compiled again for every node. Put the body behind a `dyn` call at the boundary, so
  the engine's code is compiled once per value type.
- **Evidence:** the suite's compile stage on `BASE` (survey/profile/cloud): checking an invocation takes
  0.9–7.0 ms, the macro itself at most a fifth of it; a release build takes 6–25 ms an invocation, so a
  thousand derived nodes add about 10 s.
- **Expected effect:** release build per invocation halved; run time unchanged within 1% (one indirect
  call a run). Disproved if the release build falls by less than 25%.
- **Guarantees at risk:** none (compile time only). **Cost:** medium.

## The design track, what is left

### D4: Nested fields flattened into the sub-node set

- **Idea:** `node!(pos: (x: 0.0, y: 0.0), vel: …)` gives each leaf a sub-node; `pos` as a dependency reads the
  mask of its leaves; a write of `pos` stamps those that changed. A field of a type declared elsewhere
  stays one sub-node, since there is no derive to see inside it.
- **Evidence:** Leptos and Dioxus pay a path tree, hashing and an ancestor walk per read and write for
  nesting; `stamp_for` already takes the newest stamp over any mask.
- **Expected effect:** a nested read costs what a flat one does; leaves count against the sub-node limit.
- **Proposed:** later: it is part of the store syntax, whose open questions the maintainer has.

### D6: A keyed node that dispatches by key

- **Idea:** a node whose value is a keyed collection and whose diff names changed keys; readers made with
  a key register under it, and a write reaches only the readers of changed keys, in O(m log k).
- **Evidence:** Incr_map's `Lookup`, Reflex's `fan`, Solid 2.0's projections; lithia's keyed children
  probe every row's captures when a list's creator reruns (spec §16).
- **Proposed:** later: it is the roadmap's keyed collection, after D1, O11 and D3.

## Also found

Not experiments; each is small and goes with the work it touches.

- **Spec §11.4 step 1 does not list the status stamps' `told` lock,** which four sites take under the
  node's scheduling lock (code survey 1.4). A leaf lock, but the lock order should name it.
- **A keyed node reclaimed with a store's API would keep its old sub-node count and read masks,** which are
  not part of its shape (spec §10.1); harmless while masks are fixed per site (code survey 1.5).
- **Spec §6.1 names the `im` crate,** unmaintained since 2022-04; `imbl` is the maintained fork.
- **The harness's store cases are lithia's own idiom against each library's:** Leptos's and Dioxus's
  stores indexed by field, Sycamore's selectors. No published benchmark separates these mechanisms
  (literature survey 6), so these are the only figures that compare them.
