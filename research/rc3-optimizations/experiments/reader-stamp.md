<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# R4 `reader-stamp`: an output's reader tests its sub-node and one told stamp

Branch `research/rc3-optimizations/reader-stamp` (tip `29832d0`, engine `5b64948`; first build `8bc6cdc`)
from BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** A dependency on an output reads its sub-node and both status stamps, so
`Ports::stamp_for` took the newest of three stamps per reader: 84 instructions per reader of an output
against 56 per reader of a sub-node. A slot holding the newest told stamp lets such a reader load two
words: about −25 instructions a reader, `store-outputs` and `cell-outputs` about −3 k an iteration;
readers of sub-nodes alone unmoved. *Disproved if* `store-outputs` falls by less than 2 k.

## Change

- `PortVersions` gains a slot after the two status stamps, written by `set` whenever a change names a
  status (only `Ports::tell`, under the `told` lock), so it only rises. `newest` loads it for a read of
  both status stamps.
- `8bc6cdc` tested each read before its loop; `5b64948` tests where the loop reaches the status stamps,
  which come last. A unit test checks the slot against the stamps and a newer sub-node.

## Result

Gate: `check.py full` (352 tests, 69 loom models); `tlc.py --tier quick` 63 of 63 and the outputs and
sub-node models at their recorded counts.

| case | change per count (final build) | median |
|---|---|---:|
| store-outputs | −1 217, −2 108, −2 285, −1 523 | −1 816 (−2.9%) |
| cell-outputs | −1 649, −2 168, −1 939, −2 234 | −2 054 (−2.2%) |
| store | −345, +501, +835 | +501 (+0.9%) |
| cell | +719, +187, +810 | +719 (+1.1%) |

- A reader of an output saves 15 instructions a release, not 25 (84 → 69); a reader of sub-nodes alone
  pays about 4, since the compiler splits the loop on the failure bit. The first build cleared 2 k but
  cost sub-node readers 5 (`store` +1.1% and +1.7%).
- Time within noise on every case; allocations unchanged.
- Found: a dependency on an output reads both status stamps, so a change of the host-node's status
  alone, `Pending` included, reruns every reader of its outputs. Spec §3.7 rules 5 and 7 ask only for the
  failure to reach them.

## Verdict

**Reject**: sound, but disproved by its own measure (−1.8 k, not −2 k), and it costs readers it said
would not move. Worth retrying only on top of O11, which leaves fewer releases to filter.

**Decided** (2026-12-05): rejected; retry only on top of O11. Retried in
[combine-subnode-path](combine-subnode-path.md), where it passed its rule on O11 and was adopted
(2026-12-10); in `research-and-development` through merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/reader-stamp/` at `617fe7a`.
