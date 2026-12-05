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

## Results

Engine commit `02b2545`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc's allocator), both harness binaries built with line
tables. The change measured is not the pre-registered design, which made `deep` slower; four versions
were counted on `deep`, `avoidable`, `store` and `tree` (callgrind, `--no-write`) before one was taken
through the gate:

| version | what | deep | avoidable | store | tree |
|---|---|---:|---:|---:|---:|
| A, the design | releases inline (`SmallVec<[Release; 1]>`, no thread-local spare), walked by reference; `drain_deferred` inlined over a `&mut` drain | +0.4% | +0.5% | −0.1% | +0.4% |
| **B, measured** | releases in their `Vec` and its spare, as at BASE, walked by reference, children drained in place | −1.0% | −0.6% | −1.5% | −0.8% |
| C | B, and the four parts of `Work` few steps use (wakes, diagnostics, resumes, cut reruns) boxed at first use | −1.1% | −0.3% | +0.0% | −0.8% |
| D | C, and `start_run` and `end_first_poll` carry their `Work` out in place and drop it after | +2.0% | +1.0% | −1.8% | +1.5% |

- **A.** A `Release` held inline grew `Work` from nine collections to one with a 120-byte record in it,
  and copying it into `drain_deferred` stayed a `memcpy` call even with `drain_deferred` inlined: the two
  copies a run makes went from 30 to 65 instructions each, and `Work::allocates_nothing` went out of
  line (40 a run). The spare's take and give-back (128 a run with `Work::release`'s push) went, which
  did not make up for it.
- **C.** Boxing the rare parts shrinks `Work` by four `Vec`s, but its copy into `drain_deferred` stays a
  `memcpy` call of the same cost; the tests of the parts it saves are a few instructions.
- **D.** Draining in place saves the copy, but the emptied `Work` is then dropped by its fields' drop
  glue, which costs more than the copy and the `mem::forget` BASE uses after it.

B, attributed on `deep` (`survey/profile_run.py`, `survey/callgrind_cost.py`, 431 244 → 426 838 per write),
saves 43 instructions a run: dropping each release's `Drain` (26) and the moves of each 120-byte record
out of its list in `drain_deferred` (15). `memcpy`, `Work::release` and `keep_spare` are BASE's.

**Gate.** `check.py full` on `02b2545`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 351 tests, the 69 loom models with and without the fast path, tools, spec citations, access
names, mypy: all pass. TLC not run: no step, lock or count changes.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | records-by-reference | change |
|---|---:|---:|---:|
| deep | 431 218 | 426 800 | -4 418 (-1.0%) |
| broad | 4 246 202 | 4 205 218 | -40 983 (-1.0%) |
| diamonds | 155 894 | 154 540 | -1 354 (-0.9%) |
| tree | 44 877 | 44 544 | -334 (-0.7%) |
| avoidable | 10 063 | 10 009 | -54 (-0.5%) |
| create | 49 780 478 | 49 808 467 | +27 989 (+0.1%) |
| store | 58 609 | 58 636 | +27 (+0.0%) |
| store-all | 558 821 | 553 116 | -5 705 (-1.0%) |
| store-split | 32 466 | 32 692 | +226 (+0.7%) |
| store-projections | 192 428 | 190 207 | -2 221 (-1.2%) |
| store-create | 2 289 394 | 2 293 097 | +3 703 (+0.2%) |
| cell | 65 761 | 65 316 | -445 (-0.7%) |
| store-outputs | 61 995 | 60 764 | -1 231 (-2.0%) |
| cell-outputs | 92 156 | 90 360 | -1 795 (-1.9%) |

**Time and allocations** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs;
the median over repeats, ≈ where the fastest-to-slowest ranges overlap):

