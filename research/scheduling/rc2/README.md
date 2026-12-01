<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc2: the adopted engine changes, combined

Release candidate **1.0.0-rc.2**'s engine: every engine change [`ADOPTION.md`](../ADOPTION.md) adopts,
combined on branch `research/scheduling/rc2` from `BASE` (`876162faeaea`), verified as one and
measured as one. `BASE`'s engine is rc.1's, so `BASE` against this branch is rc.1 against rc.2.

- **In:** H4 `empty-bookkeeping` and its hardening, H5 `run-sections`, H6 `fewer-atomics`, H7
  `run-reuse` (attempt 2), `h1h2-combined` (attempt 4) and H16 `walk-cutoff`.
- **Not in:** H8 `settle-loop` (a candidate) and every research-only build.
- **Left to other agents:** `docs/tla` (the TLA+ models combined on their own branch), the spec,
  the CHANGELOG and the docs.
- [`change.diff`](change.diff) is `git diff 876162faeaea -- crates/ .github/scripts/mutations.py
  .cargo/`.

## Combines

Each step is one commit, taken with `git diff <from> <to> -- crates/ …` and `git apply -3`, and
`check.py` (quick) passed before each commit.

| step | commit | source | conflicts |
|---|---|---|---|
| 1. H4 | `b6521c0` | `876162f..e756ba1` | none |
| 2. H4's hardening | `a7f75dc` | new | — |
| 3. H5 | `16a0166` | `e756ba1..88b05b8`, crates only | none |
| 4. H6 | `0305734` | `e756ba1..89e131a` | `context.rs` 1 hunk, `run/future.rs` 3 hunks |
| 5. H7 | `ddf7867` | `e756ba1..632f26b`, rebuilt on H6 | `run/future.rs` 15, `graph/node.rs` 3, `exec/fast_path.rs` 1, `protocol/work.rs` 1 |
| 6. `h1h2-combined` | `db172d7` | `876162f..081ff87`, crates and `mutations.py` | `exec/fast_path.rs` 3 hunks |
| 7. H16 | `add53ac` | `e756ba1..e26de61`, crates (no `docs/tla`) and `mutations.py` | `propagate.rs` 3, `deliver.rs` 1, `work.rs` 1, `mutations.py` 1 |
| 8. `settled` keeps rc.1's promise | `441428b` | new (the maintainer's decision) | — |
| 9. H16's rules tied to tests | `3d6dda5` | new | — |

### 1. H4 `empty-bookkeeping`

Applied cleanly onto `BASE`; the tree's crates equal `e756ba1`'s.

### 2. H4's hardening (the maintainer's conditions)

- **G11.** `Work::allocates_nothing` destructures `Work` with no `..`, so a part added later does not
  compile until it is weighed there, and it tests `closes` (`Tokens::owns_nothing`). `is_drained`
  destructures it the same way. Step 5 showed what this is for: H7 makes `spawns` a
  `SmallVec<[NodeRef; 1]>`, whose inline run a capacity test would have let `mem::forget` leak; the
  destructure put it in front of me, and the test is now "empty and not spilled".
- **G6.** `Tokens`'s list is a `Held` in a module of its own (`graph/epoch.rs`), whose field nothing
  outside can reach. It offers `take`, `swap`, reads (`list`, `owns_nothing`) and the two ways to add
  (`add`, `append`), none of which hands out the list mutably, so no assignment over the
  `ManuallyDrop` can be written. Closing a taken list is the free function `close_list`.
- **Unit tests** (`graph/epoch.rs`, `protocol/work.rs`) fill `Tokens` and `Work` with counted
  references (epochs with open tokens, run controls, a source node, its weak references), inline and
  spilled; close, append, drain, drop unclosed (a debug build reports it and lets go of the epochs)
  and drop while unwinding; then check every strong and weak count and every epoch's open tokens.
  A third test checks that a step that held anything in any part, or one inline token or run, is
  never "allocates nothing".
- **Kept mutations** B1 (the forget ignoring inline tokens) and B2 (an inline list left undropped),
  both caught by those tests (suite `lib`).
- **`.cargo/mutants.toml`**: the three `record.tokens > 0` guards' `>=` mutants, equivalent because
  `Tokens::add` returns at a count of 0. G6's and G11's own mutants are killed by the new tests, so
  they need no exclusion; the other guards (`if x.is_empty() { return }`) produce no mutant.

