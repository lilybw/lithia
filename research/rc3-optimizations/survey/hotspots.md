<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hotspots of BASE

Where a change to lithia would pay most, across all 14 cases, at the round's [`BASE`](../BASE). The
[profile](profile.md) counts instructions by phase; this survey adds what instructions miss: cycles lost to
cache misses and mispredicted branches, locked instructions, allocation sites, and time in the kernel.
Measured on 2026-12-05.

## Method

- **Code.** `BASE` with the hub's harness, release with line tables, on the 2-vCPU guest of the profile
  (Intel Xeon at 2.7 GHz, L1d 48 KiB, L2 2 MiB per core).
- **Cycles, misses and locks.** [`deep_run.py`](deep_run.py) runs each case under callgrind with cache and
  branch simulation and per-instruction counts, at one CPU and two fixed counts, and under DHAT.
  [`deep_cost.py`](deep_cost.py) takes one iteration's difference, as the profile does, and counts the
  locked instructions executed (a `lock` prefix, or `xchg` with memory) in lithia's binary; libc's
  are left out. Phases are the profile's.
- **Allocations.** DHAT's stacks, each allocation charged to the first named lithia function on its
  stack and the line it called from.
- **Kernel time and thread switches.** [`handoffs.py`](handoffs.py) at one CPU, three repeats.

## One core runs at about three instructions a cycle

| case | instructions | instructions a cycle | locked | L1 misses | allocations | kernel |
|---|---:|---:|---:|---:|---:|---:|
| deep | 434 215 | 3.0 | 4 678 | 2 423 | 16.3 | 0% |
| broad | 4 264 702 | 2.9 | 50 679 | 49 007 | 85.4 | — |
| diamonds | 157 580 | 3.2 | 1 649 | 789 | 28.6 | — |
| tree | 44 901 | 3.2 | 483 | 318 | 12.1 | — |
| avoidable | 10 086 | 3.1 | 113 | 130 | 7.0 | — |
| create | 49 901 615 | 2.8 | 750 735 | 383 052 | 31 569 | 0.3% |
| store | 59 055 | 2.4 | 1 266 | 2 461 | 17.0 | 0% |
| store-all | 558 224 | 3.1 | 6 540 | 6 520 | 27.0 | — |
| store-split | 32 836 | 2.2 | 765 | 554 | 11.2 | — |
| store-projections | 193 354 | 2.8 | 2 596 | 3 459 | 56.7 | — |
| store-create | 2 294 035 | **1.3** | 21 364 | 20 832 | 2 149 | **31%** |
| cell | 65 906 | 2.3 | 1 433 | 2 788 | 18.0 | — |
| store-outputs | 61 920 | 2.5 | 1 264 | 2 532 | 17.0 | — |
| cell-outputs | 91 488 | 2.6 | 1 589 | 3 008 | 89.0 | — |

Per iteration; instructions a cycle from the [baseline](../experiments/baseline.md)'s median time at one CPU
on `cloud` and the nominal clock, so a lower bound. The last-level cache missed almost nothing: every case
fits in this guest's 480 MiB.

- **On one core, time follows instructions.** Every case but one runs at 2.2–3.2 instructions a cycle,
  so cutting instructions cuts time nearly in proportion, and the profile's instruction shares are the
  right currency for a single core.
- **`store`, `cell` and their outputs twins run slower per instruction** (2.3–2.6) and miss L1 five to
  seven times as often as the chains (33–42 misses per 1 000 instructions against 5–7): a write visits
  128 readers, each a record of 984 bytes, 16 cache lines (O5).
- **`store-create` spends a third of its time in the kernel** (208 of 682 µs of CPU per iteration), with
  about 205 voluntary and 202 involuntary thread switches. lithia's drop pool had started six drop
  threads, each switching about 380 000 times over the run: each node freed wakes a drop thread through
  the kernel, and on one CPU the watcher adds threads because none gets to run. `create`, which frees
  1 000 nodes in one sweep, switches three times. New: O18.
- **About 47 locked instructions a run** on the chains (`deep`: 4 678 per write of 100 runs), 10–23 per
  1 000 instructions. Each costs some 20 cycles uncontended and far more when another core holds the
  line, so they matter more at many cores than this table shows.

## Where the cost sits, all cases weighed alike

Mean share of each case's figure, over the 14 cases:

| phase | instructions | locked | L1 misses | mispredicted |
|---|---:|---:|---:|---:|
| fast path and run tasks | 19.3% | 13.2% | 13.4% | 31.8% |
| releases and decide | 15.9% | 16.1% | 28.2% | 15.4% |
| lifetime and support | 10.0% | 9.4% | 9.5% | 7.1% |
| value storage and equality | 9.4% | **31.7%** | 11.3% | 1.1% |
| write: delivery and framing walk | 8.2% | 6.6% | 10.9% | 14.0% |
| gathered work (`Work`) | 6.9% | 1.2% | 2.1% | 2.1% |
| run start | 6.3% | 5.1% | 6.6% | 0.8% |
| run poll scaffolding | 5.9% | 4.5% | 3.5% | 2.5% |
| epoch tokens | 5.7% | 0.9% | 1.8% | 10.4% |
| sub-nodes | 4.3% | 0.1% | 3.3% | 2.4% |
| harness | 4.2% | 7.5% | 4.3% | 7.0% |
| outputs: emit and land | 2.0% | 1.4% | 0.6% | 2.1% |

