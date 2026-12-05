<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `drop-wakes`: freeing nodes wakes a drop thread once per burst, not once per node (O18)

Branch `research/rc3-optimizations/drop-wakes`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Where the wakes come from

Measured before any change, on BASE's harness binary:

- **`handoffs.py`** (`survey/handoffs.py`, `store-create`, three repeats, [`handoffs/`](handoffs/)): at one
  CPU 662 µs per iteration, 192 voluntary and 190 involuntary thread switches, 664 µs of CPU of which 192
  in the kernel (29%); at two CPUs 790 µs, 72 and 14 switches, 1 231 µs of CPU of which 516 in the kernel
  (42%). Five or six `lithia-drop` threads ran, each switching about 450 000 times.
- **Callgrind** (the profile of `store-create` at BASE, `--callers`, `--count`): 128 calls of
  `drops::pool::post` per iteration, all from `drop_on_pool::<Body<u64>>`, by way of a `DropBatch`'s end;
  557 system calls per iteration, 214 of them waking a waiter of the pool's mutex, 109 timed waits.
- **Why.** Each iteration drops its 128 readers' handles one after another; each drop frees one node,
  inside an operation of its own (`Node::drop` enters one), whose gather queues that node's body as one
  parcel. So "one wake per operation" is what BASE already does: there are 128 operations. Each post
  finds the drop thread asleep and wakes it; on one CPU the woken thread runs at once, drops one body and
  sleeps again before the next post, a pair of switches per node. And as the queue is never seen to
  drain while the poster runs, the watcher counts it "behind" and adds threads up to five or six, which
  on one or two CPUs only add switches.

## Hypothesis

A drop thread that has just drained the queue, and drained it once already in the last millisecond,
waits a millisecond before sleeping for good; a post that finds such a lingering thread queues its
parcel without waking anyone, and the lingering thread takes everything queued when its wait ends. A
burst of frees then costs a wake or two per millisecond instead of one per node, while a lone free still
wakes a sleeping thread at once. The watcher adds a thread for a backlog only up to the cores the process
may use, and never while a thread lingers or sleeps; it still adds one, up to 64, for a queue that has
made no progress for 10 ms, so a `Drop` that blocks holds up no later drop.

- **Moves:** `store-create` at one CPU: switches per iteration from about 380 to under 10, kernel time
  from 29% to under 5% of its CPU, time −25 to −30%; at two CPUs kernel time from 42% to under 10%.
  `create` (one sweep, three switches) and the cases that free nothing per iteration unchanged.
  Instructions: `store-create` down by the system calls' share callgrind sees, the rest within ±0.5%.
- **Disproved if** `store-create`'s kernel time stays above 10% of its CPU time at one CPU.

## Design

- `lifetime/drops.rs`, `pool`: `State` gains `lingering`, the threads in a timed wait after a drain, and
  `drained`, when the queue was last drained. A worker that empties the queue lingers for `LINGER`
  (1 ms) if it emptied it within the last `LINGER` too, else sleeps as now (counted `idle`). `post` wakes
  an idle thread only when none lingers. A worker taking a parcel arms the watcher only when no thread
  lingers or sleeps.
- The watcher's backlog rule (`behind`) also needs no thread lingering or idle and fewer threads than
  `std::thread::available_parallelism()`, which follows the process's affinity; its stall rule
  (`stuck`) is as it was, counting a lingering thread as one that will take the queue.
- Spec §10.3 is updated in the experiment's write-up only (the protocol's adoption pull request carries
  spec changes): drops outside a step are still queued one by one, but may wait up to a millisecond for a
  drop thread that has just drained the queue; threads join for a backlog only up to the cores the
  process may use.

## Guarantees

- Kept: spec §10.3: drops run on lithia's drop threads, never inside the protocol, under `catch_unwind`,
  in the node's runtime context; a `Drop` that blocks holds up no later drop beyond about 10 ms (the
  stall rule, edge test `a_drop_that_blocks_holds_up_no_later_drop`, kept mutation D1).
- Changed: a parcel queued while a drop thread lingers may wait up to 1 ms before it runs (BASE: until
  the woken thread is scheduled); threads join for a backlog only up to the cores available. No guarantee
  in the spec names how soon a queued drop runs.
