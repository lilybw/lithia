<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O12 `tell-on-change`: status stamps told only where a status can change

Branch `research/rc3-optimizations/tell-on-change` (tip `533b210`, engine `7cc500c`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** A node with sub-nodes tells its children its status at seven release sites: `Header::tell`
builds a `Told`, locks the `told` mutex (under the scheduling lock at four sites) and compares, though
almost nothing changed and a plain source's status cannot change while it lives. About −100 instructions
a write to a source with sub-nodes, −90 a release of a derived one, one lock fewer. *Disproved if* `store`
falls by less than 50 instructions a write, or a case without sub-nodes rises beyond noise.

## Change

- `deliver_framed` skips `tell` for a written `Kind::Source`: only disposal changes its status, told
  through `close_served`.
- Elsewhere, `Ports` keeps an atomic copy of the status kind last told (`told_kind`, written inside the
  lock); `Header::tell` returns without locking when the kind from the phase word equals it and is not
  `Failed`. A failed node still locks, to compare the failure's `Arc`.
- A loom model, `a_reader_of_an_output_is_told_its_hosts_last_status` (5 432 interleavings), fails with
  telling turned off.

## Result

Gate: `check.py full` (351 tests, 70 loom models); `tlc.py --tier quick` 63 of 63 and the sub-node and
outputs models at their recorded counts; no TLA+ file changed.

- `Header::tell_ports` (64 instructions an iteration, plus the `Told` built and dropped) is no longer
  called in `store` or `cell`: the predicted −100 a write and a release, and one lock fewer.
- Whole cases within the 1% spread of repeated counts: `store` 58 536 → 58 196 (−0.6%), `cell` 65 415 →
  64 776 (−1.0%), `store-outputs` −0.5%, `cell-outputs` −0.2%.
- Time within noise at 1 and 2 CPUs (`store` 8.9 → 8.8 µs); allocations unchanged.
- Found: spec §11.4 step 1 does not list the `told` lock; a failed node still locks at every release.

## Verdict

**Combine**: it does what it predicted, sound and small, but about 100 instructions a write is below what
this machine resolves in a whole case.

**Decided**: combine (2026-12-05); measured in [combine-subnode-path](combine-subnode-path.md) on O11 and
O13, where it took the `told` lock and its test off every sub-node path, and adopted (2026-12-10). In
`research-and-development` through merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/tell-on-change/` at `617fe7a`.