The functions with the largest mean share of instructions (exclusive, inlined code included):

| function | mean | largest | in |
|---|---:|---:|---|
| `propagate::release_children` | 6.8% | 17.8% | store |
| `work::drain_deferred` | 4.2% | 7.5% | deep |
| `run::future::end_poll` | 3.9% | 7.0% | broad |
| `Ports::stamp_for` | 3.8% | 17.4% | store-outputs |
| `Node::read` | 3.5% | 12.9% | store-split |
| `memcpy` | 3.4% | 4.9% | broad |
| `lifecycle::start_run` | 3.2% | 5.8% | broad |
| `BTreeMap::extract_if` over a node's subscribers | 3.1% | 11.6% | store |
| `RunFuture::poll_with` | 2.8% | 5.2% | broad |
| `support::Search::supported` | 2.6% | 34.5% | create |
| dropping `Arc<dyn AnyNode>` lists | 2.4% | 4.2% | broad |
| `Node::commit` | 2.3% | 4.0% | broad |
| `Place::read_or_panic` | 2.2% | 8.0% | store-split |
| `fast_path::run_as` | 2.0% | 3.7% | broad |

And of locked instructions: `Node::read` 17.7%, `Node::commit` 11.5%, `release_children` 11.0%,
`Search::supported` 5.4%, `start_run` 5.1%, `end_poll` 3.1%, `RunFuture::prepare` 3.0%, the subscriber
`extract_if` 3.0%. A read takes and releases the value cell's lock and clones the value's `Arc`, about four locked
instructions with the count's later decrement; with 128 readers per write, reads are the largest
single source. New: O19.

## Allocations, by the line that asked

| case | per iteration | where |
|---|---:|---|
| broad | 85.4 | `Held::append` (`graph/epoch.rs:152`) 50.7; `release_children` (`propagate.rs:158`) 10.0; `deliver_framed` (`deliver.rs:142`) 9.0; `Arc::new` 8.8 |
| deep | 16.3 | `Held::append` 8.6; the outside write's seven (below) |
| avoidable | 7.0 | the outside write: `context.rs:372`, `deliver.rs:146` and `:217`, `deliver.rs:23`, two `Arc::new`, `fast_path::keep` (O6) |
| store | 17.0 | `deliver_framed` (`deliver.rs:142`) 6; `release_children` 2; the outside write's seven |
| cell-outputs | 89.0 | `emit` (`graph/outputs.rs:296`) 32; `OutputCell::land` (`:107`) 31; `Sched::live` 6 (R1) |
| create | 31 569 | `Search::supported` (`support.rs:483–511`) 16 590; drop parcels (`lifetime/drops.rs:151`) 2 000; the node record 1 001 (O1) |
| store-create | 2 149 | drop parcels 256; boxed bodies and records 128 each; the harness's closures |

- **Token lists outgrow their inline space.** `Held::append` merges a run's epoch tokens into the
  fast path's list of tokens to close, a `SmallVec` of two, which spills about nine times per write of
  `deep` and 51 times per write of `broad`: 59% of `broad`'s allocations and half of `deep`'s. New: O21.
- **Lists that grow by doubling** in `release_children` and `deliver_framed`: O16 sizes the first; the
  framing list is the same fix.

## Where to work, in order

Ranked by the mean share each would remove, with the hypothesis that covers it:

1. **The run's machinery,** about 31% of instructions on average (fast path and run tasks, run start,
   poll scaffolding) and a third of mispredicted branches: O3 (a synchronous body as a plain call), then
   O4 (records by reference; `drain_deferred`, `memcpy`).
2. **Releases,** 16% of instructions and 28% of L1 misses: `release_children` visits every subscriber
   (O11), `stamp_for` tests every sub-node (R4, O13), and pruning dead subscribers walks a sorted map on every
   release (new: O20). The misses are the readers' records (O5).
3. **Creation and freeing:** support's sweeps are 79% of `create` (O1); waking drop threads is a third of
   `store-create` (new: O18).
4. **Reads and writes of values:** a third of all locked instructions (new: O19); R2 inlines the read;
   O15 keeps large values in place.
5. **Allocations on every write:** the outside write's seven (O6), token lists (new: O21), children and
   framing lists (O16).
6. **Framing:** 8% of instructions, 27% of `avoidable` (O9, later).

The harness itself is 4% of instructions and 7.5% of locked instructions, partly the reads' own cost
inlined into its closures: dropping a read's `Ref` decrements the value's count there.
