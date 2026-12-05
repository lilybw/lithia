<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# subscriber-list (O20): subscribers in a list pruned lazily

Branch `research/rc3-optimizations/subscriber-list`, from `BASE` (`8ecc78c`).

## Hypothesis

A node's subscribers (`Subscribers`, `graph/sched.rs`) are a sorted `SmallVec` of two while few and a
`BTreeMap` by id past 32, and every release gathers its children with `Subscribers::live`, which walks the
map with `retain` (`extract_if`) to upgrade each `Weak` and prune freed ones.

- **Evidence** (survey/hotspots.md): the map's `extract_if` is 3.1% of instructions averaged over the 14
  cases and 11.6% of `store` (6 837 per iteration for one release of 128 children, about 53 per child); the
  inline list's `retain` another 1.1%.
- **Expected:** one list in id order for any count, walked densely, cuts the walk to the upgrade and a few
  instructions per child: `store` −10%, `store-projections` −5%; `store-outputs`, `cell`, `cell-outputs`
  and `broad` (one release of 128 or 1 000 children per iteration) fall too; cases whose nodes have at most
  32 children change little.
- **Disproved** if `store` falls by less than 5%, or if freeing many children of one node (spec bench rows
  `creation`, `rebuild`, `wide-creation`, `last-handle`) slows beyond noise: the map replaced a `Vec` because
  `Header::unsubscribe` scanned it, making freeing n children of one node quadratic (BENCHMARKS.md, v0.4.0).

## Design

- `Subscribers` becomes one `SmallVec<[(NodeId, Option<WeakNodeRef>); 2]>` in id order, two inline as now,
  and a count of removed entries.
- **Insert:** children are linked as they are created, so ids arrive in order and go at the end; an id out
  of order is placed by binary search, and an id already there (a re-link) replaces its entry.
- **Remove** (`Header::unsubscribe`): binary search, and the entry's `Weak` is taken, marking it, in
  O(log n). Once marked entries are half the list, it is compacted in one pass, so freeing n children of
  one node costs O(n log n) in all, as the map did, without the map's per-node allocations.
- **Release** (`live`): one pass over the list upgrades each live `Weak` into the children list and drops
  freed and marked entries, compacting in place.
- `is_empty` counts unmarked entries; order and pruning are those of `BASE` (spec §7.5's tie order by id).

How it combines with `children-reserve` (O16): independent of it; O16 reserves the children list
`live` fills, which this list's length gives exactly, so the two stack without conflict (the list's
length counts marked entries until the pass, as the map counted freed ones).

## Guarantees

None intended. The same children in the same id order, pruned of the same freed nodes at each release;
`unsubscribe`'s "last subscriber left" test (spec §12, unread memos) counts the same entries. No TLA+ model
covers how subscribers are stored.
