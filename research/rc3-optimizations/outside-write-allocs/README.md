<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `outside-write-allocs`: a write from outside lithia allocates nothing (O6)

Branch `research/rc3-optimizations/outside-write-allocs`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

A write from outside the graph, by a task rather than a body, is a batch of its own, delivered as a new
root epoch (spec §6.2); in a lithia task, as in the harness's cases, the task's `flush` delivers it and
runs the synchronous runs it readies itself (spec §11.4 step 4). The [hotspots](../survey/hotspots.md)
survey's DHAT run names the seven allocations of such a write in `avoidable` (7.0 per write):
`context.rs:372`, `deliver.rs:146` and `:217`, `deliver.rs:23` (`upgrade_sorted`), two `Arc::new` in
`deliver`'s path, and `fast_path::keep`. A DHAT run of BASE's harness binary (`avoidable`, 10 and 110
writes, one CPU) confirms one allocation per write at each, and their stacks name them:

1. the batch's list of writes, which the write starts in the task's frame (`context::record`);
2. the root epoch (`Epoch::root`, an `Arc`);
3. the list `upgrade_sorted` makes of the live written nodes;
4. the list of counted children per written node in `deliver_framed`;
5. `Work::keep`, which `deliver_framed` fills with every written node to hold until its drain;
6. the control of the first run the writer's fast path runs (`RunControl`, an `Arc`), as its loop
   starts with none;
7. the writer's queue of runs (`fast_path::keep`), whose buffer the fast path drops when it closes.

The allocator is 10.9% of `avoidable`, about 1 080 instructions per write.

Keeping 1, 3 and 4 inline (one entry, the common case), holding a written node in `Work::keep` only when
the step's reference is its last, as `Work::keep` already does for children, keeping a closing fast
path's emptied queue for its next opening, and handing the control of the last run a fast path ran to
the next run made on that thread, leaves the epoch: an epoch is shared by every entry and run of the
write and outlived by weak references (waves), so nothing knows when it could be reused.

