<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# reader-stamp (R4): an output's reader tests its sub-node and one told stamp

Branch `research/rc3-optimizations/reader-stamp`, from `BASE` (`8ecc78c`).

## Hypothesis

A dependency on an output reads the output's sub-node and both status stamps, so a host-node's failure
reaches it (spec §3.7 rules 5 and 7, §7.6); on every release of the host-node, `Ports::stamp_for` takes
the newest of three stamps for each such reader, where a reader of one sub-node of a store takes one.

- **Evidence** (profile 2): `Ports::stamp_for` costs 10 752 instructions per iteration in `store-outputs`
  against 7 168 in `store`, 84 per reader of an output against 56 per reader of a sub-node, each case
  releasing 128 readers per write.
- **Expected:** keeping the newer of the two status stamps stamps in one more slot, which telling writes,
  lets a reader of both load two words: about −25 instructions per reader of an output per release of its
  host-node, `store-outputs` and `cell-outputs` about −3 k per iteration; readers of sub-nodes alone
  (`store`, `cell`) and cases without sub-nodes do not move.
- **Disproved** if `store-outputs` falls by less than 2 k instructions per iteration.

## Design

- `PortVersions` gains one slot after the two status stamps ones: the newest told stamp. `set` writes it
  with the stamp whenever the change names a status stamp, after the status stamps' own slots; only
  `Ports::tell` names them, under the `told` lock, so the slot only rises.
- `newest` takes that slot for a read holding both status stamps and loops over the read's sub-nodes
  alone; a read of one status stamp, which a crate may name through the access module, loads its own
  slot as before.

## Guarantees

- **§7.6, a told status reaches readers of the status stamps.** Kept: the told slot takes the same stamp
  as the reserved slots, in the same locked section, after them (Release stores, Acquire loads), and a
  release carrying a told change is gathered after the tell that took its stamp returned, so a reader
  sees the slot at least at that stamp. A reader of both status stamps takes the newer of their stamps
  either way; the slot is that newer stamp.
- **TLA+ `OutputsFail`** (a reader of an output is failed with its node): the models have no separate told
  stamp, so they cannot tell the two layouts apart; the outputs and sub-nodes models are run as a check
  (`--tier quick`, `MCOutputsFeed`, `MCOutputsWhole`, `MCPorts`, `MCPortsToldAsync`) and their counts must
  not move.

## As built

Engine commit `5b64948`, in two steps:

1. `8bc6cdc` tested each read for both status stamps before its loop, then loaded the told slot and looped
   over the sub-nodes. `store-outputs` fell by 2 510 and 3 169 instructions in two counts, but the test
   cost every reader of sub-nodes alone: `store` +1.1% and +1.7%, `cell` +0.4% and +1.7%; attributed,
   `Ports::stamp_for` went 7 168 → 7 808 in `store` (+5 per reader) and 10 752 → 8 576 in `store-outputs`
   (−17 per reader). A variant with one loop and the test after `known` was no better (`store` +3.2%).
2. `5b64948` makes the test where the loop reaches the status stamps, which come last: a read of value
   sub-nodes alone never gets there. The compiler still splits the loop on the failure bit, so a reader of a
   sub-node pays about 4 instructions: `stamp_for` 7 168 → 7 680 in `store`, 10 752 → 8 832 in
   `store-outputs` (84 → 69 per reader of an output).

A unit test (`a_reader_of_both_reserved_ports_takes_the_newest_told_stamp`) checks the told slot against
the status stamps' own and a newer sub-node.

## Results

`check.py full` passed on both builds (352 tests; loom 69 and 69). TLC on the first build (no TLA+ file
changed): `--tier quick` 63 of 63 as recorded; `MCOutputsFeed` 613 346, `MCOutputsWhole` 45 073,
`MCPorts` 7 293 and `MCPortsToldAsync` 110 908 states, as recorded.

**Instructions per iteration**, the final build ([instructions/cloud.json](instructions/cloud.json) and
three recounts of the same code):

| case | change per count | median |
|---|---|---:|
| store-outputs | −1 217, −2 108, −2 285, −1 523 | −1 816 (−2.9%) |
| cell-outputs | −1 649, −2 168, −1 939, −2 234 | −2 054 (−2.2%) |
| store | −345, +501, +835 | +501 (+0.9%) |
| cell | +719, +187, +810 | +719 (+1.1%) |

Every other case moved by −0.5% to +0.3%, except `store-split` +1.2% (no sub-nodes; within its spread).

**Time** ([cloud/ab.json](cloud/ab.json)): every case within noise (`store-outputs` 8.9 → 9.0 µs,
`cell-outputs` 12.9 → 12.8 µs, `store` 8.9 → 8.9 µs); allocations unchanged.

## Conclusion

**Reject.** The told slot works and is sound, but the hypothesis is disproved by its own measure:
`store-outputs` falls by about 1.8 k instructions (median of four counts; 1.9 k attributed to
`stamp_for`), not the 2 k it required, because a reader of an output saves 15 instructions per release,
not 25; and readers of sub-nodes alone, which it said would not move, pay about 4 per release, since
the loop must still learn whether it will meet the status stamps. Built the other way (`8bc6cdc`), the
saving clears 2 k but the cost to sub-node readers grows to 5. Neither moves time on this machine. O11, which
stops releasing readers of unchanged sub-nodes at the parent, removes most of the loop this targets; the slot
is worth trying again only on top of it, where every release a reader still gets is one it may need.

Found on the way: a dependency on an output reads both status stamps (`new_node`), so a change of the
host-node's status alone, `Pending` included, reruns every reader of its outputs. Spec §3.7 rules 5 and 7
ask for the failure to reach them; whether they also need the status sub-node is for the spec to say. If the
failure sub-node alone sufficed, its readers would load two stamps with no new slot and no test.