### 3. H5 `run-sections`

Applied cleanly. Two additions:

- **D2's engine half.** No test reached `end_first_poll`'s follow-up run: with it removed the whole
  workspace passed. `a_reflow_waiting_on_a_synchronous_run_runs_once_that_run_ends`
  (`edge/propagation.rs`) blocks a synchronous run in its first poll, reflows the node from a plain
  thread (delivered before `join` returns, so the entry waits on the run, §7.3, §11.4 step 3), and
  releases it. Removing the follow-up leaves the reflow unrun; that is kept mutation **W10**.
- **Mutants:** `end_first_poll` declining always (`None`, the guard `false`) or for every run that
  published an item (its last `&&` as `||`) only sends runs down the old path; excluded with that
  reason.

### 4. H6 `fewer-atomics`

The conflicts were in names, resolved as its README says:

- `context.rs`: H5's `take_recorded` stays; H6's `discard_batch` goes, and its use becomes
  `drop(frame.take_recorded())`.
- `run/future.rs` `poll_run`: H6's bindings (one `Frame` per future, `node`/`typed` from the lent or
  upgraded reference, the stamp loaded) with H5's `end_poll`, fed through `take_recorded`.
- `end_first_poll` takes A8's `PENDING` test, as `finalize` does: under the same lock only a run
  start sets it, and `commit` cleared it unless the run published nothing.
- H4's unit test builds H6's `Release` (node by id, held in `hold`; epoch by id).

### 5. H7 `run-reuse`, rebuilt on H6

`git apply -3` left 20 conflicting hunks; `run/future.rs` and the three others were reset to step 4
and H7's three parts redone on H6's run future:

- **R, the reused control.** H6's future owns its one `Frame`, whose target holds the control. It
  is now `Option<Frame>`: `ended_control` takes the frame of a run that is done (`Frame::into_run`),
  resets the control under `Arc::get_mut` and hands it out, or drops it there. A future without its
  frame has ended, which `poll_run` and `Drop` test. `RunControl::for_run` and `renew` take H6's
  moved `Weak` (A1), so a reused control holds the queue's reference exactly as a new one would;
  `renew` assigns it (one weak decrement either way). `run_here` keeps H6's lent strong reference
  and moved weak and takes H7's `kept`; `Open::run` passes the control along its loop, and a run
  task's poll hands its ended control to the loop it opens.
- **S, spawns inline:** as H7, with H4's `allocates_nothing` changed as above.
- **V, value in place:** as H7 (`commit`, `replace`, `with_arc`, `replace_unique`, `publish`).
- **Kept mutation C1:** without the reset of a reused control's cancel flag,
  `the_run_after_a_superseded_one_publishes` fails (spec §7.3 item 4).
- **Mutants:** `reset` returning `false` and `ended_control` returning `None` only give every run a
  new control; excluded.

### 6. `h1h2-combined`, attempt 4

Three hunks in `exec/fast_path.rs`:

- `Open::run(cx, queue, kept)` calls `run_as(cx, queue, Host::Task, kept)`; the writer's
  `run_writer` calls it with `None`. **H7's reuse works in the writer's loop too:** `run_as` is the
  one loop both hosts run, and it passes each ended run's control to the next. The control is
  dropped when `run_as` returns, at a hand-on, a yield or the end, while the fast path is open, so
  none outlives the poll that ran it, as in H7. It is not kept in the `Writer` across a yield:
  that would keep a node's `Weak` and a scope past the poll, which H7 ruled out.
