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
