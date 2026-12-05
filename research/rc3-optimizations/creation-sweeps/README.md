<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# creation-sweeps (O1): no support sweep per handle dropped while a chain is built

Branch `research/rc3-optimizations/creation-sweeps`, from `BASE` (`8ecc78c`).

## Hypothesis

When a node's last anchor falls and no parent of it anchors, its fall raises a starting point and,
outside an operation, sweeps at once (spec §10.1). Building a chain with `fold` drops the previous
handle at every step, so every step sweeps. The sweep's first check of a starting point is an exact
search backward to an anchor that trusts nothing and gives up after 64 nodes: in a chain whose anchor
is further back than that, it always gives up, and the walk that follows finds at once what the search
could not, that the starting point's parent is held by support outside the region.

- **Evidence** (profile, HYPOTHESES O1): lifetime and support are 79% of `create`'s 47.0 M instructions
  per 1 000 nodes, `Search::supported` alone 17 M; 35% of `store-create`; `create` makes 31.6 allocations
  per node, much of it the sweep's work lists growing.
- **Expected:** `create` −50–75% instructions and fewer allocations per node. `store-create`'s share is
  one sweep at the end of each iteration over the 129 nodes it lets go of, which this does not touch, so
  it should move little (HYPOTHESES expected −20–30% from deferring sweeps; the design below does not
  defer them). Cases that create nothing do not move.
- **Disproved** if `create` falls by less than 30%.

## Design

The second option of the entry: a cheaper sufficient test, kept exact.

- **A starting point's check trusts what support holds, while no node writes another.** The exact
  search from a starting point counts a node support holds, other than the starting point itself, as
  supported, as the region's border already does (spec §10.1), but only while no writer edge has ever
  been registered (`ANY_WRITER`, set under the sweep lock by `add_writer`, as `ANY_SCOPED` is by
  scoping). Without writer edges support flows only from older nodes to newer ones (parent to child,
  creator to its generation), so nothing a starting point reaches backward lies downstream of it, and
  a held node there cannot owe its support to the fall being swept.
- A starting point judged supported that is not is caught as at `BASE`: if what it trusted lost support
  through another starting point of the same sweep, that one's region walks through it and checks it
  without trust; if through a fall still to be swept, that sweep's region does.
- Nothing else changes: falls raise the same starting points, sweeps run at the same moments, and the
  region's walk and fixpoint are as before.
- **Left out:** deferring sweeps to the operation's or batch's end. A chain built outside an operation
  has no end to defer to, and a sweep of many starting points gives up on each as one sweep of one does.

## Guarantees

- **§10.1, support is exact.** Kept: support lets go of a node exactly when no anchor reaches it, once
  every sweep has run. The new trust only lets a starting point be judged supported earlier, and every
  case in which that judgement is wrong is a region of another sweep, as above. With a writer edge in
  the process, the check is `BASE`'s.
- **§10.2, §10.3, §11.4.** No change to scoping (a scoped node is never held, so never trusted; the
  search still does not pass one), to when payloads are freed, or to lock order: the test runs inside
  the sweep under the sweep lock.
- **TLA+.** `Lifetimes.tla` gains a constant `TrustStarts`, off in every existing model, which keep their
  counts. With it, a sweep's check of a starting point counts the nodes support holds other than itself
  as supported while no writer is registered. New models turn it on over each `…Fast` model (the
  engine's configuration) and over a writer cycle (`MCTrustWriter`). Undoing each part of the rule (the
  starting point trusts itself; trust despite a writer) must fail `NoLeak`.
- **Spec sentence that changes:** §10.1 "an exact search backward to an anchor, which trusts nothing and
  gives up after 64 nodes" would read "…which counts a node support holds as supported while no node
  writes another, and gives up after 64 nodes".

## As built

Engine commit `6e11dfc`, TLA+ commit `82ebd8b`.

- `support.rs` gains `ANY_WRITER` beside `ANY_SCOPED` (a loom `lazy_static` under `lithia_loom`).
  `add_writer` sets it under the sweep lock, before it pushes the writer edges, when it has targets;
  `sweep` builds the starting points' `Search` with `trust` set while it is clear. `Search::trusted`
  already excludes nodes in the search's region (none, for this search) and `supported` the starting
  point itself, so nothing else changes.
- An edge test, `a_writer_cycle_is_let_go_once_its_source_loses_its_last_handle`: a source `x`, `d` on
  it and `w` on `d` writing `x`; once `x`'s last handle drops, all three are freed. Kept mutation `L1`
  (`.github/scripts/mutations.py`) trusts despite the writer: the test fails (`mutations.py L1`: caught).