- `run_here` gets H6's lent reference and moved `Weak` and H7's `kept`.
- `hand_on(node, weak, shares)` pushes the queue's `weak` as it is (H6's A9), and the writer's
  `hold(node, weak, held)` does too, by the same argument (`weak` is `node`'s own).

### 7. H16 `walk-cutoff`

Its `docs/tla` part is left out. Beyond names, it meets H6 in substance (see Semantic checks):

- `Release::uncounted` replaces H16's `counted: bool`: `None` for a counted release, which names its
  epoch by id (H6's A5), and the epoch itself for an uncounted one, which may open entries.
  `Carry` borrows it (`uncounted: Option<&Arc<Epoch>>`) in place of `counted`.
- `release_children` takes the parent by id (A6), returns whether it queued the child (A4), and has
  H16's match over counted and uncounted releases and its test that the entry is not runnable yet.
- `reframe` and the seed re-framing in `deliver_framed` name the root by id; their callers hold it
  until the step is drained.
- Kept mutation W9 and W3's new text come from H16's `mutations.py`.

### 8. `settled` keeps rc.1's promise

`lithia::test::settled(&n)` waits for a write delivered before or by the call that can reach `n`,
as rc.1's framing walk made it (the decision, after step 7 had narrowed it; see below).

- **The wave check.** `settled`'s quiet test, and the loom models' `model::quiet`, are also false
  while the chain root of any node they check holds a wave whose epoch is under way
  (`graph::header::wave_under_way`). Only unframed writes leave waves, and only a solo region's
  nodes have a chain root that can hold one, so a framed write is seen through entries as before.
- **H5's merged end opens no gap.** A run that ends at its first poll hands its tokens back from
  `end_first_poll`, and they close only after the drain that opens its child's entry (spec §11.4
  step 6). So the wave's epoch keeps a token open from the write's delivery until the last release
  it causes has landed, and while a node is idle with its release still on its way the wave is
  under way. The loom model below explores exactly that, with the fast path and without.
- **A wave taken to be framed again stays listed.** H16 took a wave out of its root's list when a
  link or a seed framed it again. Between that and the framing walk's reaching a node below, the
  node looked quiet while the write was still on its way. The wave now stays, marked `reframed`,
  until its epoch settles; `take_waves` still hands each wave out once, so the protocol is
  unchanged (the TLA+ model's "taken out of the list" and a marked wave are the same to every
  step), and the list is pruned at the root's next write or link as before.
- **Tests.**
  - H1's `a_flush_yields_once_its_budget_is_spent_and_keeps_its_runs` waits with `settled(&tail)`
    again; it failed without the fix (step 7's first check).
  - `settled_waits_for_an_unframed_write_still_above_the_node` (`edge/propagation.rs`, current
    thread, no sleeps): `settled` on a node three levels below a solo source, for a write pending
    in the test's batch and for one a plain thread delivered before the call. Without the wave
    check `settled` returns at once (kept mutation **W11**).
  - Loom `a_node_an_unframed_write_has_yet_to_reach_is_not_quiet` (`loom/cases.rs`): a solo chain
    `s → a → b → c`, a run on `s` that links a node under `a`, and the model thread looping on
    `quiet(&c)` while the worker runs; whenever `c` is quiet it must read the write. With the wave
    taken out of the list (kept mutation **W12**) loom finds the window; with the fix it passes
    with the fast path and without.

### 9. H16's rules tied to tests

The kept mutations H16's README asked for beyond W9, each caught:

- **W13**, the upgrade: framing that meets an entry an uncounted release opened stops there; caught
  by `case_n_a_join_created_under_an_unframed_write` (loom).
- **W14**, the counted link: a link counts a new node against a parent's uncounted entry, which no
  counted release meets; caught by the same model.
- **W15**, the resilience opening: an uncounted release that carries no change opens no entry at a
  child under `resilience = PARTIAL` or `NONE`; caught by
  `a_node_failing_through_its_parent_again_stays_failed`.

### Kept mutations whose text had gone stale

`mutations.py` refuses a mutation whose text is not found exactly once. Three had drifted, none
through a change of meaning: W1 and W7 named `frame_level`'s lines, which H6's `frame_child`
reindented (H6's experiment never updated them), and F4 named `Tokens::close`'s line, which step 2
moved into `close_list`. Their texts follow the code again (steps 6 and 7 commit them).

## Semantic checks

- **H6's read of the stamp, with H5 and H7** (A7). The run's stamp is written only by its own
  task's publish (`note_stamp`), `begin_poll` resets it before every body poll and stays the first
  thing a poll does, and nothing reads it once the run has ended, merged end included. H7's `reset`
  clears it as well, so a reused control starts at `NONE` either way.
- **H5's merged end and H7's reuse.** `end_first_poll` takes the run slot and drops it, with its
  clone of the control, inside its section, so by the time `ended_control` runs the future holds the
  only reference and `Arc::get_mut` succeeds; C1 being caught on the combined build shows reuse
  happens (the superseded run's control does reach its successor).
- **H5's merged end and H6's A6.** A release `end_first_poll` gathers (`Release::unaddressed`)
  names its node by id; `poll_run` holds the node, lent or upgraded, across `end_poll`, whose drain
  carries the release out.
- **H6's A1 under the writer.** The writer's fast path is open when it polls a run, so `poll_with`
  sees `open` as `None` and its `debug_assert` holds; the writer closes the thread's tokens when it
  drops its `Open`, after `run_as` has dropped every node reference.
- **H6's A5 against H16's uncounted releases.** A5 drops a release's `Arc<Epoch>` because "the
  entries the release reaches hold it". An uncounted release opens entries on children that have
  none (`open_unframed`), which needs the epoch: with A5 as it was the combination would not compile,
  and an id would not do. So counted releases stay by id and uncounted ones hold the epoch. Only
  uncounted releases from `settle` and `Release::unaddressed` clone it; a write's own release
  borrows the delivery's.
- **H6's A3/A4 and H16's upgrade.** Framing that meets an uncounted entry upgrades it in
  `open_entry`, which returns the children to frame on; H6's `frame_child` pushes them on its stack
  as before. A child an uncounted release decides is queued through A4's return value.
- **H16 under `h1h2-combined`.** The writer delivers through `deliver_outside`, so a flush's own
  write to a solo source goes unframed (`Framing::CutOff`), and the runs its uncounted releases ready
  go to the writer's fast path like any others.
- **H5's merged end and H16 (for the TLA+ combination).** With both, a node whose run ended at its
  first poll can be idle while its uncounted release is still on its way to a child that has no
  entry yet. The epoch stays open through it (the child's entry opens before the parent's tokens
  close, §11.4 step 6), so `flush` is right; whether every protocol property holds with `OneEnd` and
  `CutOff` both on is for the TLA+ combination to check, in a model with both.

## Results

All on `claude-cloud` (2 vCPUs shared with two other agents, every measurement under the CPU
lock), the system allocator. `BASE` is rc.1's engine; the branch is `add53ac`.

### Instructions per iteration, step by step

Callgrind at 1 CPU, (110 − 10 fixed iterations) / 100, every thread: `instructions.py` with the hub's
`BASE` file. Steps 5 and 6 ran with `--no-write` and their printed tables are kept as
[`claude-cloud-step5.json`](instructions/claude-cloud-step5.json) and
[`claude-cloud-step6.json`](instructions/claude-cloud-step6.json). Step 7's run is the final one,
which wrote [`claude-cloud.json`](instructions/claude-cloud.json); its table is also
[`claude-cloud-step7.json`](instructions/claude-cloud-step7.json). `BASE` is shown from step 5's run;
it moves by up to 0.6% between runs (`broad`, `tree`).

| case | `BASE` | after step 5 (H4–H7) | after step 6 (+ `h1h2-combined`) | after step 7 (+ H16) |
|---|---:|---:|---:|---:|
| `deep` | 802 459 | 498 859 (−37.8%) | 456 221 (−43.2%) | 419 212 (−47.8%) |
| `broad` | 9 545 382 | 6 793 274 (−28.8%) | 4 427 189 (−53.7%) | 4 106 295 (−56.8%) |
| `diamonds` | 258 890 | 171 990 (−33.6%) | 152 836 (−40.9%) | 152 958 (−41.0%) |
| `tree` | 74 671 | 49 468 (−33.8%) | 44 116 (−39.3%) | 44 286 (−40.6%) |
| `avoidable` | 161 784 | 142 280 (−12.1%) | 141 122 (−12.8%) | 9 917 (−93.9%) |
| `create` | 50 404 253 | 47 112 860 (−6.5%) | 46 738 798 (−7.2%) | 46 988 720 (−6.7%) |

**The gains compose.** Against the experiments measured alone:

- **Step 5**, per run against `BASE`: `deep` −3 036, `broad` −2 752, `diamonds` −2 897, `create`
  −3 291. The separate savings add to about −3 130, −2 750, −3 000 and −3 330 (H4 −1 905 to −2 143,
  H5 about −700, H6 −1 to −4%, H7 −86 to −649). `avoidable` −19 500 per write against H4's −9 500
  plus H6's −9 600. Only `tree` falls short of the sum, by about 400 per run (−3 150 against
  −3 560): H6's A1 and H7's reuse both take work out of making a run's control, so part of their
  savings is the same work.
- **Step 6** saves at least what `h1h2-combined` saved against `BASE` alone, and mostly more:
  `deep` −42 600 (alone −32 800), `broad` −2.37 M (−2.17 M), `diamonds` −19 200 (−13 400), `tree`
  −5 400 (−3 400), `create` −0.37 M (−0.37 M). `avoidable` saves −1 200 (alone −2 100), as its
  steps hold little behind a body.
- **Step 7** saves what H16 saved against H4: `avoidable` −131 200 per write (alone −139 200, to
  13 107; here to **9 917**), `deep` −8.1% (alone −7.1%), `broad` −7.2% (−4.8%); `diamonds` and
  `tree` are flat, as alone, and `create` +0.5% (+0.8%), each link finding its chain root.

### Time per write, rc.1 against rc.2 ([`claude-cloud/ab.json`](claude-cloud/ab.json))

`ab_time.py`, the hub's `BASE` binary against `instructions.py`'s build of `add53ac`, interleaved,
5 repeats at 1 and 2 CPUs. Median of the repeats' medians in µs, with the fastest and slowest
sample over every repeat; "beyond noise" means the two ranges do not overlap.

| case | CPUs | rc.1 | rc.2 | ratio | rc.1 range | rc.2 range | |
|---|---:|---:|---:|---:|---|---|---|
| `deep` | 1 | 95.1 | 47.7 | 0.50 | 94.4–138.3 | 47.3–69.9 | beyond noise |
| `deep` | 2 | 161.1 | 48.4 | 0.30 | 146.8–216.3 | 47.5–56.6 | beyond noise |
| `broad` | 1 | 985.5 | 505.5 | 0.51 | 955.5–1 773.8 | 491.7–689.6 | beyond noise |
| `broad` | 2 | 923.3 | 724.7 | 0.78 | 857.7–1 515.9 | 615.4–1 108.3 | within noise |
| `diamonds` | 1 | 31.6 | 17.5 | 0.55 | 31.4–54.4 | 17.1–35.8 | within noise |
| `diamonds` | 2 | 96.9 | 17.4 | 0.18 | 68.2–144.0 | 17.1–29.9 | beyond noise |
| `tree` | 1 | 10.5 | 5.1 | 0.49 | 10.3–19.1 | 5.0–9.6 | beyond noise |
| `tree` | 2 | 47.1 | 5.1 | 0.11 | 42.2–69.8 | 5.0–5.4 | beyond noise |
| `avoidable` | 1 | 22.7 | 1.2 | 0.05 | 22.4–37.0 | 1.2–1.8 | beyond noise |
| `avoidable` | 2 | 66.2 | 1.2 | 0.02 | 62.5–85.7 | 1.2–1.7 | beyond noise |
| `create` | 1 | 6 602.1 | 6 261.4 | 0.95 | 6 310.0–7 722.1 | 5 919.9–9 003.4 | within noise |
| `create` | 2 | 12 439.4 | 12 344.6 | 0.99 | 6 649.9–19 477.1 | 9 135.1–16 433.7 | within noise |
| `parallel` | 1 | 2 099.9 | 2 049.3 | 0.98 | 2 086.2–2 787.2 | 2 040.8–2 151.6 | within noise |
| `parallel` | 2 | 1 145.6 | 1 150.4 | 1.00 | 1 113.9–4 222.5 | 1 134.1–2 539.5 | within noise |

- At 1 CPU `deep`, `broad`, `diamonds` and `tree` take about half rc.1's time; `diamonds` is
  "within noise" only through one slow rc.2 sample (35.8 µs against rc.1's fastest 31.4).
- At 2 CPUs the cases a write runs on its own thread no longer pay rc.1's hand-offs: `deep`,
  `diamonds`, `tree` and `avoidable` take their 1-CPU time, 3 to 55 times faster than rc.1.
- `avoidable` (a write `equals` cuts short above 100 nodes) is 1.2 µs at both CPU counts, against
  H16 alone's 3.4 and 29.3 µs: the leaner run and the writer's own thread add to the cut-off.
- `create` and `parallel` are within noise, as every experiment found alone.

### CPU time per write at 2 CPUs ([`claude-cloud/cpu.json`](claude-cloud/cpu.json))

H2's `cpu_time.py`, 5 repeats, µs: median with fastest and slowest, and the long run's wall time.

| case | rc.1 CPU | rc.2 CPU | change | | rc.1 wall | rc.2 wall |
|---|---|---|---:|---|---:|---:|
| `diamonds` | 109.0 (102.2–120.3) | 17.3 (17.0–17.9) | −84.2% | beyond noise | 103.3 | 17.9 |
| `broad` | 1 547.9 (1 454.8–1 892.6) | 1 093.8 (1 045.6–1 351.6) | −29.3% | beyond noise | 921.7 | 631.8 |
| `parallel` | 2 232.8 (2 199.5–2 299.8) | 2 182.2 (2 174.4–2 227.5) | −2.3% | within noise | 1 171.6 | 1 150.0 |

`broad`, whose CPU time `h1h2-combined` alone left at rc.1's (+1.0%), now spends 29% less: the
leaner runs of H4–H7 show once no hand-off hides them.

### A write cut short, by the size of the region below ([`claude-cloud/scaling.json`](claude-cloud/scaling.json))

H16's ignored test `cut_short.rs` (a source, a reader that keeps its value, a chain below it),
copied into an export of `BASE`; each tree built in its own target directory, CPUs by `taskset`;
median of 7 rounds of at least 100 ms, µs per write.

| CPUs | nodes below the reader | rc.1 | rc.2 | rc.1 / rc.2 |
|---:|---:|---:|---:|---:|
| 1 | 100 | 22.54 | 1.18 | 19× |
| 1 | 1 000 | 194.75 | 1.18 | 165× |
| 1 | 10 000 | 2 109.04 | 1.22 | 1 723× |
| 2 | 100 | 65.33 | 1.17 | 56× |
| 2 | 1 000 | 314.50 | 1.17 | 268× |
| 2 | 10 000 | 2 450.26 | 1.17 | 2 098× |

rc.2's cost is constant, 1.17–1.22 µs, at both CPU counts. H16 alone was constant at 1 CPU (3.3 µs)
but stepped from 21.5 to 32 µs at 2 CPUs on its hand-offs; the writer removes those.

### Allocations ([`claude-cloud/allocs.json`](claude-cloud/allocs.json))

`cargo bench -p lithia-bench --bench allocs`, the system allocator, per unit as the bench prints it.

| | rc.1 | rc.2 | H7 alone |
|---|---:|---:|---:|
| chain, per run | 3.2 | **0.1** | 0.3 |
| fan-out, per child run | 2.5 | **0.1** | 0.5 |
| detached write with one child, per write | 11.0 | 7.0 | 8.0 |
| creation, per derived node | 10.6 | 9.2 | 9.7 |

A chain run and a fan-out child allocate less than with H7 alone: the writer runs a step's runs on
its own thread, in one loop that hands each ended run's control to the next, where H7 alone had
runner tasks and spawned tasks between them. (For spec §15, which still says 10 per run.)

### Correctness gate

- **`check.py full` passes on `add53ac`:** fmt; clippy (default, scaling bench, `--cfg lithia_loom`,
  each sweep lock); rustdoc; 308 workspace tests and 1 ignored (`cut_short`); the loom models with
  the fast path (59) and without it (59); the tool tests; the spec citations; mypy.
- **And on `441428b`** (steps 8 and 9 change no engine code beyond it): 309 tests and 1 ignored, 60
  loom models each way.
- **Kept mutations** run with `mutations.py`, all as their entries say: caught F2, F4, F7, W1, W7,
  W9, W10, W11, W12, W13, W14, W15, C1, B1, B2; not caught, as marked equivalent, F5 and W3. F6 does
  not exist here: H1 attempt 2's "keep one run" does not apply to `h1h2-combined`, whose writer keeps
  every run, and F8 was retired with the watcher.
- The timings above are of `add53ac`. Steps 8 and 9 change no hot path: `take_waves` runs only when a
  node is linked or seeded under a root with waves, and the rest is `settled`'s and the tests'.
- `target/loom` was deleted after each gate.

## What did not compose as expected

- **`lithia::test::settled(&node)` stopped waiting for an unframed write still above `node`**, and
  step 8 restores it. `settled` waits until the node's subtree is quiet. Under framing, a write
  opened entries on its whole region at delivery, so a node far below it was busy at once; under H16
  a write to a solo region gives a node an entry only when the cascade reaches it, so `settled` on a
  node two or more levels below the source returned before the write got there. H1's
  `a_flush_yields_once_its_budget_is_spent_and_keeps_its_runs` hit it (`tail`, 300 nodes down, read
  301, not 302). Two narrower windows came with it: H5's merged end leaves a node idle while its
  uncounted release is still on its way (closed by the epoch's tokens once the wave is checked), and
  H16's re-framing took a wave out of its root's list before its walk had framed anything (real:
  loom finds it, W12; closed by keeping the wave listed).
- **Stale kept mutations.** H6's refactor had silently stranded W1 and W7 (and step 2 F4); nothing
  runs `mutations.py` in `check.py`, so only running it showed it. Fixed here.
- **H6's A5 needed a change for H16** (above): counted releases still name their epoch by id;
  uncounted ones hold it.
- **`tree` at step 5** saves about 400 instructions per run less than H4–H7's separate savings add
  to, which I put down to H6 and H7 removing some of the same work around a run's control.

## Conclusion

rc.2's engine combines H4 (hardened), H5, H6, H7, `h1h2-combined` attempt 4 and H16 in seven
commits that each pass `check.py`; two more keep `lithia::test::settled`'s rc.1 promise under H16 and
tie H16's rules to tests. As one it passes `check.py full` with every kept mutation caught where it
should be.

- **The gains compose.** Each step saves what its experiments saved alone, give or take a few
  percent, and step 6 saves more than `h1h2-combined` did alone. rc.2 runs 40.6–56.8% fewer
  instructions than rc.1 on `deep`, `broad`, `diamonds` and `tree`, 93.9% fewer on `avoidable`, and
  6.7% fewer on `create`.
- **In time:** about half rc.1's time at 1 CPU on the cases that run nodes, and at 2 CPUs 3.3× on
  `deep`, 5.6× on `diamonds`, 9.2× on `tree` and 55× on `avoidable`; `broad`'s CPU per write −29%;
  a write cut short by `equals` costs 1.2 µs whatever the region below; a chain run allocates 0.1
  times, not 3.2. `create` and `parallel` are unchanged within noise.
- **What the combination itself needed:** H7 rebuilt on H6's run future (an `Option<Frame>` from
  which an ended run's control is taken); H6's epoch-by-id releases kept only for counted releases,
  since H16's uncounted ones open entries; H7's control reuse carried into the writer's loop; `settled`
  taught H16's waves, and a wave kept listed while it is framed again; three kept mutations' texts
  brought back in line.
- **Added for adoption:** H4's hardening (exhaustive `Work`, the `Held` wrapper, counted-reference
  unit tests, B1 and B2), D2's engine test and W10, C1, `settled`'s tests with W11 and W12, H16's
  W13–W15, and `.cargo/mutants.toml` exclusions with reasons for the equivalent mutants of H4's, H5's
  and H7's guards.
- **Left to others:** the TLA+ combination (which should include a model with `OneEnd` and `CutOff`
  both on), the spec, CHANGELOG and docs, including §15's allocation count and `settled`'s wording:
  - **The `pub mod test` listing** (line ~412; §3.5 in `BASE`'s copy): "Delivers the pending batch, then waits until no write is on its way
    to the node's subtree and every run started in it has ended."
  - **§7.1** (the epochs paragraph): "…and `lithia::test::settled` until every run in a node's
    subtree, which follows its runs' creations and writes, has ended and no write that can reach the
    subtree is still on its way to it (11.3)."
  - **§11.3** (`lithia::test::settled(&node)`), after its first sentence: "It also waits while an
    unframed write (7.2) may still reach one of those nodes: while the source its chain of single
    parents begins at holds such a write whose epoch has not settled. That epoch keeps a token open
    from the write's delivery until the last release the write causes has opened its child's entry
    (11.4, step 6), so a node the write has yet to reach is waited for as if the write had been
    framed."
