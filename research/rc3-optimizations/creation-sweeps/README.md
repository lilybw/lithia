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