- TLA+: `Lifetimes.tla`'s `SweepEnd` computes `still` with `TrustStarts /\ reg = {}`: for each starting
  point, the fixpoint from the anchors and the nodes support holds but itself. The model's `reg = {}`
  (no writer registered now) allows trust in every state the engine's flag (none ever) does and more,
  and its `gaveUp` lets any start be judged lost, so the model's behaviours include the engine's.

## Results

**Correctness.** `check.py full` passed (352 tests; loom 69 and 69). TLC: `--tier quick` 64 of 64, and
all sixteen Lifetimes models in full at their recorded counts (`MCReturn` 23 240, `MCWriter` 66 731,
`MCGeneration` 78 358, `MCScoped` 77 166, `MCKeyed` 53 870, `MCDisposal` 71 693, `MCLateChild`
13 842, their `…Fast` twins, `MCFastRise` and `MCSkip`). New models, every invariant and `LetGoSound`
holding:

| model | states | depth | time |
|---|---:|---:|---:|
| `MCReturnTrust` | 36 236 | 21 | 19 s |
| `MCWriterTrust` | 91 167 | 25 | 48 s |
| `MCGenerationTrust` | 101 792 | 24 | 42 s |
| `MCScopedTrust` | 117 418 | 24 | 67 s |
| `MCKeyedTrust` | 87 735 | 24 | 38 s |
| `MCDisposalTrust` | 93 074 | 24 | 59 s |
| `MCLateChildTrust` | 12 695 | 17 | 10 s |
| `MCTrustWriter` (a writer cycle) | 5 470 | 18 | 3 s |

Only `MCGenerationTrust` (+12) and `MCKeyedTrust` (+5) reach states their `…Fast` twins do not. A chain
`a`, `d1`, `d2` whose `a` and `d2` fall on two threads explores 4 695 states with and without the trust
(a scratch model, not kept): when `d2`'s check trusts `d1` while `a`'s sweep is still to come, it decides
what an exact check would have decided before `a` fell, a state the engine without the change reaches
too. Undoing each part of the rule (`tla_mutations.py` L21–L22): a starting point that trusts itself
fails `NoLeak` on `MCReturnTrust` (25 913 states, 12 s); trust despite a registered writer fails
`NoLeak` on `MCTrustWriter` (184 states, 1 s).

**Instructions** ([instructions/cloud.json](instructions/cloud.json)): `create` 49 804 392 → 19 295 842
per iteration of 1 000 nodes (−61.3%), every other case within ±0.6% (`store-create` −0.2%).

Where `create` went ([cloud/create-phases.txt](cloud/create-phases.txt), callgrind per iteration):
lifetime and support 39.3 M → 9.0 M, `Search::supported` 17.2 M → 0.9 M; the allocator 13.0 M → 5.5 M
(the search's work lists and `keep` no longer grow to 64 nodes per step). What remains of support is
the one sweep that lets go of the chain at the end of each iteration and the freeing it starts.

**Time** ([cloud/ab.json](cloud/ab.json), five interleaved repeats): `create` 6.50 → 2.20 ms at one CPU
(fastest-to-slowest 6 087–13 180 against 1 945–2 622 µs, ratio 0.34) and 13.97 → 10.13 ms at two (11 596–
15 736 against 7 294–11 995 µs, overlapping, so within noise there: `second-cpu`'s guest effect, O17);
99th percentile at one CPU 6.90 → 3.80 ms. Allocations 31 567 → 17 117 per iteration, 31.6 → 17.1 per
node. Every other case within noise, allocations unchanged.

## Conclusion

**Adopt.** The hypothesis holds: `create` falls by 61% in instructions (expected 50–75%, disproved
below 30%) and by 66% in time at one CPU, with 14.5 allocations fewer per node, and no other case
moves. The check stays exact in effect: a trusting check that is wrong is caught by the region of
the sweep still to come, which the models confirm, and in their configurations trust mostly reaches
no state the engine did not reach already. The cost is one flag: in a process where any node has ever
written another, starting points are checked as at `BASE`.

Found on the way:

- The flag is coarse: lita's graphs will have writers, and one writer anywhere turns the trust off for
  good. A finer test would trust a held node behind a starting point unless a writer edge lies
  downstream of the start; a per-node count of writer edges in its subtree, or the trust kept for
  nodes older than every writer's target, are candidates, each needing a model where writers and
  chains mix.
- `store-create` does not move: its support cost is the one sweep that lets go of 129 nodes per
  iteration, which is needed. HYPOTHESES' −20–30% for it assumed deferred sweeps, which this design
  left out: a chain built outside an operation has no end to defer to.
- Spec §10.1's sentence "A sweep first checks each starting point by an exact search backward to an
  anchor, which trusts nothing and gives up after 64 nodes" would read "…which, while no node writes
  another, counts a node support holds as supported, and gives up after 64 nodes"; the CHANGELOG row
  would be `| 10.1 | a starting point's check trusts what support holds while no node writes another |
  research (O1) |`.
