<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Verification

How lithia is checked and where each check lives. [`CONTRIBUTING.md`](../CONTRIBUTING.md) has the
commands to run them, and [`known_bugs.md`](known_bugs.md) lists what they have not ruled out.

| Check | Where | Runs |
| --- | --- | --- |
| Validation cases A–CU (spec §13), K and O retired: one file per case, named for its letter and subject, but AH and CI, whose programs compile or fail to compile, CJ, whose named types span real modules and a library, and CM, a crate that names lithia-core `reactive` | `crates/validation/tests/validation`; `crates/validation/tests/compiles`, `compile_errors` and `named_types`; `crates/validation/renamed` | `ci.yml`, on every platform |
| Compile errors (spec §4.6), one case per row, grouped by what the error is about; `node!`'s expansions, one snapshot per body form | `crates/validation/tests/compile_errors`; `crates/macro/snapshots` | `ci.yml` |
| Compile errors of lithia without its features (spec §4.6), from a workspace of their own, where no other crate turns them on | `crates/validation/features-off` | `ci.yml` on Linux, `check.py` |
| Edge-case tests, one module per area, and the random differential test | `crates/test/tests/edge` | `ci.yml` |
| Loom models of the real engine, one module per area | `crates/test/tests/loom` | `ci.yml` at bound 3, `extended.yml` at bound 4 |
| TLA+ models of scheduling and lifetimes, each against its recorded state count | `docs/tla` | `ci.yml`: the quick tier on every push, the larger models to a depth bound; every model whole on pull requests but the two largest, which run in `extended.yml` |
| Fault-injection (FI) tests, cargo-mutants | `.github/scripts/fault_injection.py`, `.github/scripts/generated_faults.py` | `extended.yml`; cargo-mutants by a manual run, in full or on given files; that each FI test still finds its code, `ci.yml` and `check.py`, that each new, changed or in a changed file compiles, `ci.yml` and `check.py full`, and that every one does, `extended.yml` |
| FI tests of the TLA+ specs, each caught by its own model | `.github/scripts/tla_fault_injection.py` | `extended.yml`, on pull requests, nightly and weekly; that each still finds its text, `ci.yml` and `check.py` |
| Stress runs of every test binary | `.github/scripts/stress.sh` | `extended.yml`, on Linux x86-64 and ARM and macOS |
| Miri | `extended.yml` | unit tests, validation cases and edge-case tests |
| Line, region and function coverage of the workspace's tests, with no threshold | `.github/scripts/coverage.py` | `extended.yml`; `compare.yml` at each release, for the README's badge |

## Random differential test

`random_graphs_settle_on_their_definition_and_free_everything` builds random graphs over a few
sources: sync, async, `batches: WHOLE`, creator, keyed-creator and writer nodes. Three lithia tasks write
at once. When everything has settled, the test checks that every node's last run, and every creator's
child, computed its definition from the current values. It then drops the handles of nodes nothing
depends on, checks that support keeps them running, and finally checks that every node and body is
freed. 24 graphs run by default; `LITHIA_RANDOM_SEEDS=<n>` runs more and `LITHIA_RANDOM_SEED=<seed>`
replays one.

## TLA+

[`docs/tla/README.md`](tla/README.md) describes the seven specifications, their properties and models, what
TLC found and how to run it. Each rule its tables record is kept as an FI test in
`.github/scripts/tla_fault_injection.py`, which applies it to a copy of `docs/tla`; `extended.yml` checks that
each still fails its own model.

- Models: 198, 83 of scheduling, one of an async source's block, 40 of outputs and the values handed over to be
  awaited, and 74 of lifetimes: 22 of the counted support the engine follows, 28 (`MCLast*`) of the lifetime rule it
  does not have yet (One more emission) and the rest of the sweeps counted support replaced, each with its distinct
  states and depth in `docs/tla/models/counts.tsv` and a tier. The quick tier (186 rows) checks the small models whole
  and every larger one to a depth bound; the 129 models of the ci tier hold 25.3 million states in all; `extended.yml`
  runs the two largest, `MCCutKeyed` and `MCLastMakerLoop`.
- Termination and merged steps: each model checks termination without fairness, and `Scheduling.tla` takes three
  bookkeeping steps inside the step before them; both are described in `docs/tla/README.md` (Termination without
  fairness, Merged steps).
