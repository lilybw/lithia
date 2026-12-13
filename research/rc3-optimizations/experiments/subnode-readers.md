<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O11 `subnode-readers`: a write reaches only the readers of the sub-nodes it changed

Branch `research/rc3-optimizations/subnode-readers` (tip `553f364`; engine `98a73fc` and `8faadc9`, TLA+
`4de0173` and `553f364`) from BASE `8ecc78c`. It began as `research/rc3-optimizations/port-readers`
(tip `e8c4454`, an ancestor). Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** A write to a node with sub-nodes upgraded, framed and released every subscriber, and each
child then tested in `Ports::stamp_for` whether a sub-node it reads changed: in `store`, 124 of 128
readers read an unchanged field, about 218 instructions each. Filtering at the parent by each
subscriber's mask: `store` −40% or more, `store-outputs` likewise. *Disproved if* `store` falls by less
than 20%.

## Change

- `Subscribers` keeps each child's `reads` mask beside its `Weak` (`PortSet::ALL` for a whole reader);
  `Subscribers::reading(changed)` tests it before upgrading. `Node::commit` returns the changed sub-nodes,
  and batches carry them.
- `deliver_framed` gathers, for a written plain source (`Kind::Source`) whose delivery told no status,
  only the subscribers reading a changed sub-node, for both framing and release; a wave records the
  sub-nodes so a link or seed that frames it again (Case N) reaches the same readers. A derived node's
  releases are not filtered. Releases that filter nothing skip the test (`8faadc9`: the first build cost
  cases without sub-nodes 0.4–1.8%).
- TLA+: a constant `ParentFilter` in `Scheduling.tla`, off in every old model, and the invariant
  `WritesReachReaders`; models `MCPortsReach` (6 575 states), `MCPortsReachCut` (44 665),
  `MCPortsReachRecover` (1 102), `MCPortsReachLink` (277 236); in the second round (`553f364`)
  `MCPortsReachTold` (17 297), `MCPortsReachToldBody` (912), `MCPortsReachReflow` (14 842). TLA+
  mutations S64–S70 each fail a property.

## Result

Gate: `check.py full` (352 tests, 69 loom models); every old model at its recorded count; the models
found no engine fault.

| case | BASE | subnode-readers | change |
|---|---:|---:|---:|
| **store** instructions | 57 670 | 36 369 | **−36.9%** |
| store-outputs instructions | 61 201 | 36 442 | −40.5% |
| store time, 1 CPU | 8.9 µs | 5.7 µs | **0.64** |
| store-outputs time, 1 / 2 CPUs | 8.9 / 9.0 µs | 5.7 / 5.8 µs | 0.63, 0.65 |
| store p99 | 22.7 µs | 8.5 µs | |
| allocations a write (both) | 17 | 12 | |
| `fields` at 62, one reader each | 4 283 ns | 2 645 ns | −38% |

- What is left of the walk is the map's `extract_if` over all 128 entries, about 25 instructions per
  reader of an unchanged sub-node against about 180.
- `create` −5.3%, all allocator: a subscriber entry grew from 16 to 24 bytes, which moves a node's
  allocation size. Every other case within ±1.3% and within noise in time.

## Verdict

**Adopt**: −36.9% on `store`, past the 20% bound and just under the 40% expected; time −36% at one CPU.

**Decided**: adopt (2026-12-05), but only once TLA+ covered a delivery that told reaching every child and
the seed's filtered re-frame; modelled in `553f364`, ready to adopt. Still unmodelled: a body's write
changing only some sub-nodes of a source that tells, a generator writing such a source, and filtered
releases of derived nodes (not built). Measured with O13, O12 and R4 in
[combine-subnode-path](combine-subnode-path.md) and with O16 and O20 in
[combine-children](combine-children.md); in `research-and-development` through merge `4242d12`
(`e0abaea`), 1.0.0-rc.3. Spec §7.6 gained the rule.

Full folder: `research/rc3-optimizations/subnode-readers/` at `617fe7a`.
