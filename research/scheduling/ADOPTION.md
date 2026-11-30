<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# What the research hands to nightly

When the research concludes, everything marked *adopt* reaches `nightly` in one pull request built
fresh from `nightly`, with full verification (PROTOCOL, phase 5). That pull request is release
candidate **1.0.0-rc.2** (Lily, 2026-11-30). This file lists what it must carry, so nothing is lost
between rounds.

## Adopted

### H1 `writer-runs`: `flush` runs what its write readies

- **Source:** branch `research/scheduling/writer-runs` at 5f9dea5. Attempt 2 is the one to adopt:
  engine commit d4c1753, on top of attempt 1's 3080d75.
- **What:** `flush` awaits a `Writer` future that runs, on its own thread, the synchronous runs its
  write readies.
  - Each run spends one unit of tokio's cooperative budget. When the budget runs out, the writer
    yields and keeps its runs across the yield. If the future is dropped, each remaining run gets
    its own task.
  - The writer keeps only one run at a time; the others a step readies go to runner tasks as
    before.
  - At 2 CPUs: `deep` 179 → 92 µs, `tree` 57 → 8.3 µs, `avoidable` 87 → 20 µs. `parallel` is
    unchanged. `diamonds` at 1 CPU is back at `BASE`, about 9% slower than attempt 1.
- **The bound on the writer's time is resolved** (Lily, 2026-11-30: no time guesses). Attempt 2
  has no clock, no constant and no option:
  - `WAIT`, the 32-run cap and the 50 µs heavy window are gone.
  - `block_on` (tokio 1.54.1) gives the same budget of 128 a worker gives a task. A yield there
    only refills it, since nothing else runs on that thread.
- **The writer's held-runs deadlock is fixed.** Attempt 1 hung when two siblings met through
  `block_in_place` on one worker; attempt 2 keeps one run, and its new tests fail again without
  that. Kept mutations F6 and F7 come with it.
- **Settle before adoption** (raised by Lily, 2026-11-30):
  - A synchronous body that waits for its flushing task's own concurrent branch
    (`join!(flush(), open_gate())`) blocks the writer. This cannot be prevented in Rust. It already
    deadlocks on a current-thread runtime today. The §11 rule decided under `h1h2-combined` covers
    it: a body never waits on other bodies or tasks it shares the graph with; coordination goes
    through nodes.
  - Task identity. A body is not a task. `tokio::task::id()` in a body is already whichever task
    hosts it. Under `block_on`, as with `#[lithia::main]`, there is none, so it panics. A body also
    sees the writer's `task_local!` values. §11 says a body must not rely on either.
- **The pull request carries:**
  - spec §11, §11.2, §11.3 and §11.4 step 4;
  - a CHANGELOG row and the PDF;
  - the three loom models in `tests/loom/writer.rs`, `ModelScope::flush_batch`, and the edge tests
    in `edge/runtime.rs`, the deadlock tests included;
  - kept mutations F6 and F7, and F5's updated text.
  - No TLA+ change: `Scheduling.tla` models runs per node, not the thread that hosts them.

### H4 `empty-bookkeeping`: skip bookkeeping on empty collections

- **Source:** branch `research/scheduling/empty-bookkeeping` at fb7623f, engine commit e756ba1.
- **What:** eleven guards (G1–G11 in its README). About 1 900–2 000 fewer instructions per run,
  about 22% on `deep`, `broad`, `diamonds` and `tree`.
- **Change before adoption, so the pitfalls are caught** (Lily, 2026-11-30: they must be caught
  by tests):
  - G11's `allocates_nothing` should destructure `Work` exhaustively, with no `..`, and test
    `closes`. Then a field added later is a compile error, not a silent leak through
    `mem::forget`.
  - G6: assigning a new list over `Tokens`'s field would leak the old one, since `ManuallyDrop`
    does not drop on overwrite. The list should sit in a small wrapper that offers only `take`,
    `swap` and reads, so an overwrite cannot be written.
  - Unit tests that fill `Tokens` and `Work` with counted references, inline and spilled, closed,
    appended and dropped, then drain them and check that every count returns. Miri's leak check
    covers the same paths in the extended run.
