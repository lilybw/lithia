<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O20 `subscriber-list`: subscribers in a list pruned lazily

Branch `research/rc3-optimizations/subscriber-list` (tip `2c3d5e3`, engine `7a923bf`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** A node's subscribers were a sorted `SmallVec` of two and a `BTreeMap` by id past 32, and
every release walked the map with `extract_if` to upgrade each `Weak` and prune freed ones: 11.6% of
`store`'s instructions (about 53 a child). One list in id order, walked densely: `store` −10%,
`store-projections` −5%. *Disproved if* `store` falls by less than 5%, or freeing many children of one
node slows beyond noise (the map replaced a `Vec` whose unsubscribe was quadratic).

## Change

- `Subscribers` becomes one `SmallVec<[(NodeId, Option<WeakNodeRef>); 2]>` in id order and a count of
  removed entries. Inserts go at the end (binary search when out of order); `Header::unsubscribe` marks
  an entry by binary search and compacts once marks are half the list, O(n log n) for n frees.
- A release (`Subscribers::keep`) upgrades live entries and drops marked ones in one pass. Two unit
  tests replace the map's.

## Result

Gate: `check.py full` (351 tests, 69 loom models); not modelled in TLA+.

| case | BASE | subscriber-list | change |
|---|---:|---:|---:|
| store | 58 362 | 57 449 | −1.6% |
| store-outputs | 61 754 | 60 731 | −1.7% |
| cell-outputs | 92 589 | 90 221 | −2.6% |
| store-create | 2 298 056 | 2 223 876 | −3.2% |
| broad | 4 247 334 | 4 233 628 | −0.3% |

- The walk over 128 children fell from 54 to 43 instructions a child; the 43 left are each child's
  `Weak::upgrade` (a locked compare-and-swap) and the push, which any list pays.
- `store-create` allocates 2 148 → 2 129; time within noise at 1 and 2 CPUs.
- Freeing many children of one node (the spec bench): no row slower; a rerun freeing and recreating
  10 000 children 33.5–35.8 → 27.5–31.2 ms, 10 000 scoped watchers freed by their handles 25.3–79.6 →
  12.6–31.6 ms.

## Verdict

**Combine**: disproved (−1.6%, not −5%), since most of what was charged to the map is the upgrade, but
1.6–3.2% fewer instructions wherever a node has more than 32 children, at no measured cost. It sizes
children-reserve's list exactly, and O11 removes the upgrades of readers a release skips.

**Decided**: combine (2026-12-05); measured on children-reserve and subnode-readers in
[combine-children](combine-children.md) and adopted (2026-12-10). In `research-and-development` through
merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/subscriber-list/` at `617fe7a`.
