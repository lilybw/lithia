<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O14 `subnode-allocs`: sub-node records allocate once

Branch `research/rc3-optimizations/subnode-allocs` (tip `367f826`, engine `2a82e4a`) from BASE `8ecc78c`.
It began as `research/rc3-optimizations/port-allocs`, which points at the same commit. Measured on `cloud`,
the 2-vCPU KVM guest (glibc's allocator).

**Hypothesis.** A node with sub-nodes made three allocations beside its record (the sub-node box, the
`Arc` of `PortVersions` and the slice inside it), a reader of some sub-nodes four (two temporary mask
vectors, the slice of `Read`, the box with a `told` slot it never uses). Folding them: −1 allocation per
node with sub-nodes, −2 to −3 per partial reader; `store-create` −3–5% instructions and −385 of its 2 148
allocations. *Disproved if* `store-create` moves by less than 2%.

## Change

- `PortVersions` becomes one unsized record (sub-node count, the `told` mutex, the stamps) in a single
  `Arc`, at the smallest of 4, 8, 12, 16, 24, 32, 48 or 64 slots that holds P + 2; `told` moves out of
  the box into it. `Read` holds the `Arc` as a pointer and a length.
- A reader's box keeps one parent's `Read` inline (`SmallVec`); `Options::reads` keeps two masks inline,
  and `new_node` folds masks into each parent's `Read` without the temporary vectors. The access module's
  surface is unchanged.

## Result

Gate: `check.py full` (352 tests, 69 loom models); no TLA+ model covers allocation.

| case | BASE | subnode-allocs | change |
|---|---:|---:|---:|
| **store-create** allocations | 2 148.0 | 1 763.0 | **−385** |
| store-create instructions | 2 281 790 | 2 176 786 | −4.6% (recount −4.8%) |
| store | 58 014 | 58 896 | +1.5% (recount 0.0%) |
| cell | 64 926 | 66 241 | +2.0% (recount +1.4%) |
| store-outputs | 61 598 | 62 218 | +1.0% (recount +1.7%) |

- The release paths pay about 2 instructions per reader per release (`SmallVec`'s inline test;
  `Ports::stamp_for` 7 168 → 7 424 in `store`) instead of saving the dependent load.
- Time within noise: `store-create` 602 → 574 µs at one CPU, 914 → 891 µs at two.

## Verdict

**Adopt, for creation**: exactly the 385 allocations predicted, −4.6% to −4.8% instructions against a 2%
bound; the release cost is about 2 instructions per reader, which O11 takes off the same loop.

**Decided**: adopt (2026-12-05). In `research-and-development` through merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/subnode-allocs/` at `617fe7a`.