- **The pull request carries:**
  - No spec or CHANGELOG change, since behaviour does not change.
  - `.cargo/mutants.toml` exclusions for each guard's early return, which is an equivalent mutant.

### H5 `run-sections`: a run that ends at its first poll ends in one lock section

- **Source:** branch `research/scheduling/run-sections` at e633071, engine and TLA+ commit 88b05b8,
  stacked on H4.
- **What:** `end_first_poll` does in one section what `after_poll`'s two and `finalize`'s one did,
  with one `Work`. Every other case takes the old path. About 700 fewer instructions per run in
  every case; H4 and H5 together save 28–32% against `BASE` on `deep`, `broad`, `diamonds` and
  `tree`.
- **Decided** (Lily, 2026-11-30):
  - **D1.** A run now ends before the drain that releases its children, so another thread can
    see its node idle while that release is on its way. Accepted. The spec states it; check it
    against §7.3 and §11.4 step 6.
  - **D2. Required upon adoption:** a TLA+ model that leaves an entry waiting on a synchronous run
    that ends at its first poll, so that removing the end's follow-up run fails it. Today no model
    does, and that mutation survives. Add a kept mutation for it too.
  - **D3.** The `…End` models replace the originals rather than double CI, since the engine
    always takes the merged end where it applies. Coverage must not shrink:
    - **Every model gets a twin.** Today 13 have one, identical but for `OneEnd`, checked by
      diffing the configurations. The other 8 scheduling models have none yet: `MCBlock`,
      `MCCreate`, `MCCreateRun`, `MCDispose`, `MCKeyedRerun`, `MCRecover`, `MCReflow` and
      `MCResilience`.
    - **Every TLA+ mutation in `docs/tla/README.md`** that a replaced model caught must still fail
      some model with `OneEnd = TRUE`.
    - **Counts** are recorded for every twin, including `MCDiamondEnd`, `MCSharedTargetEnd` and
      `MCWholeEnd` from CI.
    - **Only then** are the originals removed.
  - **D4.** H6 and H7 change the same functions (`after_poll`, `finalize`, `poll_run`). Their
    results are to be combined with H5, conflicts resolved.
- **The pull request carries:** `Scheduling.tla` with `OneEnd` and `T_End`, the twins, and a
  CHANGELOG row for the new model step.

### H6 `fewer-atomics`: fewer reference-count changes and locked instructions

- **Source:** branch `research/scheduling/fewer-atomics`, results at ef7050e, engine commit
  89e131a, stacked on H4.
- **What:** nine sites (A1–A9 in its README) drop `Arc`/`Weak` clones and atomic swaps where a
  borrow outlives the use. Each site has a written argument.
  - Locked instructions per run on `deep`: 87 → 64.
  - Instructions: −1 to −6% against H4.
  - Median times at 1 CPU: 0.85–0.90 against H4, but only `tree` is beyond noise.
  - H4 and H6 together give 0.70–0.72 against `BASE` on `deep`, `broad` and `diamonds`, beyond
    noise.
- **Points for a reviewer:**
  - the one `Frame` per future;
  - epochs no longer held by releases;
  - the run's stamp read instead of swapped.
- **Combine with H5** (D4): the textual conflicts are in `poll_run`, `context.rs` and on `PENDING`
  in `finalize`. Its README says how to resolve each. H8 likely touches the same clones in
  `settle` and `Release`.
- **Tools:** its folder keeps `locked.py`, which counts locked instructions per iteration, and
  `measure.py`.

### H7 `run-reuse`: no allocation per synchronous run

- **Source:** branch `research/scheduling/run-reuse` at 21ded03, engine commit 632f26b (attempt
  2), stacked on H4.
