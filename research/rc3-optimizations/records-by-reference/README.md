<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `records-by-reference`: releases and a step's work kept in place, not moved (O4)

Branch `research/rc3-optimizations/records-by-reference`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

Every step of the protocol gathers what it will do once its locks are released in a `Work` (spec §11.4,
step 1), about 240 bytes of nine collections, and carries it out in `work::drain_deferred`, which takes
the `Work` by value. A run makes two such steps (`start_run`, and `end_first_poll` or `after_poll`), and
each builds its `Work`, copies it into `drain_deferred` and moves each 120-byte `Release` out of its list
before it calls `release_children`, which takes the release's children list by value. Releases live in a
`Vec` borrowed from a thread-local spare and handed back at the end of each drain. `address_releases`
clones the children list once per extra epoch a run released.

The [profile](../survey/profile.md) puts collections and moves at 32–38% of every case and `memcpy` at
2–5%; the [hotspots](../survey/hotspots.md) put `work::drain_deferred` at 4.2% of instructions on average
across the cases and 7.5% of `deep`.

Keeping a step's work in place (drained through a reference, its releases held inline and walked by
reference, their children drained in place) removes the copies of `Work` and of each `Release`, the
thread-local spare's take and give-back, and most of building an empty `Work`.

- **Moves:** instructions per run, −15–25% (`HYPOTHESES.md`), on every case that runs; `memcpy` calls
  per run down by two or more on `deep`. Time down with them on one CPU, within noise or better.
- **Disproved if** `deep` falls by less than 8% per run.
- **Caveat, known before measuring.** "Collections and moves" counts every instruction inlined from the
  standard library's collections, `Option`, `cell`, `ptr` and iterators, not only moves. The profile of
  `deep` at BASE (taken for `plain-call`) charges `drain_deferred` 325 instructions a run, the two copies
  of `Work` into it 60, the spare's take and give-back about 80 and the release record's construction and
  walk a few dozen: about 150–250 instructions of a run's 4 300 look removable this way, 3–6%, short of
  the 8%.

## Design

- `protocol/work.rs`: `drain_deferred` becomes a small inlined function over `Work::carry_out(&mut self)`,
  so the caller's `Work` is drained where it lies, never copied; it is forgotten, as now, when it holds
  no buffer.
- Releases are held inline in `Work` (`SmallVec<[Release; 1]>`), so a step with one release, the common
  one, borrows no thread-local buffer; the thread-local spare goes. `carry_out` takes each round's
  releases out of `Work` at once and walks them by reference, passing each one's parts by reference.
- `protocol/propagate.rs`: `release_children` takes the children list by mutable reference and drains
  it in place; its callers in `deliver.rs` and `link.rs` lend theirs.
- Unchanged: what each step gathers, `address_releases` (which clones the children list only for a run
  that released several epochs), and the rare parts of `Work`.

## Guarantees

- §11.4 steps 1, 4 and 6: kept. The same work is gathered under the same locks and carried out after
  them in the same order: releases (in the order gathered, those a batch adds forming the next batch),
  diagnostics, cut reruns, kept references and released generations, spawns, wakes, then the tokens
  handed back. Only where the records live while that happens changes.
- No other promise is touched: no step, lock or count changes, so the TLA+ specs and their counts are
  unchanged; the loom models check the engine's interleavings with and without the fast path.
