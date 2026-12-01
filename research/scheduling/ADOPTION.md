<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# What the research hands to nightly

When the research concludes, everything marked *adopt* reaches `nightly` in one pull request built
fresh from `nightly`, with full verification (PROTOCOL, phase 5). That pull request is release
candidate **1.0.0-rc.2** (Lily, 2026-11-30). This file lists what it must carry, so nothing is lost
between rounds.

The experiment folders this refers to ("its README", "its folder") are condensed in
[experiments](experiments/README.md); the originals stay in this branch's history at `25fa4ad`.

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

## In place of H1 alone

### `h1h2-combined`: H1 and H2 together (attempt 4)

- **Source:** branch `research/scheduling/h1h2-combined` at 2ccef03, engine and test commit
  081ff87 (attempt 4). It combines H1 attempt 2 (d4c1753) with H2 (68b703c), from `BASE`.
- **Decided** (Lily, 2026-11-30): if H1 alleviates H2's drawbacks, the combination goes into rc.2
  in place of H1 alone. It does:
  - Hand-off noise is gone.
  - H2's +2–4% at 1 CPU is gone.
  - `broad`'s CPU stays at `BASE`'s (+1.0% over 9 repeats, within noise).
  - H2 fixes H1's `diamonds`.
- **Results at 2 CPUs against `BASE`:**
  - `diamonds` 96.7 → 29.5 µs, with CPU time per write −74%;
  - `deep` 151 → 92.5;
  - `tree` 46.4 → 8.5;
  - `avoidable` 64.9 → 20.6.

  All four are beyond noise. `parallel` and `broad` are within noise. At 1 CPU, `tree` is 10.3 → 8.5.
- **Design:**
  - H1 attempt 2's `Writer` runs under tokio's cooperative budget.
  - The writer and tasks keep every run a step readies.
  - Runs are spread by H2's measured work and the per-node heavy hint.
  - There is no watcher, no polling and no rescue (Lily, 2026-11-30).
- **The §11 rule it rests on** (Lily, 2026-11-30): bodies never wait on each other outside the
  graph. Two bodies that coordinate do it through nodes, which lithia orders.
  - A synchronous body may block on something outside the graph that completes without it, such
    as I/O. That delays the runs held behind it until it returns, but never deadlocks.
  - The proposed spec text is in the branch's README, under attempt 4: §11's Bodies bullet becomes
    three. §13's Case N row is unchanged.
- **Tests:**
  - Case N, natively and in loom, is restaged so its bodies wait on gates the test opens, never on
    each other. It still asserts that `m` runs once with its parents settled.
  - The six held-runs deadlock tests are replaced by eight tests of what the rule allows. These
    cover the writer and the runner task, with 1 and 4 workers and under `#[lithia::main]`.
  - F8 is retired; F2 and F7 are still caught.
- **Gate:** `check.py full` passes: 299 tests and 58 loom models both ways. No TLA+ change.
- **What the rule costs:**
  - A body that blocks holds up its whole step until it returns, where `BASE` held only one runner's
    share.
  - Siblings of one step run in parallel only when measured work or the heavy hint spreads them.
- **Time constants that remain:** they decide only where runs go, never correctness.
  - `RUNS` (32) and `SLICE` (50 µs) are `BASE`'s fast-path budget (§11.4 step 4).
  - H2 adds `BEAT` (= `SLICE`), its heartbeat for spreading measured work, and `HEAVY` (20 µs),
    the heavy hint's threshold.
  - Whether to replace them with counts or per-node history is open (Lily's concern: noise and
    inconsistency).

## Pending CI

### H16 `walk-cutoff`: no framing walk below a source whose region is solo

- **Source:** branch `research/scheduling/walk-cutoff` at 1f79d81, engine and TLA+ commit e26de61,
  stacked on H4.
- **What:**
  - **Solo sources.** A source is *solo* when no node below it has two parents or
    `batches = WHOLE`. An outside write to it is not framed: it records a wave on the source. Its
    releases are uncounted: one opens a child's entry only for a change the child has not seen.
    So an equal value stops the walk at the first node, and a framing walk that meets uncounted
    work upgrades it.
  - **C4's original flag was unsound.** "No diamond below" fails because a join with a parent
    outside the region can be reached by a second seed in the same epoch. That is why the region
    must have no join at all.
