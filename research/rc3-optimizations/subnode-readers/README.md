<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# subnode-readers (O11): a write reaches only the readers of the sub-nodes it changed

Branch `research/rc3-optimizations/subnode-readers`, from `BASE` (`8ecc78c`).

## Hypothesis

A write to a node with sub-nodes gathers every subscriber (`Sched::children`, which upgrades each child's
`Weak`), frames them all when its region is framed, and releases them all; each child then locks its
scheduling lock and tests, in `Ports::stamp_for`, whether a sub-node it reads changed (spec §7.6). For a
reader of an unchanged sub-node the answer is no, and the visit is wasted.

- **Evidence** (profile 2 and 4, hotspots): in `store` the release visits all 128 readers, of which 4
  read the written field. `Subscribers::live` upgrades each (6 837 instructions per write),
  `release_children` and `Ports::stamp_for` test each (17 685): about 218 instructions per reader of an
  unchanged sub-node, 1 359 when framed. `subscriber-list` (O20) and `reader-stamp` (R4) found the
  upgrade and the loop are what is left of the walk, and that only a filter at the parent removes them.
- **Expected:** a write to one sub-node of a 62-store of sub-nodes with one reader per sub-node, about 24 k instructions
  at `BASE`, to about 12.5 k; `store` −40% or more (58.9 k instructions per iteration at `BASE`, of which
  124 unchanged readers × 218 ≈ 27 k are the visits this removes); `store-outputs` likewise, since a source
  output's write goes the same way; `store-all`, `store-split`, `create`, `cell` and the cases without
  sub-nodes within noise. Allocations per `store` write fall with the children list's size (`children-reserve`
  found it grows by doubling past two).
- **Disproved** if `store` falls by less than 20% in instructions.

## Design

- **The mask beside the subscriber.** `Subscribers` keeps, with each child's id and `Weak`, the sub-nodes
  it reads of this node: its `Read` mask for a node with sub-nodes, `PortSet::ALL` otherwise (a child reading
  the whole node, or any child of a node without sub-nodes). The link stores it when it subscribes.
