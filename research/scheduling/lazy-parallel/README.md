<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# lazy-parallel

H2 in [`../HYPOTHESES.md`](../HYPOTHESES.md): create parallelism lazily, so cheap steps stay on one
thread. Sources: P7 and §4 of `survey/profile.md`, C5 of `survey/code.md`, L2 and §5 (heartbeat
scheduling, Rayon, oneTBB) of `survey/literature.md`, on the hub. Round 1, wave 1, from `BASE`
`876162faeaea`.

## Hypothesis

*Pre-registered before any engine code; left as written.*

Today a step that readies several synchronous runs of one runtime packs them eagerly into runner
tasks of `ceil(n / workers)` runs, at most 16 each (§11.4 step 4), whatever the runs cost. At 2
workers that sends one branch of every diamond to a task of its own (about 10 spawns per write on
`diamonds`, each a chance for the other worker to take the rest of the chain), and splits `broad`
into 63 runner tasks. If instead a step keeps the runs it readies in one task, and work is spread to
other workers only once the task has *measured* that what it holds is worth more than a beat, a
small fan-out of cheap runs never leaves its thread, while a step holding a beat's worth of work
(broad's 1 000 runs, parallel's 64 bodies of about 25 µs) is still spread after its first run.

Predicted change in median time per write, branch against base, interleaved (`ab_time.py`):

| case | 2 CPUs | 1 CPU | why |
|---|---|---|---|
| `diamonds` | −15 to −30% | within noise | each diamond's branches stay in one task: about 10 spawns per write become 1–2, and the chain stops changing workers; at 1 worker the base already keeps both branches |
| `broad` | within ±10% | −1 to −4% | its measured work (about 1 ms) is promoted after the first run and split in halves until each share is under a beat, so it still spreads; spawns fall from 63 to about 50 at 2 CPUs and to about 32 continuations at 1 CPU; the contention the profile measured stays |
| `parallel` | within noise (0 to +3%) | within noise (0 to −3%) | one runner from the writer, promoted after its first 25 µs run; the second worker starts about 20 µs later per write than today, out of about 800 µs |
| `deep` | within noise | within noise | a chain: no step readies two runs |
| `tree` | within noise | within noise | a path of 8: no step readies two runs |

CPU time per write (`getrusage` around fixed-iteration runs): `diamonds` at 2 CPUs −15 to −30%
(fewer wakes of the second worker); `broad` and `parallel` within ±10%. This rule is not expected to
deliver P7's broad CPU −35–40%: by the profile's placement table, `broad` with one worker on the
other CPU from the writer takes 1 368 µs against 1 093 µs on two workers, so keeping it on one thread
would trade wall time for CPU, and the hypothesis is judged by wall time.

Instructions per iteration (callgrind, 1 CPU): within ±1% on `deep`, `tree`, `avoidable` and
`create`. Under valgrind the 50 µs slice runs out after about 4 runs, and the base then gives every
run left its own task; the branch hands them on in one runner. That cuts spawns valgrind sees on
`broad` (about 819 to about 250 per write) and `diamonds`, so expect broad −5 to −10% and diamonds
−2 to −5% in instructions, mostly a valgrind artefact that native runs do not show (they never run
out of slice on these cases).

**Disproved** if, at 2 CPUs, `diamonds` does not fall beyond noise or falls by less than 10%; or if
`parallel` slows beyond noise at 1 or 2 CPUs; or if `broad` slows by more than 10% at 2 CPUs.

## Design

Four attempts; attempt 4 is what was measured (`change.diff`). Attempt 1 is the pre-registered
design, left as written; each later one fixes what the one before broke or cost.

### Attempt 1, pre-registered

All in `crates/lithia/src/exec/fast_path.rs`; no new state in the node.

1. **A step keeps what it readies.** When a step readies several synchronous runs of one runtime,
   a task whose fast path is open for that runtime keeps all of them to run next (the 16-run cap on
   what a task holds goes). From a closed fast path (the writer, an async run's poll, another
   runtime) they go into **one** runner task together, instead of `ceil(n / workers)` per runner.
