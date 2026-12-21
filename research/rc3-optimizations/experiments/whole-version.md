<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O13 `whole-version`: a whole reader tests its parent's version, not every sub-node

Branch `research/rc3-optimizations/whole-version` (tip `2389ade`, engine `0520c12`; first build `0df4446`)
from BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** A reader without `reads` of a node with sub-nodes reads every sub-node, so each release
loops over all their stamps to find the newest (`PortVersions::newest`), which by spec §7.6 is the parent's
version: 13.5 instructions per sub-node per release. Keeping that version in a slot makes it a constant:
about −700 instructions (−6%) on a write to a 62-sub-node store with one whole reader. *Disproved if* that
write falls by less than 3%, or by less than about 360 instructions.

## Change

- `PortVersions` gains a version slot after the status stamps; `set` writes it whenever a change names a
  known sub-node, after their slots and before `Header::version`. Telling leaves it.
- `0df4446` tested every read for wholeness in `newest`; `0520c12` marks a whole read at creation instead:
  its mask is `WHOLE` (`PortSet::VALUES`), which no partial mask equals, and `newest` compares with that
  constant. A unit test checks a told status moves the status slots and not the version.

## Result

Gate: `check.py full` (352 tests, 69 loom models); `tlc.py --tier quick` 63 of 63 and `MCPorts`,
`MCPortsAsync`, `MCPortsCut`, `MCPortsToldAsync` at their recorded counts.

A write to sub-node 0 of a `[u64; P]` store, then a flush (a scratch program; the harness has no whole
reader of a node with sub-nodes):

| P | one whole reader | one reader of sub-node 0 |
|---:|---|---|
| 8 | 11 856 → 11 740 (−116, −1.0%) | 11 759 → 11 767 |
| 32 | 12 423 → 11 966 (−457, −3.7%) | 11 987 → 11 995 |
| 62 | 13 116 → 12 243 (**−874, −6.7%**) | 12 263 → 12 268 |

- A whole reader now costs what a reader of one sub-node costs; BASE's slope of 14 instructions per
  sub-node is gone. The first build gained the same, but its per-release test cost sub-node readers
  `store` +1.7% to +3.7%.
- The harness within noise in instructions and time at 1 and 2 CPUs; allocations unchanged.
- Found: a diff naming bits past the node's sub-nodes moves its version but no slot, at BASE and here;
  spec §7.6 could say a diff names only the node's own sub-nodes.

## Verdict

**Adopt**: −874 instructions (−6.7%) at 62 sub-nodes, past its 3% bound; one slot per node with sub-nodes
and one store per value change.

**Decided**: adopt (2026-12-05); measured again with O11, O12 and R4 in
[combine-subnode-path](combine-subnode-path.md). In `research-and-development` through merge `4242d12`,
1.0.0-rc.3.

Full folder: `research/rc3-optimizations/whole-version/` at `617fe7a`.
