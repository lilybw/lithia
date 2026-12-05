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

## As built

Engine commit `7a923bf`, as designed. The pass that releases and compacts is one hand-written loop over
the list's slice (`Subscribers::keep`), swapping survivors forward and truncating once. Two unit tests
replace the map's: removing every other one of 1 000 subscribers from the end keeps marks below half the
list and a re-linked id takes its place back; three ids inserted out of order come out in id order.

## Results

`check.py full` passed (351 tests; loom 69 and 69). Not a part TLA+ models.

**Instructions per iteration** ([instructions/cloud.json](instructions/cloud.json)):

| case | `BASE` | branch | change |
|---|---:|---:|---:|
| store | 58 362 | 57 449 | −1.6% |
| store-outputs | 61 754 | 60 731 | −1.7% |
| cell | 65 367 | 64 842 | −0.8% |
| cell-outputs | 92 589 | 90 221 | −2.6% |
| store-all | 559 009 | 555 920 | −0.6% |
| store-create | 2 298 056 | 2 223 876 | −3.2% |
| broad | 4 247 334 | 4 233 628 | −0.3% |
| the rest | | | −0.3% to +0.2% |

**Attribution** on `store` (`survey/profile_run.py`, `survey/callgrind_cost.py`): the map's `extract_if`
(6 837 per iteration) and the `live` wrapper around it (112) became `Subscribers::live`, 5 498: the walk
over 128 children went from 54 to 43 instructions a child. The 43 that remain are the `Weak::upgrade`, a
compare-and-swap loop on the child's count, and the push into the children list, which any list pays;
the hotspot table's 11.6% for `extract_if` counted them as the map's. The whole iteration fell 1 397 in
this profile (−2.4%).

**Allocations per iteration** ([cloud/ab.json](cloud/ab.json)): `store-create` 2 148 → 2 129, the map's
nodes for a store of 128 readers gone; nothing else moved (the other cases build their hubs once).

**Time** ([cloud/ab.json](cloud/ab.json)): every case within noise at 1 and 2 CPUs (`store` 8.8 → 8.7 µs,
`cell` 10.2 → 10.0 µs, `store-outputs` 8.9 → 8.8 µs, `broad` 553 → 535 µs).

**Freeing many children of one node** ([cloud/freeing.txt](cloud/freeing.txt), the spec bench, three
alternated runs each):

| row | `BASE` | branch |
|---|---|---|
| 10 000 scoped watchers of one hub freed by their handles | 62.5, 79.6, 25.3 ms | 31.6, 24.6, 12.6 ms |
| one sweep letting go of 10 000 watchers of a hub | 33.0, 21.0, 30.1 ms | 33.9, 28.1, 26.9 ms |
| a rerun freeing and recreating 10 000 children | 34.5, 35.8, 33.5 ms | 31.2, 28.5, 27.5 ms |
| 100 children rebuilt | 331, 370, 317 µs | 349, 306, 274 µs |
| a write into a fan-out of 1 000 | 1.06, 0.84, 0.67 ms | 0.88, 0.69, 0.65 ms |
| last-handle drops | 414–416 ns | 415–419 ns |

No row slows: unsubscribing 10 000 children of one node stays near-linear, and the rerun that frees and
recreates 10 000 children of one node is faster beyond noise (27.5–31.2 ms against 33.5–35.8 ms), as
inserting at the end of a list and marking by binary search cost less than the map's node splits and
rebalancing.

## Conclusion

**Combine.** The hypothesis is disproved: `store` falls by 1.6% (2.4% in the profile), not the 5% it
required, because most of what the hotspot table charged to the map is the upgrade of each child's
`Weak`, which a list pays too; the map's own share was about 11 instructions a child. What the change does
give is real and costs nothing measured: 1.6–3.2% fewer instructions on every case whose nodes have more
than 32 children, 19 fewer allocations per store of 128 readers created, and freeing or recreating many
children of one node no slower, the rerun of 10 000 faster. It belongs with `children-reserve` (O16),
which sizes the children list from the same walk: with this list, `live` knows the exact count before it
gathers (the list's length, marked entries included until the pass), so the two combine without
conflict, and their gains on the store cases should add (O16 −2.9% on `store`, mostly allocator). O11,
which stops releasing readers of unchanged ports at the parent, would remove the upgrades themselves for
those readers.

Found on the way: the upgrade per child per release is now the walk's cost: about 43 instructions a child,
one locked compare-and-swap each. Releasing a node's children without upgrading them (holding them
strongly while subscribed, or upgrading only those a release will reach, which O11 makes possible) is the
next step for wide releases.