2. **Promotion on measured work.** The fast path's loop reads the clock when it takes its first run,
   again after that first run, and then every fourth run as today. At each reading it estimates the
   work it still holds as (time so far ÷ runs so far) × runs held. When the runtime has two or more
   workers, at least two runs are held, and the estimate reaches one beat (`BEAT`, 50 µs, the slice),
   it *promotes*: its poll ends and the runs it holds are split evenly into
   `k = max(2, min(workers, runs held, estimate ÷ BEAT))` runner tasks. Spawned from a worker, the
   last lands in that worker's LIFO slot and the others in its stealable queue, which wakes a
   parked worker. Each runner measures again, so a large step splits in halves until a share is under
   a beat (lazy binary splitting, with heartbeat scheduling's rule that only measured work is
   spread).
3. **The slice end.** A task still stops after 32 runs or 50 µs. If the promotion rule holds then,
   it promotes; otherwise everything left goes on in one runner task (a single run in a task of its
   own), where today runs left after a heavy run each got a task of their own.
4. **Loom.** Models have no clock: they promote whenever two or more runs are held at a reading
   (into 2 runners), so the split is explored, and stop at 32 runs as today.

The simplest rule first: no per-node estimate. If `parallel` slows beyond noise, the alternative is
a per-node record of the last run's duration, read at dispatch, so a step of runs known to be heavy
is spread at once as today.

**What it showed** (commit not kept separately; `claude-cloud/explore-attempt1.json`, 2 repeats):
`parallel` held (2 CPUs 1 252 → 1 228 µs, 1 CPU 2 108 → 2 119 µs, both within noise) and `diamonds`
fell at 2 CPUs (109.4 → 88.5 µs). `broad` at 1 CPU was 4% slower beyond noise (979 → 1 017 µs):
handing the rest of a wide step on at every slice copied the whole queue, about 500 weak references
31 times a write. Moving the queue instead of copying it turned that into 1 141 → 958 µs (same
binaries re-run; the base moved by 16% between the two runs). The gate then failed on one case:
**validation Case N deadlocked**, natively and in its loom model with the fast path on. Its two
sibling bodies meet through `block_in_place`. Kept in one task, the second waited in the fast path's
private queue behind the first, which waited for it. `block_in_place` hands the worker's tokio queues
to another thread, but not lithia's. The base escapes only because it spreads a step of at most
`workers` runs into separate tasks. On one worker it packs both into one runner and deadlocks too:
a scratch copy of Case N with `worker_threads = 1` times out on the base (not committed).

### Attempt 2: a rescue for runs held behind a body (commit `a756fc1`)

Everything a task holds waits in the thread's `next` (a runner moves its queue there first). While
a body polls, `pause` moves `next` into the thread's **stash**, a mutex-guarded record shared with
one **rescue task**, queued on the worker unless one is already on its way. If the body blocks
through `block_in_place`, tokio hands the worker's queue, rescue task included, to another thread,
which takes the stash and runs it as a runner. A worker that steals the rescue task does the same.
Otherwise the body's end takes the runs back and the rescue task later finds nothing. Cost: two
uncontended lock sections per body that polls with runs held behind it, and one small task per task
poll that holds any. The gate passed in full, and the one-worker scratch case passes too.

Exploratory timing (`claude-cloud/explore-attempt2.json`, 2 repeats): `diamonds` 2 CPUs 110.8 →
90.7 µs, `broad` 2 CPUs 1 233 → 1 137 µs, `parallel` within noise at both counts; 1 CPU +2–3% on all
three, within noise.

**What it broke:** a small fan-out of heavy bodies. A scratch test of two sibling bodies of 5 ms
each, µs per write, creation first (not committed):

| build | writes |
|---|---|
| base | 5 084, 5 074, 8 585, 5 068, 5 066, 5 058, 5 073 |
| attempt 2 | 10 125, 10 130, 10 109, 10 112, 10 116, 10 195, 10 177 |
| attempt 3 | 10 139, 8 655, 5 133, 5 086, 5 084, 5 084, 5 076 |

With one heavy run held behind another, nothing is promoted: the first is measured only once it
ends, and one run left is not worth splitting. So the pair runs one after the other on every write.
The pre-registered guarantee "two heavy runs held are a beat" holds only for three or more heavy
siblings: after the first, two are held and promoted.

### Attempt 3: runs known to be heavy spread at once (commit `9332ecf`)

Attempt 2, plus the pre-registered alternative in its cheapest form: a one-bit hint on the node,
`Heavy`, a plain atomic outside loom's view, since no protocol step reads it.

