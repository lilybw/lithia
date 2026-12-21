<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O1 `creation-sweeps`: no support sweep per handle dropped while a chain is built

Branch `research/rc3-optimizations/creation-sweeps` (tip `dcc4357`; engine `6e11dfc`, TLA+ `82ebd8b`) from
BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** Building a chain with `fold` drops the previous handle at every step, and each fall sweeps
at once. The sweep's first check of a starting point searched backward to an anchor trusting nothing and
gave up after 64 nodes, so in a long chain it always gave up: lifetime and support were 79% of `create`'s
instructions, `Search::supported` alone 17 M, and `create` made 31.6 allocations per node. A cheaper
sufficient test: `create` −50–75%. *Disproved if* `create` falls by less than 30%.

## Change

- The starting point's search counts a node support holds, other than itself, as supported, but only
  while no writer edge has ever been registered (`ANY_WRITER`, set by `add_writer` under the sweep lock):
  without writers support flows only from older nodes to newer ones. A wrong judgement is caught by the
  region of another sweep, as before.
- An edge test, `a_writer_cycle_is_let_go_once_its_source_loses_its_last_handle`; kept mutation L1.
- TLA+: a constant `TrustStarts` in `Lifetimes.tla`, off in every old model; models `MC…Trust` over each
  `…Fast` model and `MCTrustWriter`; TLA+ mutations L21, L22 each fail `NoLeak`.

## Result

Gate: `check.py full` (352 tests, 69 loom models); `--tier quick` 64 of 64, all sixteen Lifetimes models
at their recorded counts, the eight new ones holding every invariant (`MCReturnTrust` 36 236 states to
`MCScopedTrust` 117 418).

| `create` | BASE | creation-sweeps |
|---|---:|---:|
| instructions per 1 000 nodes | 49 804 392 | 19 295 842 (**−61.3%**) |
| lifetime and support | 39.3 M | 9.0 M |
| time, 1 CPU | 6.50 ms | 2.20 ms (**0.34**) |
| time, 2 CPUs | 13.97 ms | 10.13 ms (≈, the guest's effect) |
| p99, 1 CPU | 6.90 ms | 3.80 ms |
| allocations per node | 31.6 | 17.1 |

Every other case within ±0.6% and within noise; `store-create` does not move, since its cost is the one
sweep that lets 129 nodes go.

## Verdict

**Adopt**: −61% instructions and −66% time on `create`, exact in effect. The flag is coarse: one writer
anywhere turns the trust off for good, and lita's graphs will have writers.

**Decided**: adopt (2026-12-05), and on that evening adopted ahead of the ownership round. Applied on
`verify/rc3-adoption` (`c1353de`), then removed there (`4908a3e`) when counted support with trial deletion
replaced the sweeps (`9e91be6`), the ownership round's option B with its repair. `TrustStarts`, its models
and L21, L22 stay in `docs/tla` as the record of the design replaced, and the edge test stays; kept
mutation L1 went with the switch. So
1.0.0-rc.3, merged as `4242d12`, has no sweeps and none of this change; its `create` is measured in
[baseline-adopted](baseline-adopted.md).

Full folder: `research/rc3-optimizations/creation-sweeps/` at `617fe7a`.
