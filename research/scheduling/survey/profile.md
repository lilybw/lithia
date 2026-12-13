<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile of the baseline scheduler

Where lithia's scheduler spends its time when bodies do nothing, at `BASE`, and the candidate
hypotheses that follow from it. Phase 1 of the round described in [`../PROTOCOL.md`](../PROTOCOL.md).

**Summary.**

- A run costs about 8 000 instructions whatever the graph's shape: deep, broad, diamonds and tree
  all land between 8 000 and 9 500 per run. The body itself is about 10 of them, and storing its
  value about 200.
- No single step dominates that cost. It is spread over about a dozen bookkeeping steps, and
  about a fifth of it is work on empty collections.
- Each run also executes about 94 locked instructions. Instruction counts hide these: at about
  4.9 ns each they may account for up to half of a run's time.
- At 2 CPUs a write is about twice as slow as at 1 CPU. Almost all of that comes from two
  cross-CPU hand-offs between the writing thread and a worker, plus cache traffic on every node
  both threads touch. Tokio's own instructions are 3–5% of a run at 1 CPU; broad's 15% is mostly
  a measurement artefact (finding 6).
- `create` is a lifetime problem rather than a scheduling one: two thirds of its cost is a support
  sweep per dropped handle.

## Method

- **Code.** Branch `research-phase1/profile` at `cd09f9d`, the hub after `BASE` (`876162faeaea`).
  `git diff 876162faeaea HEAD -- crates/` is empty, so the engine measured is `BASE`'s.
- **Machine.** A KVM (Firecracker) guest with 2 vCPUs, "Intel(R) Xeon(R) Processor" at 2.7 GHz
  nominal, and 8 GB of memory.
  - Software: Ubuntu 24.04.5, rustc 1.97.0, tokio 1.54.1, and the system allocator (glibc).
  - Steal time is accounted (`/proc/stat`) and was negligible.
- **Build.** The harness in release, with line tables added so callgrind can name inlined code.
  - Command: `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release --locked --manifest-path crates/compare/Cargo.toml`.
  - Line tables do not change the code: deep counts 802 321 instructions per write, against the
    802 000 that `instructions.py` measures.
- **Instructions.** Each case was run under `valgrind --tool=callgrind` with `--only lithia --cpus 1
  --case C`, once with `--fixed 10` and once with `--fixed 110` (`create`: 5 and 25).
  - A case's cost is the difference between the two runs divided by 100 (`create`: 20), over every
    thread, so set-up and tear-down cancel out.
  - Totals per write: deep 802 321, broad 9 492 694, diamonds 259 139, tree 74 402, avoidable
    161 817, create 50 414 798.
- **Attribution.** `callgrind_cost.py` (in the history at `4ae34a2`) reads the raw callgrind files and
  subtracts the two runs.
  - Functions named in its `PHASES` table take that phase. Every other function (the allocator,
    memcpy, drop glue, `SmallVec`) shares out its exclusive cost among its callers' phases, in
    proportion to what each call cost.
  - Code inlined from `graph/epoch.rs`, `lifetime/` and `diag.rs` counts towards those files'
    phases. Nothing was left unattributed (under 0.01% in every case).
  - "Kinds" classify each instruction by the source file it came from: the allocator, atomics,
    collections and so on.
  - Command: `python3 research/scheduling/survey/callgrind_cost.py LONG.out SHORT.out --per 100`,
    with `--phase-detail`, `--inclusive`, `--callers`, `--callees` and `--count` for the tables
    below.
- **Locked instructions.** Deep and avoidable were rerun with `--dump-instr=yes`, and executions of
  every `lock`-prefixed or `xchg` instruction were summed. The instruction list came from
  `objdump -d` of the binary; callgrind records the binary's own virtual addresses, so the two
  match directly. The count is the 110-iteration run minus the 10-iteration run, over 100.
- **Threads.** [`handoffs.py`](handoffs.py) runs a case with `--fixed 1000` and `--fixed 6000`
  (broad 200/1 200, create 100/600, tree and diamonds 1 000/6 000).
  - It reports the harness's time per write, and context switches and CPU time per write from the
    children's rusage, as the difference between the two runs.
  - It can re-pin the block_on thread and the tokio workers once they exist, which separates
    "two workers" from "two CPUs".
  - Command: `python3 research/scheduling/survey/handoffs.py BINARY --case deep --cpus 1 --pin
    main:1,workers:0 --fixed 1000,6000 --repeats 5`.
  - The time is the median over repeats (3; 5 for deep, 2 for tree, diamonds, broad and create).
- **System calls.** `strace -f -c -e trace=futex,sched_yield,epoll_wait,write,read` on deep, at
  `--fixed 100` and `--fixed 1100`. strace slows every system call a lot, so these counts are
  indicative only.
- **Machine costs.** Two 40-line C programs in the scratchpad, not committed:
  - two threads hand a turn back and forth 20 000 times, by spinning on one cache line, by futex
    wait/wake, or by futex while touching 400 cache lines the other thread just wrote;
  - one thread times 2·10⁸ locked adds against plain adds through memory.

