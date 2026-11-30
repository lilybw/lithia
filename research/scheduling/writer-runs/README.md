<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# writer-runs

H1 in [`../HYPOTHESES.md`](../HYPOTHESES.md): the writer runs what its write readies. Sources: P1
and the cross-thread section (§4) of `survey/profile.md`, C1 and C11 of `survey/code.md`, and §5 of
`survey/literature.md` on the hub. Round 1, wave 1, from `BASE` `876162faeaea`.

## Hypothesis

*Pre-registered before any engine code; left as written.*

Today `flush` delivers its batch, the delivery spawns the first ready run into tokio's inject queue
(the writer's fast path is never open), and the writer parks until the last token close wakes it.
At 2 CPUs those two hand-offs, the spurious wake of a second worker, and the cache lines every node
moves from the framing thread to the running one cost about 37 µs per write plus 0.2–0.4 µs per
node. If the writer instead runs the synchronous runs its own write readies, on its own thread,
through the fast path, a write that has no fan-out crosses no thread at all, and 2-CPU times of the
synchronous cases fall to near their 1-CPU times.

Predicted change in median time per write, branch against base in the same interleaved run:

| case | 2 CPUs | 1 CPU | why |
|---|---|---|---|
| `tree` | −60 to −80% | −10 to −25% | 8 runs in a chain, all on the writer; no spawn, no park |
| `avoidable` | −55 to −75% | −5 to −15% | 1 run and 100 settles, all on the writer |
| `deep` | −35 to −50% | −2 to −6% | 100 runs; needs the lifted budget (C11), else the writer hands off after 32 |
| `diamonds` | −5 to −25% | −5 to −15% | at 2 workers `pack` still sends one branch of each diamond to a task of its own (H2's area); at 1 worker the whole write stays on the writer |
| `broad` | −5 to +5% | −5 to +5% | the writer keeps one share of 16 of 1 000; 62 runner tasks still go to the workers |
| `parallel` | within noise | within noise | heavy runs: the writer runs at most one window of 4 before handing the rest on, as a task does today |

Instructions per iteration (callgrind, 1 CPU): down 1–3% on `avoidable`, `tree` and `diamonds`
(one spawn through the inject queue, about 2 300 instructions, and the park and wake per write);
`deep` and `broad` within ±2%, because under callgrind the 50 µs window still expires after about 4
runs and the rest is handed on as today (`survey/profile.md` finding 6). Instruction counts cannot
confirm or refute this hypothesis; time at 2 CPUs decides.

**Disproved if** at 2 CPUs `tree` or `avoidable` falls by less than 30%, or `deep` by less than 20%;
or if `parallel` is slower beyond noise at 1 or 2 CPUs.

## Design

1. **`flush` runs what its delivery readies.** When `flush` delivers a non-empty batch for a scope
   (a lithia task, a plain task or a thread, never a body), it opens the fast path on its own thread
   for the tokio runtime it runs in, then delivers as today: framing first, so glitch freedom is
   untouched. The delivery's ready synchronous runs of that runtime are kept by the writer (`keep`,
   up to 16, and the first share of a packed fan-out) instead of spawned. The writer runs them in
   the fast path's loop, with no frame current, exactly as a run task would, hands on what is left,
   and closes the fast path, which closes the runs' tokens once their node references are gone. Then
   it waits on the scope as before; when everything ran inline the scope has settled already and
   `flush` returns without parking. Asynchronous runs, and runs of other runtimes, are spawned as
   today.
2. **The budget while the writer waits (C11).** A run or runner task keeps its budget (32 runs, or
   50 µs from its start). A waiting writer has no run cap; it reads the clock as often as a task
   does, every 4 runs, and:
   - a window of 4 runs that took 50 µs or more means heavy runs: the rest is handed on as today,
     each in a task of its own, so heavy fan-outs still spread over the workers;
   - after 1 ms in all it hands the rest on in one runner task, so a long chain does not hold the
     writer's own task (other branches of a `select!`, or a worker's queue if the writer is a task on
     a worker) for longer than that.
