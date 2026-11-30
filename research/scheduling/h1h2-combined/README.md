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

## Conclusion

**Against the pre-registered hypothesis** (written for H1 attempt 1; the measured build combines H1
attempt 2, and has attempt 2's watcher in place of H2's rescue task per body):

| prediction | outcome |
|---|---|
| `diamonds` 2 CPUs −55 to −75% | −69.2%, to 30.0 µs, its 1-CPU time; **within noise against `BASE`** by the overlap rule (base's fastest sample 37.2 µs, the combination's slowest 45.3 µs); beyond noise against H1 (−71.4%) and H2 (−62.9%) |
| `diamonds` 1 CPU −3 to −10% | −2.4%, within noise: just short |
| `deep` 2 CPUs −35 to −50%, 1 CPU −3 to +2% | −38.5% beyond noise; −2.4% |
| `tree` 2 CPUs −70 to −85%, 1 CPU −10 to −25% | −81.7% beyond noise; −18.0% |
| `avoidable` 2 CPUs −60 to −80%, 1 CPU −5 to −15% | −69.0% and −9.0%, both beyond noise |
| `broad` ±10% at 2 CPUs, −2 to +5% at 1 CPU | −1.1% and +2.4% |
| `parallel` within noise, −3 to +5% | +3.2% at 2 CPUs and +0.8% at 1 CPU, within noise |
| against H1: `diamonds` 2 CPUs −55 to −75%, the rest within noise | −71.4% beyond noise; `tree` 2 CPUs +2.9% beyond noise (8.3 → 8.5 µs), the rest within noise |
| against H2: 2 CPUs `deep` −35 to −50%, `tree` −70 to −85%, `avoidable` −60 to −80%, `diamonds` −50 to −70%; 1 CPU `diamonds` −5 to −10%, `tree` −15 to −25% | −44.7%, −83.6%, −74.6%, −62.9%, all beyond noise; −6.1%, −17.3% |
| CPU at 2 CPUs: `diamonds` −55 to −75%, `parallel` ±10%, `broad` +5 to +20% | −72.5% beyond noise; +1.3%; `broad` **+0.4%: missed** |
| instructions within ±3% of H2's counts | missed: 4.5–8% below them on `deep`, `broad`, `diamonds` and `tree` (H1 attempt 2's writer reads no clock, so it keeps chains under valgrind too) |

The four questions:

1. **`diamonds` at 2 CPUs is fixed.** 109 µs at `BASE` (97.7 in this run) and 105 µs on H1 become
   30.0 µs, the case's 1-CPU time, and its CPU time falls by 72.5%, beyond noise: one thread does
   the whole write. By the letter of the disproof rule the comparison with `BASE` alone is within
   noise, through one fast base sample (a write whose worker shared the writer's CPU) and one slow
   sample of the combination; against both parents the ranges are well apart, and both
   exploratory runs of the watcher agree (−72%, −72%).
2. **H2's +2–4% at 1 CPU is gone** against `BASE`: `diamonds` −2.4%, `deep` −2.4%, `tree` −18%,
   `avoidable` −9%, all faster, and `broad` +2.4% within noise. The second half of the prediction,
   that `broad` would stay slower than H1, is disproved the favourable way: +0.2% against H1. What
   is left of the guard rails shows only against H1 alone, +0.5 to +3.8% on the cheap cases at 1 CPU
   and +2.9% on `tree` at 2 CPUs, the clock reading after a poll's first run.
3. **`broad`'s extra CPU is gone** (+0.4% against `BASE`, where H2 alone had +16%), so the prediction
   that it would stay is disproved. But H1 did not remove it: the watcher did. It replaces H2's
   rescue task per poll, the cause H2 found, as Design step 5 aimed. H1 does not touch runner
   tasks, where that cause lies; attempt 1, which kept H2's rescue tasks, only added the writer's.
4. **`parallel` does not slow beyond noise:** +3.2% and +0.8% against `BASE`, +3.7% and +0.6%
   against H1, −1.3% and +1.0% against H2. But it is slower at 2 CPUs in every run against `BASE`
   or H1 in attempts 2 and 3 (+6.0%, +3.2%, +3.2%, +3.7%): the writer runs the first 25 µs body itself before it can
   measure that the step is worth spreading, H2's laziness, plus the watcher's ticks on two busy
   CPUs. Within the 5% the rule allows.

**Does H1 alleviate H2's drawbacks?** Yes for two of three, and the integration settles the third.

- *Noise from hand-offs:* gone. `diamonds` at 2 CPUs spans 29.8–45.3 µs here against 71.5–93.6 µs
  for H2, since the write no longer leaves the writer.
- *+2–4% at 1 CPU:* gone against `BASE`, because H1's savings at 1 CPU exceed the guard rails, and
  the watcher removed the rescue task per poll that was part of them.
- *Extra CPU on `broad`:* gone, by the watcher, not by H1.
- And H2 fixes H1's `diamonds` at 2 CPUs (−71% against H1 attempt 2); at 1 CPU it is 2.6% faster
  than H1 attempt 2, within noise, part of the gain its keep-one rule gave up.

**What the attempts found:**

1. **H2's rescue task does not fit a writer on `block_on`'s thread.** There every rescue spawn goes
   through tokio's inject queue and wakes a worker. Merged as it was (attempt 1), `diamonds` got
   41% slower at 1 CPU and kept H2's 88 µs at 2 CPUs, since a rescue polled mid-body took the held
   branch and the write followed it. The combination needs a rescue that costs nothing until a body
   has actually stalled.
2. **The stash watcher is that rescue,** and it is better for tasks too: no task per poll, any width
   and worker count, and bodies that block without `block_in_place`. It also fixes the base's own
   case from `ADOPTION.md`, three siblings a runner task holds on one worker (a new test that fails
   without it). Its costs: a thread, waking 1 000 times a second while bodies hold runs, and 1–2 ms
   before a body blocked on a held sibling sees it run.
3. **The keep-one rule and the watcher are alternatives.** H1 attempt 2 keeps one run so that
   nothing waits behind a writer's body; the combination keeps a whole step and lets the watcher hand
   on what waits. Keeping a whole step is what `diamonds` needs; H1 attempt 2's five sibling tests
   pass either way.

**Verdict: adopt**, attempt 3, in place of H1 alone, as the maintainer decided for this outcome:
`diamonds` at 2 CPUs −71% against H1 attempt 2 and −72.5% in CPU time against `BASE`, every
other case within noise of H1 attempt 2 but `tree` at 2 CPUs (+2.9%, 0.2 µs), no H2 drawback left,
and the gate passes. For adoption, beyond what `ADOPTION.md` lists for H1 attempt 2:

- The spec text for the combined rule (Guarantees, attempt 3), the CHANGELOG row and the PDF.
- The watcher is a new lithia thread and a new mechanism: review its arming argument (the code's
  comment), and consider a loom model of arming and stopping with an explicit look in place of the
  clock; today loom models a rescue task per filling instead.
- `STALL` (1 ms) is a time constant, of the kind the maintainer asked H1 to avoid for the writer's
  budget. It bounds how long a blocked body waits for its sibling, not how long a write runs; H2's
  `BEAT` (50 µs) and `HEAVY` (20 µs) are the others the combination reads.
- H1 attempt 2's F6 (keep one run) does not apply; F7 and F8 are kept.
- Not tried: making the writer keep a share when it spreads (it hands every share on now), which
  might take `parallel`'s +3% back.
