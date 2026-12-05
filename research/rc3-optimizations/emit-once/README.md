<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `emit-once`: an emit allocates once, and only for a value that changed (R1)

Branch `research/rc3-optimizations/emit-once`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

An emit boxes its value in an `Arc<dyn Any>`; landing downcasts it, unwraps it and boxes it again in an
`Arc<T>`, and the output's comparator then finds most emits equal and drops the new box. `cell-outputs`
emits all 32 outputs every run, 31 of them equal: `outputs: emit and land` is 25 241 of its 92 261
instructions, and it allocates 89 times per iteration against `cell`'s 18 ([profile](../survey/profile.md),
finding 3).

Landing the emitted box as it is (`Arc::downcast` gives the `Arc<T>`), and comparing with the output's
value at the emit, so that an equal emit is never boxed or recorded, leaves one allocation per changed
output and a compare per equal one.

- **Moves:** `cell-outputs` −15 to −20 k instructions per iteration, and about 25 allocations instead of
  89; it then costs less than `cell`. Time down by about the same share. `store-outputs` (writes of
  source outputs, which never emit) and the cases without outputs within ±0.5%.
- **Disproved if** `cell-outputs` saves less than 10 k instructions per iteration.

## Design

- `graph/outputs.rs`:
  - The sink a run enters around each poll of a host-node's body holds, besides the emits, the
    host-node itself when it is a derived host-node. `emit` reaches the output's typed cell through it
    and compares the value with the output's current one, on a clone of that and under a closure guard,
    as the land does. An emit its comparator finds equal is dropped there, in the body, unless the
    output's first emit must land whatever `equals` says (rule 5) or the poll already recorded an emit of
    that output, whose land the later emit must be compared with.
  - Every other emit is recorded as before, boxed once. `OutputCell::land` takes the `Arc<T>`, compares
    it under the write lock as now, and lands it as it is; an equal one goes back to be dropped off the
    protocol, as now.
- Why only a derived host-node compares at the emit: its outputs change only by the items of its
  current run. A source output can be written from outside between the emit and the poll's end, where
  the emit commits (rule 4, Case CB), so a source host-node's emits are all recorded and compared at the
  land, as now; they still allocate once.
- `run/future.rs`, `expand/hosts.rs`: the sink is entered with its host-node, or none.

## Guarantees

- Kept: spec §3.7 rule 2 (emits publish at the poll's end as one item; a superseded run's are discarded),
  rule 3 (an equal emit changes nothing), rule 4 (of a write and an emit, the later to commit is kept:
  a source host-node's emits are compared at the land, under the write lock), rule 5 (pending until
  emitted a different value; the first emit of an always-emitted output lands whatever `equals` says),
  §11.4 step 5 (an output's value and its stamp land under the write lock, in the order they do now),
  §10.3 (a displaced value drops off the protocol).
- Changed, not weakened: a derived host-node's comparator runs in its body's poll, outside the write
  lock, rather than under it at the land. A comparator that panics fails the run as a panicking body
  does, before anything publishes; at BASE it failed the run part-way through the land.
- The argument that nothing changes a derived host-node's output between the emit and the land: a write
  needs a `SourceNode` or a `Setter`, which a derived output never has, and the land of any run other
  than the current one is discarded under the write lock (`runs` moved past it when the current run
  started). A test checks a poll that emits an output twice, equal then different and different then
  equal.