3. **Unchanged:** the delivery at the end of a lithia task's poll still spawns, because that task
   is not waiting: a test that writes, yields, and only then opens a gate a body waits on
   (`crates/test/tests/edge/propagation.rs`, `reads_of_a_join`) would deadlock if the poll ran the
   body. `lithia::test::settled` and a body's own `flush` (whose fast path is paused) are unchanged.
4. **Loom.** `ModelScope` gains a batch delivered through the writer's path, and new models run it
   beside a worker and beside another writer. Both `check.py full` loom passes run them, with the
   fast path on and off.
5. **Variant, if the first attempt stalls:** hand the whole delivery, framing included, to one
   worker task (C1b), so framing and runs share a core and the writer pays one spawn and one wake.

## Guarantees

- **Results:** none change. The protocol's steps, their order and their locks are the same; only
  the thread that carries out a run's steps differs.
- **§11.4 step 2 (framing before release):** kept; the delivery frames its whole region before it
  releases anything, as today.
- **§11.4 step 4, §11.2 (the fast path):** changed. A writer waiting in `flush` becomes a third kind
  of task that keeps and runs ready synchronous runs of its runtime, under its own budget (above).
  The fast path stays closed while a body polls, so a body that blocks until runs finish still never
  waits on its own poll.
- **§11 ("every run is spawned on the tokio runtime where its node was created"), §11.3 (which task
  runs a synchronous body):** weakened in wording only. A synchronous body may now also run in the
  task or on the thread whose `flush` delivered the write that readied it, and only for nodes of the
  runtime that thread is in. `tokio::task::id()` inside such a body is the writer's, or none on
  `block_on`'s thread.
- **§10.1 (no node reference when tokens close):** kept; the writer's loop drops each node before
  the fast path closes, and the delivery's `Work` is drained before that.
- **§6.3, §11.3 (`flush` returns once the scope has settled):** kept; it still waits on the scope.
- **Blocking bodies (§11):** a synchronous body that blocks until the *flushing task itself* does
  something in a concurrent branch (`join!(flush(), open_gate())`) would now block the writer. Such
  a body already blocks its worker today, and `flush` already waits for it.
- **TLA+:** `Scheduling.tla` models runs as per-node task processes, not the thread that hosts them;
  a run's token closes at its task's poll end (`t_end`). On the writer they close when the writer's
  loop ends, which is the same boundary the fast path already has on a run task. No modelled step
  changes, so no model needs rerunning and no count moves.

## Results

Engine change: [`change.diff`](change.diff) (`git diff 876162faeaea -- crates/`), commit `3080d75`.
It touches `api.rs` (`flush`), `context.rs` (`unframed`), `exec/fast_path.rs` (the writer's budget
and `deliver_and_run`) and `exec/model.rs` (`ModelScope::flush_batch`), plus three loom models
(`crates/test/tests/loom/writer.rs`) and one edge test
(`a_flush_runs_the_synchronous_runs_its_write_readies_on_its_own_thread`, `edge/runtime.rs`).

### Correctness gate

- `check.py full` passes: fmt, clippy, clippy-scaling, clippy-loom, clippy-locks, doc, 290 tests,
  57 loom models with the fast path and 57 without (54 existing and the 3 new ones), tools,
  spec-refs, mypy.
- TLA+: no model changes and none needs rerunning (see Guarantees); nothing is left for CI.
- Not done on this branch, since experiments change the engine only: the spec text of §11, §11.2,
  §11.3 and §11.4 step 4, the CHANGELOG row and the PDF. Adoption needs them.

### Time