- A run on the fast path is timed when other runs wait behind it, or while its node counts as heavy.
  It records whether it took `HEAVY` (20 µs, about a spawn plus a wake of another worker here) or
  more, writing the bit only when it changes.
- A step that readies a run known to be heavy spreads its runs at once, as the base does: about one
  runner per worker, at most 16 each, keeping the first share. Each goes to a runner, never a task
  of its own, so it is timed again and a node that turns cheap loses the bit.
- Runs with no record, and cheap ones, take attempt 2's lazy path. So a heavy fan-out runs serially
  only until one of its runs has been timed: in the table, the creation's first runs.

The gate passed in full. Measured like the final build (`claude-cloud/ab-attempt3.json`, 5 repeats;
`claude-cloud/instructions-attempt3.json`), it showed what the guard rails cost on cheap runs:

| case | 1 CPU, µs | 2 CPUs, µs | instructions |
|---|---|---|---|
| `diamonds` | 31.7 → 33.4 | 109.1 → 91.2 | 258 799 → 263 961 (+2.0%) |
| `broad` | 987.2 → 1 102.4 | 1 183.0 → 1 254.9 | 9 507 487 → 8 551 916 (−10.1%) |
| `deep` | 95.3 → 97.0 | 179.0 → 174.0 | 802 669 → 807 063 (+0.5%) |
| `tree` | 10.4 → 10.5 | 54.1 → 53.8 | 73 334 → 75 141 (+2.5%) |
| `parallel` | 2 127.8 → 2 108.8 | 1 189.4 → 1 211.9 | not counted |

All within noise by the ranges, but `broad` +12% at 1 CPU in the median. Callgrind on `diamonds`
(1 CPU, per write) put the fast path's own code at 29 886 → 38 433 instructions. `pause` and its
end, which now stash and take back, went from 3 750 to 6 098. `Open::run`, now timing runs, went
from 3 358 to 5 045, plus 854 in `Timespec::sub_timespec`. tokio's share fell 11 258 → 8 006, with
fewer spawns. On `broad` every run pays both: two clock reads, and a stash with two lock sections.

### Attempt 4: a cheaper hint (commit `68b703c`, measured)

Attempt 3, with the hint's cost cut and nothing else changed:

- **(a)** Only the first run of each task's poll is timed, from the budget's own reading before it,
  plus runs whose node counts as heavy, which re-time themselves. A heavy pair is still caught.
  From the writer, its first run is its runner's first. Mid-propagation, a heavy run ends the
  slice, so the run after it starts a new poll and is timed there. Exploratory
  (`claude-cloud/explore-attempt4a.json`, 3 repeats): `broad` at 1 CPU 995.1 → 1 018.9 µs (+2%, from
  +12%), but at 2 CPUs 1 162.8 → 1 262.4 µs (+9%).
- **(b)** The step checks the hint only when it readies at most 16 runs. On `broad`, checking read
  1 000 header lines on the writer's thread, last written on the other CPU. A wider step is
  promoted on its measured work after one run anyway, heavy or not. Exploratory
  (`claude-cloud/explore-attempt4b.json`, 3 repeats): `broad` 1 197.7 → 1 231.6 µs at 2 CPUs and
  985.8 → 1 019.1 µs at 1 CPU (both +3%); `diamonds` 113.1 → 92.6 µs at 2 CPUs; `parallel` within 3%.

The stash and the rescue task stay as in attempt 2: they are what Case N needs, and they cost each
body polled with runs held behind it two uncontended lock sections, and each such task poll a small
task.

## Guarantees

As pre-registered for attempt 1, revised for attempt 4 where the attempts showed the first version
wrong; the revisions are marked.

- **Results: unchanged.** Which task polls a ready synchronous run changes no result (§11.2); §11.3
  already says a body's `tokio::task::id()` may be another run's. Every run still runs with its own
  `catch_unwind`, no lock held, in a loop, with its tokens closed at its task's poll end after its
  node's references are gone (§10.1, §11.4 step 4). A run the rescue task takes runs in the rescue
  task's poll, on the same terms.
- **§11.4 step 4, first bullet:** "packs them into runner tasks, about one per worker thread and at
  most 16 runs each, keeping the first share itself" becomes: keeps them all when its fast path is
  open for that runtime, else puts them in one runner task; the up-to-16 limit on what a task keeps
  goes. *(Attempts 3–4)* Except when a step of at most 16 runs holds one known to be heavy: then
  as before, in runner tasks only.