- **Results:**
  - `avoidable` goes from 152 268 to 13 107 instructions per write against H4, which beats H3's
    `unordered` ceiling.
  - Its time is 21.6 → 3.4 µs at 1 CPU and 92.6 → 29.3 at 2.
  - `deep` is −7.1% in instructions. The other cases are within noise.
  - The cost below an unchanged reader is now constant:

    | below the reader | H4, 1 CPU | H16, 1 CPU |
    |---|---|---|
    | 100 nodes | 21.4 µs | 3.27 µs |
    | 1 000 nodes | 182 µs | 3.26 µs |
    | 10 000 nodes | 2.29 ms | 3.30 µs |

    This was measured by the ignored test `cut_short.rs`.
- **Case N:** frame on link, plus a seed rule, are sound. A link under a source with a wave under
  way, or a seed landing in its region and epoch, frames the wave again from the source. Each rule
  was shown needed by removing it in TLA+ (`MCCutJoin`, `MCCutChild`, `MCCutKeyed`), and the loom
  model `case_n_a_join_created_under_an_unframed_write` fails without the link's re-framing (kept
  mutation W9).
  - Clearing the flag alone (option 3) is unsound.
  - Delaying the new node (option 1) was not built: a `flush` inside the creator's body would return
    before the new node's first run.
- **TLA+:**
  - `CutOff` is a new constant, off in every old model. Eight old models rerun kept their counts.
  - Six new models are recorded; the rest are in CI.
  - TLC found a real race in the design, now fixed in both: a seed upgraded a runnable entry
    that then ran before its children were framed.
- **Gate:** `check.py full` passes, with 289 tests and 55 loom models both ways.
- **Before adoption:**
  - **CI.** Extended run 46546263737 runs the large new models (`MCCutJoinBeside`,
    `MCCutChildBeside`, `MCCutOutside`, `MCCutKeyed`, `MCCutMixed`), `MCDiamond`, `MCSharedTarget`,
    `MCWhole` and the old models not rerun here. It must pass, and its counts must be recorded.
  - **Review the glitch property.** Under `CutOff`, `NoGlitch` is judged by values rather than by
    obligations: a run that publishes its first item for an epoch it still owes is a glitch if a
    child already took that epoch. With `CutOff` off, the old definition is unchanged. To trust the
    new form, check that it catches every glitch mutation in `docs/tla/README.md`, by running it
    beside the old one on the old models.
  - **Spec.** §7.2 and §11.4 steps 2, 4 and 7 need the wording its README's conclusion gives.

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

### A fix found by H2: runs held behind a blocking body (settled by the rule)

- **The bug in `BASE`:** runs a runner task holds wait behind a body that blocks. Siblings that
  meet through `block_in_place` on one worker hang. H2 found it, and H1 attempt 2's tests confirmed
  it on `BASE`.
- **Settled by the §11 rule, not by code** (see `h1h2-combined`): bodies never wait on each other
  outside the graph, so conforming code cannot hit it.
  - The tests that staged it are replaced.
  - No `known_bugs.md` entry is needed.
  - rc.2's spec states the rule.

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

## Measured

On minas-tirith (Ryzen 9 7950X3D, 16 cores, 32 threads, Windows 11; `run_all.py --only baseline,rc2`,
3 interleaved repeats, system allocator; `comparisons/minas-tirith/`), rc.2 (d5f4709) against rc.1:

- Every synchronous case is faster at every core count, and rc.2's times no longer grow with cores:
  deep 2.2–2.7×, diamonds 2–4×, tree 2.8–5.7×, avoidable 18–33×, broad 1.5–1.9×; create 4–12% faster.
- Fan-outs of heavy nodes are slower at 4 to 16 CPUs: 30–300 nodes of 20 000 rounds +4–17%, 64 nodes of
  10 000–20 000 rounds +3–18%, the `parallel` case +15% at 8 CPUs (just beyond noise). The writer runs a
  step's runs itself until it has measured one as heavy or spent its slice. Follow-up: remember a node's
  measured weight across writes.
- A run on N CPUs is pinned to the first N logical processors; Windows numbers a core's two threads next
  to each other, so 2 CPUs are most likely one core's two threads.

`marketing/minas-tirith/` is the comparison set on mimalloc from the same engine. On mimalloc, Dioxus
is level with rc.2 on deep (32.3 against 32.9 µs) and tree, and ahead on diamonds; the system heap had
made rc.2 look ahead. The set reads `lithia-core` 1.0.0-rc.1, the version `research/scheduling/rc2`
declares, so it is not published: the set for `docs/comparative/<machine>` is measured again with
`marketing.py --engine` on the final rc.2 branch once it carries the comparison harness (after #5 or
with it) and the commit-stamp fix.