- **What:**
  - An ended run's control is passed along the fast path's loop to the next run.
  - The spawns list is a `SmallVec` with room for one.
  - Allocations per chain run drop from 3.2 to 0.3, and per fan-out child from 2.5 to 0.5.
  - Instructions fall 1–9% against H4. Medians fall 4–7% at 1 CPU, within noise.
  - H4 and H7 together are 0.80–0.83 against `BASE` at 1 CPU on `diamonds` and `tree`, beyond
    noise.
- **Guarantee checked:** a superseded run's control does reach its successor, and only the reset
  of its cancel flag keeps that flag away (§7.3 item 4). Removing the reset fails
  `the_run_after_a_superseded_one_publishes`; make it a kept mutation.
- **Combine with H5** (D4). Its README has notes for the combination, mostly renames in `poll_run`.

## How the adopted changes fit together

A textual check (2026-11-30): each engine diff was applied three-way onto H4+H5 and onto H4+H6.

| onto | H1 | H2 | H6 | H8 |
|---|---|---|---|---|
| H4+H5 | clean | clean | `context.rs` 1 hunk, `run/future.rs` 3 hunks | clean |
| H4+H6 | `exec/fast_path.rs` 1 hunk | `exec/fast_path.rs` 2 hunks | — | `protocol/propagate.rs` 10 hunks |

- **H5 and H6** conflict only in names: H6's one `Frame` per future and destructured fields, against
  H5's `end_poll` and `take_recorded`. Both sides are kept. `discard_batch` and `take_recorded`
  can coexist.
- **H6 and H5 (semantic):** H6 reads the run's stamp instead of swapping it out. That still holds
  with H5's merged end:
  - the stamp is written only while the run's own task polls (`note_stamp`, from publishing the
    node's own item);
  - `begin_poll` resets it before every poll;
  - nothing reads it after a run ends.

  It holds for H7's reuse of a run's control too, as long as `begin_poll` stays the first thing a
  poll does.
- **H8 and H6** both rewrite how releases hold references in `propagate.rs`. If H8 is adopted, it is
  rebuilt on H6 rather than merged.
- **H7** (checked the same way):
  - Against H4+H5: 2 hunks in `run/future.rs`.
  - Against H4+H1 attempt 2: 1 hunk in `exec/fast_path.rs`.
  - Against H4+H6: 15 hunks in `run/future.rs`, 3 in `graph/node.rs` and 1 in `exec/fast_path.rs`.
    Both restructure the run future, so H7 is best rebuilt on H6 rather than merged.
- **A clean textual merge proves no semantic fit.** Before rc.2, the adopted changes are combined
  in one experiment from `BASE`, which passes `check.py full` and TLA+ and is measured as one.

## Pending

### `h1h2-combined`: H1 and H2 together, in place of H1 alone

- **Source:** branch `research/scheduling/h1h2-combined` at 5401048, engine commit 15d14a7
  (attempt 3). It combines H1 attempt 2 (d4c1753) with H2 (68b703c).
- **Decided** (Lily, 2026-11-30): if H1 alleviates H2's drawbacks, the combination goes into rc.2
  in place of H1 alone. **It does:**
  - Hand-off noise is gone: `diamonds` at 2 CPUs ranges 30–45 µs, against H2's 72–94.
  - The +2–4% at 1 CPU is gone.
  - `broad`'s extra CPU is gone, through the watcher below.
  - H2 fixes H1's `diamonds`: 98 → 30 µs at 2 CPUs (105 → 30 against H1 alone, beyond noise), and
    CPU time per write 113 → 31 µs.
- **What changes against H1 attempt 2:**
  - The writer keeps every run a step readies, as H2's tasks do, instead of one.
  - H2's rescue task per body gives way to one watcher thread, `lithia-stash-watch`. While bodies
    hold runs, it wakes every 1 ms (`STALL`) and hands runs held behind a body for 1–2 ms to a
    runner task. That fixes the held-runs deadlock for any number of siblings and workers,
    `BASE`'s runner-task version included. Its three-sibling test is the committed reproduction
    the candidate below asks for.
