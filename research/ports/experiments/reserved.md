<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# PH4 `reserved`: status and failure as two reserved ports

Branch `research/ports/reserved` (tip `de1e638`, engine `d86acda`), stacked on [`versions`](versions.md)
(`896b7d5`) from BASE `fe01e12`; its TLA+ gate passed on [`access`](access.md) at `0850b22`.

**Hypothesis.** lithion reads a cell's status and failure as ports (lithion P3, P5), which lithia keeps
unexposed: bits 62 (`STATUS`) and 63 (`FAILURE`), each with a version. A `STATUS` reader runs once each
time the status told to the parent's children changes (ready, pending, failed, ghost, as `lithia::status`
says), not for a synchronous run's passing `Pending`; a `FAILURE` reader on failing, recovering, failing
anew; value and plain readers as on the parent; plain nodes ±0.5%; ports' commit rows within +2%.
*Disproved if* a change goes unseen once the scope settles, a value reader reruns for one, or plain nodes move.

## Change

- `graph/ports.rs`: at most 62 value ports, `PortVersions` two more slots, `Told`, `Ports::tell`;
  `graph/header.rs`: `Header::tell` (an inlined test, `tell_ports` out of line), `told`. Called where a
  node releases its children: `start_run`, `after_poll`, `end_first_poll`, `finalize`, `abandon`
  (`protocol/lifecycle.rs`), `deliver_framed` (`deliver.rs`), `settle` (`propagate.rs`).
- A node with ports compares `status()` with what it last told; a changed status stamps `STATUS`, a
  changed failure (compared as `Arc`s) `FAILURE`, with one fresh stamp, and the release's carry rises to it.
  The filter is unchanged: value readers find their ports' change older than the carry and seen, so none.
- Plain readers of a node with ports get a reader entry for every value port. A status reader reads
  `lithia::status(&parent)`; nothing public changes. Spec §9.2 unchanged; spec §7 as on the parent.
- TLA+ (`0850b22`): a `Tells` constant (`{}` in old models); `Tell(n)` stamps both ports and raises the carry
  of any open obligation (a run's or handover's unreleased record, an entry, a write's plan), and a solo
  write's uncounted release may carry a told stamp: a superset of the engine's release sites. A teller's
  children read only some ports, its value ports by default.

## Evidence

- Edge tests `readers_of_the_reserved_ports_run_when_status_or_failure_changes`,
  `a_reader_of_status_sees_an_async_cell_pending_then_ready` catch each of the kept mutations P5 (never
  stamping), P6 (plain readers unfiltered), P7 (a first poll's release not raised), P8 (a suspended run's
  pending not told). `check.py full`: 321 tests, 62 loom models with and without the fast path.
- TLA+ in `ci.yml`, states/depth on this spec (nightly's differ; the TLA+ round dropped `MCPortsTold`):
  `MCPortsTold` 17 087/33, `MCPortsToldFail` 18 641/33, `MCPortsToldSource` 11 590/45, `MCPortsToldAsync`
  459 593/68 pass `ScopeConsistent`, `PortsPrecise`, `AbsorbedReleased` and the rest; every old model
  keeps its count. Undoing the raise, the filter of a teller's children or their default reads fails
  `ScopeConsistent`, `PortsPrecise` or `AbsorbedReleased`.
- Callgrind against BASE / against `versions`: deep +1.12% / +0.05%, broad +1.17% / +0.58%, diamonds
  +0.78% / +0.15%, tree +0.70% / +0.36%, avoidable +0.43% / +0.58%, create +0.31% / +0.13%.
- Telling costs about 100 instructions per write (+0.4% to +1.8% on the sweep's rows; `P = 32` twice on
  both engines: 19 058 on `versions`, 19 311 to 19 405 here). The cell, 8 ports × 4 readers: 29 845 one
  port changed, 143 738 all (29 516, 142 641 on the parent). No 64-port rows: 62 value ports at most.

## Verdict

**Adopt** (TLA+ gate passed). Within ±0.6% of the parent on plain nodes (the inlined test per release
site); with `versions` +0.3% to +1.2% against BASE, the parent's own share +0.0% to +0.8% in its runs.

## Pitfalls

- A release site that tells must raise its carry (P7): that is what makes a status change a change for
  status readers, in the release's epoch, absorbed or not. The model's `Tell` covers any open obligation,
  a superset of today's sites.
- A plain reader of a node with ports must read every value port (P6), or a raised carry reruns it.
- Open: whether lithion's whole-cell dependency (`adder`) names the reserved bits, and what a status
  reader under `resilience = NONE` does when its parent fails (it fails through its parents first).
- One plain `check.py` saw `support::a_new_writer_holds_again_what_support_let_go_of` count one live node
  too many; 36 runs alone and six of the edge suite passed. Support, not ports; not in `known_bugs.md`.

Full folder: research/ports/reserved/ at c1dd3ec
