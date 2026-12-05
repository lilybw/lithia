<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# whole-version (O13): a whole reader tests its parent's version, not every sub-node

Branch `research/rc3-optimizations/whole-version`, from `BASE` (`8ecc78c`).

## Hypothesis

A reader without `reads` of a node with sub-nodes reads every sub-node (spec §7.6, Reads), so on every
release of that parent `Ports::stamp_for` loads each sub-node's stamp to find the newest
(`PortVersions::newest`, a loop over the mask's bits), and so does the recovery test
`parents_changed_since`. The newest sub-node's stamp is, by §7.6, the parent's version.

- **Evidence** (code survey 1.3, C3): 13.5 instructions per sub-node per release; one whole reader of a
  62-store of sub-nodes costs 11 605 instructions per write against 10 373 at 8 sub-nodes, about 730 of the
  difference in the 54 extra slots.
- **Expected:** that cost becomes a constant: about −700 instructions (−6%) on a write to a 62-store of sub-nodes
  with one whole reader, about −90 at 8 sub-nodes; nothing on readers of some sub-nodes. The round's harness has
  no whole reader of a node with sub-nodes (its store readers read one sub-node, `store-projections`' store has
  none), so its cases should not move beyond noise; the effect is measured with a scratch benchmark of
  the survey's shape (below), not committed.
- **Disproved** if the 62-sub-node write with one whole reader falls by less than 3%, or by less than
  half the per-sub-node cost (13.5 × 54 / 2 ≈ 360 instructions).

## Design

- `PortVersions` keeps one more slot after the reserved ones: the version, as the sub-nodes record it. `set`
  stores a change's stamp into it whenever the change names a sub-node, after the sub-nodes' slots.
  Every sub-node change goes through `set` under the node's write lock with a stamp taken under that
  lock (`stamp_version`, `reflow`), so the slot is the newest sub-node's stamp; telling stores only
  status stamps and leaves it.
- A read is whole when its mask holds every sub-node. `newest` then takes the version slot for the
  sub-nodes and loops only over the status stamps the mask also holds, none for a plain reader. No
  mark is stored: the test is a compare against `all()`, which the loop computed already.
- `stamp_for` and `parents_changed_since` go through `newest` and need no change.

## Guarantees

- **§7.6, the version is the newest sub-node's stamp.** Kept and relied on: the slot is written with
  the same stamp as the sub-nodes, after them, by the same calls, under the write lock, so it is the
  newest of them once a change has landed. A diff that named only bits past the node's sub-nodes would move
  the node's version without any sub-node; it moves no slot either, as at `BASE`.
- **§11.4 step 5, sub-node stamps land before the version.** The slot is stored after the sub-nodes' slots
  and before `Header::version` (Release stores, Acquire loads). A release carries a change only after
  the commit that made it has returned, so a reader sees the slot at least at that change. A concurrent
  write between its stores of sub-nodes and its slot store is seen by a whole reader one release later than by
  sub-node loads; that write's own release reaches the reader, and a release's stamp is capped at its carry
  either way, so no change is lost and none is taken early (a torn read, which at `BASE` could hand a
  reader a newer sub-node stamp before the version, now hands it none).
- No TLA+ model separates the version from the sub-node stamps (they share a stamp in the models), so the
  sub-nodes models are run as a check (`MCPorts`, `MCPortsAsync`, `MCPortsDerived`, `MCPortsRecover`,
  `MCPortsCut`), and their counts must not move.

## As built

Engine commit `0520c12`, in two steps:

1. `0df4446` tested every read for wholeness in `newest`, against `all()`, as designed above. The whole
   reader gained as predicted, but every reader of some sub-nodes paid the test: `store` +1.7% to +3.7%,
   `store-outputs` +1.0% to +2.4%, `cell` +1.5% over four counts.
2. `0520c12` marks the read at creation instead, as the entry first proposed: a whole read's mask is
   `WHOLE` (`PortSet::VALUES`, every sub-node a node may have), which no mask naming fewer of a node's
   sub-nodes equals; `new_node` gives it to a plain reader and to any read whose mask, intersected with the
   parent's sub-nodes, is exactly every sub-node. `newest` compares the mask with that constant and
   otherwise loops as at `BASE`. `set` writes the version slot when the change names a known sub-node.

A unit test (`a_whole_reader_takes_the_newest_value_port_from_the_version`) checks that a told status
moves the reserved slots and not the version, and that partial and mixed reads still load their own slots.

## Results

`check.py full` passed on both builds (352 tests; loom 69 and 69). TLC, on the first build (no TLA+ file
changes, so the second cannot differ): `--tier quick` 63 of 63 at their recorded counts; `MCPorts`
7 293 states, `MCPortsAsync` 24 257, `MCPortsCut` 105 321, `MCPortsToldAsync` 110 908, all as recorded.

**A whole reader** ([cloud/whole-reader.txt](cloud/whole-reader.txt); the round's harness has none, so a
scratch program of the code survey's shape, not committed): instructions per write to sub-node 0 of a
`[u64; P]` store with P sub-nodes, then a flush:

| P | no reader | one whole reader | one reader of sub-node 0 |
|---:|---|---|---|
| 8 | 4 984 → 4 988 | 11 856 → 11 740 (−116, −1.0%) | 11 759 → 11 767 |
| 32 | 5 213 → 5 218 | 12 423 → 11 966 (−457, −3.7%) | 11 987 → 11 995 |
| 62 | 5 486 → 5 491 | 13 116 → 12 243 (−874, −6.7%) | 12 263 → 12 268 |

A whole reader now costs what a reader of one sub-node costs, at every P: at `BASE` it cost 14 instructions
per sub-node more than that reader, (1 260 − 504) / 54 between 8 and 62 sub-nodes, and that slope is gone. The first build measured the same (−856 at 62).

**The harness** ([instructions/cloud.json](instructions/cloud.json), [cloud/ab.json](cloud/ab.json)):
every case within noise in instructions (−0.3% to +0.2%, except `store-split` −2.4% and `store-outputs`
+1.0%, both inside the spread repeated counts showed for those cases) and in time at 1 and 2 CPUs
(`store` 8.9 → 8.8 µs, `cell` 10.1 → 10.2 µs); allocations unchanged.

## Conclusion

**Adopt.** The hypothesis holds: at 62 sub-nodes a write with one whole reader falls by 874 instructions,
6.7% (it predicted about 700 and 6%, and was disproved below 3%), and a whole reader's cost no longer
grows with the sub-node count. Marking the read at creation is what makes it free for every other reader:
testing wholeness per release cost the readers of single sub-nodes more than whole readers gained in the
harness. The price is one slot per node with sub-nodes and one store per value change.

Found on the way:

- The mark relies on a whole read's mask being a value no other read can have. `PortSet::VALUES` is
  that only because masks are intersected with the parent's sub-nodes at creation; a node of exactly 62
  sub-nodes read through every sub-node is whole either way. If masks ever come from elsewhere (O11's masks at
  the parent), they should carry the mark the same way.
- Spec §7.6 says the version is the newest sub-node's stamp; with this change the engine stores that
  stamp twice (`Header::version` and the slot). A diff naming only bits past the node's sub-nodes moves the
  version and neither the sub-nodes nor the slot, at `BASE` and here alike: a whole reader of such a node does
  not rerun though its parent's version moved. Harmless for a correct diff; the spec could say a diff
  names only the node's own sub-nodes.
