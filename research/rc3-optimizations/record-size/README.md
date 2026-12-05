<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `record-size`: the node record keeps rc.2's size (R3)

Branch `research/rc3-optimizations/record-size`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

rc.3 added `outputs: Box<[Arc<dyn AnyOutput>]>`, a fat pointer of 16 bytes, to every node record, and
`create` costs 5.9% more instructions than rc.2's (46 959 608 per iteration, 1 000 nodes), all of it in
glibc's allocator (`_int_malloc` +1.70 M, `malloc_consolidate` +0.40 M, `unlink_chunk` +0.21 M) with the
same 31 568 allocations ([profile](../survey/profile.md), finding 1).

Measured with a throwaway test printing `size_of` on both engines: `Node<u64>` is 984 bytes at rc.2
(`a1030a6`) and 1 000 at BASE (the header 896 on both, `Ports` 56); with the `Arc`'s two counts its
allocation asks glibc for 1 000 bytes at rc.2 and 1 016 at BASE. The record's size does not depend on
the value type: the value, body and comparator are behind pointers. glibc rounds a request up to a chunk of `request + 8` in steps of 16: 1 008 bytes at
rc.2, 1 024 at BASE. 1 024 is where glibc's large requests begin (`MIN_LARGE_SIZE`): once the thread's
cache of that size is empty, a large request consolidates the fast bins first and is served from the
sorted bins, which is the `malloc_consolidate` and `unlink_chunk` the profile shows. The record's size
is not the cost; the boundary is. So:

- **A record of rc.2's 984 bytes** puts `create` back to rc.2's count. A record one word larger, 992
  bytes, asks for 1 008 bytes, a chunk of 1 024 again, and keeps BASE's cost: "at most one word" is not
  enough on glibc, and nothing else in the record can give up that word cheaply.
- **Moves:** `create` −4 to −6% instructions (to within 2% of rc.2's 46 959 608), `store-create` some
  of its +3.5%; the rest within ±0.5%. Allocations per iteration unchanged.
- **Disproved if** `create` stays more than 2% above rc.2's 46 959 608 instructions per iteration
  (above 47 898 800).

## Design

- `graph/ports.rs`, `graph/header.rs`: a host-node's outputs move into its `Ports`, the box the header
  already keeps for a node with ports, which every host-node has (a port per output, spec §7.6). A node
  without ports pays nothing; a node with ports, or a reader of some ports, 16 bytes more in a box of
  56. `Header::outputs()` gives them, empty for a node without.
- `graph/node.rs`: `Node` loses its `outputs` field; `AnyNode::outputs` and every use read the header's.
  Hot paths (`commit`, a write, a run's poll) test `header.ports` first, so a plain node tests one
  pointer, as it tested the slice's length.
- A variant measured on the way, not kept: `outputs: Option<Box<Outputs>>` in the record, 992 bytes, to
  test the boundary.
- Checked with a test that the record of a `Node<u64>` is at most rc.2's 984 bytes, so a field added
  later fails it rather than going unnoticed in the allocator.

## Guarantees

- Kept: all. No behaviour changes: where outputs are kept is not observable (spec §3.7, §7.6).
- Weakened or dropped: none.
