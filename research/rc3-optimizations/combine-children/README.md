<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# combine-children: subscriber-list (O20) on children-reserve (O16) and subnode-readers (O11)

Branch `research/rc3-optimizations/combine-children`, from `BASE` (`8ecc78c`).

subscriber-list (O20) was judged *combine*: `store` −1.6% alone, 19 fewer allocations per store of 128
readers created, too small to judge by itself. This experiment measures its increment on top of the two
adopted experiments it builds on, in two steps, one commit each:

1. **P** = `BASE` + children-reserve (O16, engine `b99b1d6`, `2d1ee49`) + subnode-readers (O11, engine
   `98a73fc`, `8faadc9`; TLA+ `4de0173`, `553f364`).
2. **P + O20** = P + subscriber-list (O20, engine `7a923bf`), with O20's list giving O16's reserve its
   exact count.

O20's effect here is the difference between the two steps; the whole combination is also measured
against `BASE`.

## Hypothesis

What P leaves for O20 (from the three experiments' figures on `cloud`):

- **A filtered write walks the map.** O11's `Subscribers::reading` tests each subscriber's mask before
  upgrading it, but over the `BTreeMap` with `extract_if`: in `store` that walk is 3 236 instructions per
  write for 128 entries, about 25 an entry, of which 4 are upgraded (O11's `cloud/store-phases.txt`), out
  of about 36 k per iteration. O20 alone found a dense walk costs about 11 instructions an entry less than
  the map's before the upgrade; with no upgrade for 124 of the 128 entries, the map's share is most of
  what is left. A dense loop over the list, testing one word per entry, should cost about 5–8 an entry.
- **An unfiltered release** (`live`: derived nodes, nodes without sub-nodes, deliveries that told a
  status) walks the map as at `BASE`, and O20 alone measured it: `cell` −0.8%, `cell-outputs` −2.6%,
  `broad` −0.3%.
- **Creating 128 readers of one node** builds the map's nodes: O20 alone `store-create` −3.2%, 2 148 →
  2 129 allocations.
- **O16 in P.** O16's reserve is in `live`; O11's filtered writes gather through `reading`, which O16 does
  not size (reserving the whole count there would ask for 2 KiB to gather `store`'s 4 readers). So in P
  `store` and `store-outputs` keep O11's 12 allocations per write, and `store-all`, whose write reaches
  all 128 readers through `reading`, keeps `BASE`'s 27 where O16 alone made it 22. O20 changes neither:
  it gives `live` the count of entries not removed (`list.len() − removed`), the number the map's length
  gave, so no case's allocations per write should move from P.

**Expected, P + O20 against P:**

- `store` and `store-outputs`: −4% to −8% in instructions (about 2.2 k of 36 k: the map walk's 3.2 k
  down to about 1 k). Time: about −0.3 µs of 5.7, likely within noise on this machine.
- `cell-outputs` −1% to −3%, `cell` −0.5% to −1%, `store-create` −2% to −4%, `broad` and `store-all` under
  −1%; every other case within ±0.5%.
- Allocations per iteration: `store-create` 19 fewer; every other case as P.
- The spec bench's rows that free many children of one node (`creation`, `rebuild`, `wide-creation`,
  `last-handle`, `framing`) no slower than P; the rerun freeing and recreating 10 000 children faster, as
  O20 alone found.

**Whole combination against `BASE`:** `store` about −41% and `store-outputs` about −44% in instructions,
`cell` about −2%, `store-create` −2% to −3%, `create` about −5% (O11's allocator effect),
`cell-outputs` near zero (O16's +2% in glibc against O20's −2.6%); `store` and `store-outputs` faster
beyond noise in time.

**Disproved** if, against P, `store` falls by less than 3% in instructions, or any case's instructions
rise by more than 0.5% with the counts of both binaries repeated, or any freeing row of the spec bench
slows beyond noise (ranges not overlapping over three alternated runs).

## Design

- **P.** O16 and O11 both change `Subscribers` (`graph/sched.rs`). O11 turns each entry into a
  `Subscriber { child, reads }` and adds `reading`; O16 adds `len` and reserves in `live`. Merged: `live`
  reserves as O16 built it; `reading` gathers as O11 built it, growing its list by doubling, since the
  count of readers of the changed sub-nodes is not known before the walk. O16's test inserts with
  `PortSet::ALL`, as O11's tests do.
- **P + O20.** O20's list carries O11's entries: `SmallVec<[(NodeId, Option<Subscriber>); 2]>` in id
  order and a count of removed entries, `None` marking a removed one (32 bytes an entry, as in P's map;
  O20 alone had 24). Insert, remove and the compaction at half are O20's. `live` and `reading` both run
  O20's one pass (`keep`): `live` upgrades every unmarked entry; `reading` upgrades only entries whose
  mask meets the changed sub-nodes, keeps the others without touching their `Weak`, and drops marked
  entries in the same pass. `live` reserves `list.len() − removed`.
- What O11's `reading` promised stays: a reader of unchanged sub-nodes is neither upgraded nor pruned
  (its unit test kept). Marked entries are dropped by every pass, filtered or not.

## Guarantees and boundaries at risk

- **Spec §7.5, children in id order:** kept; the list is O20's, in id order.
- **Spec §7.6, a write reaches only the readers of the sub-nodes it changed:** O11's filter, unchanged
  in its test; the TLA+ models O11 added (`ParentFilter`, `WritesReachReaders`, MCPortsReach*) come with it.
- **Spec §12, the last subscriber leaving an unread memo:** `is_empty` counts unmarked entries.
- **TLA+:** the models change only with O11's commits; P's counts are O11's, and O20 touches no model, so
  P + O20 must keep every count of P. O11's kept TLA+ mutations (S64–S70, `.github/scripts/tla_mutations.py`)
  come with its models.
- **Guard variables:** freeing many children of one node (O20 replaced the map that made it
  logarithmic; its compaction is one O(n) pass on the unsubscribe that reaches half), the rerun of
  10 000 children, the longest single call, and the memory a list keeps: a list whose subscribers leave
  keeps its buffer (`truncate` does not shrink it), where the map freed its nodes.
