<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# h1h2-combined

H1 and H2 measured as one change. Round 1, combination wave, from `BASE` `876162faeaea`. The
question, from `ADOPTION.md` on the hub: does H1 remove H2's drawbacks, and does H2 fix H1's
`diamonds`? If H1 alleviates H2's drawbacks, the combination goes into 1.0.0-rc.2 in place of H1
alone.

## Combines

- **H1** `writer-runs`, engine commit `3080d75`: `flush` runs what its write readies on the writer's
  thread, under a writer's budget.
- **H2** `lazy-parallel`, engine commit `68b703c` (attempt 4, the measured build): a step's runs stay
  in one task and are spread once their measured work is worth a beat; a per-node heavy hint; a
  stash and rescue task for runs held behind a body that blocks.

## Hypothesis

*Pre-registered before any engine code; left as written.*

H1 alone leaves `diamonds` at 2 CPUs where it was (111 µs against the base's 109 µs), because `pack`
sends one branch of each of its 10 diamonds to a runner task, and the write follows that branch to a
worker. H2 alone keeps both branches in one task, but that task is a runner the writer hands off to,
so the two hand-offs per write stay, and they make most of its noise. Together, the writer keeps
every run its write readies and runs the whole write on its own thread, as H1 does for chains.

Predicted change in median time per write, combination against base, in the same interleaved run
(`ab.json`):

| case | 2 CPUs | 1 CPU | why |
|---|---|---|---|
| `diamonds` | −55 to −75% | −3 to −10% | the writer keeps both branches of each diamond; no hand-off, no worker woken |
| `deep` | −35 to −50% | −3 to +2% | H1's chain; H2 adds a clock reading after the first run |
| `tree` | −70 to −85% | −10 to −25% | H1's path of 8 |
| `avoidable` | −60 to −80% | −5 to −15% | H1's one run and 100 settles |
| `broad` | −10 to +10% | −2 to +5% | the writer runs one run, measures 1 000 held, spreads them into two runners and parks; H2's guard rails stay |
| `parallel` | within noise, −3 to +5% | within noise | the writer runs one 25 µs body, then spreads the 63 held; as H2 does from a runner |

Against the parents (`ab-vs-h1.json`, `ab-vs-h2.json`):

- against H1: `diamonds` at 2 CPUs −55 to −75%; every other case within noise at 2 CPUs; at 1 CPU
  the cheap cases cost H2's guard rails, 0 to +4%;
- against H2: at 2 CPUs `deep` −35 to −50%, `tree` −70 to −85%, `avoidable` −60 to −80%, `diamonds`
  −50 to −70%; at 1 CPU `diamonds` −5 to −10%, `tree` −15 to −25%.

CPU time per write at 2 CPUs (`cpu.json`, H2's `cpu_time.py`), against base: `diamonds` −55 to
−75%, since one thread does all of it; `parallel` within ±10%; `broad` +5 to +20%, as in H2.

Instructions per iteration (callgrind, 1 CPU): within ±3% of H2's counts on every case, since
under valgrind a run takes about the slice and both parents' gains are wakes and cache lines, not
instructions. They cannot confirm or refute this hypothesis.

The four questions, with what would disprove each answer:

1. **`diamonds` at 2 CPUs is fixed:** it falls beyond noise, by 55–75%, to within 1.5× its 1-CPU
   time. *Disproved* if it falls by less than 40% against base, or within noise.
2. **H2's +2–4% at 1 CPU:** removed against base on `diamonds`, `tree`, `avoidable` and `deep`,
   where H1's savings at 1 CPU exceed the guard rails' cost; not removed on `broad`, where H1 saves
   nothing at 1 CPU and every body still stashes. Against H1 alone the guard rails still show, 0 to
   +4%. *Disproved* if any of `diamonds`, `tree`, `avoidable` and `deep` is more than 2% slower than
   base in the median at 1 CPU, or if `broad` is not slower than H1 at 1 CPU.
3. **`broad`'s extra CPU at 2 CPUs is not removed by H1:** its cause is the rescue task each runner
   poll queues, which a promotion's spawns push out of tokio's LIFO slot and so wake the other
   worker; H1 does not touch runners. Expect +5 to +20% CPU against base. *Disproved* if `broad`'s
   CPU at 2 CPUs is within ±5% of base or below it. The variant in Design, step 5, aims at it.
4. **`parallel` does not slow:** within noise at 1 and 2 CPUs, against base and both parents.
   *Disproved* if it is slower beyond noise, or by more than 5% in the median, at either count.

## Design

Attempt 1 is the two engine changes with their conflicts resolved, all in
`crates/lithia/src/exec/fast_path.rs` apart from H1's `flush`, `unframed` and model hook and H2's
hint field:

1. **One fast path, three hosts.** A run task, a runner task, and a writer waiting in `flush` on its
   own write (H1). Every run any of them holds waits in the thread's `next` (H2), so what follows
   applies to all three alike.
2. **What a step keeps** (H2). With the fast path open for its runtime, a step keeps every run it
   readies, with no 16-run cap, so the writer keeps both branches of a diamond and every run of
   `broad`'s one step. A step of at most 16 runs holding one known to be heavy is spread at once,
   the host keeping the first share, as in the base and as H1's writer did.
3. **One budget, the writer's arm in one function.** H2's `Budget` reads after the first run and
   every 4 runs, and spreads what the host holds once its measured work is worth a beat, for every
   host. Whether the host's budget is spent is one function, `Budget::spent`:
   - a task: 32 runs, or 50 µs from its first run;
   - the writer (H1, unchanged): no run cap; a window between readings of 50 µs or more, or 1 ms in
     all. What is left goes on as H2 hands on: split into runner tasks if it is worth spreading,
     else one runner, which measures again.

   H1's attempt 2, on its own branch, replaces the writer's arm with tokio's cooperative budget.
   It is not redesigned here; **rc.2 will take attempt 2's budget** in place of this function's
   writer arm.
4. **One stash and rescue for every host** (H2, unchanged). When a body polls with runs held
   behind it, `pause` moves `next` into the thread's stash and queues a rescue task, unless one is
   on its way. The writer's held runs are stashed like a task's. So a body run by the writer that
   blocks through `block_in_place`, waiting for a sibling the writer still holds, does not wait for
   good: on a worker tokio hands the worker's queue, rescue included, to another thread; on
   `block_on`'s thread, as under `#[lithia::main]`, the rescue sits in the runtime's inject queue,
   which a worker takes from. A test of that pattern runs on a multi-thread runtime and under
   `#[lithia::main]`.
5. **The known risk, and the variant.** From `block_on`'s thread, where `#[lithia::main]` and the
   harness write, every rescue is spawned into tokio's inject queue and wakes a parked worker, and
   a rescue polled while the writer is in a body takes the runs it holds, so the rest of the write
   leaves the writer. `diamonds` stashes 10 times a write. If exploratory timing shows `diamonds` at
   2 CPUs held back by that, attempt 2 queues no rescue task per body: a watcher thread, like the
   one lithia's drop pool has, looks at the stashes every millisecond while any is in use and spawns
   a rescue only for a stash the same body has held since its last look. That would serve runner
   tasks too, so it would remove H2's per-poll rescue task and with it `broad`'s extra wakes. Loom
   models, which have no clock, would keep a rescue per stash, which explores the same take.
6. **Unchanged from H1:** the delivery at the end of a lithia task's poll still spawns; a body's own
   `flush` delivers as before; asynchronous runs and runs of other runtimes are spawned.
7. **Tests:** H1's three loom models in `crates/test/tests/loom/writer.rs`, `ModelScope::flush_batch`
   and the edge test in `edge/runtime.rs`; a loom model of a writer's held sibling taken by a
   rescue beside a worker; and the blocking-sibling test above.

## Guarantees

- **Results:** none change. Which thread polls a ready synchronous run changes no result (§11.2).
  Every run still runs with its own `catch_unwind`, no lock held, in a loop, its tokens closed once
  the host's loop ends, after its node's references are gone (§10.1).
- **§11** (where runs run): "every run is spawned on the tokio runtime where its node was created"
  is weakened in wording, as in H1: a synchronous body may also run in the task or on the thread
  whose `flush` delivered the write that readied it, only for nodes of that thread's runtime.
  Bodies that block: runs the fast path holds behind a body that blocks through `block_in_place`
  no longer wait for it, whatever the host (task, runner or writer), the step's width or the worker
  count (H2); a body that blocks otherwise holds them up, as it holds up tokio's queue. The rule
  ADOPTION.md states for §11 holds wherever a body runs: a synchronous body never waits for another
  task, and must not rely on `tokio::task::id()` or a `task_local!`.
- **§11.2** (the fast path): "packs a wide step's ready runs into a few runner tasks" becomes: keeps
  a step's ready runs in the host that readied them (a run or runner task, or the waiting writer),
  and spreads them across workers once their measured work is worth a beat, or at once when a few
  are known to be heavy.
- **§11.3** (which task runs a synchronous body): a body may run in a run task, a runner task, a
  rescue task, or the writer's task or thread; `tokio::task::id()` in it is that task's, or there is
  none on `block_on`'s thread.
- **§11.4 step 4:** first bullet as H2 (no 16-run cap on what a host keeps; one runner from a closed
  fast path; heavy small steps spread at once); second bullet: a task's slice stays (32 runs or
  50 µs), and the writer spends its own budget (step 3 of the design) until rc.2 takes H1's attempt
  2; spreading by measured work as H2; the stash's mutex is a leaf, taken with no other lock held and
  never across user code; third bullet (weak references held; a runner or rescue dropped unpolled)
  unchanged.
- **§6.3, §11.3** (`flush` returns once its scope has settled): kept; the writer still waits on the
  scope, and returns without parking when everything ran on its thread.
- **§11.4 step 2** (framing before release): kept; the writer's delivery frames before it releases,
  as today.
- **TLA+:** `Scheduling.tla` models runs per node as task processes whose tokens close at their
  task's poll end, not the thread that hosts them or which runs share a task. Neither parent changed
  a modelled step, and combining them adds none, so no count can move. To be confirmed after the
  merge by reading what the model's steps cover.

## Attempts

The pre-registration above is left as written. Three attempts were built; attempt 3 is what was
measured.

**Which H1.** The pre-registration combines H1 attempt 1 (`3080d75`). While attempt 2 below was in
its gate, H1's own attempt 2 (`d4c1753`, on `3080d75`) was finished and judged *adopt*, and rc.2
takes its writer. So, before any measurement, the combination was rebuilt on it: attempts 1 and 2
combine H2 with H1 attempt 1 and were timed only exploratorily; **attempt 3 combines H2 (`68b703c`)
with H1 attempt 2 (`d4c1753`)**, and every result below is attempt 3's. The parent H1 in
`ab-vs-h1.json` is H1 attempt 2's binary (`research-bin/writer-runs-attempt2`). H1 attempt 2
replaced H1's budget with tokio's cooperative budget, as Design step 3 foresaw, so `Budget::spent`
and its writer arm are gone.

### Attempt 1: the two changes merged, on H1 attempt 1 (commit `898226e`)

H2's engine change, then H1's, applied with `git apply -3`; the four conflicts, all in
`exec/fast_path.rs`, resolved as Design steps 1–4 say. H1's writer budget became `Host::Writer`
in H2's `Budget`, its rule in `Budget::spent`.

Exploratory timing ([`claude-cloud/explore-attempt1.json`](claude-cloud/explore-attempt1.json),
`ab_time.py`, 2 repeats, against `BASE`), µs per write:

| case | CPUs | base | attempt 1 | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 31.6 (31.4–31.9) | 44.6 (37.0–52.7) | +41.3% | no |
| `diamonds` | 2 | 110.5 (94.1–127.5) | 88.2 (33.5–105.1) | −20.1% | yes |
| `broad` | 1 | 974.9 (958.3–991.9) | 1 115.4 (970.8–1 522.2) | +14.4% | yes |
| `broad` | 2 | 1 023.1 (881.0–1 502.9) | 976.1 (901.8–1 067.4) | −4.6% | yes |
| `tree` | 1 | 10.4 (10.3–12.6) | 8.4 (8.3–16.7) | −18.8% | yes |
| `tree` | 2 | 49.7 (46.6–52.9) | 8.5 (8.4–12.0) | −82.9% | no |

The risk step 5 named, in full. From `block_on`'s thread every filling of the stash with no rescue
on its way spawns one into tokio's inject queue, which wakes a parked worker; `diamonds` fills it
10 times a write. At 1 CPU the woken worker takes the CPU from the writer: `diamonds` +41%, beyond
noise, and `broad` +14%. At 2 CPUs a rescue polled while the writer is in a body takes the branch
it holds, and the rest of the write follows that branch to the worker: `diamonds` 88 µs, H2's own
figure. `tree`, which never holds a run behind a body, kept H1's gain.

### Attempt 2: a watcher in place of a rescue task per body, on H1 attempt 1 (commit `7c5f965`)

Design step 5's variant, natively; loom models keep attempt 1's rescue task per filling, which
takes the stash at any point while the body polls and so covers any moment the watcher could.

- **The stash** is as in H2, plus a count of fillings. Each thread's stash is registered with the
  watcher when the thread first makes one.
- **The watcher**, a thread `lithia-stash-watch` started at the first filling (like the drop pool's
  `lithia-drop-watch`), looks at every stash each `STALL` (1 ms) while it is armed. A stash that
  still holds runs and whose count has not moved since the last look has been held by one body for
  1–2 ms: the watcher takes its runs, under the stash's lock, and hands them to a runner task on
  their runtime. When the body ends, `Paused` takes back whatever is left, as before.
- **Arming.** A filling reads one flag after its lock section and arms the watcher only if it has
  stopped. The watcher clears the flag *before* it looks and sets it again if any stash moved or
  holds runs. So a filling after a stash's look finds the flag cleared, through that stash's lock,
  and arms it; a filling before is seen. In a run of writes the watcher stays armed, and no filling
  wakes anything.
- **What it costs:** per body polled with runs held behind it, H2's two lock sections and one load
  of the flag; no task. While bodies keep filling stashes, the watcher wakes 1 000 times a second.
- **What it changes beyond the writer:** runner tasks no longer queue a rescue per poll, which is
  what woke `broad`'s second worker in H2. A body that blocks through `block_in_place` waits 1–2 ms
  for a sibling held behind it, where H2's rescue on a worker took it at once. Runs held behind a
  body that blocks *without* `block_in_place`, or simply runs for over 1–2 ms, are handed on too.
- **Tests** (replaced in attempt 3 by H1 attempt 2's): two sibling bodies meeting through
  `block_in_place`, the writer a task on the one worker, or `#[lithia::main]`'s thread with one
  worker. Both passed; with the stash turned off, as in H1 attempt 1, both failed, the first body
  timing out after 10 s. A loom model, `a_writers_held_sibling_is_rescued_beside_it`
  (`loom/writer.rs`), has a worker's rescue race the writer for a held sibling.
- **The gate's first run** failed H1's `a_flush_runs_the_synchronous_runs_its_write_readies_on_its_own_thread`
  under load: the merge had the writer's 50 µs window read after its first run, H2's extra reading,
  so a slow first run handed the second on. Fixed by reading it every 4 runs, as H1 did; then
  superseded before the gate finished.

Exploratory timing ([`claude-cloud/explore-attempt2.json`](claude-cloud/explore-attempt2.json),
2 repeats, against `BASE`), µs per write:

| case | CPUs | base | attempt 2 | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 31.9 (31.5–35.6) | 30.9 (30.5–32.0) | −2.9% | yes |
| `diamonds` | 2 | 106.8 (80.8–166.4) | 29.8 (29.5–33.3) | −72.1% | no |
| `broad` | 1 | 1 093.0 (969.4–1 643.4) | 1 003.2 (979.8–1 188.7) | −8.2% | yes |
| `broad` | 2 | 1 063.4 (872.4–1 388.5) | 1 056.4 (895.8–1 390.7) | −0.7% | yes |
| `tree` | 1 | 10.4 (10.3–11.2) | 8.4 (8.3–9.0) | −19.5% | no |
| `tree` | 2 | 51.0 (43.1–56.4) | 8.6 (8.4–11.4) | −83.2% | no |
| `parallel` | 1 | 2 096.5 (2 087.4–2 144.7) | 2 134.5 (2 120.3–2 554.7) | +1.8% | yes |
| `parallel` | 2 | 1 148.2 (1 130.0–1 259.9) | 1 217.3 (1 178.3–2 051.8) | +6.0% | yes |

### Attempt 3: on H1 attempt 2, the writer keeping every run (commit `15d14a7`, measured)

H1 attempt 2's writer, with H2's packing and attempt 2's watcher:

- **From H1 attempt 2:** `flush` awaits a `Writer` future; each run spends one unit of tokio's
  cooperative budget (`coop::poll_proceed`, `made_progress`); when it is spent the writer puts its
  runs back in the future, wakes its task and returns `Pending`, and goes on at its next poll on a
  thread of the same runtime, or gives each run a task of its own elsewhere or when dropped. No
  `WAIT`, no run cap, no heavy window of the writer's own. Its tests come too: the five sibling
  cases, `a_flush_yields_once_its_budget_is_spent_and_keeps_its_runs`, and kept mutation F7.
- **Not taken from it: the writer keeping one run at a time.** That is H1's own fix for the
  held-runs deadlock, and it is what sends a diamond's second branch to a worker. Here the writer
  keeps every run a step readies, as a task does in H2, and the watcher covers runs held behind
  its bodies, so H1 attempt 2's mutation F6 has nothing to mutate. Its five sibling cases are the
  test of that, at one and two workers, on `block_on`'s thread and on a worker. Kept mutation F8
  (the watcher never armed) fails `siblings_a_flush_readies_meet_through_block_in_place_on_one_worker`.
- **The budget** is one `Budget` with a `Stop` per run: `Run`; `HandOn(shares)` when H2's measured
  work is worth spreading, for every host, or when a task's slice (32 runs, 50 µs) is spent; and
  `Yield` when a writer's cooperative budget is spent. Measured-work spreading takes the place of
  H1 attempt 1's heavy window for heavy fan-outs the writer keeps.
- **Unchanged from attempt 2:** the stash, the watcher, H2's heavy hint, runner tasks, the loom
  model of a rescued sibling.
- **A new test for the base's own case:** `three_siblings_a_runner_task_holds_meet_through_block_in_place_on_one_worker`
  (`edge/runtime.rs`). A task writes and ends without `flush`, so its poll's end delivers the write
  and one runner task gets all three siblings, which then meet through `block_in_place` on the one
  worker. It passes; with the watcher never armed (F8's change) two of the three give up after 5 s,
  as they would on `BASE`, where `pack` puts all three in one runner too (`ceil(3 / 1)`). It is the
  committed reproduction `ADOPTION.md` asks for; it fails on `nightly` by the same reasoning, not run.

Exploratory timing ([`claude-cloud/explore-attempt3.json`](claude-cloud/explore-attempt3.json),
2 repeats, against `BASE`), µs per write:

| case | CPUs | base | attempt 3 | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 31.6 (31.4–31.9) | 30.5 (30.2–32.7) | −3.6% | yes |
| `diamonds` | 2 | 108.9 (101.4–117.4) | 30.2 (29.7–37.0) | −72.3% | no |
| `broad` | 1 | 981.9 (959.4–1 019.4) | 1 003.8 (979.9–1 538.4) | +2.2% | yes |
| `broad` | 2 | 1 364.2 (1 120.3–1 668.3) | 1 364.0 (1 172.0–1 802.5) | −0.0% | yes |
| `deep` | 1 | 95.0 (94.4–98.3) | 93.1 (92.3–96.2) | −2.0% | yes |
| `deep` | 2 | 187.9 (171.9–244.2) | 94.5 (92.1–113.9) | −49.7% | no |
| `tree` | 1 | 10.4 (10.3–10.6) | 8.6 (8.4–11.4) | −17.0% | yes |
| `tree` | 2 | 58.0 (31.1–67.7) | 8.6 (8.5–19.4) | −85.2% | no |
| `parallel` | 1 | 2 098.3 (2 084.5–2 137.4) | 2 116.2 (2 104.6–2 305.5) | +0.9% | yes |
| `parallel` | 2 | 1 168.2 (1 103.1–1 324.7) | 1 205.8 (1 146.4–1 404.3) | +3.2% | yes |

### Guarantees, where attempt 3 differs from the pre-registration

- **§11.4 step 4, §11.2:** a waiting writer hosts the fast path for every synchronous run its
  delivery readies of its runtime, as a run task does in H2, within its task's cooperative budget,
  one unit a run, across as many polls as it takes (H1 attempt 2). It spreads what it holds by H2's
  measured work, or at once for a step of at most 16 runs with one known to be heavy, keeping the
  first share. The writer has no clock or constant of its own; H2's `BEAT` (50 µs), shared with
  tasks, is the one time constant it reads.
- **§11, bodies that block:** runs held behind a body, by any host (a run, runner or rescue task, or
  the writer), are handed on by the watcher once one body has held them for 1–2 ms, whatever the
  step's width or the worker count. A body that waits for such a sibling through `block_in_place`
  waits 1–2 ms, not for good. One that blocks without it gets the sibling run too, if another worker
  is free. This also settles the base's own case in `ADOPTION.md` (a runner holding more siblings
  than there are workers).
- **§10.3 / §11, lithia's threads:** a second watcher thread, `lithia-stash-watch`, started at the
  first body polled with runs held behind it, armed while bodies keep doing so, idle otherwise.
- **§11.4 step 1, locks:** the stash's mutex is a leaf; the watcher takes it under its own registry
  lock, a filling takes the registry lock only after its stash section, to arm the watcher.
- **Loom** models keep a rescue task per filling (H2's), which takes the stash at any moment the
  body polls, the moments the watcher could. The watcher's arming and stopping are argued in the
  code, not modelled.
- **TLA+:** as pre-registered. A stashed run holds no token, and a run the watcher hands on closes
  its tokens at its runner's poll end, the boundary `t_end` models; a writer's yield falls between
  runs, as H1 attempt 2 found. `git diff 876162f -- docs/tla` is empty; nothing to rerun.

## Results

Attempt 3, engine commit `15d14a7`, against `BASE` `876162faeaea`; [`change.diff`](change.diff) is
`git diff 876162faeaea -- crates/`. Machine `claude-cloud`: a 2-vCPU KVM guest (Intel Xeon), Ubuntu
24.04.5, rustc 1.97.0, tokio 1.54.1, the system allocator. Another agent shared the machine; every
build and measurement held its CPU lock. Binaries: this branch's from `instructions.py`
(`target/research/bin/instructions-h1h2-combined`), `BASE`'s, H1 attempt 2's and H2's from
`/home/claude/research-bin/` (`base`, `writer-runs-attempt2`, `lazy-parallel`).

### Correctness gate

- `check.py full` passes on `15d14a7`'s engine: fmt, clippy, clippy-scaling, clippy-loom,
  clippy-locks, doc, 296 tests, 58 loom models with the fast path and 58 without (54 of the base,
  H1's 3, the rescued-sibling model), tools, spec-refs, mypy. The three-sibling test came after;
  fmt, clippy, clippy-loom and the 297 tests were run again on the commit.
- Kept mutations F7 and F8 are caught (`mutations.py F7 F8`).
- TLA+: neither parent changed anything `Scheduling.tla` models, and this changes nothing it models
  (Guarantees above): it models runs and token closes per node, not the thread or task that hosts
  them. `docs/tla` is untouched; nothing to rerun, nothing left for CI.
- Not done, as on every experiment branch: the spec text, the CHANGELOG row and the PDF.

### Time per write against `BASE` ([`claude-cloud/ab.json`](claude-cloud/ab.json))

`ab_time.py`, interleaved, 5 repeats; µs per write, median of the repeats' medians, fastest and
slowest sample over all repeats; bold where the ranges do not overlap.

| case | CPUs | base | combined | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 31.6 (31.4–42.3) | 30.8 (30.5–31.5) | −2.4% | yes |
| `diamonds` | 2 | 97.7 (37.2–122.7) | 30.0 (29.8–45.3) | −69.2% | yes |
| `broad` | 1 | 964.6 (956.0–987.8) | 987.8 (970.5–1 008.9) | +2.4% | yes |
| `broad` | 2 | 895.2 (839.5–1 528.9) | 885.4 (834.2–1 206.3) | −1.1% | yes |
| `deep` | 1 | 95.0 (94.5–104.3) | 92.7 (92.2–95.8) | −2.4% | yes |
| `deep` | 2 | 151.8 (146.0–204.8) | 93.3 (92.1–97.9) | **−38.5%** | no |
| `tree` | 1 | 10.3 (10.3–10.6) | 8.5 (8.4–11.6) | −18.0% | yes |
| `tree` | 2 | 47.1 (44.4–58.1) | 8.6 (8.5–9.4) | **−81.7%** | no |
| `avoidable` | 1 | 22.6 (22.5–23.0) | 20.6 (20.5–21.0) | **−9.0%** | no |
| `avoidable` | 2 | 66.3 (60.2–77.1) | 20.5 (20.3–28.7) | **−69.0%** | no |
| `parallel` | 1 | 2 098.5 (2 086.0–2 379.2) | 2 116.3 (2 101.8–2 177.6) | +0.8% | yes |
| `parallel` | 2 | 1 140.6 (1 112.7–1 504.0) | 1 176.6 (1 152.4–1 470.1) | +3.2% | yes |

### Time against each parent ([`ab-vs-h1.json`](claude-cloud/ab-vs-h1.json), [`ab-vs-h2.json`](claude-cloud/ab-vs-h2.json))

The same, 3 repeats. H1 is attempt 2 (`d4c1753`):

| case | CPUs | H1 | combined | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 32.3 (32.0–35.3) | 31.4 (30.4–36.5) | −2.6% | yes |
| `diamonds` | 2 | 105.0 (86.0–166.6) | 30.0 (29.8–39.9) | **−71.4%** | no |
| `broad` | 1 | 995.2 (983.3–1 202.9) | 997.3 (979.9–1 046.2) | +0.2% | yes |
| `broad` | 2 | 1 186.2 (832.7–1 307.5) | 1 111.9 (863.8–1 239.9) | −6.3% | yes |
| `deep` | 1 | 92.6 (90.4–112.6) | 93.1 (92.5–95.1) | +0.5% | yes |
| `deep` | 2 | 90.9 (90.4–122.9) | 92.9 (92.4–96.5) | +2.2% | yes |
| `tree` | 1 | 8.2 (8.2–9.0) | 8.6 (8.5–8.7) | +3.8% | yes |
| `tree` | 2 | 8.3 (8.2–8.5) | 8.5 (8.5–9.2) | **+2.9%** | no |
| `avoidable` | 1 | 20.0 (19.8–20.5) | 20.5 (20.4–20.9) | +2.5% | yes |
| `avoidable` | 2 | 20.0 (19.9–23.9) | 20.5 (20.3–27.2) | +2.4% | yes |
| `parallel` | 1 | 2 100.0 (2 086.4–2 243.4) | 2 113.5 (2 103.7–2 244.5) | +0.6% | yes |
| `parallel` | 2 | 1 152.4 (1 125.9–2 166.6) | 1 195.3 (1 172.6–1 662.4) | +3.7% | yes |

H2 is attempt 4 (`68b703c`):

| case | CPUs | H2 | combined | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 32.7 (32.4–48.8) | 30.7 (30.4–37.1) | −6.1% | yes |
| `diamonds` | 2 | 80.8 (71.5–93.6) | 30.0 (29.8–33.2) | **−62.9%** | no |
| `broad` | 1 | 1 028.6 (988.9–1 445.0) | 987.4 (975.7–1 047.3) | −4.0% | yes |
| `broad` | 2 | 1 153.4 (1 066.6–1 570.2) | 1 143.8 (1 007.6–1 957.1) | −0.8% | yes |
| `deep` | 1 | 95.8 (95.4–100.9) | 92.9 (92.2–99.8) | −3.1% | yes |
| `deep` | 2 | 167.8 (162.4–210.7) | 92.7 (92.2–95.9) | **−44.7%** | no |
| `tree` | 1 | 10.5 (10.4–11.0) | 8.7 (8.4–14.1) | −17.3% | yes |
| `tree` | 2 | 52.5 (25.6–55.9) | 8.6 (8.5–12.5) | **−83.6%** | no |
| `avoidable` | 1 | 22.1 (22.0–22.5) | 20.4 (20.3–28.3) | −7.6% | yes |
| `avoidable` | 2 | 81.1 (64.0–86.2) | 20.6 (20.5–21.1) | **−74.6%** | no |
| `parallel` | 1 | 2 091.2 (2 078.0–2 128.8) | 2 112.1 (2 097.8–2 373.7) | +1.0% | yes |
| `parallel` | 2 | 1 206.2 (1 162.2–1 699.3) | 1 190.5 (1 163.4–1 450.6) | −1.3% | yes |

### CPU time per write ([`claude-cloud/cpu.json`](claude-cloud/cpu.json))

H2's `cpu_time.py` (`getrusage` of the harness, every thread, a long and a short `--fixed` run, the
difference per iteration), 3 interleaved repeats at 2 CPUs, against `BASE`; µs, median with fastest
and slowest; wall time is the long run's own median:

| case | CPUs | base CPU | combined CPU | change | base wall | combined wall |
|---|---|---|---|---|---|---|
| `diamonds` | 2 | 113.0 (108.4–115.2) | 31.1 (30.2–32.2) | **−72.5%, beyond noise** | 103.7 | 30.3 |
| `broad` | 2 | 1 520.0 (1 490.8–1 625.4) | 1 525.5 (1 514.0–2 204.7) | +0.4% | 933.8 | 908.7 |
| `parallel` | 2 | 2 187.3 (2 176.3–2 246.5) | 2 216.3 (2 201.2–2 283.6) | +1.3% | 1 140.9 | 1 175.8 |

### Instructions per iteration ([`instructions/claude-cloud.json`](instructions/claude-cloud.json))

Callgrind at 1 CPU, (110 − 10 iterations) ÷ 100, every thread. The parents' columns are their own
runs' changes against `BASE`, from their READMEs:

| case | base | combined | change | H1 attempt 2 | H2 |
|---|---:|---:|---:|---:|---:|
| `deep` | 802 375 | 776 493 | −3.2% | −5.6% | +1.3% |
| `broad` | 9 514 031 | 7 597 174 | −20.1% | −1.6% | −13.6% |
| `diamonds` | 258 741 | 249 049 | −3.7% | +0.4% | +2.3% |
| `tree` | 73 381 | 69 883 | −4.8% | −8.3% | +1.9% |
| `avoidable` | 161 653 | 159 863 | −1.1% | −2.3% | −0.8% |
| `create` | 50 410 488 | 50 159 121 | −0.5% | −0.8% | −0.2% |

- `diamonds` −3.7%: the writer keeps the whole write, so no runner task is spawned; H2 alone paid
  for its stash, a rescue task per poll and the clock, H1 alone for its spawns.
- `deep` and `tree` save less than H1 attempt 2 alone (−3.2% against −5.6%, −4.8% against −8.3%):
  H2's guard rails on a chain, the clock reading after the first run and its timing for the hint.
- `broad` −20%: under callgrind a run takes about the slice, so the base gives each run left after a
  slice a task of its own, where H2 hands them on in one runner and here the writer spreads them
  into two after its first run. Natively `broad` is within noise (above).

## Attempt 4: no watcher, under a rule for bodies that block (commit `081ff87`)

Attempt 3 stays as written above; this attempt changes it on one point.

- **The maintainer's decision** (Lily, 2026-11-30) replaces the watcher with a rule for spec §11.
  Polling and timers bring noise and inconsistency.
- **The rule:** bodies never wait on each other outside the graph. Two bodies that must coordinate
  do it through nodes, which lithia orders.
- **What a body may still do:** a synchronous body may block on something unrelated to the graph.
  That only delays the runs held behind it until it returns.
- **Consequence:** conforming code cannot deadlock on held runs, so nothing needs to rescue them.

### Design

**Removed:** everything that existed only to rescue runs held behind a body (`exec/fast_path.rs`,
−256 lines against attempt 3):

- the watcher thread `lithia-stash-watch`:
  - its `STALL` (1 ms);
  - its registry and its `WATCHING` flag;
  - its arming (`watch::register`, `watch::arm`);
  - its hand-off to a runner task (`watch::rescue`);
- the stash:
  - `Stash`, and `Held` with its counts of fillings;
  - the thread-local `STASH`;
  - `stash` and `unstash`;
- `Rescue`, the loom models' rescue task per filling, which stood in for the watcher;
- `Paused`'s `stashed` flag.

`pause` and `Paused` are now `BASE`'s again. While a body polls, the runs its host holds wait in the
saved fast path, and they come back when the body returns. The doc comment of `pause` cites the rule
(§11).

**Kept**, all of it for speed or fairness:

- H1 attempt 2's writer:
  - `flush` awaits a `Writer`;
  - each run spends one unit of tokio's cooperative budget;
  - `Yield` keeps the runs across polls (`hold`);
  - if the writer is dropped, each run gets a task of its own (`hand_over`).
- The writer, and every task, keeps every run a step readies, with no 16-run cap (H2).
- H2's measured spreading: `Budget`, `READ_EVERY`, `BEAT`, `SLICE`, `RUNS`, `spread` and `hand_on`.
- H2's heavy hint: `Heavy`, `HEAVY`, `spread_now` and `PACK`.
- Runner tasks.

**One piece served both.** Before its first run, the fast path moves the queue a runner task or
writer brings into the thread's `next`.

- H2 did this so that `pause` could stash every held run from one place.
- The budget also counts the runs held there (`held_next`) to project measured work, and `hand_on`
  splits them from there.
- So it stays, and its comment now gives that reason. Without it, both would have to read two
  queues.

**Not changed:**

- `docs/tla` (see Gate below);
- the spec, which is never edited on an experiment branch (proposed text below).

### Tests where bodies met outside the graph

How they were found:

- **Searched:** every edge test, validation case and loom model, for bodies that block on a channel,
  a mutex, a condition variable, a barrier, or a spin on an atomic, inside `block_in_place` or not.
- **Checked:** what each one waits for.
- **Confirmed by running:** with the rescue gone, the full suite and both loom runs pass. No other
  test leaned on it.

Five tests had bodies waiting on each other:

| test | how its bodies met |
|---|---|
| validation `case_n_created_mid_propagation` (`cases.rs`) | `_maker` blocked on `slow`'s "started" and `slow` on `_maker`'s "go", both through std channels inside `block_in_place` |
| loom `case_n_created_mid_propagation` (`loom/cases.rs`) | the same, through `wait_for` spins on two atomics |
| edge `siblings_a_flush_readies_meet_through_block_in_place` and its `_on_one_worker` variant, `siblings_a_task_on_the_only_worker_readies_meet_through_block_in_place`, and `siblings_a_flush_under_main_readies_meet_through_block_in_place` with its `_on_one_worker` variant (H1 attempt 2, `edge/runtime.rs`) | two siblings meeting at a condition variable inside `block_in_place` |
| edge `three_siblings_a_runner_task_holds_meet_through_block_in_place_on_one_worker` (attempt 3) | three siblings gathering at a condition variable inside `block_in_place` |
| loom `a_writers_held_sibling_is_rescued_beside_it` (`loom/writer.rs`, attempt 2) | no meeting, but it modelled the rescue |

The other blocking bodies are fine.

- **Bodies that wait on the test** wait for a gate the test opens, a sleep, or the test's disposal:
  - `reads_of_a_join` in `edge/propagation.rs` and `consistency.rs`;
  - the superseded-run gates in `edge/propagation.rs`;
  - the whole-batches join in `edge/diagnostics.rs`;
  - Case AR in `support.rs` and in `loom/creation.rs`;
  - `blocking_work_creating_after_its_node_was_freed_warns`.
- **Waits through the graph:** `a_body_blocking_on_flush_does_not_wait_for_its_own_poll_to_end`
  waits for its own write's runs through `flush`.
- **A `Drop`, not a body:** `a_drop_that_blocks_holds_up_no_later_drop`.
- **The remaining spins and condition variables** are a test waiting on a body, not a body waiting
  on a body.

### How each was restaged

**Validation Case N.** The case's interleaving needs two runs of one propagation to make progress at
once:

- `_maker` creates `m` while `slow`, a sibling, has a run in flight.

Under this combination, a step's synchronous runs share one host. So whichever of the two runs first
would hold the other behind it. The restaged test therefore keeps them apart by a guarantee of §11,
and has each body wait only on the test:

- **Separate hosts:** `slow` is created on a second runtime with one worker. A run runs on its
  node's runtime, and the fast path keeps only runs of its own runtime, so no task holds one body's
  run behind the other's.
- **Gates the test opens:**
  - `slow` blocks, through `block_in_place`, on a gate the test opens last;
  - `_maker` blocks on a gate the test opens once `slow` has signalled that it started.
- **Order:** `_maker` creates `m` from `slow` and signals; the test then lets `slow` go and flushes.
- **Assertions:** as before, `m` is 2. New: `m`'s runs are counted, and the count must be 1, as the
  loom model already asserted.

The first restaging was wrong, and it shows why the creator must be in the same propagation:

- It readied `_maker` by a later write of the test, after `slow` had started.
- `m` then ran twice in one run out of three. That is allowed: `m`'s seed lands in an epoch `slow`
  does not owe, so `m` may run there on `slow`'s settled value and again once `slow` releases.
- The final version passed 30 runs in a row, and the gate's run.

**Loom Case N.** The spins are gone, and the bodies wait on nothing. `maker` creates `m` while
`slow`, a sibling in the same epoch, has an open entry or a run in flight, in whatever order the
model picks:

- **Fast path off:** every interleaving, including `maker` creating `m` at each point of `slow`'s
  run.
- **Fast path on:** the two share a runner and run in turn.

`m` runs once and reads 2 either way.

**The six held-runs deadlock tests** checked a pattern that is now outside the contract. Eight tests
replace them, of what the rule allows. In each:

- **The body:** three siblings read one input. Each blocks, through `block_in_place`, on a `Gate`
  outside the graph for every write (two writes).
- **The gate:** a plain thread of the test opens the gate for a write once any body has arrived for
  it, whatever the others do. So the first body to run blocks with its siblings held behind it.
- **The check:** once the gate opens, the blocked body returns, and every sibling then runs and
  reads the write. No wait at the gate times out (5 s bound, never reached).
- **No sleeps:** ordering is by the condition variable only.

| test | host of the held siblings | runtime |
|---|---|---|
| `runs_a_writer_holds_behind_a_blocked_body_run_once_it_returns` | the test's `flush` | 4 workers |
| `…_on_one_worker` | the test's `flush` | 1 worker |
| `runs_a_writer_on_the_only_worker_holds_behind_a_blocked_body_run_once_it_returns` | a `lithia::spawn` task's `flush`, on the only worker | 1 worker |
| `runs_a_writer_under_main_holds_behind_a_blocked_body_run_once_it_returns` | `flush` on `block_on`'s thread | `#[lithia::main]` |
| `…_on_one_worker` (under main) | `flush` on `block_on`'s thread | `#[lithia::main(worker_threads = 1)]` |
| `runs_a_runner_task_holds_behind_a_blocked_body_run_once_it_returns` | a runner task: a task that writes and ends without `flush` | 4 workers |
| `…_on_one_worker` (runner) | a runner task | 1 worker |
| `runs_a_runner_task_under_main_holds_behind_a_blocked_body_run_once_it_returns` | a runner task | `#[lithia::main]` |

The tests do not assert that the siblings were held, because that is not a promise.

- After the first write, the blocked body's node counts as heavy, by the timing of the host's first
  run.
- So with several workers, the second write should spread the siblings at once, which would cover
  H2's heavy path too. This follows from the code; it was not observed.

**The loom rescue model** becomes `a_writer_keeps_both_siblings_beside_a_worker`. This is what the
combination changes against H1 attempt 2, which kept one run:

- the writer keeps both siblings its write readies, across its yield;
- meanwhile a worker runs the same two nodes for an earlier write of the scope;
- the model checks one run of each node at a time, each ending on the last write.

**Kept mutations** (`.github/scripts/mutations.py`):

- **F8 retired.** The watcher it disarmed is gone, and so is its test.
- **F2 and F7 stay valid:** their text is unchanged and occurs once. Both are caught (`mutations.py
  F2 F7`).
- **No new mutation** was added.

### Correctness gate

- **`check.py full` passes on `081ff87`** (5.8 min):
  - fmt, clippy, clippy-scaling, clippy-loom and clippy-locks;
  - doc;
  - 299 tests: attempt 3's 297, less the six meeting tests, plus the eight that replace them;
  - 58 loom models with the fast path and 58 without;
  - tools, spec-refs and mypy.
- **Kept mutations** F2 and F7 are caught (`mutations.py F2 F7`).
- **TLA+:** nothing `docs/tla/Scheduling.tla` models changes, and `git diff 876162f -- docs/tla` is
  empty, so there is nothing to rerun.
  - The model's steps are the lock sections and atomics of `protocol/`, `run/`, `graph/`, `expand/`
    and `lifetime/dispose.rs`.
  - It models run tasks as processes, one slot per node, whose pending work is a set handled in
    every order.
  - The stash and the watcher lived in `exec/fast_path.rs`, outside every modelled step.
  - A stashed run held no token. Removing the stash changes only which thread starts a held run, and
    when, and the model already explores every order of pending runs.
- **Not done,** as on every experiment branch: the spec, the CHANGELOG row and the PDF.

### Time per write against `BASE` ([`claude-cloud/ab-attempt4.json`](claude-cloud/ab-attempt4.json))

The run is like attempt 3's:

- `ab_time.py`, interleaved, 5 repeats;
- the branch binary is `instructions.py`'s build of `081ff87`;
- µs per write: the median of the repeats' medians, with the fastest and slowest sample over all
  repeats;
- bold where the ranges do not overlap.

| case | CPUs | base | attempt 4 | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 31.6 (31.4–48.3) | 29.4 (29.3–32.3) | −6.8% | yes |
| `diamonds` | 2 | 96.7 (93.6–123.4) | 29.5 (29.1–45.1) | **−69.5%** | no |
| `broad` | 1 | 975.2 (953.4–1 444.9) | 934.2 (919.3–1 005.5) | −4.2% | yes |
| `broad` | 2 | 890.3 (818.9–1 511.6) | 848.6 (820.2–1 670.9) | −4.7% | yes |
| `deep` | 1 | 95.1 (94.2–98.9) | 93.3 (91.4–102.8) | −1.8% | yes |
| `deep` | 2 | 151.0 (145.9–218.7) | 92.5 (91.6–104.4) | **−38.8%** | no |
| `tree` | 1 | 10.3 (10.3–10.9) | 8.5 (8.4–9.4) | **−17.9%** | no |
| `tree` | 2 | 46.4 (41.4–68.0) | 8.5 (8.4–12.2) | **−81.8%** | no |
| `avoidable` | 1 | 22.6 (22.4–23.8) | 20.6 (20.3–26.7) | −8.9% | yes |
| `avoidable` | 2 | 64.9 (62.8–126.3) | 20.6 (20.5–26.2) | **−68.2%** | no |
| `parallel` | 1 | 2 096.8 (2 084.7–2 207.0) | 2 075.0 (2 063.7–2 139.1) | −1.0% | yes |
| `parallel` | 2 | 1 139.3 (1 113.5–1 395.3) | 1 161.3 (1 148.5–1 795.0) | +1.9% | yes |

### Time against attempt 3 ([`claude-cloud/ab-attempt4-vs-attempt3.json`](claude-cloud/ab-attempt4-vs-attempt3.json))

The same, 3 repeats, against attempt 3's binary (`research-bin/h1h2-combined`, `15d14a7`):

| case | CPUs | attempt 3 | attempt 4 | change | ranges overlap |
|---|---:|---:|---:|---:|---|
| `diamonds` | 1 | 30.6 (30.4–31.5) | 29.3 (29.1–30.0) | **−4.3%** | no |
| `diamonds` | 2 | 29.9 (29.7–31.8) | 29.4 (29.2–30.1) | −1.6% | yes |
| `broad` | 1 | 994.0 (971.2–1 045.9) | 953.7 (920.3–1 039.7) | −4.1% | yes |
| `broad` | 2 | 1 155.7 (918.9–1 333.9) | 1 062.5 (866.5–1 135.0) | −8.1% | yes |
| `deep` | 1 | 94.4 (92.5–134.9) | 95.0 (90.9–131.8) | +0.6% | yes |
| `deep` | 2 | 92.7 (92.1–101.0) | 92.1 (91.0–121.4) | −0.6% | yes |
| `tree` | 1 | 8.5 (8.4–8.8) | 8.4 (8.4–8.7) | −1.6% | yes |
| `tree` | 2 | 8.5 (8.4–8.6) | 8.4 (8.3–8.5) | −0.5% | yes |
| `avoidable` | 1 | 20.5 (20.3–27.4) | 20.6 (20.5–21.6) | +0.6% | yes |
| `avoidable` | 2 | 20.6 (20.3–20.9) | 20.6 (20.5–21.0) | +0.1% | yes |
| `parallel` | 1 | 2 111.8 (2 101.3–2 148.3) | 2 074.4 (2 067.5–2 298.1) | −1.8% | yes |
| `parallel` | 2 | 1 172.7 (1 146.5–1 225.0) | 1 157.1 (1 147.7–1 505.6) | −1.3% | yes |

### CPU time per write ([`claude-cloud/cpu-attempt4.json`](claude-cloud/cpu-attempt4.json), [`cpu-attempt4-broad.json`](claude-cloud/cpu-attempt4-broad.json))

H2's `cpu_time.py` at 2 CPUs, against `BASE`; µs, median with fastest and slowest; wall time is the
long run's own median.

- **The first run** (3 repeats) was much noisier on `broad` than attempt 3's: `BASE` alone spanned
  1 432–2 103 µs, against 1 491–1 625 then.
- **So `broad` was run again** alone, with 9 repeats (second row). Both runs hold the CPU lock;
  the other agent's work between them may account for the noise.

| case | CPUs | base CPU | attempt 4 CPU | change | base wall | attempt 4 wall |
|---|---|---|---|---|---|---|
| `diamonds` | 2 | 111.2 (100.7–112.9) | 29.2 (29.2–29.3) | **−73.7%, beyond noise** | 104.9 | 29.4 |
| `broad` | 2 | 1 804.2 (1 432.3–2 103.2) | 1 944.5 (1 621.5–2 041.7) | +7.8%, within noise | 1 187.7 | 1 124.2 |
| `broad`, 9 repeats | 2 | 1 862.3 (1 646.2–2 199.9) | 1 880.3 (1 666.4–2 148.5) | +1.0%, within noise | 1 149.3 | 1 091.8 |
| `parallel` | 2 | 2 250.7 (2 210.6–2 256.8) | 2 235.7 (2 198.7–2 264.2) | −0.7% | 1 176.5 | 1 224.2 |

### Instructions per iteration ([`instructions/claude-cloud-attempt4.json`](instructions/claude-cloud-attempt4.json))

How it was run:

- `instructions.py --machine claude-cloud --no-write`, with the hub's `BASE` file copied in for the
  run and removed after;
- callgrind at 1 CPU, (110 − 10 iterations) ÷ 100, every thread;
- the JSON is the printed table, rounded to whole instructions.

The last column is attempt 3's count from its own run:

| case | base | attempt 4 | change | attempt 3 | attempt 4 against attempt 3 |
|---|---:|---:|---:|---:|---:|
| `deep` | 802 577 | 769 755 | −4.1% | 776 493 | −0.9% |
| `broad` | 9 535 013 | 7 364 133 | −22.8% | 7 597 174 | −3.1% |
| `diamonds` | 258 756 | 245 344 | −5.2% | 249 049 | −1.5% |
| `tree` | 72 821 | 69 422 | −4.7% | 69 883 | −0.7% |
| `avoidable` | 161 827 | 159 760 | −1.3% | 159 863 | −0.1% |
| `create` | 50 396 568 | 50 028 518 | −0.7% | 50 159 121 | −0.3% |

What the removal saved:

- **Each body polled with runs held behind it** no longer pays the stash's two lock sections, nor
  the load of the watcher's flag.
- **`broad`** pays it once per run of its 1 000-run step, so it saves most.
- **`diamonds`** pays it 10 times a write.
- **`tree` and `avoidable`** hold nothing behind a body, so they barely move.
- **`BASE`'s own counts** moved between the two runs by up to 0.8% (`tree`, 73 381 → 72 821),
  so the differences of under 1% against attempt 3 are about that size.

### What attempt 4 shows

**It keeps attempt 3's gains, with no thread and no timer.** At 2 CPUs against `BASE`:

| case | attempt 3 | attempt 4 | against `BASE` |
|---|---:|---:|---|
| `diamonds` | 30.0 µs | 29.5 µs | beyond noise this time: `BASE`'s fastest sample 93.6 µs, attempt 4's slowest 45.1 |
| `deep` | 93.3 µs | 92.5 µs | |
| `tree` | 8.6 µs | 8.5 µs | |
| `avoidable` | 20.5 µs | 20.6 µs | |

**Against attempt 3 itself:**

- every case is within noise at 2 CPUs;
- at 1 CPU, `diamonds` is 4.3% faster, beyond noise (30.6 → 29.3 µs).

Two likely causes of the 1-CPU gain, given that the instruction count falls only 1.5%:

- the stash's locked instructions, 10 a write;
- the watcher's ticks. While a run of writes keeps it armed, it wakes every millisecond and takes
  the
  one CPU from the writer.

**`broad`'s CPU stays at `BASE`'s:** +1.0% with 9 repeats, and +7.8% with 3, both within noise.

- H2 alone had +16%, from a rescue task queued per runner poll.
- Attempt 3 removed that with the watcher.
- Attempt 4 removes the watcher too, and nothing replaces either.

### Guarantees, where attempt 4 differs from attempt 3

- **§11, bodies that block:** the rule below replaces the watcher's 1–2 ms hand-off. The runs a
  host holds behind a body wait for that body to return, whatever the host, the step's width or the
  worker count.
  - Against `BASE`, this delays more runs. `BASE`'s `pack` split a step into about one runner per
    worker, so a blocked body held up only its runner's share.
  - Here a host keeps the whole step. Its next budget reading, which could spread the rest, comes
    only after the body returns.
  - So a body that blocks for long leaves its siblings, and idle workers, waiting until it returns.
    The proposed text sends such work to `lithia::spawn_blocking` or an async body.
- **§10.3 and §11, lithia's threads:** no new thread. lithia's threads are `BASE`'s.
- **§11.4 step 1, locks:** the fast path takes no lock of its own again; the stash's leaf mutex is
  gone.
- **Loom:** no rescue task stands in for anything. The writer keeping a whole step is modelled by
  `a_writer_keeps_both_siblings_beside_a_worker`.
- **`ADOPTION.md`'s candidate "a fix found by H2"** (runs held behind a blocking body) is settled
  by the rule rather than by code:
  - siblings that meet through `block_in_place` are outside the contract, in `BASE`'s runner tasks
    as in this combination;
  - the committed reproduction it asked for (attempt 3's three-sibling test) is gone with the
    pattern;
  - no `known_bugs.md` entry is needed once §11 states the rule.

### Proposed spec text, for the adoption pull request

Not applied on this branch. In §11, the **Bodies** bullet becomes these three:

> - Bodies: every run runs on the tokio runtime where its node was created. A synchronous body runs
>   in a task of its own, in the task or on the thread whose run or `flush` delivered the write that
>   readied it, or in a runner task with others (11.4, step 4). So the runs one step readies may
>   wait in one task while one of them polls, and run once it returns.
> - Bodies never wait on each other outside the graph. Two bodies that must coordinate do it
>   through nodes, which lithia orders: a reader runs after what it reads has settled, so reading a
>   node never waits. A body that waits for another body through a channel, a lock, a condition
>   variable or a barrier may wait for good, since the other body's run may be held behind it.
> - A synchronous body may block on something outside the graph that completes without it, such
>   as file I/O, a timer or a lock held briefly. That delays the runs held behind it until it
>   returns, and never deadlocks. A wait completes without the body only if it waits for no run
>   and not for the task whose `flush` runs the body: a branch joined with that `flush`, as in
>   `join!(flush(), open_gate())`, cannot run while the body blocks its task. Long or blocking work
>   belongs in `lithia::spawn_blocking`, whose writes stay part of the run (7.1), or in an async
>   body; neither delays other runs. A body that must block where it runs does so through
>   `tokio::task::block_in_place`, so that tokio hands the worker's own queue on.

The third bullet keeps the rule `ADOPTION.md` states for H1 attempt 2, that a synchronous body never
waits for another task, in the form that matters: the task whose `flush` runs it.

**§13, Case N:** the row ("Node created mid-propagation") needs no change, since the case still
pins the same promise (§7.1: a node created mid-propagation runs once, with its parents settled).
Its test now stages the interleaving as follows:

- `slow` lives on a second runtime;
- each body blocks only on a gate the test opens;
- `m`'s runs are counted.

## Conclusion

Revised for attempt 4.

- **Both measured builds** combine H2 with H1 attempt 2:
  - attempt 3 (`15d14a7`), with the watcher;
  - attempt 4 (`081ff87`), with neither watcher nor rescue, under the rule.
- **The hypothesis was pre-registered for H1 attempt 1.**
- **The parents were measured against attempt 3 only.** Attempt 4 is within noise of attempt 3 at
  2 CPUs on every case, so those comparisons stand.

**Against the pre-registered hypothesis:**

| prediction | attempt 3 | attempt 4 |
|---|---|---|
| `diamonds` 2 CPUs −55 to −75% | −69.2%, to 30.0 µs; within noise against `BASE` by the overlap rule (one fast `BASE` sample) | −69.5%, to 29.5 µs, its 1-CPU time; **beyond noise** |
| `diamonds` 1 CPU −3 to −10% | −2.4%, within noise | −6.8%, within noise (one slow `BASE` sample) |
| `deep` 2 CPUs −35 to −50%, 1 CPU −3 to +2% | −38.5% beyond noise; −2.4% | −38.8% beyond noise; −1.8% |
| `tree` 2 CPUs −70 to −85%, 1 CPU −10 to −25% | −81.7% beyond noise; −18.0% | −81.8% and −17.9%, both beyond noise |
| `avoidable` 2 CPUs −60 to −80%, 1 CPU −5 to −15% | −69.0% and −9.0%, both beyond noise | −68.2% beyond noise; −8.9% |
| `broad` ±10% at 2 CPUs, −2 to +5% at 1 CPU | −1.1% and +2.4% | −4.7% and −4.2%, within noise; 1 CPU faster than predicted |
| `parallel` within noise, −3 to +5% | +3.2% at 2 CPUs, +0.8% at 1 CPU | +1.9% and −1.0%, within noise |
| against H1: `diamonds` 2 CPUs −55 to −75%, the rest within noise | −71.4% beyond noise; `tree` 2 CPUs +2.9% beyond noise, the rest within noise | not rerun; within noise of attempt 3 at 2 CPUs |
| against H2 (2 and 1 CPU) | all as predicted, beyond noise at 2 CPUs | not rerun; within noise of attempt 3 at 2 CPUs |
| CPU at 2 CPUs: `diamonds` −55 to −75%, `parallel` ±10%, `broad` +5 to +20% | −72.5% beyond noise; +1.3%; `broad` +0.4%: **missed** | −73.7% beyond noise; −0.7%; `broad` +1.0% (9 repeats) and +7.8% (3), within noise: **missed** |
| instructions within ±3% of H2's counts | missed: 4.5–8% below them | missed further: −4.1%, −22.8%, −5.2%, −4.7% on `deep`, `broad`, `diamonds`, `tree` against `BASE`, where H2 had +1.3%, −13.6%, +2.3%, +1.9% |

**The four questions:**

1. **`diamonds` at 2 CPUs is fixed.**
   - Time: 96.7 µs at `BASE` in this run (109 µs in the pre-registration) and 105 µs on H1 become
     29.5 µs, the case's 1-CPU time.
   - Attempt 4 is beyond noise against `BASE` too, which attempt 3 missed only through one fast
     `BASE` sample.
   - CPU time per write: −73.7%, beyond noise. One thread does the whole write.
2. **H2's +2–4% at 1 CPU is gone** against `BASE`:
   - `diamonds` −6.8%, `deep` −1.8%, `tree` −17.9%, `avoidable` −8.9%, all faster;
   - `broad` −4.2%, within noise.

   Against attempt 3, `diamonds` at 1 CPU is 4.3% faster, beyond noise. What the watcher and the
   stash cost at 1 CPU is gone with them. (Attempt 3's comparison with H1 alone showed the guard
   rails' +0.5 to +3.8% on the cheap cases at 1 CPU, the clock reading after a poll's first run; not
   rerun for attempt 4.)
3. **`broad`'s extra CPU is gone, so the prediction that it would stay is disproved** in both
   builds:
   - attempt 4: +1.0% with 9 repeats, +7.8% with 3, both within noise;
   - attempt 3: +0.4%.

   Its cause was H2's rescue task per runner poll. Attempt 3 replaced it with the watcher, and
   attempt 4 needs neither. H1 did not remove it; H1 does not touch runner tasks.
4. **`parallel` does not slow:**
   - against `BASE`: +1.9% at 2 CPUs and −1.0% at 1 CPU;
   - against attempt 3: −1.3% and −1.8%;
   - all within noise.

   Attempt 3's steady +3–4% at 2 CPUs is down to +1.9%, so the watcher's ticks on two busy CPUs may
   have been part of it. The rest is H2's laziness: the writer runs the first 25 µs body itself
   before it can measure that the step is worth spreading.

**Does H1 alleviate H2's drawbacks?** Yes for two of three, and the integration settles the third.

- **Hand-off noise:** gone. At 2 CPUs `diamonds` spans 29.1–45.1 µs here, against 71.5–93.6 µs for
  H2, since the write no longer leaves the writer.
- **+2–4% at 1 CPU:** gone against `BASE`, because H1's savings at 1 CPU exceed the guard rails.
  Neither the rescue task per poll nor the watcher is left to add to them.
- **Extra CPU on `broad`:** gone. It went in attempt 3 through the watcher, and in attempt 4 through
  the rule that makes any rescue unnecessary; not through H1.
- **H2 fixes H1's `diamonds` at 2 CPUs:** −71% against H1 attempt 2.

**What the attempts found:**

1. **H2's rescue task does not fit a writer on `block_on`'s thread.**
   - There every rescue spawn goes through tokio's inject queue and wakes a worker.
   - Merged as it was (attempt 1), `diamonds` got 41% slower at 1 CPU.
   - It also kept H2's 88 µs at 2 CPUs, since a rescue polled mid-body took the held branch and the
     write followed it.
2. **A watcher can rescue at no cost per write** (attempt 3). Its price is a thread, a 1 ms timer
   while bodies hold runs, and 1–2 ms before a body blocked on a held sibling sees it run. The
   maintainer rejected the timer.
3. **Under the rule, nothing needs rescuing** (attempt 4).
   - Removing the rescue costs nothing measured and saves a little:
     - no thread, no timer, no constant of its own;
     - no lock section per body polled with runs held behind it;
     - 0.1–3.1% fewer instructions than attempt 3;
     - `diamonds` 4.3% faster at 1 CPU.
   - What it gives up: a body that blocks holds up the whole step its host keeps until it returns.
     In `BASE` it held up only its runner's share. The proposed §11 text sends long or blocking work
     to `lithia::spawn_blocking` or an async body.
4. **Siblings no longer run in parallel unless measured work or the heavy hint spreads them.**
   - A test that needs two bodies of one step running at once can no longer get it from a second
     worker.
   - Restaging Case N showed this: its two bodies now need runtimes of their own to make progress
     together.
   - A first restaging, which readied the creator by a later write instead, let `m` run twice. That
     is allowed across epochs, and the restaged case now counts `m`'s runs.
5. **The keep-one rule (H1 attempt 2) and keeping a whole step are alternatives.**
   - Keeping a whole step is what `diamonds` needs.
   - Under the rule, keeping a whole step needs no rescue either.

**Verdict: adopt attempt 4** (`081ff87`), in place of attempt 3 and of H1 alone. This is the outcome
for which the maintainer decided the combination goes into rc.2:

- `diamonds` at 2 CPUs −69.5% against `BASE`, beyond noise, and −73.7% in CPU time;
- `deep`, `tree` and `avoidable` keep H1's gains;
- every case is within noise of attempt 3 at 2 CPUs, and `diamonds` is faster at 1 CPU;
- no H2 drawback is left, and no thread or timer is added;
- the gate passes.

For adoption, beyond what `ADOPTION.md` lists for H1 attempt 2:

- **The spec:**
  - the proposed §11 text above;
  - attempt 3's guarantee changes for §11.2, §11.3 and §11.4 step 4, less every line about the
    watcher and the stash;
  - the CHANGELOG row and the PDF.
- **The tests:**
  - the eight blocked-body tests in `edge/runtime.rs`, in place of H1 attempt 2's deadlock tests;
  - Case N as restaged, in `crates/validation` and in the loom models;
  - H1's three loom models, with `a_writer_keeps_both_siblings_beside_a_worker` in place of the
    rescue model.
- **Kept mutations:**
  - F7, and F2 with its updated text;
  - F8 is retired;
  - H1 attempt 2's F6 (keep one run) does not apply.
- **`ADOPTION.md`'s candidate "a fix found by H2"** is settled by the rule rather than by code; no
  `known_bugs.md` entry is needed.
- **Time constants:** `STALL` is gone. The ones the combination still reads are H2's, for measured
  spreading and the heavy hint: `BEAT` (= `SLICE`, 50 µs) and `HEAVY` (20 µs). The writer has none
  of its own.
- **Not tried:** making the writer keep a share when it spreads (it hands every share on now), which
  might take `parallel`'s last +2% back.