`perf` is not available on this machine. Per-iteration figures are per write, except in `create`,
where an iteration creates, runs and drops 1 000 nodes.

## Findings

### 1. Instructions per node by phase, 1 CPU

"Node" means the nodes a write runs: deep 100, broad 1 000, diamonds 30, tree 8, create 1 000 (plus
its source). Avoidable runs one node and settles 100 more unchanged, so its column is per touched
node (101). Every column includes its case's per-write fixed costs.

| phase | deep | broad | diamonds | tree | avoidable | create |
|---|---:|---:|---:|---:|---:|---:|
| gathered work (`Work`: built, drained and dropped 3× per run; release records) | 1 360 | 1 407 | 1 412 | 1 436 | 185 | 1 391 |
| fast path and run tasks (`Open::run`, `run_here`, `RunFuture::new`/drop, `dispatch`, `pause`) | 949 | 1 177 | 991 | 941 | 9 | 952 |
| run poll scaffolding (`poll_run`, frame, `catch_unwind`, `Batch`, `prepare`) | 944 | 1 068 | 969 | 1 034 | 17 | 1 147 |
| epoch tokens (`Tokens` smallvec, `Epoch` counters, `close_later`) | 739 | 748 | 758 | 817 | 54 | 816 |
| releases and decide (child lock, `decide`/`settle`, children lists) | 735 | 567 | 746 | 744 | 674 | 824 |
| lifetime and support (generation, keyed sets, holdover, `wake_gated`, drops, sweeps) | 656 | 671 | 664 | 717 | 70 | **38 086** |
| run start (`start_run` less its drain and lifetime parts) | 594 | 594 | 594 | 594 | 6 | 594 |
| write: delivery and framing walk (writing thread) | 578 | 532 | 828 | 990 | 539 | 1 120 |
| delivery after a poll (`after_poll` less drain and `finalize`) | 436 | 436 | 436 | 436 | 4 | 436 |
| value storage and equality (`publish`, `commit`, parent reads) | 417 | 460 | 407 | 480 | 4 | 419 |
| run end (`finalize`) | 327 | 327 | 327 | 327 | 3 | 327 |
| tokio (spawn, harness, worker loop, park/unpark) | 224 | 1 440 | 374 | 508 | 23 | 361 |
| diagnostics | 34 | 33 | 37 | 49 | 2 | 155 |
| flush and scope wait | 10 | 1 | 33 | 125 | 10 | 1 |
| harness (bodies, loop, reads) | 18 | 31 | 59 | 101 | 4 | 3 785 |
| **total per node** | **8 023** | **9 493** | **8 638** | **9 300** | **1 602** | **50 415** |

By kind, per node:

| kind | deep | broad | diamonds | tree | avoidable | create |
|---|---:|---:|---:|---:|---:|---:|
| collections and moves (`Vec`, `SmallVec`, `VecDeque`, `BTreeMap`, `ptr`/`mem`, drop glue) | 3 559 | 3 604 | 3 757 | 3 852 | 743 | 19 091 |
| lithia's own code | 2 601 | 2 628 | 2 696 | 2 794 | 650 | 11 634 |
| allocator (glibc malloc/free, `RawVec` growth) | 661 | 1 553 | 792 | 1 184 | 51 | 11 883 |
| atomics and `Arc` counts | 446 | 477 | 489 | 488 | 106 | 4 526 |
| memcpy | 354 | 411 | 371 | 397 | 20 | 1 334 |
| locks and once cells | 159 | 173 | 174 | 206 | 14 | 1 092 |
| tokio's own code | 122 | 520 | 224 | 222 | 12 | 190 |
| thread-locals, other, kernel | 112 | 115 | 122 | 134 | 6 | 626 |

What these show:

- **A run costs about 8 000 instructions whatever the shape.** Of those, about 10 are the body
  and about 200 store its value.
- **Nearly half is moving and dropping collections.** These are the `Work`, `Batch`, `Tokens`,
  `Served`, `Release` and children lists a run builds and tears down.
- **Work on empty collections costs about a fifth of a run.**
  - "Gathered work" is three `Work` structs per run (`start_run`, `after_poll`, `finalize`), each
    of nine `Vec`s and a `Tokens`. Each `drain_deferred` costs about 400 instructions even when
    nearly empty, and `Work` drop glue another 427 per run.
  - "Lifetime and support" is 656 per run in cases that create nothing. `take_generation` runs
    twice per run (`decide` and `start_run`) and moves an empty `KeyedSet`, a `BTreeMap` whose
    empty `IntoIter` alone costs 228. `holdover.drain_into` and up to three `wake_gated` calls on
    empty vectors add the rest.
- **Tokio's own instructions are small at 1 CPU.** They are 224 per node in deep. Broad's 1 440
  is inflated by a measurement artefact (section 6).
- **Unchanged settling is cheaper, but not cheap.** A node framed and then settled unchanged
  costs 1 602 instructions. About 520 frame it on the writing thread (`frame`, inclusive),
  and about 900 settle it on the worker: the worker's 99 771 per write, less one run and its task.