- **§11.4 step 4, second bullet:** the 32-run / 50 µs slice stays, so a task in tokio's LIFO slot
  still waits at most a slice plus one run (the extra clock reading after the first run tightens it
  when that run is heavy). "The runs left then go on in one runner task if they were cheap, and in
  tasks of their own if one was heavy" becomes: the runs a task holds are spread across workers once
  their measured work reaches a beat, at a reading or at the slice end, and otherwise go on in one
  runner. *(Revised)* "Heavy bodies keep parallelism through promotion" was wrong for a pair:
  attempt 2 ran two 5 ms siblings serially on every write. With the hint (attempts 3–4), heavy
  bodies are spread at once from the first write after one of them was timed, as in the base. A
  fan-out whose runs have never run on the fast path is serial once.
- **§11, bodies that block** *(new, attempt 2)*: "a run queued behind a blocking body can wait until
  that body returns" still holds of tokio's queues. Runs the fast path holds behind a body that
  blocks through `block_in_place` no longer wait for it, whatever the step's width or the worker
  count; the base guaranteed that only for steps of at most `workers` runs (Case N at one worker
  deadlocks on the base). A body that blocks without `block_in_place` holds them up, as it holds up
  tokio's queue.
- **§11.4 step 1, locks** *(new, attempt 2)*: the stash's mutex is a leaf, taken with no other lock
  held and never across user code.
- **§11.2:** "packs a wide step's ready runs into a few runner tasks instead of one task each"
  becomes "keeps a step's ready runs in one task, and spreads them across workers once their
  measured work is worth it, or at once when they are known to be heavy".
- **§11.4 step 4, third bullet** (weak references held, a runner dropped unpolled hands each run to
  a task of its own): unchanged. A task may now hold more than 16 runs by weak reference; so may a
  stash, and a rescue task dropped unpolled leaves them to the paused task.
- **Loom:** models have no clock, so the hint is never set and they explore the lazy path, the split
  and the rescue task; the at-once spreading of heavy runs is the base's code, which no model reaches
  on this branch.
- **TLA+:** `Scheduling.tla` models the fast path's task boundaries as a run's token closes held to
  its poll's end; which runs share a task, and how many, is not modelled (pending spawns are sets
  handled in every order). Neither the rescue task nor the hint changes that step: a stashed run
  holds no token, and a rescued run closes its tokens at the rescue task's poll end. No model
  changes, so no count can move, and no TLC run is needed; nothing is left for CI.
- The spec text is not edited on this branch; the rows above are what adoption would change.

## Results

Attempt 4, commit `68b703c`, against `BASE` `876162faeaea`. Machine `claude-cloud`: a 2-vCPU KVM
guest (Intel Xeon), Ubuntu 24.04.5, rustc 1.97.0, the system allocator. Other agents shared the
machine; every build and measurement held its CPU lock.

### Time per write (`claude-cloud/ab.json`)

`ab_time.py`, 5 interleaved repeats, median of medians with the fastest and slowest sample over
all repeats, µs:

| case | CPUs | base | branch | change | verdict |
|---|---|---|---|---|---|
| `diamonds` | 1 | 31.6 (31.3–38.8) | 32.6 (32.5–34.1) | +3.4% | within noise |
| `diamonds` | 2 | 109.4 (48.9–209.7) | 87.4 (35.0–100.0) | **−20.1%** | within noise |
| `broad` | 1 | 984.2 (957.7–1 640.1) | 1 013.6 (1 003.1–1 195.6) | +3.0% | within noise |
| `broad` | 2 | 1 181.9 (891.4–1 428.8) | 1 133.5 (872.4–1 432.2) | −4.1% | within noise |
| `deep` | 1 | 94.9 (94.1–111.0) | 96.5 (95.5–117.0) | +1.7% | within noise |
| `deep` | 2 | 163.2 (148.8–250.6) | 175.0 (147.8–288.4) | +7.2% | within noise |
| `tree` | 1 | 10.4 (10.3–12.4) | 10.5 (10.4–11.5) | +1.6% | within noise |
| `tree` | 2 | 51.5 (46.0–67.6) | 52.3 (45.0–59.5) | +1.6% | within noise |
| `parallel` | 1 | 2 105.5 (2 086.8–3 003.0) | 2 095.4 (2 081.8–3 345.2) | −0.5% | within noise |
| `parallel` | 2 | 1 199.7 (1 137.6–1 759.0) | 1 228.9 (1 186.8–1 621.2) | +2.4% | within noise |

