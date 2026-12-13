<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O16 `children-reserve`: children lists sized once

Branch `research/rc3-optimizations/children-reserve` (tip `1ec42f5`, engine `2d1ee49`; first build
`b99b1d6`) from BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator).

**Hypothesis.** `Subscribers::live` gathered a release's children into a `SmallVec<[NodeRef; 2]>` one
push at a time, so R > 2 children cost ⌈log2 R⌉ − 1 allocations, each but the first a reallocation.
Reserving the subscriber count first makes it one: `broad` 85.5 → about 77.5 allocations a write, `store`
17 → about 12. *Disproved if* `broad`'s or `store`'s allocations fall by fewer than 7 and 4, or any case's
instructions rise beyond noise.

## Change

- `Subscribers::live` makes the list empty and calls `reserve_exact` with the subscriber count only past
  the inline capacity (`b99b1d6` reserved on every release and cost two-child cases +0.4–0.8%). Order and
  pruning unchanged.
- A unit test, `live_children_are_gathered_into_a_list_sized_once`, fails at BASE (capacity 4 for 3).

## Result

Gate: `check.py full` (352 tests, 69 loom models); not modelled in TLA+.

| case | allocations BASE → branch | instructions |
|---|---|---:|
| broad (1 000 children) | 85.3 → 77.3 | −0.5% |
| store, store-outputs (128) | 17.0 → 12.0 | −2.9%, −1.6% |
| store-all | 27.0 → 22.0 | +0.1% |
| cell, cell-outputs | 18.0 → 13.0, 89.0 → 84.0 | −0.4%, **+2.1%** |
| parallel (64) | 23.0 → 19.0 | |
| store-projections (32) | 56.7 → 53.7 | −1.1% |

- `cell-outputs` rises repeatably (+2.1% to +3.4%): the 128 children now take one 2 KiB request, which
  glibc serves from its large bins after consolidating the fast bins that the case's 89 small allocations
  fill (`malloc_consolidate` +1 194, `_int_malloc` +1 564, `realloc` −2 033).
- Time within noise at 1 and 2 CPUs (`store` 8.9 → 8.8 µs, `broad` 539 → 544 µs at one CPU).

## Verdict

**Adopt**: exactly the allocations predicted gone, no cost in time. The `cell-outputs` rise is glibc's and
goes with the small allocations R1 removes; to be measured with emit-once and under mimalloc.

**Decided** (2026-12-05): adopt, with that measurement to follow. Combined with subnode-readers and
subscriber-list in [combine-children](combine-children.md), where subscriber-list sizes its list exactly.
In `research-and-development` through merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/children-reserve/` at `617fe7a`.
