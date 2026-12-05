<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# subnode-allocs (O14): sub-node records allocate once

Branch `research/rc3-optimizations/subnode-allocs`, from `BASE` (`8ecc78c`).

## Hypothesis

A node with sub-nodes and a reader of some of a parent's sub-nodes pay allocations that hold nothing
long-lived (code survey 1.1, 1.5, C4, C5):

- **A node with sub-nodes** makes 3 allocations beside its record: the `Ports` box, the `Arc` of
  `PortVersions`, and the boxed slice inside it, which every `newest` and `set` reaches through one
  more pointer.
- **A partial reader** makes 4: the `Vec` `Options::reads` copies its masks into, the `merged`
  vector `new_node` folds them into (both freed at once), the slice of `Read`, and the `Ports` box,
  56 bytes, 32 of them a `told` slot only a node with sub-nodes uses. A reader of an output builds a
  `hosted` vector of masks the same way.

Expected (HYPOTHESES.md O14):

- −1 allocation per node with sub-nodes, −2 to −3 per partial reader, −1 dependent load per reader per
  release, −32 bytes per reader's box.
- `store-create` (a 32-store of sub-nodes and 128 readers of one sub-node each, created, flushed and dropped per
  iteration) −3–5% instructions, about −385 of its 2 148 allocations (1 + 3 × 128).
- **Disproved** if `store-create` moves by less than 2%.
- The release paths (`store`, `cell`, `store-outputs`) may gain a little from the shorter chain to
  the stamps; cases without sub-nodes should not move.

## Design

- **Versions and `told` in one `Arc`.** `PortVersions` becomes an unsized record: the sub-node
  count, the `told` mutex and the stamps, a slice. It is built at the smallest of a few fixed slot
  counts that holds P + 2 and unsized to `Arc<PortVersions>`, a pointer and a length, so the stamps sit
  in the `Arc`'s own allocation (one allocation where there were two, one dependent load fewer), and
  `told` moves out of the `Ports` box into the record only a node with sub-nodes has. Its children's
  `Read`s share the same `Arc`, as before; only the node itself locks `told`.
- **A reader's box holds its reads inline.** `Ports::reads` keeps up to one parent's `Read` inline (a
  `SmallVec`), so a reader of one parent with sub-nodes allocates only its box, now without the `told`
  slot.
- **No temporary masks.** `Options::reads` keeps up to two masks inline instead of copying them into a
  `Vec`; `new_node` builds each parent's `Read` with an empty mask and folds every dependency's mask into
  its parent's by binary search, so neither the `merged` nor the `hosted` vector exists. The masks are
  the ones `BASE` computes: given ones intersected with the parent's sub-nodes, an output's sub-node and the
  reserved ones for a dependency on an output, the own sub-node and the reserved ones for one on a
  host-node, and every sub-node otherwise.
- The access module's surface (`lithia_access::reads(options, &[PortSet])`) is unchanged.

## Guarantees

None at risk: the same masks, the same stamps, the same telling under the same lock (spec §7.6); only
where they are stored changes. `told` stays a leaf lock taken by the node alone. A node's failure, held by
`told` while told, now lives in an `Arc` its readers share, so it is freed with the last of the node and
its readers instead of with the node; a `Failure` owns no user data, so where it drops does not matter
(spec §10.3). No TLA+ model covers allocation; the loom models run under `check.py full`.

As built (`2a82e4a`): the fixed slot counts are 4, 8, 12, 16, 24, 32, 48 and 64, so the record is at most
half again the size its sub-nodes need (a 32-store of sub-nodes's 34 slots take 48, 384 bytes against `BASE`'s 272
in two blocks). `Read` holds the record's `Arc` as a pointer and a length, three words where it was two;
`Option<Read>` is still niche-packed. A unit test builds the record for every sub-node count and checks every
sub-node's slot and that the padding slots stay untouched.

## Results

`check.py full` passed (352 tests; loom 69 and 69 with and without the fast path; `access` unchanged:
the access module's surface is untouched). Measured on `cloud` (2 vCPUs, glibc's allocator).

**Allocations per iteration** ([cloud/ab.json](cloud/ab.json), one CPU): `store-create` 2 148.0 →
1 763.0, exactly the −385 predicted (−1 for the store, −3 for each of its 128 readers of one sub-node: the
copy of the masks, the merged vector and the slice of `Read`). No other case allocates differently: the
store cases create their nodes once, outside the iterations.

**Instructions per iteration** ([instructions/cloud.json](instructions/cloud.json)):

| case | `BASE` | branch | change | recount |
|---|---:|---:|---:|---:|
| store-create | 2 281 790 | 2 176 786 | −4.6% | −4.8% |
| store | 58 014 | 58 896 | +1.5% | +0.0% |
| cell | 64 926 | 66 241 | +2.0% | +1.4% |
| store-outputs | 61 598 | 62 218 | +1.0% | +1.7% |
| cell-outputs | 91 671 | 92 793 | +1.2% | |
| store-all, store-split | | | +0.4%, +0.6% | |
| every case without sub-nodes | | | −0.3% to +0.3% | |

The release paths of a node with sub-nodes do not gain the dependent load the design removed: attributed
with `survey/profile_run.py` and `survey/callgrind_cost.py` on `store`, `Ports::stamp_for` costs 7 424
instructions per iteration against 7 168, 2 more for each of the 128 children of a release, which is
`SmallVec`'s test of where its one inline `Read` lives before indexing; the rest of that run's +568 was
a contended `futex` lock (+379, timing) and `end_first_poll` no longer inlined into `end_poll` (−120 net).
The recounts above put the noise of a count on these cases at about one percent, so the release cost is
0–1.7%, about 2 instructions per reader per release of a node with sub-nodes.

**Time** ([cloud/ab.json](cloud/ab.json), five interleaved repeats): everything within noise.
`store-create` 602 → 574 µs at one CPU (ranges overlap) and 914 → 891 µs at two; `store` 8.9 → 8.8 µs,
`cell` 10.1 → 10.1 µs.

## Conclusion

**Adopt, for creation.** The hypothesis holds: `store-create` −4.6% to −4.8% instructions (it needed 2%),
and exactly the 385 allocations it predicted gone per store of 32 sub-nodes with 128 readers: a node with
sub-nodes allocates 2 blocks instead of 3, a reader of some sub-nodes 1 instead of 4 (2 of them freed at
once), and a reader's box loses the 32-byte `told` slot. Its price is about 2 instructions per reader of
a node with sub-nodes on each release, from the inline `Read`; within noise in time, and smaller than what
O11 (filtering at the parent) would take off the same loop. If that loop matters more than creation, keep
the reads in a boxed slice and take only the record in one `Arc` and the mask folding: −1 and −2
allocations instead of −1 and −3.

Found on the way: none of the harness's store cases reads a node with sub-nodes without `reads`, so the
whole-reader path (O13) and readers of several parents with sub-nodes are not measured by it.