`diamonds` at 2 CPUs fell in every interleaved run of every attempt: −19%, −21% (attempt 1, before
and after its fix), −18% (2), −16% (3), −14% and −18% (4, exploratory) and −20% here. It never fell
beyond noise, because both sides' ranges are wide at 2 CPUs. The base's fastest sample (48.9 µs) and
the branch's (35.0 µs) are writes where the worker ran on the writer's CPU.

### Instructions per iteration (`instructions/claude-cloud.json`)

Callgrind at 1 CPU, (110 − 10 iterations) ÷ 100, every thread:

| case | base | branch | change |
|---|---|---|---|
| `deep` | 802 455 | 812 847 | +1.3% |
| `broad` | 9 560 671 | 8 256 058 | −13.6% |
| `diamonds` | 258 788 | 264 826 | +2.3% |
| `tree` | 74 200 | 75 625 | +1.9% |
| `avoidable` | 161 832 | 160 465 | −0.8% |
| `create` | 50 469 845 | 50 388 154 | −0.2% |

`broad`'s −13.6% is the valgrind artefact the hypothesis named. Under callgrind the slice runs out
after about 4 runs; the base then gives every run left a task of its own, and the branch hands them
on in one runner. Natively neither runs out of slice on `broad`, and its time at 1 CPU is +3%. The
+1.3 to +2.3% on `deep`, `diamonds` and `tree` are the guard rails, by attempt 3's profile. They
are the stash's two lock sections per body polled with runs held behind it, one rescue task per
such poll, the clock reading after a poll's first run, and the hint's check. On two cores the
instruction counts and the times move apart on `diamonds` (+2.3% against −20%), so by the
protocol's rule it is within noise there too.

### CPU time per write (`claude-cloud/cpu.json`)

`cpu_time.py` (in this folder): `getrusage` of the harness process, user and system time over every
thread, for a long and a short `--fixed` run. The difference per iteration cancels set-up. 3
interleaved repeats, median with fastest and slowest, µs; wall time is the long run's own median:

| case | CPUs | base CPU | branch CPU | change | base wall | branch wall |
|---|---|---|---|---|---|---|
| `diamonds` | 1 | 31.6 (31.6–31.6) | 32.7 (32.6–32.8) | +3.6% | 31.7 | 32.8 |
| `diamonds` | 2 | 116.6 (111.9–121.6) | 91.5 (86.6–91.7) | **−21.5%, beyond noise** | 109.3 | 88.7 |
| `broad` | 1 | 1 090.7 (1 025.1–1 107.5) | 1 064.3 (1 024.2–1 118.5) | −2.4% | 1 094.1 | 1 060.6 |
| `broad` | 2 | 1 751.9 (1 690.7–1 929.2) | 2 032.7 (1 837.2–2 225.7) | +16.0% | 1 064.5 | 1 193.6 |
| `parallel` | 1 | 2 107.0 (2 100.3–2 109.2) | 2 112.8 (2 095.2–2 131.4) | +0.3% | 2 111.1 | 2 113.1 |
| `parallel` | 2 | 2 235.2 (2 180.4–2 280.7) | 2 290.8 (2 285.5–2 301.9) | +2.5% | 1 197.7 | 1 234.4 |
| `deep` | 1 | 95.4 (95.2–96.3) | 96.7 (93.7–97.4) | +1.4% | 95.5 | 97.1 |
| `deep` | 2 | 164.8 (152.8–178.9) | 180.3 (163.7–184.1) | +9.4% | 164.0 | 178.1 |
| `tree` | 1 | 10.5 (10.5–10.8) | 10.6 (10.6–10.7) | +1.3% | 10.5 | 10.7 |
| `tree` | 2 | 54.7 (51.6–57.7) | 53.1 (51.0–55.3) | −3.0% | 54.9 | 52.3 |

- `diamonds` at 2 CPUs saves a fifth of its CPU, beyond noise: about 10 spawns and wakes per write
  are gone.