[`claude-cloud/ab.json`](claude-cloud/ab.json): `ab_time.py`, base and branch binaries from
`instructions.py`, interleaved, 5 repeats, system allocator, 2-vCPU KVM guest ("Intel(R) Xeon(R)
Processor"), rustc 1.97.0. Median of the repeats' medians, µs per write, with the fastest and
slowest sample over all repeats.

| case | CPUs | base | branch | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `deep` | 1 | 95.0 (94.3–132.2) | 92.6 (91.4–129.9) | −2.5% | yes |
| `deep` | 2 | 176.1 (164.0–282.4) | 92.1 (91.3–124.5) | **−47.7%** | no |
| `broad` | 1 | 980.9 (957.1–1 418.7) | 981.2 (962.8–1 376.5) | +0.0% | yes |
| `broad` | 2 | 1 202.9 (1 033.4–1 744.2) | 1 208.0 (991.9–1 565.6) | +0.4% | yes |
| `diamonds` | 1 | 32.0 (31.4–48.0) | 29.5 (29.2–31.7) | −7.8% | yes |
| `diamonds` | 2 | 109.4 (39.2–120.6) | 111.2 (38.7–153.2) | +1.6% | yes |
| `tree` | 1 | 10.4 (10.3–16.7) | 8.4 (8.3–11.6) | −20.1% | yes |
| `tree` | 2 | 53.1 (12.5–68.1) | 8.4 (8.3–9.8) | **−84.2%** | no |
| `avoidable` | 1 | 22.7 (22.5–30.8) | 20.3 (19.9–37.5) | −10.9% | yes |
| `avoidable` | 2 | 85.4 (71.7–101.5) | 20.1 (19.9–27.4) | **−76.5%** | no |
| `parallel` | 1 | 2 105.1 (2 086.4–2 442.5) | 2 107.9 (2 086.3–2 453.2) | +0.1% | yes |
| `parallel` | 2 | 1 203.9 (1 148.4–2 268.8) | 1 218.6 (1 153.9–2 676.2) | +1.2% | yes |

At 2 CPUs, `deep`, `tree` and `avoidable` now take what they take at 1 CPU (92, 8.4 and 20 µs), and
`tree` at 2 CPUs is faster than the base at 1 CPU. At 1 CPU every synchronous case's median moved the
predicted way and by the predicted amount, but each range overlaps, so by the protocol's rule those
are within noise.

### Instructions

[`instructions/claude-cloud.json`](instructions/claude-cloud.json): callgrind, 1 CPU, per iteration.

| case | base | branch | change |
|---|---:|---:|---:|
| `deep` | 802 323 | 806 209 | +0.5% |
| `broad` | 9 563 259 | 9 536 460 | −0.3% |
| `diamonds` | 258 812 | 258 725 | −0.0% |
| `tree` | 72 709 | 73 621 | +1.3% |
| `avoidable` | 161 801 | 157 233 | −2.8% |
| `create` | 50 386 842 | 50 446 843 | +0.1% |

All within ±3%, as pre-registered: under callgrind a run takes about 50 µs, so the writer's first
window of 4 runs already exceeds the slice and the rest is handed on as in the base, and what the
change saves natively (two cross-CPU wakes and the cache lines that follow them) is not instructions.
The protocol's rule that two-core instruction counts must move with the time cannot confirm this
hypothesis, as `survey/profile.md` finding 6 foresaw; the 2-CPU ranges, which do not overlap, decide.

### Attempt 2 (ablation): the writer under the task budget

To see what the budget lift (C11) contributes, a build whose writer kept the task budget (32 runs or
50 µs from the start; a one-line change to `run_waiting`, not committed) was timed against the
branch: [`claude-cloud/ablation-task-budget.json`](claude-cloud/ablation-task-budget.json), 5
repeats.

| case | CPUs | writer's budget | task budget | change |
|---|---:|---:|---:|---:|
| `deep` | 1 | 92.8 | 96.0 | +3.5% |
| `deep` | 2 | 91.9 | 176.6 | +92.2% |
| `tree` | 1 | 8.3 | 8.5 | +2.1% |
| `tree` | 2 | 8.3 | 8.3 | −0.2% |

Under the task budget `deep` at 2 CPUs is back at the base's 176 µs: once the writer hands even one
run on, the last token close must wake it from another CPU, so both hand-offs return whatever share
of the chain the writer ran. The lift is what makes `deep` move. (P1 predicted −20% for the capped
writer; it is 0%.) The overlap rule calls this 1.92× ratio within noise only because one task-budget
sample took 390 µs.

### Against the pre-registered hypothesis

- `tree` −84%, `avoidable` −77% and `deep` −48% at 2 CPUs: within or beyond the predicted ranges,
  and far past the disproof thresholds (30%, 30% and 20%).
- `broad`: unchanged, as predicted. `parallel`: unchanged at both CPU counts, as required.
- `diamonds` at 2 CPUs: **missed** (predicted −5 to −25%, measured +1.6%, within noise). `pack`
  splits each diamond's two branches one per worker, so the writer keeps one branch and spawns the
  other; the join is released by whichever branch ends last, which should mostly be the spawned
  one, so the rest of the write runs on the workers while the writer parks and is woken as before
  (reasoned from the code, not traced). At 1 worker the whole write stays on the writer (−7.8%).
- 1 CPU: tree −20%, avoidable −11%, diamonds −8%, deep −2.5%, all inside the predicted ranges but
  within noise by the overlap rule.

## Attempt 2: tokio's cooperative budget, one run kept

The maintainer accepted attempt 1's gains but not its writer budget: no 32-run cap is wanted, but no
fixed time either (`WAIT`, 1 ms), and no per-node timeout, since how long a write will take cannot be
guessed. This attempt replaces the writer's budget with tokio's cooperative budget and fixes a
deadlock that attempt 1 shares with the base. (The section *Attempt 2 (ablation)* above is attempt 1's
ablation, not this.)

### Design

All in `exec/fast_path.rs`, plus `flush` (`api.rs`) and the loom harness (`exec/model.rs`).

1. **`flush` awaits a `Writer` future.** Its first poll delivers the batch with the fast path open on
   its thread, as in attempt 1. Then it runs the runs it keeps while its task has cooperative budget:
   each run spends one unit through `tokio::task::coop::poll_proceed` and `made_progress`, tokio's
   own idiom for a resource that does work per poll. Once the budget is spent, `poll_proceed` wakes
   the task and the writer returns `Pending`, the runs it still keeps moved into the `Writer` itself.
   Its next poll, on whichever thread tokio polls it, opens the fast path there and goes on, provided
   that thread is in the runtime the runs belong to; anywhere else, or if dropped (a `select!` that
   took another branch), it gives each run it keeps a task of its own. Each poll closes the tokens of
   the runs it ran when it ends, as a run task's poll does. Under `unconstrained`, or with no budget
   (outside a runtime's poll), `poll_proceed` always proceeds and the writer runs to the end, as tokio
   documents for every budgeted resource.
2. **A writer keeps one run at a time.** `keep` gives a writer the first ready run of a step only
   while it holds none; a step's other runs go to runner tasks at once, as in the base. So a writer
   never holds a run behind a body it runs (see the deadlock below), and in a chain (`deep`, `tree`,
   `avoidable`) it still runs everything itself. A fan-out is spread when it is readied, so nothing is
   left for attempt 1's heavy window to spread: the writer has no clock and no constant of its own.
   Run and runner tasks keep the base's budget (32 runs or `SLICE`), unchanged.
3. **Loom.** A model writer yields after every run, so every model with `flush_batch` also explores a
   writer going on at a later poll with a run it kept.

### The held-runs deadlock

Tested first, on attempt 1, with five new cases in `edge/runtime.rs`
(`siblings_a_…_meet_through_block_in_place…`): two sibling bodies, readied by each of two writes that
`flush` delivers, each arrive at a meeting and wait through `block_in_place` until the other has
arrived. A body gives up after 5 s and counts a miss, so a deadlock fails the test instead of hanging
it (the harness's timeout cannot fire while `block_on`'s own thread is the one blocked).

| case | `BASE` | attempt 1 | attempt 2 |
|---|---|---|---|
| `#[lithia::test]`, 2 workers | passes | passes | passes |
| `#[lithia::test]`, 1 worker | **misses** | **misses** | passes |
| a `lithia::spawn` task on the only worker | **misses** | **misses** | passes |
| `#[lithia::main]`, default workers (2 here) | passes | passes | passes |
| `#[lithia::main(worker_threads = 1)]` | **misses** | **misses** | passes |

- On attempt 1 the writer kept both siblings at one worker (`pack`'s share is `ceil(2 / 1) = 2`) and
  ran the first, which waited for good for the second, held in the writer's private queue. On the
  thread of `block_on` (`#[lithia::test]`, `#[lithia::main]`) `block_in_place` hands nothing to
  anyone: it just calls the closure. On a worker it hands tokio's queues to another thread, but not
  the writer's.
- `BASE` misses the same three cases: its delivery packs both siblings into one runner task, which
  holds the second behind the first in the same way. With two workers each sibling gets a task of
  its own in both builds. So attempt 1 added no new case, but it moved the base's bug onto the
  writer, where H1 must fix it.
- Attempt 2 fixes it for the writer by keeping one run: the second sibling goes to a runner of its
  own, which the worker runs. Reverting only that (a writer keeping the whole share again) fails the
  three cases again; it is kept as mutation F6.
- Not fixed here: the base's runner tasks still hold a share privately, so three siblings meeting on
  one worker, or more siblings than workers, still wait for good, on this branch as on `BASE` (the
  candidate fix of `ADOPTION.md`, to land on its own).

### `block_on` and the budget (tokio 1.54.1)

- **It gives a budget.** `CachedParkThread::block_on` (`runtime/park.rs`), which a multi-thread
  runtime's `block_on` uses on the caller's thread, wraps every poll of the future in
  `coop::budget`, 128 units, as a worker does for each task (`worker.rs`, `run_task`, where a task's
  LIFO successors share its 128). The current-thread scheduler's `block_on` does the same. So under
  `#[lithia::main]` and `#[lithia::test]` a writer has 128 runs a poll, less whatever the same poll
  already spent.
- **A yield there costs almost nothing and gives way to nothing.** `poll_proceed`'s waker
  registration defers the wake to the scheduler where there is one (`context::defer`); on
  `block_on`'s thread of a multi-thread runtime there is none, so it wakes the thread at once.
  `block_on` returns from `park` without sleeping (the unpark token is set) and polls again with a
  fresh budget. Nothing else runs on that thread, so there the yield only refills the budget; the
  workers run their own tasks throughout. On a current-thread runtime the deferred wake lets the
  scheduler run up to 61 tasks (its `event_interval`) before it polls `block_on`'s future again.
- **On a worker,** the deferred wake comes when the worker runs out of local work and finds nothing
  to steal (`park_yield`), so a writer that is a task gives way to everything queued there, then goes
  on, possibly on another worker; its runs go with it.

### Guarantees, where attempt 2 differs from attempt 1

- **§11.4 step 4, §11.2:** a waiting writer hosts the fast path for one kept run at a time, within its
  task's cooperative budget, across as many polls as it takes; there is no time bound and no run cap
  of the writer's own. Run and runner tasks are as in the base.
- **§11 (blocking bodies):** a body the writer runs never has a run held behind it on the writer, so
  a body that blocks through `block_in_place` until a sibling runs no longer waits for good there.
  Runner tasks are unchanged, so the base's case of more siblings than workers stays open.
- **Holding the writer's task:** a long chain now holds it for at most 128 runs (less what the poll
  already spent) before it yields, however long each run takes; a writer under `unconstrained` runs
  its whole chain in one poll. This is the bound every tokio resource has; a run that takes long
  holds its task for as long as it takes, in a writer as in a run task.
- **`select!` and dropped flushes:** a `flush` dropped across a yield hands the runs it keeps to tasks
  of their own, so the write still settles.
- **TLA+:** nothing `docs/tla/Scheduling.tla` models changes. It models each run's steps and token
  closes per node, not the thread or task that hosts them; a yield falls between two runs, never
  inside one, and a run kept across it is a ready run not yet started, which the model already lets
  wait for any length of time. Each poll closes the tokens of the runs it ran at its end, the
  boundary a run task's poll already has (`t_end`). No model needs rerunning and no count moves.

### The heavy window

Dropped for the writer. It is a guess about time in the maintainer's sense: it takes four runs that
take 50 µs between them to be worth a hand-off to another worker, a constant tuned on one machine.
Attempt 1 needed it because its writer kept a fan-out's whole first share, up to 16 runs, and without
it would have run a share of `parallel` (16 runs of about 33 µs) one after another while workers sat
idle. Keeping one run removes the need: a fan-out's other runs go to runner tasks when they are
readied, as in the base, and a chain cannot be spread at all. Dropping it costs nothing measured:
`parallel` is unchanged at both CPU counts (below). Keeping one run costs instead attempt 1's gain on
`diamonds` at 1 CPU (below). Runner tasks still spread heavy runs by the base's `SLICE`; that is the
base's budget for a run task, not a bound on a write, and this experiment leaves it as it is.

### Results (attempt 2)

Engine commit `d4c1753`; [`change.diff`](change.diff) is now attempt 2's. Besides the engine it adds six
edge tests (the five sibling cases and `a_flush_yields_once_its_budget_is_spent_and_keeps_its_runs`,
which polls a `flush` of a 300-run chain once, finds it pending, then checks that every run ran on the
writer's thread and that a `flush` dropped across a yield still settles) and two kept mutations, F6
(a writer keeping the whole share) and F7 (a dropped `flush` dropping its runs), both checked by
hand to fail their tests. F5's text follows `pack`'s new lines.

**Gate:** `check.py full` passes: fmt, clippy, clippy-scaling, clippy-loom, clippy-locks, doc, 296
tests (attempt 1's 290 and the six new ones), 57 loom models with the fast path and 57 without, tools,
spec-refs, mypy. TLA+: nothing modelled changes (Guarantees above); nothing to rerun.

**Time against `BASE`** ([`claude-cloud/ab-attempt2.json`](claude-cloud/ab-attempt2.json)): as for
attempt 1, `ab_time.py`, interleaved, 5 repeats, system allocator, same machine, rustc 1.97.0, tokio
1.54.1; µs per write, median of the repeats' medians, fastest and slowest sample over all repeats.

| case | CPUs | base | attempt 2 | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `deep` | 1 | 95.3 (94.4–133.5) | 91.5 (90.0–96.4) | −4.0% | yes |
| `deep` | 2 | 179.2 (166.1–242.3) | 92.0 (90.2–144.7) | **−48.6%** | no |
| `broad` | 1 | 982.7 (963.7–1 138.1) | 996.4 (980.3–1 778.3) | +1.4% | yes |
| `broad` | 2 | 1 266.9 (1 053.4–1 641.8) | 1 235.0 (1 048.8–1 542.5) | −2.5% | yes |
| `diamonds` | 1 | 31.6 (31.3–33.7) | 32.2 (32.0–57.1) | +2.1% | yes |
| `diamonds` | 2 | 113.7 (103.7–144.4) | 110.6 (102.5–132.9) | −2.7% | yes |
| `tree` | 1 | 10.4 (10.3–13.9) | 8.3 (8.2–10.3) | −20.1% | yes |
| `tree` | 2 | 56.9 (43.5–71.6) | 8.3 (8.2–12.2) | **−85.4%** | no |
| `avoidable` | 1 | 22.6 (22.4–27.1) | 20.0 (19.8–21.5) | **−11.6%** | no |
| `avoidable` | 2 | 87.1 (34.4–142.4) | 20.1 (19.9–26.0) | **−76.9%** | no |
| `parallel` | 1 | 2 099.0 (2 088.0–2 380.9) | 2 097.0 (2 085.9–2 149.7) | −0.1% | yes |
| `parallel` | 2 | 1 175.9 (1 145.1–2 280.8) | 1 173.6 (1 126.7–2 588.5) | −0.2% | yes |

**Time against attempt 1** ([`claude-cloud/ab-attempt2-vs-attempt1.json`](claude-cloud/ab-attempt2-vs-attempt1.json),
`/home/claude/research-bin/writer-runs` against attempt 2, 3 repeats):

| case | CPUs | attempt 1 | attempt 2 | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `deep` | 1 | 92.0 (91.3–106.3) | 92.6 (90.2–143.5) | +0.7% | yes |
| `deep` | 2 | 98.7 (91.2–139.4) | 102.9 (90.3–133.5) | +4.2% | yes |
| `broad` | 1 | 1 011.4 (959.7–1 194.2) | 1 014.9 (976.2–1 238.7) | +0.3% | yes |
| `broad` | 2 | 1 156.9 (855.9–2 084.6) | 1 158.1 (848.0–1 632.2) | +0.1% | yes |
| `diamonds` | 1 | 29.5 (29.1–40.6) | 32.3 (32.1–39.3) | +9.5% | yes |
| `diamonds` | 2 | 107.0 (101.1–138.4) | 105.7 (100.7–139.0) | −1.2% | yes |
| `tree` | 1 | 9.1 (8.3–11.8) | 8.4 (8.2–9.4) | −7.8% | yes |
| `tree` | 2 | 8.4 (8.3–11.5) | 8.3 (8.2–9.6) | −2.1% | yes |
| `avoidable` | 1 | 20.0 (19.9–23.0) | 22.3 (19.8–23.0) | +11.5% | yes |
| `avoidable` | 2 | 22.3 (19.9–27.7) | 20.3 (19.9–25.4) | −9.0% | yes |
| `parallel` | 1 | 2 305.9 (2 089.4–2 457.4) | 2 291.6 (2 087.9–2 354.8) | −0.6% | yes |
| `parallel` | 2 | 1 255.8 (1 121.4–2 087.3) | 1 140.1 (1 114.4–2 234.0) | −9.2% | yes |

**Instructions** ([`instructions/claude-cloud-attempt2.json`](instructions/claude-cloud-attempt2.json),
`instructions.py --no-write`, its printed table saved by hand; attempt 1's file is left as it was):

| case | base | attempt 2 | change | attempt 1's change |
|---|---:|---:|---:|---:|
| `deep` | 802 596 | 757 900 | −5.6% | +0.5% |
| `broad` | 9 559 391 | 9 404 137 | −1.6% | −0.3% |
| `diamonds` | 258 758 | 259 757 | +0.4% | −0.0% |
| `tree` | 74 364 | 68 160 | −8.3% | +1.3% |
| `avoidable` | 161 957 | 158 305 | −2.3% | −2.8% |
| `create` | 50 400 341 | 49 992 844 | −0.8% | +0.1% |

- At 2 CPUs attempt 2 keeps attempt 1's gains: `deep` 92 µs, `tree` 8.3 µs, `avoidable` 20 µs, each
  its 1-CPU time, all beyond noise against `BASE` and within noise against attempt 1.
- `parallel` does not slow down without the heavy window: −0.1% and −0.2% against `BASE`, −0.6% and
  −9.2% (within noise) against attempt 1.
- `diamonds` at 1 CPU is back at `BASE` (32.2 against 31.6 µs). Against attempt 1 it is 9.5% slower;
  the ranges overlap only through one slow sample of attempt 1, and the fastest samples are 29.1
  against 32.1 µs, so this is most likely real: keeping one run sends each write's first diamond's
  second branch to the worker, which then runs the rest of the write, as in the base. That is the
  price of the deadlock fix at one worker. At 2 CPUs nothing changes (`pack` already gave each branch
  its own task).
- `avoidable` at 1 CPU is now beyond noise against `BASE` (−11.6%). Its median against attempt 1
  (22.3 µs) is bimodal between repeats (19.8–23.0) and says nothing either way.
- Instructions now move with the time: `deep` −5.6% and `tree` −8.3%, where attempt 1 had +0.5% and
  +1.3%. Under callgrind runs are slow enough that attempt 1's writer hit its heavy window after four
  runs and handed the chain on; attempt 2's writer reads no clock, so it keeps the chain under
  valgrind as natively, and the spawns and the park it saves show as instructions.

## Attempt 3: not tried

The optional design with no time threshold at all (the writer works a queue from one end, an offer
task lets an idle worker take from the other) was not built, for usage. What attempt 2 shows about it:

- Its first two aims are met already: attempt 2's writer reads no clock and has no constant, and it
  holds nothing behind a body.
- What it would add is help with fan-outs the writer keeps, which matters mainly for `diamonds` at 2
  CPUs, the one case H1 leaves at `BASE` (110 µs against 32 µs at 1 CPU). `h1h2-combined` measures
  the same question with H2's stash and rescue task.
- Its costs, by the same mechanisms H2 measured: a task spawned for every fan-out the writer keeps,
  which wakes an idle worker on the other CPU (the hand-off H1 removes) whether or not it finds
  anything to take, and a lock section for every run taken from a queue two threads share. On
  `broad` one offer task brings one idle worker, so the rest would still need `pack`'s runner tasks
  or offers that spawn further offers.

## Conclusion

**Verdict: adopt attempt 2.** Attempt 1 is superseded: its gains stand, its writer budget and the
held-runs deadlock it shared with `BASE` do not.

- At 2 CPUs the writer running its own write removes the two cross-CPU hand-offs per write for
  synchronous chains and small graphs: `deep`, `tree` and `avoidable` take their 1-CPU times (92, 8.3
  and 20 µs; −49%, −85% and −77% against `BASE`), `parallel` and `broad` are unchanged, and no result
  changes. Attempt 2 keeps every gain of attempt 1, within noise of it on every case but `diamonds` at
  1 CPU.
- The writer's budget is tokio's: one unit of the task's cooperative budget per run, a yield once it
  is spent, and the runs it keeps carried in the `flush` future across the yield to whichever thread
  polls it next. No constant, no clock, no option. `block_on` gives the same 128 a poll, and a yield
  on its thread costs a re-poll and gives way to nothing, since nothing else runs there.
- The writer keeps one run at a time. That fixes the held-runs deadlock on the writer (the three
  one-worker sibling cases failed on attempt 1 and on `BASE`, and pass now) and makes the heavy window
  unnecessary, so it is gone too. Its price is attempt 1's gain on `diamonds` at 1 CPU, now at `BASE`.
- `diamonds` at 2 CPUs still needs H2 or something like attempt 3: as long as a two-run step is
  spread over the workers, the write leaves the writer at its first diamond. In `h1h2-combined`, H2's
  stash and rescue task could let the writer keep a whole step again, which may bring the 1-CPU gain
  back; keep-one is what H1 needs on its own.
- For adoption, as a fresh pull request: the spec text of §11 (where bodies run), §11.2, §11.3 (which
  task runs a synchronous body) and §11.4 step 4 (a waiting writer hosts the fast path for one run at
  a time, within its task's cooperative budget, and yields to go on), a CHANGELOG row, the PDF and the
  extended run. Of the points `ADOPTION.md` lists, `WAIT` and the writer's held runs are settled here;
  `join!(flush(), open_gate())` and task identity stay as stated there.
- The base's own case stays open: a runner task holds a step's share privately, so more siblings than
  workers that meet through `block_in_place` still wait for good. On this branch the one-worker
  sibling tests no longer reach it, because the delivery no longer packs its runs into a runner; the
  stand-alone fix needs a test of three siblings on one worker, or must land before H1.
- Not tried: running runs at the end of a writing task's poll (unsafe for the tests above), the C1b
  variant (a whole delivery to one worker), and attempt 3.

### Notes for the hub

- `instructions.py` reads `research/scheduling/BASE`, which experiment branches created from `BASE`
  do not have (the hub added it afterwards). For this run the hub's `BASE` was copied in as an
  untracked file and removed after; no script was changed. Other wave-1 experiments will meet the
  same error.
