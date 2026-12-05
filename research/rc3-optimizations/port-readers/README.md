<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# port-readers (O11): a write reaches only the readers of the ports it changed

Branch `research/rc3-optimizations/port-readers`, from `BASE` (`8ecc78c`).

## Hypothesis

A write to a node with ports gathers every subscriber (`Sched::children`, which upgrades each child's
`Weak`), frames them all when its region is framed, and releases them all; each child then locks its
scheduling lock and tests, in `Ports::stamp_for`, whether a port it reads changed (spec §7.6). For a
reader of an unchanged port the answer is no, and the visit is wasted.

- **Evidence** (profile 2 and 4, hotspots): in `store` the release visits all 128 readers, of which 4
  read the written field. `Subscribers::live` upgrades each (6 837 instructions per write),
  `release_children` and `Ports::stamp_for` test each (17 685): about 218 instructions per reader of an
  unchanged port, 1 359 when framed. `subscriber-list` (O20) and `reader-stamp` (R4) found the
  upgrade and the loop are what is left of the walk, and that only a filter at the parent removes them.
- **Expected:** a write to one port of a 62-port store with one reader per port, about 24 k instructions
  at `BASE`, to about 12.5 k; `store` −40% or more (58.9 k instructions per iteration at `BASE`, of which
  124 unchanged readers × 218 ≈ 27 k are the visits this removes); `store-outputs` likewise, since a source
  output's write goes the same way; `store-all`, `store-split`, `create`, `cell` and the cases without
  ports within noise. Allocations per `store` write fall with the children list's size (`children-reserve`
  found it grows by doubling past two).
- **Disproved** if `store` falls by less than 20% in instructions.

## Design

- **The mask beside the subscriber.** `Subscribers` keeps, with each child's id and `Weak`, the ports
  it reads of this node: its `Read` mask for a node with ports, `PortSet::ALL` otherwise (a child reading
  the whole node, or any child of a node without ports). The link stores it when it subscribes.
- **A write carries the ports it changed.** `Node::commit` returns the change's ports with its stamp,
  and a batch records them with each write (`place.rs` records an output's port). Writes of one node in
  a batch are merged as now, their ports united.
- **The parent filters.** `deliver_framed` asks a written plain source (`Kind::Source`, the only kind
  whose writes the filter covers) for the subscribers whose mask meets the ports its writes changed,
  before upgrading any. That one list is framed and released, so a counted release still reaches
  exactly the children its framing counted (spec §7.2). A write whose delivery told a status change
  (`Header::tell`) reaches every child, as now.
- **A wave keeps its ports.** An unframed write's wave records the ports, so a link or a seed that
  frames it again (Case N) frames and releases the same readers.
- **Left out:** a derived node's own releases. Its counted releases must reach every child framing
  counted, and framing runs before the run knows what it changes; only its uncounted releases could
  filter, which needs each run's changed ports carried through its served records. A second step, if
  this one holds.

## Guarantees

- **§7.6, a reader of some ports reruns only when one of them changed.** Kept: the parent's filter
  drops only children for which `stamp_for` would hand no change of this write's ports. A child that has
  not yet seen an older change of its ports (where `stamp_for` hands that change) is reached by that
  change's own release, which met its mask.
- **§7.2, framing and releasing.** Kept: framing and the release share one list, first and again. A
  child a write no longer frames is one whose run it never waited for, which is the point.
- **§9.2, resilience.** An uncounted release opens an entry for a child whose resilience sees its
  parents' failures even without a change; a plain source's status does not change while it lives, and
  a write that tells one reaches every child, so a filtered child misses no failure or recovery.
- **§11.4 steps 2 and 4.** The filter runs under the parent's scheduling lock, where the list is
  gathered now; no lock is added.
- **TLA+.** A constant `ParentFilter` in `Scheduling.tla`, off in every existing model, filters each
  write's framing and release, first and again, by the child's read ports; a new invariant
  `WritesReachReaders` states it. New models turn it on over `MCPorts`, `MCPortsCut`, `MCPortsRecover`
  and `MCCutOutside` with ports (Case N); every old count must hold. Each new rule is undone once to
  show a property fails.
