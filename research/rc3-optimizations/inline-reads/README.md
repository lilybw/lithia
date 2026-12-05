<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `inline-reads`: reads inline through the place (R2)

Branch `research/rc3-optimizations/inline-reads`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

rc.3 reads every handle through a `Place` (a node's own value, or an output of a host-node). `get()`
calls `Place::read_or_panic`, which is not inlined, which calls `Node::read`, which is not inlined either:
in `store`, 2 560 + 4 224 instructions for 128 reads against rc.2's 5 412, about 11 more per read
([profile](../survey/profile.md), finding 1). Inlining the place's match and the node's read into `get()`,
with the output arm and the panic out of line, gives those 11 back.

- **Moves:** `store-split` about −1.5 k instructions per iteration (128 reads), `store` and `cell` about
  −1.4 k, `store-outputs` and `cell-outputs` likewise for their 128 reads (through the output arm, so
  less); the other cases by about 11 instructions per read they make (`broad` 1 000 reads, `deep` one).
  Time within noise on most cases; the reads are a few percent of a write.
- **Disproved if** `store-split` falls by less than 1 k instructions per iteration.

## Design

- `place.rs`: `Place::read` and `Place::read_or_panic` are `#[inline]`. The node arm calls `Node::read`
  inline; the output arm is a function of its own, `#[inline(never)]`, so the match stays two words of
  code at each call. The panic of a read under `disposed = FAIL` moves to a `#[cold]` function that
  keeps `#[track_caller]`, so the message and its location stay as they are.
- `handles.rs`: `Node::read` is `#[inline]`; its ghost branch (a diagnostic or `Err(Ghosted)`) stays as
  it is, behind the one load of the phase.
- Nothing else changes: no type, no lock, no ordering.

## Guarantees

- Kept: spec §10.5 (a read of a disposed node fails, warns or reads as its `disposed` option says), the
  panic's message and caller location, §3.7 (an output reads its own cell), §11.4 (reads take the value
  cell's read lock only).
- Weakened or dropped: none. Only where the compiler places code changes.