- **Moves:** allocations per write in `avoidable` from 7.0 to 1.0 (the epoch); `avoidable` −10%
  instructions (`HYPOTHESES.md`), less what the epoch costs; every case that writes from a task (all of
  the harness's) by up to six allocations per write. A write from a task lithia did not start also
  spawns a task for its runs (no fast path is open there), which stays.
- **Disproved if** more than two allocations remain per outside write. `HYPOTHESES.md` expects 0; the
  epoch is known before measuring to stay.

## Design

- `context.rs`: a batch's writes and reflows are a `SmallVec` of one (`Changed`), so recording a single
  write builds no heap list.
- `protocol/deliver.rs`: `upgrade_sorted` returns a `SmallVec` of one; the counted children are a
  `SmallVec` of one; the written, reflowed, created and rerun nodes go to `Work::keep` one by one, which
  holds a node only where the step's reference is its last, and drops the others at once.
- `exec/fast_path.rs`: a fast path that closes with its queue of runs empty leaves the queue's buffer in
  place for its next opening, up to 64 entries.
- `run/control.rs`, `exec/fast_path.rs`: when a fast path's loop ends, the reset control its last run
  left (`RunControl::reset`) is kept in a thread-local spare; `RunControl::for_run`, given no control,
  takes the spare before making one. A spare is reset, and held by nothing else, as a control passed
  between runs on the fast path is today.

## Guarantees

- §6.2, §7.1, §11.4 steps 1 and 4: kept. The write is delivered the same way, into a new root epoch,
  framed and released as before; only the lists that hold it are inline.
- §10.1: kept. A written node the step holds the last reference to is still held until the drain and
  freed there, before its spawns; one held elsewhere too is let go of at once, which frees nothing
  unless its other holder lets go in the same instant, as for a child `release_children` lets go of
  through `Work::keep` today (the node's own drop then frees it, inside an operation of its own).
- §7.3 item 4: kept. A control is reused only once `reset` found nothing else referring to it, as on the
  fast path; the spare is taken by one run at a time, on its own thread.
- Weakened: a thread keeps one reset control (its weak reference to the last node it ran, and that
  node's scope) until its next run, as a fast path's loop keeps one between runs today; and a thread's
  fast path keeps an emptied queue buffer of up to 64 entries between its openings.
- TLA+: no modelled step changes.

## Results

Engine commit `e16c7e7`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc's allocator), both harness binaries built with line
tables.

**Allocation sites** (DHAT, `avoidable`, one CPU, 110 writes less 10, per write; stacks to the first
lithia frame):

| site | BASE | outside-write-allocs |
|---|---:|---:|
| the batch's list of writes (`context.rs:372`, `record_write`) | 1.00 | — |
| the run's control (`RunControl::for_run`, `Arc::new`) | 1.00 | — |
| the root epoch (`Epoch::root`, `Arc::new`) | 1.00 | 1.00 |
| `upgrade_sorted` (`deliver.rs:23`) | 1.00 | — |
| the written nodes kept (`deliver.rs:217`) | 1.00 | — |
| the counted children (`deliver.rs:146`) | 1.00 | — |
| the writer's queue of runs (`fast_path.rs:504`, `keep`) | 1.00 | — |
| **total** | **6.99** | **1.00** |

**Beyond the pre-registered design.** The first build held a batch's reflows inline too; that made every
`Batch`, which each run's frame carries and moves when its poll ends, 32 bytes larger, and `deep` 0.3%
dearer. Reflows are rare, so they stay a `Vec`, taken over into the inline list without a copy of its
buffer (`SmallVec::from_vec`) when they are delivered: `deep` went from +0.3% to −0.2%.

**Gate.** `check.py full` on `e16c7e7`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 351 tests, the 69 loom models with and without the fast path, tools, spec citations, access
names, mypy: all pass. TLC not run: no step, lock or count changes.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | outside-write-allocs | change |
|---|---:|---:|---:|
| deep | 431 226 | 430 204 | -1 023 (-0.2%) |
| broad | 4 247 697 | 4 225 786 | -21 911 (-0.5%) |
| diamonds | 155 906 | 155 152 | -754 (-0.5%) |
| tree | 44 867 | 43 988 | -879 (-2.0%) |
| avoidable | 9 987 | 8 721 | -1 266 (-12.7%) |
| create | 49 776 603 | 49 898 065 | +121 462 (+0.2%) |
| store | 58 624 | 57 309 | -1 315 (-2.2%) |
| store-all | 558 252 | 557 385 | -867 (-0.2%) |
| store-split | 32 901 | 30 905 | -1 996 (-6.1%) |
| store-projections | 192 539 | 189 128 | -3 411 (-1.8%) |
| store-create | 2 301 840 | 2 303 693 | +1 853 (+0.1%) |
| cell | 65 235 | 65 400 | +165 (+0.3%) |
| store-outputs | 61 451 | 60 694 | -757 (-1.2%) |
| cell-outputs | 92 100 | 90 569 | -1 531 (-1.7%) |

Attributed on `avoidable` (`survey/profile_run.py`, `survey/callgrind_cost.py`, 10 065 → 8 631 per write in
that run): the allocator's instructions fall from 1 095 to 151 per write; growing and dropping the five
lists goes (`finish_grow`, `reserve`, the `Vec` iterators: about 450); with no written node to keep, the
drain enters no operation and runs no sweep check (80). The inline lists and the spare add back a few
hundred (`SmallVec` drops, `record_write`'s push, `RunControl::spare`).

**Time and allocations** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs;
the median over repeats, ≈ where the fastest-to-slowest ranges overlap):

| case | CPUs | BASE µs [fastest–slowest] | branch | ratio | allocations |
|---|---:|---|---|---:|---|
| deep | 1 | 51.5 [49.9–83.6] | 50.3 [49.9–51.8] | 0.98 ≈ | 16.3 → 9.6 |
| deep | 2 | 50.4 [49.9–57.9] | 50.7 [50.1–52.8] | 1.01 ≈ | 16.4 → 9.6 |
| broad | 1 | 533.4 [527.8–711.5] | 547.6 [522.0–583.4] | 1.03 ≈ | 85.3 → 72.7 |
| broad | 2 | 819.3 [562.2–1 192.6] | 736.9 [543.5–1 054.3] | 0.90 ≈ | 318.8 → 237.9 |
| diamonds | 1 | 18.1 [17.9–25.0] | 18.0 [17.9–21.9] | 1.00 ≈ | 28.6 → 23.4 |
| diamonds | 2 | 18.1 [17.9–25.5] | 18.1 [17.9–19.2] | 1.00 ≈ | 28.7 → 23.4 |
| tree | 1 | 5.4 [5.3–6.5] | 5.3 [5.2–7.3] | 0.98 ≈ | 12.1 → 6.0 |
| tree | 2 | 5.3 [5.3–7.1] | 5.4 [5.2–7.1] | 1.01 ≈ | 12.0 → 6.0 |
| avoidable | 1 | 1.2 [1.2–1.4] | 1.1 [1.1–1.5] | 0.92 ≈ | 7.0 → 1.0 |
| avoidable | 2 | 1.2 [1.2–1.7] | 1.1 [1.1–1.2] | 0.92 | 7.0 → 1.0 |
| create | 1 | 6 393.2 [5 968.6–7 093.5] | 6 643.3 [6 166.3–7 288.6] | 1.04 ≈ | 31567.7 → 31557.3 |
| create | 2 | 15 093.3 [10 114.9–17 723.1] | 14 534.0 [11 228.3–19 864.6] | 0.96 ≈ | 31569.3 → 31558.3 |
| parallel | 1 | 2 056.5 [2 045.5–3 390.1] | 2 051.9 [2 044.0–2 834.0] | 1.00 ≈ | 23.0 → 17.0 |
| parallel | 2 | 1 163.3 [1 131.5–4 411.1] | 1 161.1 [1 131.8–1 613.8] | 1.00 ≈ | 173.0 → 106.0 |
| store | 1 | 8.9 [8.8–13.9] | 8.8 [8.7–9.0] | 0.98 ≈ | 17.0 → 11.0 |
| store | 2 | 8.9 [8.8–9.7] | 8.9 [8.7–11.5] | 1.00 ≈ | 17.0 → 11.0 |
| store-all | 1 | 66.8 [66.5–68.5] | 67.0 [66.4–88.6] | 1.00 ≈ | 27.0 → 22.0 |
| store-all | 2 | 131.2 [107.1–196.7] | 127.5 [96.0–149.2] | 0.97 ≈ | 54.0 → 42.5 |
| store-split | 1 | 5.4 [5.4–5.6] | 5.3 [5.3–5.5] | 0.99 ≈ | 11.0 → 5.0 |
| store-split | 2 | 5.5 [5.4–6.1] | 5.4 [5.3–5.6] | 0.99 ≈ | 11.0 → 5.0 |
| store-projections | 1 | 25.0 [24.8–27.0] | 24.5 [24.4–26.9] | 0.98 ≈ | 56.7 → 50.3 |
| store-projections | 2 | 25.9 [25.0–28.6] | 25.6 [24.8–33.7] | 0.99 ≈ | 56.6 → 50.3 |
| store-create | 1 | 566.7 [338.5–883.9] | 601.8 [354.0–1 042.0] | 1.06 ≈ | 2148.0 → 2146.0 |
| store-create | 2 | 821.1 [571.0–1 976.5] | 632.2 [503.1–2 038.1] | 0.77 ≈ | 2174.9 → 2166.3 |
| cell | 1 | 10.2 [10.0–12.2] | 10.2 [10.0–11.2] | 0.99 ≈ | 18.0 → 12.0 |
| cell | 2 | 10.5 [10.2–11.7] | 10.6 [10.3–11.8] | 1.01 ≈ | 18.0 → 12.0 |
| store-outputs | 1 | 8.9 [8.8–14.6] | 8.9 [8.8–9.3] | 1.00 ≈ | 17.0 → 11.0 |
| store-outputs | 2 | 9.0 [8.9–11.0] | 8.9 [8.8–14.1] | 0.99 ≈ | 17.0 → 11.0 |
| cell-outputs | 1 | 12.8 [12.7–17.1] | 12.7 [12.6–13.0] | 0.99 ≈ | 89.0 → 83.0 |
| cell-outputs | 2 | 13.4 [13.0–17.4] | 13.5 [12.9–24.5] | 1.00 ≈ | 89.1 → 83.0 |

- Allocations fall in every case that writes: by 6 per write where a write readies one run at a time
  (`avoidable` 7 → 1, `tree` 12.1 → 6.0, `store`, `store-outputs`, `cell` and `cell-outputs` by 6,
  `store-split` 11 → 5, `deep` 16.3 → 9.6), and by more where several runner tasks start, each with its
  first run's control (`broad` 85.3 → 72.7 at one CPU and 318.8 → 237.9 at two, `parallel` 173 → 106 at
  two). `create` and `store-create`, which allocate per node, are unchanged but for a few.
- Time: `avoidable` is 8% faster at two CPUs outside noise, and 8% by the median at one CPU, within noise
  there (BASE 1.2–1.4 µs, the branch 1.1–1.5 µs). Every other case is within noise.

## Conclusion

**Adopt.** Not disproved: one allocation remains per outside write, the root epoch, where more than two
would have disproved the hypothesis; `avoidable`'s instructions fall by 12.7% (9 987 → 8 721), past the
−10% expected, its allocator share from 10.9% to under 2%. The expectation of zero allocations was not
met: an epoch is one `Arc` shared by every entry, release and run of its write and outlived by weak
references (a chain root's waves), so nothing can tell when it could be reused; making that possible
would mean a different representation of epochs, not storage reuse.

What it found:

- Every write from a task paid six allocations that only held one node at a time; a control thread
  writing every frame now pays one, and every case of the harness saves six per write.
- Runner tasks that start runs from nothing now take a spare control, so wide steps at two CPUs save
  one allocation per runner as well.

For the maintainer: two pieces of state now outlive the work that made them, both per thread and
bounded. A thread keeps the reset control of the last run its fast path ran, with that run's weak
reference to its node (holding the node's memory, not its value) and its scope's `Arc`, until the next
run on that thread renews it; and a fast path keeps its emptied queue's buffer, up to 64 entries,
between openings. Neither is visible through the API; the first could be cleared on keeping (one
`Arc::get_mut` more per loop) if holding a freed node's memory matters.
