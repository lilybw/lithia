<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# whole-version (O13): a whole reader tests its parent's version, not every port

Branch `research/rc3-optimizations/whole-version`, from `BASE` (`8ecc78c`).

## Hypothesis

A reader without `reads` of a node with ports reads every value port (spec §7.6, Reads), so on every
release of that parent `Ports::stamp_for` loads each value port's stamp to find the newest
(`PortVersions::newest`, a loop over the mask's bits), and so does the recovery test
`parents_changed_since`. The newest value port's stamp is, by §7.6, the parent's version.

- **Evidence** (code survey 1.3, C3): 13.5 instructions per port per release; one whole reader of a
  62-port store costs 11 605 instructions per write against 10 373 at 8 ports, about 730 of the
  difference in the 54 extra slots.
- **Expected:** that cost becomes a constant: about −700 instructions (−6%) on a write to a 62-port store
  with one whole reader, about −90 at 8 ports; nothing on readers of some ports. The round's harness has
  no whole reader of a node with ports (its store readers read one port, `store-projections`' store has
  none), so its cases should not move beyond noise; the effect is measured with a scratch benchmark of
  the survey's shape (below), not committed.
- **Disproved** if the 62-port write with one whole reader falls by less than 3%, or by less than
  half the per-port cost (13.5 × 54 / 2 ≈ 360 instructions).

## Design

- `PortVersions` keeps one more slot after the reserved ones: the version, as the ports record it. `set`
  stores a change's stamp into it whenever the change names a value port, after the value ports' slots.
  Every value port change goes through `set` under the node's write lock with a stamp taken under that
  lock (`stamp_version`, `reflow`), so the slot is the newest value port's stamp; telling stores only
  reserved ports and leaves it.
- A read is whole when its mask holds every value port. `newest` then takes the version slot for the
  value ports and loops only over the reserved ports the mask also holds, none for a plain reader. No
  mark is stored: the test is a compare against `all()`, which the loop computed already.
- `stamp_for` and `parents_changed_since` go through `newest` and need no change.

## Guarantees

- **§7.6, the version is the newest value port's stamp.** Kept and relied on: the slot is written with
  the same stamp as the value ports, after them, by the same calls, under the write lock, so it is the
  newest of them once a change has landed. A diff that named only bits past the node's ports would move
  the node's version without any port; it moves no slot either, as at `BASE`.
- **§11.4 step 5, port stamps land before the version.** The slot is stored after the value ports' slots
  and before `Header::version` (Release stores, Acquire loads). A release carries a change only after
  the commit that made it has returned, so a reader sees the slot at least at that change. A concurrent
  write between its port stores and its slot store is seen by a whole reader one release later than by
  port loads; that write's own release reaches the reader, and a release's stamp is capped at its carry
  either way, so no change is lost and none is taken early (a torn read, which at `BASE` could hand a
  reader a newer port stamp before the version, now hands it none).
- No TLA+ model separates the version from the port stamps (they share a stamp in the models), so the
  ports models are run as a check (`MCPorts`, `MCPortsAsync`, `MCPortsDerived`, `MCPortsRecover`,
  `MCPortsCut`), and their counts must not move.
