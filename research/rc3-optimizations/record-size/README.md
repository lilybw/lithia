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
  already keeps for a node with sub-nodes, which every host-node has (a sub-node per output, spec §7.6). A node
  without sub-nodes pays nothing; a node with sub-nodes, or a reader of some sub-nodes, 16 bytes more in a box of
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

## Results

Engine commit `9bdbc07`; [`change.diff`](change.diff) against BASE. The variant measured on the way is
commit `36906c9` (`outputs: Option<Box<Outputs>>` in the record). Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc 2.39's allocator).

**Sizes** (the throwaway test, `size_of::<Node<u64>>()`, and with the `Arc`'s counts):

| engine | record | allocation | glibc chunk | range |
|---|---:|---:|---:|---|
| rc.2 `a1030a6` | 984 | 1 000 | 1 008 | small |
| BASE | 1 000 | 1 016 | 1 024 | large |
| variant `36906c9`, one word | 992 | 1 008 | 1 024 | large |
| record-size `9bdbc07` | 984 | 1 000 | 1 008 | small |

**Gate.** `check.py full` on `9bdbc07`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 352 tests (one new: `a_node_record_stays_below_the_allocators_large_requests`, which fails at
BASE's 1 016 bytes and the variant's 1 008), the 69 loom models with and without the fast path, tools,
spec citations, access names, mypy: all pass. TLC not run: nothing the TLA+ models describe changed.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | record-size | change |
|---|---:|---:|---:|
| deep | 431 227 | 431 508 | +281 (+0.1%) |
| broad | 4 245 704 | 4 252 342 | +6 637 (+0.2%) |
| diamonds | 155 987 | 156 768 | +780 (+0.5%) |
| tree | 44 909 | 45 069 | +160 (+0.4%) |
| avoidable | 10 044 | 10 068 | +24 (+0.2%) |
| **create** | **49 831 125** | **47 041 118** | **−2 790 007 (−5.6%)** |
| store | 58 628 | 58 692 | +64 (+0.1%) |
| store-all | 557 978 | 558 878 | +901 (+0.2%) |
| store-split | 32 747 | 32 525 | −222 (−0.7%) |
| store-projections | 192 431 | 192 596 | +166 (+0.1%) |
| store-create | 2 294 150 | 2 263 336 | −30 814 (−1.3%) |
| cell | 65 435 | 65 466 | +32 (+0.0%) |
| store-outputs | 61 838 | 61 407 | −432 (−0.7%) |
| cell-outputs | 92 203 | 92 119 | −84 (−0.1%) |

- `create` is 47 041 118, 0.17% above rc.2's 46 959 608: back to rc.2. Attributed with
  `survey/profile_run.py` and `survey/callgrind_cost.py` (a second callgrind run: 49 941 333 → 46 939 453),
  the allocator's share falls from 13.59 M to 10.62 M per iteration: `_int_malloc` 5.18 M → 3.23 M,
  `malloc_consolidate` 0.79 M → 0.29 M, `unlink_chunk` 0.73 M → 0.50 M. Everything else is unchanged
  (35.16 M against 35.17 M outside the allocator and `memcpy`).
- The one-word variant, [`instructions/cloud-one-word.txt`](instructions/cloud-one-word.txt): `create`
  49 789 917 → 49 986 880 (+0.4%), `store-create` +1.3%. A record of 992 bytes costs what BASE's 1 000 do:
  the boundary, not the size, is the cost, and holding outputs behind one word in the record would not
  have helped.
- The other cases move by 0.5% or less. On `avoidable` (+22 in the profiling run) the difference is in
  instructions callgrind attributes to no phase (+15) and the harness (+7), not in the write's path.
- Allocations per iteration are unchanged on every case (`create` 31 567–31 570 on both sides).

**Time** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs): within noise on
every case and CPU count by the overlap rule.

| case | CPUs | BASE median [fastest–slowest] | record-size | ratio |
|---|---:|---|---|---:|
| create | 1 | 6 443 µs [6 035–6 771] | 6 182 µs [5 921–9 075] | 0.96 ≈ |
| create | 2 | 13 864 µs [10 923–16 844] | 13 608 µs [10 561–15 789] | 0.98 ≈ |
| store-create | 1 | 598 µs [299–799] | 601 µs [328–792] | 1.00 ≈ |
| store-create | 2 | 817 µs [440–1 268] | 653 µs [506–1 111] | 0.80 ≈ |

`create` is 4% faster at one CPU by the median, as the instructions say, but one slow branch sample
(9.1 ms) widens its range past BASE's.

## Conclusion

**Adopt.** The hypothesis holds: `create` falls 5.6% to within 0.2% of rc.2's count, all of it in glibc's
allocator, with the same allocations; the other cases stay within ±0.5%. Time follows by the median
(−4% at one CPU) within this machine's noise.

Found on the way, for the maintainer:

- **The record sits on glibc's boundary.** At rc.2 every node's allocation was 1 000 bytes, 8 below the
  1 008 that glibc still serves as a small request; any word added to `Header` or `Node` sends every node
  to glibc's large-request path, as `outputs` did. The new test fails when that happens, so a later field
  must pay for itself or move something cold out. O5 (hot and cold halves of the record) would give room.
- R3's "at most one word" (HYPOTHESES.md) is not enough on glibc: the measured variant (992 bytes) kept
  BASE's cost. Only no word in the record keeps rc.2's.
- Other allocators have other boundaries, so the gain is glibc's. `run_all.py --mimalloc` measures with
  mimalloc, whose size classes are four to a doubling (`mi_bin` in `libmimalloc-sys` 0.1.49's
  `c_src/mimalloc/v2/src/page-queue.c`): 897 to 1 024 bytes share one class, so the records of rc.2, BASE
  and this branch are all 1 024-byte blocks there. Not measured with mimalloc here.
- A host-node's outputs now sit in the sub-node box, which every host-node has; a reader of some sub-nodes pays
  16 bytes more there (a 56-byte box becomes 72, both small requests).