### 2. Anatomy of one run (deep, per run)

| | count per run |
|---|---:|
| instructions | 8 023 |
| locks of the node's own scheduling lock (`start_run`, two in `after_poll`, `finalize`) | 4 |
| other locks: the child's scheduling lock, body, write, value cell, `held_by` when created | 4–5 |
| `Work` structs built, drained and dropped | 3 |
| locked instructions (`lock`-prefixed or `xchg`) | 94.3 |
| `malloc` / `free` calls | 3.66 / 3.86 |
| `memcpy` calls (moves of `Work`, `Batch`, `RunFuture`, `Served`, …) | 12.5 |
| `OnceLock` initialisations (`RunControl::scope`, through `Once::call`) | 1 |

- **Allocations per run:** one `Arc<u64>` for the new value (`Node::commit`, freed through
  `Arc<u64>::drop_slow`), one `Arc<RunControl>` (`RunFuture::new`), and one `spawns` `Vec` grown
  in `decide` and freed in `dispatch`. Tokio's task cells add 0.04 per run natively (0.2 under
  callgrind, finding 6).
- **Locked instructions per run, by function:** `poll'2` 7.2, `publish` 7, `commit` 6,
  `start_run` 6, `finalize` 6, `after_poll` 5, `Open::run` 4.7, `drain_deferred` 4,
  `Arc<RunControl>` drop 4, then `RunFuture::new`, `read_or_panic`, `prepare`, `frame_level`,
  `release_children` and `open_entry` with 3 each.
- **Locked instructions per settled node (avoidable):** 19.8 (1 980 per write): `drain_deferred`
  4, `release_children` 3, `frame_level` 3, `open_entry` 3, `Subscribers::live` 2, `settle` 2,
  `Tokens::add` 1.
- **What a locked instruction costs here.** An uncontended locked add takes 4.9 ns, against 1.8 ns
  for a plain add through memory. So 94 locked instructions per run cost up to about 0.46 µs of the
  about 1.0 µs a deep run takes at 1 CPU.
  - The real share is lower, because some of them overlap with other work, but instruction counts
    do not show it at all.
  - At 1 CPU every case runs at 0.11–0.13 ns per instruction (deep 0.127, broad 0.110).

Top exclusive functions, inlined code included, per write:

| deep | instructions | avoidable | instructions |
|---|---:|---|---:|
| `work::drain_deferred` | 56 604 | `propagate::release_children` | 17 827 |
| `memcpy` | 35 445 | `Subscribers::live` (`SmallVec::retain`) | 13 911 |
| `lifecycle::after_poll` | 29 300 | `propagate::frame_level` | 12 243 |
| `lifecycle::start_run` | 27 700 | `propagate::settle` | 12 000 |
| `lifecycle::finalize` | 26 400 | `Sched::open_entry` | 10 908 |
| drop glue of `Work` | 22 274 | `Entries::remove` | 9 400 |
| `_int_free` | 21 009 | `work::drain_deferred` | 8 968 |
| drop of `Tokens`' `SmallVec` | 20 426 | `propagate::decide` | 8 707 |
| `RunFuture::poll` (inner run) | 20 400 | `propagate::frame` | 6 920 |
| drop glue of `Batch` | 18 359 | `Work::release` | 5 704 |
| `propagate::release_children` | 17 651 | `Subscribers::live` | 5 656 |
| `Tokens::append` | 17 440 | `Vec<NodeRef>::extend` from `SmallVec` | 4 921 |

### 3. Per write: the writing thread and the worker

Inclusive instructions per write, at 1 CPU:

| | deep | broad | diamonds | tree | avoidable |
|---|---:|---:|---:|---:|---:|
| writing thread (`block_on_main`) | 61 684 | 1 354 215 | 30 872 | 14 133 | 62 018 |
| of which the framing walk (`propagate::frame`) | 51 960 | 439 737 | 21 556 | 5 498 | 52 411 |
| worker thread (`worker::run`) | 740 662 | 8 136 488 | 228 249 | 60 228 | 99 771 |

- **Fixed cost on the writing thread:** about 9 000 instructions per write once framing is taken
  off. That covers `set`, the delivery, the first release and the spawn into tokio's inject queue,
  `flush`'s `Notify`, and the harness's reads.
- **Framing walk:** 440–720 instructions per framed node (a join is framed once per parent), with
  6 locked instructions each. Each
  level builds the node's children list by upgrading every weak subscriber (`Subscribers::live`,
  called again when the node settles), and keeps every framed node and child alive in
  `work.keep` until the step ends.
- **Tokio tasks per write, natively.** The fast path runs at most 32 runs per task (`RUNS`) and
  packs fan-outs 16 to a runner task (`PACK`). So deep spawns 4 tasks per write (1 from the writer,
  3 `hand_on` runners), broad 63 runner tasks (all spawned by the writer), and diamonds, tree and
  avoidable 1 each.
- **Tokio's cost per task:** about 1 100 instructions to spawn and poll on a worker (deep), and
  about 2 300 for the writer's spawn, which goes through the inject queue and unparks a worker
  (avoidable).

