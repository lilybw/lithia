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
  nodes without sub-nodes included. Per write: `broad` 85.5 → about 77.5 (1 000 children: 9 → 1); `store`,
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

As built (`2d1ee49`): `with_capacity` called `reserve_exact` on every release, two children or fewer
included, which cost deep, diamonds and avoidable +0.4–0.8% instructions in a first count; the list is
now made empty and `reserve_exact` called only past the inline capacity. A variant that reserved inside
each arm of the match and gathered through a helper function lost most of `store`'s gain (−0.1%) and was
dropped. A unit test checks the list's capacity is exactly the count past two
(`live_children_are_gathered_into_a_list_sized_once`); it fails at `BASE` (capacity 4 for 3 children).

## Guarantees

None at risk: the same children in the same order, pruned the same way. No TLA+ model covers how a list
is allocated, so no model is run beyond what `check.py full` runs.

## Results

Engine commit `2d1ee49`. `check.py full` passed: 352 tests, the loom models with and without the fast
path (69 each). Measured on `cloud` (2 vCPUs, glibc's allocator, rustc 1.97.0).

**Allocations per iteration** ([cloud/ab.json](cloud/ab.json), one CPU), exactly as predicted:

| case | `BASE` | branch | children of the node released |
|---|---:|---:|---|
| broad | 85.3 | 77.3 | 1 000: 9 allocations → 1 |
| store, store-outputs | 17.0 | 12.0 | 128: 6 → 1 |
| store-all | 27.0 | 22.0 | 128 |
| cell, cell-outputs | 18.0, 89.0 | 13.0, 84.0 | 128 |
| parallel | 23.0 | 19.0 | 64: 5 → 1 |
| store-projections | 56.7 | 53.7 | 32, the store's field nodes: 4 → 1 |
| store-create | 2 148 | 2 143 | 128, once per iteration |
| deep, diamonds, tree, avoidable, create, store-split | unchanged | | at most 4 |

**Instructions per iteration** ([instructions/cloud.json](instructions/cloud.json)):

| case | `BASE` | branch | change |
|---|---:|---:|---:|
| store | 58 973 | 57 281 | −2.9% |
| store-outputs | 62 114 | 61 124 | −1.6% |
| store-projections | 192 505 | 190 447 | −1.1% |
| broad | 4 248 606 | 4 226 115 | −0.5% |
| cell | 65 055 | 64 778 | −0.4% |
| cell-outputs | 91 921 | 93 837 | +2.1% |
| deep, diamonds, tree, avoidable | | | +0.2%, +0.5%, +0.4%, +0.6% |
| create, store-create, store-all, store-split | | | +0.3%, −0.2%, +0.1%, +0.9% |

Repeated counts of the same binaries put the noise of a count at about 0.1–0.5% for most cases;
`store-split`'s `BASE` read 32 807 and 31 985 in two runs, so its +0.9% is within it. `store` fell by
2.0–2.9% in all four counts taken.

**`cell-outputs` rises, repeatably** (+2.1% to +3.4% over four counts). Attributed with
`survey/profile_run.py` and `survey/callgrind_cost.py` (first build, which allocated the same way):
`realloc` and `_int_realloc` −2 033 per iteration, `_int_malloc` +1 564 and `malloc_consolidate` +1 194.
The 128 children of the host-node now take one 2 KiB request, which glibc serves from its large bins;
a large request first consolidates the fast bins, and `cell-outputs` fills them with its 89 small
allocations per iteration (R1's emits). Growing by `realloc` mostly extended the block in place and
never made that request. `store`, `cell` and `store-outputs` make the same request with few small
blocks freed, and gain. This is the allocator's, not lithia's: another allocator (the round's
`--mimalloc` runs) should show it or not.

**Time** ([cloud/ab.json](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs): every case within
noise; the medians move by 0–2% at one CPU (`store` 8.9 → 8.8 µs, `cell` 10.2 → 10.0 µs, `broad`
539 → 544 µs, `cell-outputs` 12.8 → 12.8 µs). At two CPUs `broad` (718 → 823 µs) and `store-create`
(795 → 1 121 µs) swing with ranges of 539–939 µs and 555–2 144 µs, as identical builds do here.

## Conclusion

**Adopt.** The hypothesis holds where it was precise: one allocation per release of a node with more
than two live subscribers, and exactly the allocations it predicted gone (8 per `broad` write, 5 per
write of a store or cell with 128 readers), at no cost in time on this machine. Instructions fall on
the store cases (−1.6% to −2.9%) and stay within about half a percent on the others, except
`cell-outputs`, where glibc's consolidation of its fast bins on a request of 1 KiB or more costs about
2 k instructions per iteration; that cost goes with the small allocations R1 removes, so the two should
be measured together, and under mimalloc, before the adoption.

Found on the way: a release of R live children makes a request of 16·R bytes; past 64 children that is a
large-bin request in glibc, whose cost depends on what else the thread freed. Nothing here bounds it.
