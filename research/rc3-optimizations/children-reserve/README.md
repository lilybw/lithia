<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# children-reserve (O16): children lists sized once

Branch `research/rc3-optimizations/children-reserve`, from `BASE` (`8ecc78c`).

## Hypothesis

`Subscribers::live` (`crates/lithia/src/graph/sched.rs`) gathers a release's children into a
`Children`, a `SmallVec<[NodeRef; 2]>`, by pushing one live subscriber at a time, so a list of R > 2
children is allocated once and grown by doubling: ⌈log2 R⌉ − 1 allocations per release, each but the
first a reallocation that copies what was gathered. Reserving the subscriber count first makes it one.

- **Evidence** (code survey 1.3, C9; profile): a store write makes 10 allocations with 8 readers and 13
  with 62, the release otherwise the same; `broad`, a hub of 1 000, makes 85.5 allocations per write.
- **Expected:** at most one allocation per release of a node with more than two live subscribers,
  nodes without ports included. Per write: `broad` 85.5 → about 77.5 (1 000 children: 9 → 1); `store`,
  `store-outputs` and `cell` (128 readers of one node: 6 → 1) about 5 fewer, `store` 17 → about 12;
  `store-all` about 5 fewer. Instructions fall by the reallocations and their copies, about 1–2% on
  the store cases and well under 1% on `broad`; time at most that, likely within noise. Cases whose
  nodes have at most two children (`deep`, `diamonds`, `tree`, `avoidable`) do not move.
- **Disproved** if `broad`'s or `store`'s allocations per write fall by less than predicted (fewer than
  7 and 4 respectively), or if any case's instructions rise beyond noise.

## Design

`Subscribers::live` starts its list with `Children::with_capacity` of the number of subscribers held
(the inline vector's length or the map's, both O(1)), then gathers as before. Two or fewer stay inline
and allocate nothing; more allocate once, exactly. Freed subscribers still counted make the list at
most that many entries longer than needed, and are pruned as before. Order (spec §7.5) and the
pruning are unchanged.

## Guarantees

None at risk: the same children in the same order, pruned the same way. No TLA+ model covers how a list
is allocated, so no model is run beyond what `check.py full` runs.