### 4. Why 2 CPUs are slower than 1

Microseconds per write (median), and the voluntary switches and kernel time per write over all
threads:

| placement | deep | avoidable | tree | diamonds | broad | create (per 1 000 nodes) |
|---|---:|---:|---:|---:|---:|---:|
| 1 CPU, 1 worker (`--cpus 1`) | 101.8 · 1.0 · 0.8 | 22.7 · 1.0 · 1.4 | 11.5 · 1.0 · 1.2 | 34.3 · 1.0 · 0.7 | 1 042 · 1.1 · 10 | 6 855 · 4.2 · 29 |
| 2 workers and main all on CPU 0 | 98.7 · 2.6 · 4.3 | 24.5 · 2.0 · — | 12.7 · 2.7 · 2.4 | 39.7 · 3.7 · 6.2 | 1 033 · 4.7 · 9 | 6 854 · 5.3 · 67 |
| 1 worker on CPU 0, main on CPU 1 | 177.9 · 2.0 · 21.8 | 76.4 · 2.0 · 15.0 | 48.4 · 2.0 · 16.6 | 83.7 · 2.0 · 16.6 | 1 368 · 2.2 · 47 | 7 385 · 4.9 · 63 |
| 2 CPUs, unpinned (`--cpus 2`) | 185.8 · 3.0 · 22.8 | 84.4 · 3.0 · 17.4 | 56.6 · 2.9 · 23.7 | 112.4 · 5.0 · 38.1 | 1 093 · 7.4 · 63 | 14 445 · 613 · 4 707 |

Each cell is µs per write · voluntary switches per write · kernel µs per write. Involuntary
switches are about 1 per write at 1 CPU and about 0 at 2 CPUs.

- **CPU time equals wall time.** At every placement except broad and create at 2 CPUs, the
  process's CPU time per write is within 8% of its wall time (deep at 2 CPUs: 183.0 µs CPU per
  185.8 µs). The extra time is spent running on a CPU, not waiting idle.
- **Two CPUs cost what splitting the threads costs.**
  - Two workers sharing one CPU cost 0–16% over one worker (deep 98.7 against 101.8 µs, diamonds
    +16%). Tokio's two-worker logic is therefore not the problem.
  - Putting one worker and the writing thread on different CPUs costs almost the whole penalty:
    deep +76 µs, avoidable +54, tree +37, diamonds +49, broad +326.
  - Across the cases, the split penalty is about **37 µs per write plus 0.2–0.4 µs per node both
    threads touch**: tree 9 nodes +37, diamonds 31 +49, avoidable 102 +54, deep 101 +76,
    broad 1 001 +326.
- **What crosses threads per write.**
  - The writing thread's fast path is never open, because only run and runner tasks open it (see
    `TaskFuture::poll`). So the delivery spawns the first ready run into tokio's inject queue and
    unparks a worker: 1 hand-off.
  - The worker runs the whole region on the fast path. The last token close calls `Scope::dec`,
    whose `Notify` wakes the parked writer: 2 hand-offs.
  - With two or more workers, the woken worker leaves its searching state on finding the task. It
    was the last searcher, so tokio 1.54.1 calls `notify_parked_local` and wakes a second worker
    (`worker.rs`, `transition_worker_from_searching`). That worker finds nothing and parks again,
    which is the third voluntary switch.
  - Under strace, deep makes 2.06 futex calls per write at 1 CPU. At 2 CPUs it makes 2.79 futex
    calls, 0.74 `epoll_wait` and 0.72 eventfd `write`s per write: most writes find the worker
    parked in the I/O driver and wake it through its eventfd.
  - Runs did not hop between workers in chains. In diamonds, `pack` hands each diamond's two
    branches to different tasks ("about one per worker"), and 2 CPUs cost 29 µs more than one
    worker on another CPU (5.0 against 2.0 voluntary switches).
- **What one hand-off costs on this machine.**
  - A futex wake/wait round trip between the two vCPUs takes 9.7–10.4 µs per hand-off, 7.6 µs of
    it in the kernel, against 0.68 µs on one CPU. This is the cost of waking a halted vCPU through
    an IPI under KVM; bare metal would show less.
  - A cache line bounced by spinning takes 116–161 ns.
  - Touching 400 lines the other CPU just wrote added about 2 µs per hand-off, sequentially and
    prefetched. lithia's per-node state is scattered (scheduling lock and entries, the `Arc` counts
    of the node and its children, the epoch's counters), which fits the 0.2–0.4 µs per node above
    at 2–3 lines per node.
- **Broad gets no speed-up from a second worker.** At 2 CPUs it takes 1 093 µs, against 1 042 µs
  on one CPU, while CPU time grows from 1 040 to 1 788 µs per write: 1.79 µs per node instead of
  1.04.
  - Every run reads the one source: `get()` takes the value cell's lock and clones its `Arc`
    (`read_or_panic`: 3 locked instructions, plus one when the `Ref` drops).
  - Every run also clones and drops the scope's and the epoch's `Arc`s and closes tokens on the
    epoch's two counters.
  - Running side by side, the two workers ping-pong those shared lines. This is consistent with the
    CPU growth, but the profile cannot separate the sources; P5 below would.