- **A write carries the sub-nodes it changed.** `Node::commit` returns the change's sub-nodes with its stamp,
  and a batch records them with each write (`place.rs` records an output's sub-node). Writes of one node in
  a batch are merged as now, their sub-nodes united.
- **The parent filters.** `deliver_framed` asks a written plain source (`Kind::Source`, the only kind
  whose writes the filter covers) for the subscribers whose mask meets the sub-nodes its writes changed,
  before upgrading any. That one list is framed and released, so a counted release still reaches
  exactly the children its framing counted (spec §7.2). A write whose delivery told a status change
  (`Header::tell`) reaches every child, as now.
- **A wave keeps its sub-nodes.** An unframed write's wave records the sub-nodes, so a link or a seed that
  frames it again (Case N) frames and releases the same readers.
- **Left out:** a derived node's own releases. Its counted releases must reach every child framing
  counted, and framing runs before the run knows what it changes; only its uncounted releases could
  filter, which needs each run's changed sub-nodes carried through its served records. A second step, if
  this one holds.

## Guarantees

- **§7.6, a reader of some sub-nodes reruns only when one of them changed.** Kept: the parent's filter
  drops only children for which `stamp_for` would hand no change of this write's sub-nodes. A child that has
  not yet seen an older change of its sub-nodes (where `stamp_for` hands that change) is reached by that
  change's own release, which met its mask.
- **§7.2, framing and releasing.** Kept: framing and the release share one list, first and again. A
  child a write no longer frames is one whose run it never waited for, which is the point.
- **§9.2, resilience.** An uncounted release opens an entry for a child whose resilience sees its
  parents' failures even without a change; a plain source's status does not change while it lives, and
  a write that tells one reaches every child, so a filtered child misses no failure or recovery.
- **§11.4 steps 2 and 4.** The filter runs under the parent's scheduling lock, where the list is
  gathered now; no lock is added.
- **TLA+.** A constant `ParentFilter` in `Scheduling.tla`, off in every existing model, filters each
  write's framing and release, first and again, by the child's read sub-nodes; a new invariant
  `WritesReachReaders` states it. New models turn it on over `MCPorts`, `MCPortsCut`, `MCPortsRecover`
  and `MCCutOutside` with sub-nodes (Case N); every old count must hold. Each new rule is undone once to
  show a property fails.

## As built

Engine commits `98a73fc` and `8faadc9`, TLA+ commit `4de0173`.

- `Subscribers` holds a `Subscriber { child, reads }` per id; `Subscribers::reading(changed)` tests each
  entry's `reads` against `changed` before upgrading it, and prunes a freed one only when it visits it;
  `live` is unchanged, and `Sched::children_reading` calls it when `changed` is every sub-node, so releases
  that filter nothing pay no test (`8faadc9`: the first build's test in `live` cost the cases without
  sub-nodes 0.4–1.8% in instructions).
- `link_entries` stores the child's `Read` mask for that parent, or `PortSet::ALL`.
- `Node::commit` returns `(Stamp, PortSet)`; `record_write` and `Batch::writes` carry the sub-nodes;
  `deliver_framed` unites a node's sub-nodes over its writes in the batch (`upgrade_writes`), widens them to
  every sub-node when the delivery told a status or the node is not a plain source, and `written_children`
  gathers `children_reading(ports)` for both its framing and its release, recording the sub-nodes in the wave.
- `link` and `reframe_for_seed` gather each taken wave's readers by its sub-nodes (`with_readers`).
- A unit test (`a_change_visits_only_the_subscribers_reading_it`) checks that a reader of an unchanged
  sub-node is neither upgraded nor pruned.

TLA+ (`docs/tla/README.md`, the `ParentFilter` table): the constant filters `DelivFr`, the plan's release
at `FrameEnd` (`RelToW`), the unframed release in `W_Deliver`, and the waves framed again by `LinkAll` and
`SeedStep`. A delivery of a write of a source that tells may tell a status first, in the same step and
before its framing, as `deliver_framed` does (`W_Deliver`, and `T_Rec` and `T_Child` for a body's
writes): its carry is the told stamp (`Told`) and it frames and releases every child; one that told
nothing filters. `Tell` no longer raises the carry of a source's write once framed. `WritesReachReaders`
says every release of a write of a source carries a change of a sub-node its child reads
(`SeesChange`), unless its delivery told a status.

## Results

**Correctness.** `check.py full` passed on the final build (352 tests; loom 69 and 69 with and without
the fast path). TLC: `--tier quick` 71 of 71 at their recorded counts, and `MCPorts` 7 293,
`MCPortsCut` 105 321, `MCPortsAsync` 24 257 and `MCCutOutside` 58 676 states in full, all as recorded.
New models, each passing every invariant of its twin plus `WritesReachReaders`:

| model | states | depth | time |
|---|---:|---:|---:|
| `MCPortsReach` (`MCPorts` with the filter) | 6 575 | 55 | 5 s |
| `MCPortsReachCut` (`MCPortsCut`) | 44 665 | 33 | 19 s |
| `MCPortsReachRecover` (`MCPortsRecover`) | 1 102 | 41 | 2 s |
| `MCPortsReachLink` (`MCCutOutside` with sub-nodes) | 277 236 | 46 | 74 s |

Undoing each rule (`tla_mutations.py` S64–S67): no filter fails `WritesReachReaders` on `MCPortsReachCut`
(8 states); framing every child while releasing the filtered list fails `NoStuckWait` on `MCPortsReach`
(32); releasing every child after a filtered framing fails `WritesReachReaders` on `MCPortsReach` (17); a
link framing the wave again through every child fails `NoStuckWait` on `MCPortsReachLink` (466).

The second round checks the two rules the first left unchecked, with three more models, each passing
every invariant of its twin plus `WritesReachReaders`:

| model | states | depth | time |
|---|---:|---:|---:|
| `MCPortsReachTold` (`MCPortsReach` with a source that tells) | 17 297 | 55 | 9 s |
| `MCPortsReachToldBody` (that source written by a body) | 912 | 31 | 2 s |
| `MCPortsReachReflow` (`MCCutReflow` with sub-nodes) | 14 842 | 48 | 7 s |

- **A delivery that told a status reaches every child; one that told nothing filters.** Undone (a told
  delivery filtered by its carry like any other, S68), it fails `AbsorbedReleased` on `MCPortsReachTold`
  (27 states) and `ScopeConsistent` on `MCPortsReachToldBody` (70): the reader of the other value
  sub-node misses the write. The order matters too: with `Tell` free to raise a framed write's carry
  after its framing (S69), `MCPortsReachTold` fails `ScopeConsistent` (5 901 states, depth 29). A write
  of the second sub-node frames only its reader, the told carry then releases both children, and the
  status reader, never framed, drops the counted release and misses the status. The engine tells in
  `deliver_framed` before `written_children` gathers the list it frames, so it is handled.
- **The seed's filtered re-frame.** In `MCPortsReachReflow` a write of the second sub-node reaches only
  its reader, whose run reflows the reader of the first in the wave's epoch; the seed frames the wave
  again through the write's readers, which leave out the node it seeds. Framing it through every child
  instead (S70) fails `NoStuckWait` (312 states): the seeded node waits on a release that goes only to
  the other reader.

Every old model kept its count: the quick tier 69 of 69, and in full `MCPortsToldAsync` 110 908,
`MCPortsReachLink` 277 236, `MCAsyncChain` 156 845, `MCPortsCut` 105 321, `MCPortsAsync` 24 257,
`MCCutReflow` 14 390, `MCGenerator` 60 329, `MCOutputsWhole` 45 073, `MCOutputsFeed` 613 346 and
`MCPorts` 7 293, all as recorded. The models found no engine fault.

**Instructions** ([instructions/cloud.json](instructions/cloud.json), final build): `store` 57 670 →
36 369 (−36.9%), `store-outputs` 61 201 → 36 442 (−40.5%); every other case within ±1.3% except
`create` −5.3%, which the first build showed too (−5.4%) and which is all allocator: `create`'s
lifetime and support phase spends 10.7 M allocator instructions per iteration at `BASE` and 8.9 M here,
the same in kernel and libc (28.0 M); a subscriber entry grew from 16 to 24 bytes, which changes the
size of a node's allocation (the effect R3 found in the other direction).

Where `store` went ([cloud/store-phases.txt](cloud/store-phases.txt), callgrind per iteration): releases
and decide 13 590 → 3 054, sub-nodes 7 217 → 436 (`stamp_for` leaves the profile), the delivery and
framing walk 9 878 → 6 116. What is left of the walk is the map's `extract_if` over all 128 entries,
3 236 instructions (6 837 at `BASE`, when it also upgraded every child): about 25 per reader of an
unchanged sub-node, against about 180 at `BASE`.

**Time** ([cloud/ab.json](cloud/ab.json), five interleaved repeats): `store` 8.9 → 5.7 µs at one CPU
(fastest-to-slowest 8.75–9.48 against 5.64–7.16 µs, ratio 0.64) and 9.0 → 5.7 µs at two (8.77–12.04
against 5.67–10.46, overlapping, so within noise there); `store-outputs` 8.9 → 5.7 µs (8.85–10.99 against
5.65–5.98) and 9.0 → 5.8 µs (8.89–10.16 against 5.69–6.83), ratios 0.63 and 0.65. The 99th percentile of
`store` 22.7 → 8.5 µs. Allocations per write 17 → 12 on both. Every other case within noise.

**The fields series** ([cloud/fields.txt](cloud/fields.txt), the harness's `--case fields`, a store of P
fields with one reader each, two interleaved runs per binary): at P = 62 a write costs 4 283 → 2 645 ns
(ranges 4 238–4 362 against 2 619–2 724), at 32 2 786 → 1 969, at 8 1 655 → 1 415, at 1 unchanged;
allocations 13 → 8 at 62 sub-nodes, 8 from 4 sub-nodes on. The slope, about 49 ns per field at `BASE`, is about
23 ns here: the per-entry test and the map walk, plus the store's larger value.

## Conclusion

**Adopt.** The hypothesis holds: `store` falls by 36.9% in instructions (disproved below 20%; expected
40% or more, so slightly under the estimate) and by 36% in time at one CPU, `store-outputs` by 40.5% and
35–37%; a 62-sub-node write by 38% in time, with five allocations fewer. Cases without sub-nodes do not move once
releases that filter nothing skip the test. The TLA+ models found no fault, and they now say what the
engine promises: a write's framing and release reach the same readers, those of the sub-nodes it changed.

Found on the way:

- The rest of a filtered write's cost is the walk over the subscriber map, which still visits every
  entry to test its mask. Grouping subscribers by mask (the entry's second step), or `subscriber-list`'s
  vector (O20), would cut that; they combine with this change, since the mask lives in the entry.
- A derived node's releases are not filtered (`cell` does not move). Its uncounted releases could be,
  by the sub-nodes its run changed; that needs those sub-nodes carried in its served records (spec §7.2), and a
  `ParentFilter` rule for `RelToC` in `Settle`, `CloseServed` and the run's releases.
- The model filtered no write of a node that tells at first, since its `Tell` could raise a carry after
  framing; the second round models where the engine tells (before framing, in the same delivery) and
  checks the rule. What stays unmodelled: a body's write in the model changes every sub-node of a
  source, so the order is checked only for outside writes, and no model has a generator writing a
  source that tells (`T_Child`'s telling is not reached).
- Spec §7.6 would gain a sentence (Reads): "A write reaches only the children reading a sub-node it
  changed, unless it tells a status: they are framed and released, the others are not visited."
- `reader-stamp` (R4) is worth trying again on top of this, as its conclusion said: a reader of an
  output is now released only when one of its sub-nodes may have changed.