- **Decided** (Lily, 2026-11-30): no watcher, no polling, no timer. Instead, a rule in spec §11:
  **bodies never wait on each other outside the graph.** If two bodies must coordinate, they do it
  through nodes, which lithia orders. A synchronous body may still block on something outside the
  graph, such as I/O; that only delays the runs held behind it. Conforming code then cannot
  deadlock on held runs, and nothing needs rescuing.
  - Attempt 4, on the same branch, removes the watcher and the rescue.
  - It restages Case N and the deadlock tests so bodies wait on the test, not on each other.
  - It checks that attempt 3's gains hold without a thread.
- **Gate:** `check.py full` passes: 297 tests and 58 loom models both ways. No TLA+ change. The
  watcher's arming logic is argued in a comment; the loom models keep a rescue task per stash.
- **Kept mutations:** F7 and F8 (the watcher never armed) are caught. F2 is updated.
- `parallel` at 2 CPUs is +3–4%, within noise, in every run. `tree` at 2 CPUs is 8.3 → 8.5 µs
  against H1 alone, beyond noise.

## Candidates

### H8 `settle-loop`: a direct loop below an unchanged release

- **Source:** branch `research/scheduling/settle-loop` at e9ebfca, engine commit d6eb10b
  (attempt 4), stacked on H4.
- **What:** nodes below a release that changed nothing are settled in a direct loop.
  - On `avoidable`: 8.9% fewer instructions per write than H4 (136 per settled node), and 1 CPU
    times of 21.7 → 19.1 µs. Every other case is unchanged.
  - The hypothesis as stated (−35–50%) is disproved. The agent's verdict is adopt, for the small
    gain.
- **To weigh:**
  - The gain depends on `#[inline(always)]` on `release_child` and `#[inline(never)]` on
    `settle_below`, which a compiler change could undo.
  - H6 likely touches the same reference-count changes in `settle` and `Release`.
  - Decide whether a gain on writes cut short by `equals` is worth that fragility.

### A fix found by H2: runs held behind a blocking body

- **Source:** branch `research/scheduling/lazy-parallel`, commit a756fc1, attempt 2 in its README:
  the stash and the rescue task.
- **The bug, in the engine as it is:** a runner task polls the runs it holds one after another. When
  a step readies more runs than there are workers, two siblings can share one runner. If the first
  blocks through `block_in_place` waiting for the second, tokio hands its own queues to another
  thread, but not the runner's, so both wait for good. Case N does this. A scratch copy of it with
  `worker_threads = 1` timed out on `BASE`; the copy was not committed.
- **Confirmed** by H1 attempt 2's tests: two siblings meeting through `block_in_place` on one
  worker hang on `BASE`. Attempt 2 keeps the writer out of it. Runner tasks still hold a share
  privately, so more siblings than workers that meet still hang.
- **Before rc.2:**
  - Reproduce it with a committed test that fails on `nightly`: three siblings on one worker, since
    attempt 2 no longer reaches the two-sibling case. List it in `docs/known_bugs.md`.
  - Fix it on its own, ahead of H2.
  - Any change that keeps runs privately must handle it too: H1's writer, and H2.

## Findings that shape later work

- **H2 `lazy-parallel`** (inconclusive):
  - `diamonds` at 2 CPUs fell 20% in time, within noise, and 21.5% in CPU time, beyond it.
  - Cheap cases cost 2–4% more at 1 CPU.
  - Two heavy siblings ran one after the other until a per-node "heavy" hint was added.
  - To be measured again together with H1, whose hand-offs make most of the noise.

- **H3 `floor`** (measurement only, nothing to adopt):
  - Combining H5–H7 is worth it: the floor is 0.23 µs per node.
  - H11 stays later. A cut-off before the framing walk (C4) is the cheaper option to weigh first.

## Also in rc.2

- Spec §15 says 10 allocations per run; `docs/BENCHMARKS.md` says 3.2. Bring §15 up to date with
  whatever the adopted changes measure.
