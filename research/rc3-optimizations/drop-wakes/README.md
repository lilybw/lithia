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

## Results

Engine commit `e1114b6`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), Linux 6.18).

**Gate.** `check.py full` on `e1114b6`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 351 tests (`a_drop_that_blocks_holds_up_no_later_drop` among them), the 69 loom models with and
without the fast path, tools, spec citations, access names, mypy: all pass. The drop pool is absent from
loom builds, so the loom models do not see this change; the edge tests do. Kept mutation D1 (the watcher
never adds a thread) is still caught: `mutations.py D1` → "ok D1 caught". TLC not run: the TLA+ models do
not model the drop threads.

**Thread switches and kernel time** (`survey/handoffs.py`, `store-create`, three repeats, medians per
iteration, [`handoffs/`](handoffs/)):

| CPUs | | time | voluntary + involuntary switches | CPU | in the kernel | drop threads |
|---:|---|---:|---:|---:|---:|---:|
| 1 | BASE | 662.0 µs | 192.3 + 190.3 | 663.8 µs | 192.4 µs (29%) | 6 |
| 1 | drop-wakes | **265.5 µs** | **0.28 + 0.28** | 264.5 µs | **3.6 µs (1.4%)** | 1 |
| 2 | BASE | 790.1 µs | 71.6 + 13.9 | 1 230.7 µs | 516.1 µs (42%) | 5 |
| 2 | drop-wakes | **438.0 µs** | **5.41 + 0.75** | 540.9 µs | **38.8 µs (7.2%)** | 2 |

`create`, which frees its 1 000 nodes in one sweep, is unchanged at one CPU: 6 495 → 6 541 µs, 3.24 + 3.13
→ 3.25 + 3.15 switches, 20.0 → 21.2 µs in the kernel ([`handoffs/`](handoffs/)).

The user-space CPU time of `store-create` fell too (471 → 261 µs at one CPU): besides the system calls,
the main thread no longer contended for the pool's mutex with a drop thread that had just been woken, and
no longer had its caches refilled after each of 190 preemptions.

**Time** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs):

| case | CPUs | BASE µs [fastest–slowest] | drop-wakes | ratio | p99 BASE / drop-wakes |
|---|---:|---|---|---:|---|
| **store-create** | 1 | 540.3 [308.4–775.8] | 263.1 [258.1–270.0] | **0.49** | 1 028 / 369 µs |
| store-create | 2 | 786.5 [370.8–1 311.8] | 423.7 [270.3–860.8] | 0.54 ≈ | 1 296 / 642 µs |
| create | 1 | 6 476.4 [6 063.7–9 835.8] | 6 555.7 [6 195.0–6 920.8] | 1.01 ≈ | 6 923 / 6 998 µs |
| create | 2 | 14 447.1 [8 094.6–18 575.2] | 14 644.7 [6 146.6–20 874.3] | 1.01 ≈ | 15 347 / 15 907 µs |

`store-create` at one CPU is a difference by the overlap rule (its range also narrows from 467 µs wide
to 12), and the instructions move the same way; at two CPUs one fast BASE sample (370.8 µs) overlaps the
branch's range. Every other case and CPU count is within noise, with allocations unchanged.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | drop-wakes | change |
|---|---:|---:|---:|
| deep | 431 186 | 431 243 | +56 (+0.0%) |
| broad | 4 245 577 | 4 248 050 | +2 473 (+0.1%) |
| diamonds | 155 902 | 155 903 | +1 (+0.0%) |
| tree | 44 938 | 44 903 | −34 (−0.1%) |
| avoidable | 10 051 | 10 053 | +2 (+0.0%) |
| create | 49 819 670 | 49 800 336 | −19 334 (−0.0%) |
| store | 58 049 | 58 415 | +366 (+0.6%) |
| store-all | 557 542 | 558 024 | +482 (+0.1%) |
| store-split | 32 527 | 32 106 | −421 (−1.3%) |
| store-projections | 192 439 | 192 527 | +88 (+0.0%) |
| **store-create** | **2 287 816** | **2 187 449** | **−100 368 (−4.4%)** |
| cell | 65 589 | 65 644 | +54 (+0.1%) |
| store-outputs | 61 447 | 61 785 | +338 (+0.6%) |
| cell-outputs | 92 074 | 92 043 | −30 (−0.0%) |

`store-create`'s −4.4% is the user-space side of the system calls it no longer makes (callgrind counts no
kernel instructions); `store`, `store-split` and `store-outputs` move within callgrind's spread on them.

## Conclusion

**Adopt.** The hypothesis holds, by far more than expected: at one CPU `store-create`'s kernel time falls
from 29% to 1.4% of its CPU (the 10% that would have disproved it), its thread switches from about 380
to under one per iteration, and its time by 51% (−25 to −30% expected), a difference by the protocol's
rule; at two CPUs its kernel time falls from 42% to 7.2% and its time by 46%. `create` and every case
that frees nothing per iteration are unchanged.

What it changes, for the maintainer and the spec (§10.3, which adoption would update):

- **"Once per operation" was already so.** Each freed node is its own operation and its body one parcel;
  the harness, as an application would, drops 128 handles one after another. The wakes are saved across
  operations, by a drop thread that lingers 1 ms once frees come one after another, not by gathering.
- **Latency.** A parcel queued while a drop thread lingers waits up to 1 ms for it; a lone free still
  wakes a sleeping thread at once. Proposed text for §10.3, fifth point: "A drop thread that has drained
  the queue twice within a millisecond waits a millisecond for more before it sleeps; drops queued
  meanwhile wake no thread and run when it wakes." The spec promises no bound on when a queued drop runs,
  so nothing in it is weakened, but the text should say so.
- **Threads.** Another thread joins for a backlog only up to the cores the process may use
  (`available_parallelism`, which follows its affinity) and only while no thread sleeps or lingers; one
  joins for a stall (10 ms without a parcel taken) as before, up to 64, which is what keeps a blocking
  `Drop` from holding up later ones (D1 still caught). Proposed text: "...or holds more than four parcels
  per thread while fewer threads run than the process has cores, up to 64."
- Not measured here: a machine with many cores, where a lingering thread delays frees by up to 1 ms that
  another core could have run at once. The run on the maintainer's machine (`run_all.py`) would show it.
