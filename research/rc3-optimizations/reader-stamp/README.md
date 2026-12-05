<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# reader-stamp (R4): an output's reader tests its port and one told stamp

Branch `research/rc3-optimizations/reader-stamp`, from `BASE` (`8ecc78c`).

## Hypothesis

A dependency on an output reads the output's port and both reserved ports, so a host-node's failure
reaches it (spec §3.7 rules 5 and 7, §7.6); on every release of the host-node, `Ports::stamp_for` takes
the newest of three stamps for each such reader, where a reader of one port of a store takes one.

- **Evidence** (profile 2): `Ports::stamp_for` costs 10 752 instructions per iteration in `store-outputs`
  against 7 168 in `store`, 84 per reader of an output against 56 per reader of a port, each case
  releasing 128 readers per write.
- **Expected:** keeping the newer of the two reserved stamps in one more slot, which telling writes,
  lets a reader of both load two words: about −25 instructions per reader of an output per release of its
  host-node, `store-outputs` and `cell-outputs` about −3 k per iteration; readers of value ports alone
  (`store`, `cell`) and cases without ports do not move.
- **Disproved** if `store-outputs` falls by less than 2 k instructions per iteration.

## Design

- `PortVersions` gains one slot after the two reserved ones: the newest told stamp. `set` writes it
  with the stamp whenever the change names a reserved port, after the reserved ports' own slots; only
  `Ports::tell` names them, under the `told` lock, so the slot only rises.
- `newest` takes that slot for a read holding both reserved ports and loops over the read's value ports
  alone; a read of one reserved port, which a crate may name through the access module, loads its own
  slot as before.

## Guarantees

- **§7.6, a told status reaches readers of the reserved ports.** Kept: the told slot takes the same stamp
  as the reserved slots, in the same locked section, after them (Release stores, Acquire loads), and a
  release carrying a told change is gathered after the tell that took its stamp returned, so a reader
  sees the slot at least at that stamp. A reader of both reserved ports takes the newer of their stamps
  either way; the slot is that newer stamp.
- **TLA+ `OutputsFail`** (a reader of an output is failed with its node): the models have no separate told
  stamp, so they cannot tell the two layouts apart; the outputs and ports models are run as a check
  (`--tier quick`, `MCOutputsFeed`, `MCOutputsWhole`, `MCPorts`, `MCPortsToldAsync`) and their counts must
  not move.