- FI tests: 253 rules (S1–S107 but S9, S56 and S90, L1–L38 but L24 and L25, A1–A7, E1–E113 but E76, E77, E85, E89, E90,
  E92 and E93), each failing its own model by a named property but S77, S81, S102, L27 and L33, kept as rows no model
  catches, with the reason in `tla_fault_injection.py`; 136 of the 162 models have at least one. The quick tier caught 70 of the first 78, as
  `docs/tla/README.md` records; `tla_fault_injection.py --tier quick` counts it anew.
- Not modelled: no model has a node's parents fail it while a cut rerun of it is seeded, so that what the rerun
  was to leave alone is then left to no run (`Decide` and `T_Start` empty it in `Scheduling.tla`) is checked
  by no model and no rule, only by the edge test of spec §7.4 and FI test K16. No node fails in
  `MCWaitingFramed`, the only model that checks `FlushWaitsForFirstPolls`, so that `flush` waits for the first poll of a
  node its parent fails is checked only by an edge test and FI test G79.

## Loom

Built with `RUSTFLAGS="--cfg lithia_loom"`, the engine swaps its mutexes, atomics, thread-locals, value
cells and version clock for loom's (`crates/lithia/src/engine/sync.rs`) and runs bodies on a small model
executor instead of tokio. The cfg is not called `loom` because tokio reacts to that name. Each model
runs the real engine: the main thread delivers batches and polls runs, worker threads poll runs beside
it, and the model checks the final values once everything settles. Lifetime models also check each
scope's live count.

- Models: 143, in `crates/test/tests/loom/`. Each one's doc comment says what it races and which case
  it covers.
- Paths: every model runs with the fast path and again with `LITHIA_LOOM_FAST_PATH=off`, which gives
  every ready run a task of its own.
- Lifetimes: no node may outlive an execution. Every scope's live count is zero at the end of each, or the model
  fails, so one whose nodes support themselves (spec §10.1, Case AW) disposes one of them.
- Bound: 3 in `ci.yml`, a minute or two on two threads, and 4 in `extended.yml`.
  `LOOM_MAX_PREEMPTIONS` sets it. A model that takes hours at 4 with the fast path off stays at 3 there
  (`check_slow_path_up_to`).
- Determinism: trials and rises walk in an order the graph fixes, support's one process-wide counter
  orders trials by age and only the order of ages is compared, and tokens that close together close in
  propagation window order. Models running side by side in one process therefore explore the same interleavings.
- Fences: loom treats `SeqCst` accesses as `AcqRel` but checks `SeqCst` fences, so the store-then-load
  handshakes between a count's change and the reads that decide whether to settle use fences (spec §10.1).
  Flicker suppression's handshake, a phase change against a stabilization's busy mark (spec §7.6), rests
  on the total order of its `SeqCst` accesses alone; `sync::seq_cst_handshake` stands for that order with
  a fence under loom only, so the models check the protocol without a fence on its fast path.
- Reference counts: loom does not see `Arc` counts, so a model that needs an order only they decide, such as
  the absorbed rise's, holds a thread there with a value whose `Drop` waits for a flag.
- Wakers: a pending task is parked until its waker moves it back to the queue. A thread waiting for a
  scope fails the model when every task stays parked while nothing else is under way, which is what a
  lost wakeup looks like.
- What loom sees: `crates/lithia/clippy.toml` forbids std's and parking_lot's locks, atomics and lazy
  cells outside `sync.rs`. A use loom need not see, such as an id counter, a diagnostics table or a
  handle's own flag, is allowed where it stands, with the reason beside it.
- Debug checks: every release of a scheduling lock checks its invariants (`SchedulingState::check`), and propagation window
  tokens dropped unclosed fail a debug build.
- Not modelled: reference counts (`Arc`, `Weak`) and tokio's internals. A race that lies entirely
  between two operations loom sees is collapsed. Every path that depends on a reference count is
  bracketed by locks or atomics loom does see, and stress runs check the rest. For example, the Case J
  model does not catch a run that closes its tokens while it still holds its node.

## Fault-injection testing

A fault-injection (FI) test injects one known error into the code and names a test that must then fail: the
FI test is caught if that test fails, and missed if it still passes. `.github/scripts/fault_injection.py`
keeps each as code (an id, what it breaks, the text it replaces and the test), 259 of them for the engine,
and `tla_fault_injection.py` keeps 253 for the TLA+ specs, each caught by a model (above).

- Scope: the core of the engine only, `crates/lithia/src/engine` and the TLA+ specs of scheduling and
  lifetimes. There is no natural limit to the number of FI tests, so they are kept to what stays manageable;
  ordinary tests hold the rest of lithia.