- `broad` at 2 CPUs uses more CPU, not the 35–40% less P7 hoped for: the measured-work rule spreads
  it, as pre-registered, by splitting in halves. Each runner's poll also queues a rescue task, which
  a promotion's spawns push out of the LIFO slot into the stealable queue, waking the other worker.
  So the parked worker is woken for rescue tasks that find nothing. This is a cost of attempt 2's
  design, not of laziness. Its wall time is within noise either way: −4.1% in `ab.json`, +12% here.
- `deep` at 2 CPUs: +7.2% and +9.4% in this build's two runs, −2.8% in attempt 3's. Attempts 3 and
  4 run the same code for a chain: no step readies two runs, so nothing is stashed, kept or spread.
  Taken as noise.

## Conclusion

**Against the pre-registered hypothesis:**

| prediction | outcome |
|---|---|
| `diamonds` 2 CPUs −15 to −30% | −20.1% in the median, but **within noise**; the same direction in all 7 interleaved runs over the attempts |
| `diamonds` 1 CPU within noise | +3.4%, within noise; +2 to +4% in every run, the guard rails' cost |
| `broad` 2 CPUs within ±10% | −4.1% |
| `broad` 1 CPU −1 to −4% | +3.0%, within noise: missed |
| `parallel` within noise at 1 and 2 CPUs | −0.5% and +2.4% |
| `deep`, `tree` within noise | yes |
| CPU: `diamonds` 2 CPUs −15 to −30% | −21.5%, beyond noise |
| CPU: `broad`, `parallel` within ±10% | `parallel` +2.5%; `broad` +16%, within noise: missed |
| instructions within ±1% on `deep`, `tree`, `avoidable`, `create` | `avoidable` −0.8%, `create` −0.2%; `deep` +1.3%, `tree` +1.9%: missed |
| instructions `broad` −5 to −10%, `diamonds` −2 to −5% | −13.6%, a valgrind artefact as predicted; `diamonds` +2.3%: missed |

By its own pre-registered rule the hypothesis is **disproved**: `diamonds` did not fall beyond
noise at 2 CPUs. The rule did not foresee how wide this machine's 2-CPU ranges are (35–210 µs per
write over both builds). Within them the median fell by the predicted amount in every run, and the
CPU time fell beyond noise. Nothing slowed beyond noise, and `parallel` held.

**What the experiment found beyond the numbers:**

1. **Laziness alone is unsound for bodies that block.** Keeping a step's runs in one task deadlocked
   validation Case N: sibling bodies that meet through `block_in_place` wait on a run the fast path
   holds privately, which `block_in_place` does not hand to another thread. **The base has the same
   hazard** whenever a step readies more runs than there are workers: Case N with one worker
   deadlocks on the base. Attempt 2's stash and rescue task fix it for any width and worker count,
   for two lock sections per body polled with runs held behind it and a small task per such poll.
   This fix stands on its own and could go to `nightly` without the rest. `docs/known_bugs.md`
   may want the base's case.
2. **Measured-work promotion misses small heavy fan-outs.** Two 5 ms siblings ran one after the
   other on every write (10.1 ms against the base's 5.1 ms). A heavy run is known only once it ends,
   and one run left behind it is not worth splitting. A one-bit hint on the node fixes it from the
   second write.
3. **The hint must stay off the writer's wide steps.** Reading it for 1 000 nodes on the writer's
   thread, lines last written on the other CPU, cost `broad` about 6 points at 2 CPUs (+9% in
   attempt 4a against +3% in 4b, exploratory and within noise).
4. **What laziness buys is CPU, and on these two vCPUs the noise hides it in wall time.** The
   writer-to-worker hand-off that H1 targets dominates `diamonds`' 2-CPU spread (35–210 µs per
   write over both builds), and swamps the spawns H2 removes.

**Verdict: inconclusive.** The disproof rests on the width of the noise, not on an opposite effect.
`diamonds` at 2 CPUs moved as predicted in every run and saves a fifth of its CPU beyond noise, and
every other case stayed within noise. But its wall time is within noise by the protocol's rule, and
the guard rails the idea turned out to need cost 2–4% at 1 CPU. Recommended next steps:

- Carry it into a combination with H1 (`writer-runs`), where the hand-off noise is gone and the
  spawns this removes should show. Make the rescue task double as the slice's continuation runner,
  or as one of a promotion's runners, so a poll spawns one task, not two.
- Measure on a quieter machine with `run_all.py`.
- Offer the rescue on its own as a robustness fix for the base.
