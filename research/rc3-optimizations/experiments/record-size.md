<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# R3 `record-size`: the node record keeps rc.2's size

Branch `research/rc3-optimizations/record-size` (tip `2cee743`, engine `9bdbc07`; the one-word variant
`36906c9`) from BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest (glibc 2.39's allocator).

**Hypothesis.** rc.3 added a 16-byte `outputs` slice to every node record, and `create` cost 5.9% more
instructions than rc.2, all in glibc's allocator. `Node<u64>` was 984 bytes at rc.2 and 1 000 at BASE; with
the `Arc`'s counts glibc serves 1 008- and 1 024-byte chunks, and 1 024 is where its large requests begin
(`malloc_consolidate`, `unlink_chunk`). The boundary, not the size, is the cost: a record of rc.2's 984
bytes brings `create` back. *Disproved if* `create` stays more than 2% above rc.2's 46 959 608
instructions.

## Change

- `graph/ports.rs`, `graph/header.rs`, `graph/node.rs`: a host-node's outputs move into its sub-node box,
  which every host-node has; `Node` loses its `outputs` field. A plain node tests one pointer on hot paths;
  a node with sub-nodes or a reader of some pays 16 bytes more in that box (56 → 72).
- A test, `a_node_record_stays_below_the_allocators_large_requests`, fails at BASE's 1 016-byte allocation.

## Result

Gate: `check.py full` (352 tests, 69 loom models). TLC not run: nothing modelled changed.

| engine | record | allocation | glibc chunk | `create` instructions |
|---|---:|---:|---:|---:|
| rc.2 `a1030a6` | 984 | 1 000 | 1 008 | 46 959 608 |
| BASE | 1 000 | 1 016 | 1 024 | 49 831 125 |
| variant `36906c9`, outputs behind one word | 992 | 1 008 | 1 024 | +0.4% on BASE |
| record-size `9bdbc07` | 984 | 1 000 | 1 008 | 47 041 118 (−5.6%) |

- The allocator's share of `create` 13.59 M → 10.62 M an iteration; everything else unchanged. Allocations
  unchanged (31 567–31 570); other cases within ±0.5% (`store-create` −1.3%).
- Time within noise: `create` 6 443 → 6 182 µs at one CPU (0.96 by the median, one slow sample).
- mimalloc puts 897 to 1 024 bytes in one size class, so the gain is glibc's; not measured with mimalloc.

## Verdict

**Adopt**: `create` back to within 0.17% of rc.2's count. One word more than rc.2 keeps BASE's cost, so
the record sits right on glibc's boundary.

**Decided**: adopt with the guard test (2026-12-05, a record over 1 000 bytes fails); on 2026-12-10 the
bound was set aside, as the combined record is 1 024 bytes (subnode-readers' wider subscriber entries,
lock-free-reads' value cell). The move of outputs into the sub-node box is in `research-and-development`
through merge `4242d12`, 1.0.0-rc.3, with the guard test marked `#[ignore]`. The record's size is a round
of its own, `research/node-size`.

Full folder: `research/rc3-optimizations/record-size/` at `617fe7a`.
