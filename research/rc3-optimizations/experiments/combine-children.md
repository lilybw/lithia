<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O20 on O16 and O11 `combine-children`: a subscriber list sized and walked once

Branch `research/rc3-optimizations/combine-children` (tip `ac60d32`) from BASE `8ecc78c`, in two steps:
**P** `ac657d4` (children-reserve O16 and subnode-readers O11, with TLA+ mutations S64–S70) and **P + O20**
`28480af` (subscriber-list). Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** On P a filtered write still walks the subscriber map, about 25 instructions an entry for
the 124 of 128 it does not upgrade; O20's dense list at 5–8 an entry: `store` and `store-outputs` −4% to
−8% against P, `cell-outputs` −1% to −3%, `store-create` −2% to −4%, allocations as P but `store-create`
19 fewer. *Disproved if*, against P, `store` falls by less than 3%, any case rises by more than 0.5%, or a
spec bench row that frees many children of one node slows beyond noise.

## Change

- P: O11's entries (`Subscriber { child, reads }`) with O16's reserve in `live`; O11's `reading` gathers
  unsized, so a filtered write reaching every reader (`store-all`) keeps BASE's 27 allocations.
- P + O20: O20's list in id order carries O11's entries, `(NodeId, Option<Subscriber>)`, 32 bytes, `None`
  marking a removed one; `live` and `reading` both run O20's one pass, `reading` upgrading only entries
  whose mask meets the change; `live` reserves the entries not removed.

## Result

Gate at both steps: `check.py full` (353 tests, 69 loom models); `tlc.py --tier quick` 69 of 69, no count
moved.

| O20 on P, three counts each | P | P + O20 | change |
|---|---:|---:|---:|
| store | 36 705 | 35 031 | −4.6% |
| store-outputs | 35 695 | 34 879 | −2.3% |
| cell | 65 001 | 62 808 | −3.4% |
| cell-outputs | 93 790 | 91 940 | −2.0% |
| store-create | 2 315 777 | 2 235 953 | −3.4% |

- 11 of 14 cases lower beyond the counts' noise, none higher. The filtered walk saves 1 137 instructions a
  write: about 15.5 an entry skipped, not 5–8. `store-create` 2 143 → 2 124 allocations. Time within noise
  everywhere against P.
- Freeing many children of one node: every row overlaps P; in instructions the rerun of 10 000 −4.0% and
  the rebuild of 100 −2.6%, both below BASE.
- **The whole against BASE** (five interleaved repeats): `store` −40.0% instructions, 8.8 → 5.6 µs at one
  CPU and 9.0 → 5.7 µs at two; `store-outputs` −43.8%, 8.9 → 5.5 µs and 9.0 → 5.6 µs; p99 at one CPU
  21.3 → 7.2 and 11.6 → 6.8 µs; `cell` −4.2%, `create` −5.8%; allocations `store` 17 → 12, `cell` 18 →
  13, `broad` 85.2 → 77.5. Guard variables, from the partners and within noise in time: `avoidable`
  +1.2%, `cell-outputs` +1.1%, `diamonds` +0.7%, `tree` +0.6%, `store-split` +0.5%.
- Not measured: the list never shrinks (a node that once had 10 000 children keeps about 320 KB until it
  is freed), and compaction at half is one O(n) pass.

## Verdict

**Adopt O20 on its partners**: past its 3% threshold, short of its −4% to −8% estimate in the single
trace, no guard variable worse against P. Its gain is in work, not yet in time on this machine.

**Decided** (2026-12-10): adopt subscriber-list (O20) on children-reserve and subnode-readers; merged with
O11, O16's reserve reaches only `live`, and entries are 32 bytes, not 24. In `research-and-development`
through merge `4242d12` (`85929d9`), 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/combine-children/` at `617fe7a`.