- **Create at 2 CPUs blocks constantly.**
  - It makes 663 voluntary switches per iteration, against 4.3 at 1 CPU: about 212 on the
    creating thread and 413 on lithia's drop thread. The figures are per-thread counters over a
    300-iteration run, divided.
  - Kernel time is 4.97 ms per iteration, which is about 660 cross-CPU wakes at 7.5 µs each.
  - At 1 CPU the drop thread runs only while the creator is blocked, so they never meet.
  - The few stacks strace caught (36 waits, with strace slowing it heavily) are in the drop pool's
    condvar (`drops::pool::post`/`work`). Whether the creator also waits on the sweep lock, which
    drops of captured handles take on the drop thread, is not settled.

### 5. Create: a sweep per dropped handle

`create` builds its chain with `fold`. Each step moves the previous handle into the new node's
capture and drops it, so the previous node's last anchor falls with no anchored parent, and
`raise_fallen` sweeps.

- **1 000 sweeps per iteration.** Each sweep's exact start check (`Search::supported`, which trusts
  nothing) walks `START_BUDGET` = 64 predecessors before giving up: 63 922 `Search::blocked` calls
  per iteration.
- **Cost.** These sweeps take 33.6 M of the iteration's 50.4 M instructions, about 33 600 per node.
  `Search::supported` alone is 17 200 per node, exclusive.
- **Cost of the creation itself:** creating a derived node costs about 3 250 instructions
  inclusive, of which `link` is 240.
- **Pattern.** The cost grows with the chain length up to 64 per node. Building any chain longer
  than 64 handle by handle meets it.

### 6. A caveat for `instructions.py`

The fast path also stops a task after 50 µs (`SLICE`, checked every 4 runs). Under callgrind,
which slows execution about 50 times, the slice expires after about 4 runs, so the counted
executions spawn far more tasks than native ones do:

- deep: 20 tasks per write instead of 4;
- broad: 748 own-task spawns (the slice marks the runs heavy) plus 63 runners, instead of 63
  runners;
- tree: 2 instead of 1.

At about 1 100 tokio instructions per task, plus the fast path's own set-up, this adds about 3% to
deep's count and about 11% to broad's. An experiment that changes how long a run takes under
valgrind also changes how many tasks callgrind sees. Its instruction counts then move for that
reason alone, in the same direction as the real change, but by a different amount.

Hypotheses that cut locked instructions or cross-CPU traffic (P1, P4, P5) barely move instruction
counts at all, so the protocol's rule that two-core instruction counts must move the same way as
the timings cannot confirm them.

### 7. What scales with the nodes a write touches

With bodies doing nothing:

- **Per run:** about 8 000 instructions and about 94 locked instructions, 3.7 allocations, 12.5
  memcpy calls, and 4 locks of the node's own scheduling lock.
- **Per framed node, on the writing thread:** 440–720 instructions and about 6 locked
  instructions, with a weak-to-strong upgrade of each child and a `keep` reference held to the
  step's end.
- **Per node settled unchanged, on the worker:** about 900 instructions and about 14 locked
  instructions. `Subscribers::live` builds a fresh children list each time, and each level makes a
  `Release` with a cloned `Arc<Epoch>` and writer set, which a `Work` drains.
- **Per 32 runs in a chain, or per 16 in a fan-out:** one tokio task, about 1 100 instructions.
- **Per node touched by both threads, at 2 CPUs:** about 0.2–0.4 µs of cache-line transfer.
- **Per node read by runs on two workers:** shared-line writes from the value cell lock, the
  value's `Arc` count, and the epoch's and scope's `Arc` counts and counters.

## Candidate hypotheses

Ranked by expected value for the cost of trying. Every expected effect is a prediction to
pre-register, not a measurement. Percentages are of the baseline figures above, at the CPU counts
named.

### P1: Run ready synchronous runs in the writing lithia task

- **Idea:** let a lithia task (`#[lithia::main]`, `#[lithia::test]`, `lithia::spawn`) open the fast
  path for its own runtime when it delivers a batch and is about to wait: in `flush()` before it
  awaits, and when a poll's batch is delivered.
  - Ready synchronous runs then run in that task, under the existing budget: 32 runs and 50 µs per
    task, with heavy runs handed to tasks of their own.
  - A variant lifts the 32-run cap and the slice for cheap runs while the writer is about to wait
    anyway. Heavy runs are still handed on, and fan-outs are still packed.
  - A write followed by `flush` then crosses no thread unless the work is heavy or asynchronous,
    or a fan-out is packed onto other workers.
  - User code never polls with the fast path open, so a body that blocks until runs finish cannot
    wait on its own poll, as now.
- **Where the time goes today:**
  - At 2 CPUs: about 37 µs per write for two cross-CPU hand-offs, plus 0.2–0.4 µs per node both
    threads touch, plus a spurious wake of a second worker (finding 4).
  - At 1 CPU: 2 context switches and about 2 300 tokio instructions per write. That is about
    2 µs of tree's 11.5 µs, whose 74 402 instructions take about 9.4 µs.
