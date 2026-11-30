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

## Conclusion

**Verdict: adopt.**

- At 2 CPUs the writer running its own write removes the two cross-CPU hand-offs per write for
  synchronous chains and small graphs, bringing `deep`, `tree` and `avoidable` to their 1-CPU times
  (−48%, −84%, −77%), with `parallel` and `broad` unchanged and no result changed.
- The budget lift is not optional: without it `deep` does not move at all.
- `diamonds` needs H2 (`lazy-parallel`) as well: as long as `pack` spreads a two-run step over the
  workers, the write leaves the writer at its first diamond. H1 and H2 should be measured together in
  the combination wave; together they should bring `diamonds` at 2 CPUs near its 1-CPU 30 µs.
- For adoption, as a fresh pull request: the spec text of §11 (where bodies run), §11.2, §11.3 (which
  task runs a synchronous body) and §11.4 step 4 (the waiting writer as a host of the fast path, and
  its budget), a CHANGELOG row, the PDF, and the extended run. Points to review then:
  - the 1 ms bound on a waiting writer (`WAIT`), which bounds how long `flush` holds its task's other
    branches, or a worker if the writer is a task on one; nothing measured here reaches it;
  - a synchronous body that blocks until the flushing task itself does something in a concurrent
    branch (`join!(flush(), open_gate())`) now blocks the writer; no test does this, and the
    delivery at a task's poll end, where tests do rely on it, still spawns;
  - `tokio::task::id()` in such a body is the writer's, or none on `block_on`'s thread.
- Not tried: running runs at the end of a writing task's poll (unsafe for the tests above) and the
  C1b variant (a whole delivery to one worker), since the first design did not stall.

### Notes for the hub

- `instructions.py` reads `research/scheduling/BASE`, which experiment branches created from `BASE`
  do not have (the hub added it afterwards). For this run the hub's `BASE` was copied in as an
  untracked file and removed after; no script was changed. Other wave-1 experiments will meet the
  same error.