- Changes: while a part of the engine or a spec is being changed, its FI tests are disabled: the script's
  `DISABLED` table names the part and what is being changed. When that work ends, each of them is gone
  through: those no longer relevant are removed, the missing ones added, and the entry taken out.
  `release.py` refuses a release while either table has an entry.
- Running: `fault_injection.py` runs every enabled FI test, and with ids the ones named, disabled or not;
  `--list` names them all. It injects into a copy of the workspace that stays beside its builds and takes
  from the working tree only the files that differ, so a build with one fault is never reused for the next.
- `--check` only looks for each enabled FI test's code and test, so a replacement that no longer compiles
  passes it. `--compiles` injects each fault and runs `cargo check` on lithia-core: the ids given, every
  enabled one with `--all`, as `extended.yml` does, and else the enabled ones in files that differ from the
  merge base with `origin/research-and-development` and those new or changed in the script since it.
- An entry marked `caught=False` records a fault that its test misses, with the reason beside it.

### cargo-mutants

`extended.yml` runs cargo-mutants on a manual run, over `crates/lithia/src/engine` in 16 shards, each taking
every 16th generated fault; the weekly run leaves it out while the engine is still changing. It runs the tests
of `lithia-core`, `lithia-validation` and `lithia-test`, but not the compile-fail cases, and lists the faults
they miss. `generated_faults.py` runs it on given files, with each process's memory capped
(`LITHIA_GENERATED_FAULTS_MEMORY_GB`), so a fault that leaks without bound fails its tests instead of
exhausting the machine. `.cargo/mutants.toml` leaves out the generated faults reviewed as unable to change
what lithia does, one pattern each, under its reason:

- compiled only for loom: the model executor and the loom twins in `sync.rs` and the fast path;
- the fast path's routing, which only chooses where a ready run is polled; the loom models check both routes;
- hash quality, buffers kept for reuse, token merging, duplicate spawns, and hints that only skip work;
- debug builds' invariant checks, the clean-up of a node being freed, and the safety nets for a
  protocol step a panic leaves undrained;
- internal ids' formatting, and replacements that compute the same value;
- a `Setter`'s capture hooks, failure records read only while their bit is set, unread-memo checks
  that find what they would anyway, a run's own waker, and `settled`'s trace pruning and wake-ups.

The review of 2026-12-21 (a07bcef, cargo-mutants 27.1.0) tested about 2 960 generated faults: 355 were missed,
340 of them distinct, and 236 timed out, which are hangs the tests catch. New tests caught 139 of the 340, 115
are left out in `.cargo/mutants.toml`, and `known_bugs.md` lists the rest.

## Stress

`.github/scripts/stress.sh <release runs> <debug runs> <one-core runs>` runs every test binary that
many times, in release, in debug and pinned to one core (Linux only), and keeps the output of every
failed run. A failure in a test listed in `.github/scripts/known-flaky.txt`, each described in
`known_bugs.md`, is reported without failing the run. `extended.yml` runs it 200, 100 and 100 times. On Linux
each run may use 8 GB, so a test that runs away fails by itself, with its output kept.

## Miri

`extended.yml` runs the unit tests and validation cases under Miri, and the edge-case tests in three
shards by module (`.github/scripts/miri-shards.py` lists them from the test files), with isolation and leak
checks off for tokio's threads. Several tests stage races with sleeps, which Miri's slowness can reorder,
so the job fails only on undefined behaviour or on an operation Miri cannot run. In the last full run (27ba2d1) every shard finished within two hours, with
no undefined behaviour. Only the rerun-rate test failed: Miri cannot run a node 50 000 times a second.

## Coverage

`.github/scripts/coverage.py` runs the workspace's tests (`cargo test --workspace --features
lithia-bench/counters`, compile-fail cases included) under
[cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and reports the line, region and function
coverage of lithia's own crates, `lithia-core`, `lithia-macro`, `lithia-parsing` and `lithia-ecosystem`.
The validation cases, test helpers and benchmarks (`lithia-validation`, `lithia-test`, `lithia-bench`) run
but are left out of the report. `lithia-macro`, `lithia-parsing` and `lithia-ecosystem` run inside rustc as
it expands `node!` in the crates under test, and cargo-llvm-cov counts those expansions as well as their
own unit tests. Doctests, which cargo-llvm-cov measures only on nightly, do not count, nor do the loom
models and Miri, which run in jobs of their own. `extended.yml`'s coverage job shows each crate's figures
in its run summary; the README's badge is the total line coverage, which `compare.yml` measures the same
way at each release and keeps on the `stats` branch with the other badges.