- **Expected effect:**
  - At 2 CPUs, writes that fit the budget and have no fan-out come close to the 1-CPU times:
    avoidable 84 → about 22 µs (−70%), tree 57 → about 10 (−80%).
  - Deep has 100 runs. With today's budget the writer hands the last 67 to a worker after 32,
    which keeps both hand-offs: about −20% (186 → about 150 µs). With the variant, about −45%
    (→ about 100 µs).
  - Diamonds: `pack` still sends one branch of each diamond to the other worker, so about −25%
    alone (112 → about 85 µs), and about −70% (→ about 35 µs) together with P7.
  - At 1 CPU: tree −15–25%, avoidable −8–12%, deep −2–3%.
  - Broad: about neutral; most runs still go to runner tasks.
  - Create: unchanged.
  - `parallel`: must not regress. The writer would keep the first pack of 16 and run at most 4
    heavy runs before the slice check hands the rest to tasks of their own, so this needs
    measuring at 1 and 2 CPUs.
  - Disproved if tree at 2 CPUs stays above 30 µs, or, for the variant, deep at 2 CPUs above
    140 µs.
- **Guarantees at risk:**
  - §11.3 and §11.4 step 4: which tasks may run a body. Today a synchronous body runs in its own
    task, the task of a run that readied it, or a runner task; this adds the writing task.
  - §11.2's description of the fast path.
  - No result changes. The protocol is untouched, so the TLA+ models keep their counts. Loom needs
    a model where a task's `flush` runs the runs.
  - `tokio::task::id()` inside a body may become the writer's.