| case | CPUs | BASE µs [fastest–slowest] | branch | ratio | allocations |
|---|---:|---|---|---:|---|
| deep | 1 | 50.7 [50.0–59.3] | 49.9 [49.5–51.6] | 0.99 ≈ | 16.4 → 16.3 |
| deep | 2 | 50.0 [49.8–71.8] | 49.8 [49.4–70.4] | 1.00 ≈ | 16.3 → 16.3 |
| broad | 1 | 545.9 [525.3–731.0] | 541.6 [519.0–560.7] | 0.99 ≈ | 85.5 → 85.3 |
| broad | 2 | 924.9 [718.6–1 288.6] | 1 010.7 [826.9–1 280.9] | 1.09 ≈ | 364.5 → 411.3 |
| diamonds | 1 | 18.0 [17.9–18.6] | 17.9 [17.7–27.2] | 0.99 ≈ | 28.6 → 28.6 |
| diamonds | 2 | 18.0 [17.8–20.0] | 17.9 [17.7–21.8] | 1.00 ≈ | 28.6 → 28.6 |
| tree | 1 | 5.3 [5.3–5.5] | 5.3 [5.2–5.4] | 0.99 ≈ | 12.1 → 12.1 |
| tree | 2 | 5.4 [5.3–6.4] | 5.3 [5.2–8.0] | 0.98 ≈ | 12.0 → 12.0 |
| avoidable | 1 | 1.2 [1.2–1.7] | 1.2 [1.2–1.4] | 0.98 ≈ | 7.0 → 7.0 |
| avoidable | 2 | 1.2 [1.2–1.4] | 1.2 [1.2–1.6] | 0.98 ≈ | 7.0 → 7.0 |
| create | 1 | 6 574.4 [6 240.7–9 797.5] | 6 536.1 [6 176.2–10 569.0] | 0.99 ≈ | 31567.7 → 31568.0 |
| create | 2 | 14 831.0 [8 232.2–16 271.2] | 14 931.2 [10 550.3–16 597.3] | 1.01 ≈ | 31568.3 → 31569.3 |
| parallel | 1 | 2 054.9 [2 042.2–3 486.4] | 2 051.4 [2 042.4–2 201.2] | 1.00 ≈ | 23.0 → 23.0 |
| parallel | 2 | 1 191.7 [1 156.1–1 287.8] | 1 195.7 [1 164.2–1 445.2] | 1.00 ≈ | 173.0 → 173.0 |
| store | 1 | 8.9 [8.8–9.1] | 8.8 [8.7–9.2] | 0.99 ≈ | 17.0 → 17.0 |
| store | 2 | 8.9 [8.8–9.3] | 8.9 [8.8–9.5] | 1.00 ≈ | 17.0 → 17.0 |
| store-all | 1 | 66.8 [66.4–69.9] | 66.2 [65.6–67.4] | 0.99 ≈ | 27.0 → 27.0 |
| store-all | 2 | 159.6 [130.8–214.1] | 147.9 [122.0–173.3] | 0.93 ≈ | 65.1 → 55.5 |
| store-split | 1 | 5.4 [5.4–6.3] | 5.4 [5.3–5.4] | 0.99 ≈ | 11.0 → 11.0 |
| store-split | 2 | 5.5 [5.4–7.8] | 5.4 [5.3–6.0] | 0.99 ≈ | 11.0 → 11.0 |
| store-projections | 1 | 24.9 [24.7–25.9] | 24.4 [24.3–25.5] | 0.98 ≈ | 56.7 → 56.7 |
| store-projections | 2 | 26.1 [24.9–32.7] | 25.8 [24.5–32.1] | 0.99 ≈ | 56.7 → 56.8 |
| store-create | 1 | 604.8 [342.3–792.7] | 588.9 [305.1–779.1] | 0.97 ≈ | 2148.0 → 2148.0 |
| store-create | 2 | 1 028.4 [481.8–1 704.4] | 1 112.2 [628.2–1 812.1] | 1.08 ≈ | 2182.5 → 2186.2 |
| cell | 1 | 10.1 [10.0–10.4] | 10.1 [10.0–10.5] | 0.99 ≈ | 18.0 → 18.0 |
| cell | 2 | 10.6 [10.2–16.1] | 10.6 [10.2–14.3] | 1.00 ≈ | 18.0 → 18.0 |
| store-outputs | 1 | 8.9 [8.8–9.4] | 8.9 [8.8–9.5] | 1.00 ≈ | 17.0 → 17.0 |
| store-outputs | 2 | 9.0 [8.8–11.0] | 9.0 [8.8–9.7] | 0.99 ≈ | 17.0 → 17.0 |
| cell-outputs | 1 | 12.7 [12.7–16.0] | 12.8 [12.7–14.0] | 1.00 ≈ | 89.0 → 89.0 |
| cell-outputs | 2 | 14.0 [13.2–21.1] | 13.5 [13.0–16.7] | 0.97 ≈ | 89.1 → 89.0 |

Every case and CPU count is within noise; allocations are BASE's.

## Conclusion

**Reject.** Disproved: `deep` falls by 1.0% of its instructions per run (4 312 → 4 268), not the 8% that
would have kept the hypothesis, and no case moves by more than 2%; time is within noise everywhere. The
caveat written before measuring held, and the moves it counted on were smaller still: what the profile
calls "collections and moves" is mostly inlined collection and `Option` code, not copies.

What it found:

- A step's `Work` cannot be made cheaper by keeping it in place alone: copying it into `drain_deferred`
  costs about 30 instructions, and dropping it in place by its parts costs more; BASE's `mem::forget`
  of an empty step after the copy is the cheaper of the two. Holding a release inline makes the copy
  dearer and loses the spare buffer's reuse, so it costs more than the thread-local spare it removes.
- Walking releases by reference is a small, safe saving (43 instructions a run on `deep`, 1%), worth
  folding into a later change that touches `drain_deferred` anyway, not adopting on its own.
- The cost of a step is in its protocol work (`release_children`, `start_run`, `end_first_poll`,
  `take_where`), not in moving its records; O11 and O20 aim there.
