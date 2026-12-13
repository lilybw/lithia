<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O18 `drop-wakes`: freeing nodes wakes a drop thread once per burst, not once per node

Branch `research/rc3-optimizations/drop-wakes` (tip `11b93f1`, engine `e1114b6`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest (Linux 6.18).

**Where the wakes came from.** `store-create` drops its 128 readers' handles one after another; each
frees one node in an operation of its own, whose gather posts that node's body as one parcel. So BASE
already woke once per operation: each post found the drop thread asleep and woke it, a pair of switches
per node at one CPU (192 voluntary and 190 involuntary an iteration, 29% of CPU in the kernel), and the
watcher, never seeing the queue drain, added threads up to five or six.

**Hypothesis.** A drop thread that has drained the queue twice within a millisecond lingers a millisecond
before sleeping, and a post that finds it lingering wakes no one; the watcher adds a thread for a backlog
only up to the cores the process may use. `store-create` at one CPU: switches about 380 → under 10, kernel
time 29% → under 5%, time −25 to −30%. *Disproved if* its kernel time stays above 10% at one CPU.

## Change

- `lifetime/drops.rs`, the pool: `lingering` and `drained` in its state, `LINGER` of 1 ms; `post` wakes an
  idle thread only when none lingers; the backlog rule also needs fewer threads than
  `available_parallelism()`. The stall rule (10 ms without progress adds a thread, up to 64) is kept, and
  kept mutation D1 is still caught.

## Result

Gate: `check.py full` (351 tests, 69 loom models; the pool is absent from loom builds). TLC not run: the
drop threads are not modelled.

| `store-create` | CPUs | BASE | drop-wakes |
|---|---:|---:|---:|
| time (`handoffs.py`) | 1 | 662.0 µs | **265.5 µs** |
| switches, voluntary + involuntary | 1 | 192.3 + 190.3 | **0.28 + 0.28** |
| in the kernel | 1 | 192.4 µs (29%) | **3.6 µs (1.4%)** |
| time (`handoffs.py`) | 2 | 790.1 µs | 438.0 µs |
| in the kernel | 2 | 516.1 µs (42%) | 38.8 µs (7.2%) |
| time, interleaved (`ab_time.py`) | 1 | 540.3 µs [308.4–775.8] | 263.1 µs [258.1–270.0], **0.49** |
| p99 | 1 | 1 028 µs | 369 µs |
| instructions | 1 | 2 287 816 | 2 187 449 (−4.4%) |

`create` (one sweep) and every case that frees nothing per iteration unchanged; allocations unchanged.

## Verdict

**Adopt**: far beyond its bound, −51% in time at one CPU, a difference by the overlap rule. A parcel queued
while a thread lingers may wait up to 1 ms; spec §10.3 promised no bound. Not measured on many cores,
where a lingering thread may delay frees another core could run at once.

**Decided**: decided at adoption (2026-12-05), and on that evening adopted with creation-sweeps, linger
included, ahead of the ownership round. Applied on `verify/rc3-adoption` (`6e0d012`), then removed there
(`4908a3e`) when drops made inline by the thread that lets go replaced the drop threads (`9e91be6`). So
1.0.0-rc.3, merged as `4242d12`, has no drop threads and none of this change.

Full folder: `research/rc3-optimizations/drop-wakes/` at `617fe7a`.