- **Cost to try:** small to medium.
  - The engine change is local to `api::flush`, `TaskFuture::poll` and `exec::fast_path`: open the
    fast path when the target is a scope on the same runtime.
  - The care is in the budget (the variant's rule for "cheap"), and in a `flush` reached from
    inside a nested `block_on`.
- **Sources:** this profile; tokio 1.54.1 `multi_thread/worker.rs`
  (`transition_worker_from_searching`); the run-to-completion inline execution of Sycamore and
  Leptos, which avoid hand-offs altogether.
- **Decision:** *open*.

### P2: Skip the bookkeeping of empty collections

- **Idea:** return early wherever a step handles collections that are empty in the common case.
  The behaviour does not change.
  - `take_generation`, `KeyedSet::merge`/`drain_into` and `holdover` when the generation and keyed
    sets are empty.
  - `wake_gated` when nothing is gated.
  - `drain_deferred` and `Work`'s drop when the work holds nothing.
  - A `Batch` made only when a body writes.
  - `RunControl::scope` set without a `OnceLock` once per run.
- **Where the time goes today:** in deep, 656 instructions per run of lifetime bookkeeping that
  handles nothing (`BTreeMap` `IntoIter` alone 228), and about 1 360 per run for three `Work`s
  and their release records (`drain_deferred` 566 exclusive, drop glue 427). `Batch` drop glue and moves cost about 250 per
  run, and the `OnceLock` about 130 (finding 1).
- **Expected effect:**
  - Instructions per run −15–20% in deep, broad, diamonds and tree (8 000 → about 6 500).
  - Time −10–18% at 1 CPU, with the same share at 2 CPUs on top of the hand-off costs.
  - Avoidable −5–10%; create −3%.
  - Disproved if deep's count falls by less than 800 per run.
- **Guarantees at risk:** none intended.
  - §10.1 (generations: "undecided" flags are set only for members, so none are skipped).
  - §11.4 step 1 (work carried out after unlocking): the order of what is carried out is kept.
- **Cost to try:** small. Local guards in `graph/sched.rs`, `expand/keyed.rs`, `protocol/work.rs`,
  `context.rs` and `run/control.rs`. No model changes.
- **Sources:** this profile.
- **Decision:** *open*.

### P3: One critical section sequence for a synchronous run

- **Idea:** a synchronous body ends within its first poll. Give that common case a lifecycle of its
  own.
  - Take the node's scheduling lock once at the start and once at the end, instead of in
    `start_run`, twice in `after_poll` and in `finalize`.
  - Fold the end's release, token closes, `PENDING` clear and follow-up check into one `Work`, with
    one drain.
  - Skip the served-epoch snapshot when the batch is empty.
- **Where the time goes today:** "run start" 594, "delivery after a poll" 436, "run end" 327 and
  two of the three `Work` drains (about 800) per run; 4 own-lock acquisitions; `start_run`,
  `finalize` and `after_poll` account for 17 of the 94 locked instructions (findings 1 and 2).
- **Expected effect:**
  - Instructions per run −12–20% on top of P2, at all CPU counts, in deep, broad, diamonds and
    tree. Avoidable and create barely move.
  - Time somewhat more than instructions, from about 8 fewer locked instructions per run.
- **Guarantees at risk:**
  - §7.3 items 1–2 (what a run takes over and releases at its first item) and §11.4 step 6 (a
    run opens its children's entries before it closes its own): the order of steps must stay.
  - The TLA+ steps become coarser, which refines the models, so counts should not move.
  - Loom must cover a supersession arriving between start and end.
- **Cost to try:** medium. `protocol/lifecycle.rs` and `run/future.rs`, with the asynchronous and
  generator paths left as they are.
- **Sources:** this profile.
- **Decision:** *open*.

### P4: Fewer locked instructions per run

- **Idea:** cut the locked read-modify-writes a run executes from about 94 to about 40.
  - Borrow rather than clone `Arc<Epoch>` and `Arc<Scope>` where a run already holds one. Today
    they are cloned into each `Entry`, `Served`, `Release`, `Tokens` entry and `RunControl`.
  - Stop keeping strong references a step does not need until its end.
  - Avoid weak/strong round trips where a strong reference is already held.
  - Use `Release` stores where `SeqCst` buys nothing. On x86 a `SeqCst` store is an `xchg`. The
    clock of §11.4 step 5 stays `SeqCst`.
- **Where the time goes today:** 94.3 locked instructions per run in deep and 19.8 per settled
  node in avoidable. At 4.9 ns each against 1.8 ns for a plain add, they bound about 0.46 µs of a
  run that takes about 1.0 µs (finding 2).
- **Expected effect:**
  - Time −10–25% per run at 1 CPU, and more at 2+ CPUs where the lines are shared (see P5).
  - Instructions −2–5% only, so this must be judged by timings.
  - Disproved if deep at 1 CPU improves by less than 5% with locked instructions halved.
- **Guarantees at risk:**
  - §10.1: a strong reference held across a step is sometimes what keeps a node alive until its
    tokens close.
  - §11.4 step 5: the `SeqCst` clock.
  - The loom models check the orderings.
- **Cost to try:** medium: many small sites in `protocol/`, `graph/epoch.rs` and `exec/fast_path.rs`.
- **Sources:** this profile; the C microbenchmark of a locked add.
- **Decision:** *open*.

### P5: No per-run writes to lines that every run of a write shares

- **Idea:** remove, for runs that do not need them, every write to a cache line that all of a
  write's runs share.
  - Read a parent's value without taking the value cell's lock or cloning its `Arc`: an
    `arc-swap`-style debt slot, or an epoch-based guard held by `Ref`.
  - Close epoch tokens per worker, and fold them into the epoch's counters once per task poll, as
    the fast path already does for its own closes.
  - Keep the scope out of each `RunControl` as a cloned `Arc`.
- **Where the time goes today:** broad at 2 CPUs uses 1.79 µs of CPU per node against 1.04 at
  1 CPU, and gains no wall-clock time from its second worker (1 093 against 1 042 µs).
  - Every run reads the one source: 3 locked instructions to read, and 1 more when the `Ref` drops.
  - Every run clones and drops the scope's and the epoch's `Arc`s (finding 4).
- **Expected effect:**
  - Broad at 2 CPUs: CPU per node towards 1.1 µs, wall −25–40%.
  - Diamonds −5–10% at 2 CPUs; 1 CPU −2–5%.
  - A first step can split the three sources by removing one at a time.
- **Guarantees at risk:**
  - §11.4 step 1: the value cell's lock "held only for a clone or a swap".
  - §5.2/§6.1: a read sees a published value.
  - `Ref<K>` holds an `Arc<K>` today; its public behaviour (`Deref`, `Clone`, lifetime) must stay.
  - §11.4 step 6: token accounting must still never reach zero early.
- **Cost to try:** medium to large: a new value cell, and token closes per worker.
- **Sources:** this profile; the `arc-swap` crate's debt lists; RCU and epoch-based reclamation
  (`crossbeam-epoch`).
- **Decision:** *open*.

### P6: A direct loop for unchanged releases

- **Idea:** when a node settles unchanged and its subscribers wait on it alone, release them in a
  loop over the subscriber list.
  - No `Release` record per level: no cloned writer set, no `Arc<Epoch>` clone and no fresh
    children list.
  - Settles go on down single-parent children within the same step, in `NodeId` order.
  - Joins and changed releases keep today's path.
- **Where the time goes today:** avoidable spends about 900 instructions per node settling and
  about 520 framing. `release_children` is 177 per node, `Subscribers::live` 194, `settle` 119,
  `Entries::remove` 93, `drain_deferred` and `Work` 145, `decide` 86 (findings 1 and 2).
- **Expected effect:**
  - Avoidable instructions −35–50% (162 k → 90–105 k per write), and time about the same at 1 CPU.
  - Writes cut short by `equals` elsewhere gain the same per settled node.
  - Deep and broad: no change.
- **Guarantees at risk:**
  - §7.2 (settling unchanged, one obligation per epoch, ties in `NodeId` order) and §11.4 step 1
    (one scheduling lock at a time).
  - The steps are the same as today's, so the TLA+ models are unaffected.
- **Cost to try:** medium: `protocol/propagate.rs` and `protocol/work.rs`.
- **Sources:** this profile.
- **Decision:** *open*.

### P7: Keep cheap fan-outs on one worker

- **Idea:** pack ready synchronous runs by how long their nodes' last runs took, not by count.
  - Runs that were cheap (say under 2 µs) stay in the current task up to `PACK`.
  - Only heavy ones are spread "about one per worker".
  - Each run's duration would be stored in the node when the fast path already reads the clock, or
    sampled.
- **Where the time goes today:**
  - Diamonds at 2 CPUs: 112 µs, against 84 µs with one worker on the other CPU, with 5.0 voluntary
    switches per write against 2.0. Each diamond's branches go to separate tasks.
  - Broad at 2 CPUs: 72% more CPU than at 1 CPU for 5% less wall time (finding 4).
- **Expected effect:**
  - Diamonds at 2 CPUs −20–25% alone. Together with P1 the whole write stays on the writer's
    thread: about −70%.
  - Broad at 2 CPUs: CPU −35–40%, wall ±10%.
  - `parallel` unchanged, since its runs are heavy.
  - 1 CPU: no change.
- **Guarantees at risk:** none in results. §11.4 step 4's packing rule and §11.2 describe the
  policy and would change.
- **Cost to try:** small to medium: `exec/fast_path.rs`, plus a duration field in the node's
  header.
- **Sources:** this profile; work-stealing granularity control (lazy binary splitting, Tzannes et
  al.).
- **Decision:** *open*.

### P8: Recycle what a run allocates

- **Idea:** reuse a node's `RunControl` between runs (one run is in flight per node; run ids
  already tell stale runs apart), and keep the `spawns` list in a `SmallVec` or a thread's spare
  buffer.
  - The value's `Arc<u64>` stays.
- **Where the time goes today:** the allocator is 661 instructions per run in deep (8%), with 3.66
  allocations and 3.86 frees per run (finding 2). Of these, `RunControl` (with its mutexes and once
  cells) is about 170 to make and 100 to drop, plus allocator calls, and the `spawns` `Vec` about
  150.
- **Expected effect:**
  - Instructions −4–7% per run.
  - More on many cores with glibc, where frees cross threads.
- **Guarantees at risk:** §10.1 (a `RunControl` outlives its run through wakers and yielders, so
  reuse must not let a stale waker cancel a new run) and §7.3 item 4 (cancel flags).
- **Cost to try:** small to medium: `run/control.rs`, `run/future.rs`, `exec/fast_path.rs` and loom.
- **Sources:** this profile.
- **Decision:** *open*.

### P9: Cheaper support checks for chains built handle by handle (lifetime, not scheduling)

- **Idea:** one of two approaches, to be chosen.
  - Batch the anchor falls of one operation into one sweep.
  - Let the exact start check stop at a parent that support holds and that a sweep since the last
    fall upstream found supported, recorded as a stamp per node.
- **Where the time goes today:** in `create`, 33 600 of 50 400 instructions per node.
  - There are 1 000 sweeps per 1 000 nodes, each walking the 64 predecessors of
    `START_BUDGET`.
  - At 2 CPUs the creating thread and lithia's drop thread block each other about 660 times per
    1 000 nodes, with 4.97 ms of kernel time (findings 4 and 5).
- **Expected effect:**
  - `create` −50–65% at 1 CPU (6.9 → about 2.5–3.4 ms per 1 000 nodes), and more at 2 CPUs if the
    contention goes with the sweeps.
  - No other case moves.
- **Guarantees at risk:** §10.1 (support is exact: no early let-go, no leak once lithia is idle)
  and the lifetime TLA+ models.
- **Cost to try:** medium.
- **Sources:** this profile.
- **Decision:** *open*. The suggestion is *later* for this round: it is lifetime work and belongs
  with the lifetime specs. The drop-thread contention should be confirmed first.

### Considered and not worth trying

**P10: Frame on a worker (deliver a batch in a task).**
- **Idea:** move the framing walk to the thread that will run the region, so per-node state stays
  on one CPU.
- **Why not:**
  - It keeps both hand-offs, which cost about 37 µs of the penalty, and adds one at 1 CPU.
  - P1 removes both the hand-offs and the per-node traffic for the write-then-flush pattern.
- **Decision:** *dropped* unless P1 is rejected.

**P11: Spin before parking.**
- **Idea:** have `flush`'s wait, or tokio's idle workers, spin before parking, to hide the
  wake-up.
- **Why not:**
  - It burns a core, and helps only when propagation is shorter than the spin. Deep's is about
    100 µs.
  - It does not touch the per-node traffic.
  - P1 removes the wait.
- **Decision:** *dropped*.

**P12: Frame lazily below single-parent nodes.**
- **Idea:** open no entry on a node with one parent until its parent releases it.
- **Why not:**
  - Framing is 5–8% of a run case (deep 520 of 8 023 instructions per node). It is 32% of
    avoidable, where P6 gets much of the gain without touching the protocol.
  - It changes §7.2 ("the whole downstream region of a batch is framed before anything in it is
    released") and §11.4 steps 2, 6 and 7 (creation mid-propagation opens entries from framed
    parents).
  - It needs new TLA+ models.
- **Decision:** *later*, if P6 and P2 leave avoidable's framing dominant.
