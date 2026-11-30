<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# empty-bookkeeping

H4 in [`HYPOTHESES.md`](../HYPOTHESES.md), from P2 in [the profile](../survey/profile.md). Round 1,
wave 1, from `BASE` `876162faeaea`.

## Hypothesis

A run costs about 8 000 instructions whatever the graph's shape, and about a fifth of that is work
on collections that are empty in the common case: three `Work`s gathered, drained and dropped per
run, a generation and a keyed set taken and merged when the run created nothing, a holdover drained
when it holds nothing, gated lists drained when nothing is gated, and token lists appended and
dropped empty.

Guarding each of these so that an empty collection costs a test and nothing more (no move, no
iterator, no allocation, no reference count, no lock) should:

- cut instructions per run by 15–20% on `deep`, `broad`, `diamonds` and `tree`, from about 8 000 to
  about 6 500;
- cut time at 1 CPU by 10–18% on those cases, with the same absolute saving at 2 CPUs on top of the
  hand-off costs, which this does not touch;
- move `avoidable` by 5–10% and `create` by about 3%.

**Disproved** if `deep` falls by less than 800 instructions per node.

## Design

Measured on `BASE` before any change (callgrind, `deep`, 1 CPU, per run; `callgrind_cost.py` with
`--phase-detail` and `--count`), each guard and the profile lines it removes:

| guard | where | what it skips when empty | profile lines (deep, per run) |
|---|---|---|---|
| G1 | `Sched::take_generation` (`graph/sched.rs`) | returns at once when the generation and the keyed set are both empty: no `KeyedSet` taken, merged or iterated | `take_generation` 100, `KeyedSet::merge` 84, two of the three empty `BTreeMap` `IntoIter`s (`dying_next` 162 and `IntoIter` drop 66 for all three); 2 calls per run |
| G2 | `KeyedSet::merge`, `KeyedSet::drain_into` (`expand/keyed.rs`) | `merge` of an empty set and `drain_into` from an empty one return at once, so no `BTreeMap` is taken or iterated | `drain_into` 39 and the third empty `IntoIter` (finalize's holdover); covers G1's callers elsewhere |
| G3 | `wake_gated` (`protocol/work.rs`) | returns when nothing is gated: no `Drain` built and dropped, no `extend` | `extend_trusted` over `Drain` 64, `Drain` drop 60, `wake_gated` 36; 2 calls per run |
| G4 | `drain_deferred` (`protocol/work.rs`) | each part (releases, diagnostics, cut reruns, resumes, wakes) runs only if it holds something, so no empty `Vec` is taken, turned into an iterator and dropped; the spare release buffer is handed back only if one was taken | `drain_deferred` 566 exclusive, `keep_spare` 104, `IntoIter<CutRerun>` and `Vec<CutRerun>` drops 111, `IntoIter<Arc<RunControl>>` drop 57; 3 calls per run |
| G5 | `Tokens::append` (`graph/epoch.rs`) | appending no tokens returns at once instead of draining an empty `SmallVec` into another | `Tokens::append` 174, `SmallVec::extend` over `Drain` 109; 4.8 calls per run |
| G6 | `Tokens`'s drop (`graph/epoch.rs`) | an empty token list that never spilled owns nothing, so its `SmallVec` is not dropped | `SmallVec` drop 204; 9.7 calls per run |
| G7 | `finalize`, `after_poll`, `close_served` (`protocol/lifecycle.rs`) | a served record holding no tokens adds none, so its epoch's `Arc` is not cloned for `Tokens::add` to drop at once | `finalize`'s `closes.add(record.epoch.clone(), 0)`: two locked instructions per run on the epoch's count, which every run of the epoch shares (code review §1.7) |
| G8 | `RunControl::set_scope` (`run/control.rs`) | a run whose epochs belong to its node's own scope leaves the `OnceLock` unset, as `scope()` then returns that scope anyway; no `Arc` clone | `Once::call` 49, `OnceLock::initialize` 19, `call_once_force` 14, and two locked instructions on the scope's count |
| G9 | `Frame`'s batch (`context.rs`) | a frame holds no `Batch` until something is recorded, so frames whose body records nothing build and drop none | `Batch` drop glue 183 (three empty batches per run), `Frame::take_batch` 29 |

Rules for every guard:

- The guard tests only what the skipped code would have found empty, so the code that runs when the
  collection is not empty is the code that ran before, in the same order.
- No new allocation, lock or atomic is added on any path.
- No change to the TLA+ models is expected: no guard removes or reorders a protocol step they
  describe (a step that gathered nothing still takes and releases the same locks), and the models
  do not describe empty collections.

The guards may be revised after measuring; each attempt and its numbers are recorded under
**Results**, and this hypothesis stays as written.

## Guarantees

None is meant to change.

- **§11.4 step 1** (work gathered under a lock, carried out after it): `drain_deferred` carries out
  what it holds in the order it did: releases in the order gathered, diagnostics, cut reruns, the
  step's references and released generations, spawns with resumes, wakes, then the token closes it
  hands back. Only the parts that hold nothing are skipped. `progress::bump` still runs once per
  drain, as `lithia::test::settled` counts steps.
- **§10.1** (generations): the "undecided" flag is set for every member of a released generation
  and keyed set, as before; G1 returns only when there are no members. The order "release drops,
  then sweep, before the step's spawns" is untouched (G4 keeps that part's position).
- **§10.1** (token closes once no node reference is held), **§11.4 step 6** (token accounting): G5
  to G7 change only how empty token lists are handled; every token still closes exactly once, at
  the same point. A token list dropped unclosed is still caught in debug builds and still closed
  late in release builds.
- **§7.3 item 1**, **§11.3** (a run's scope): G8 leaves `RunControl::scope()` returning the same
  scope in every case.
- **§6.2** (batches): G9 only defers making a frame's batch until its first record; an absent batch
  is delivered as the empty one was.

## Design, revised after measuring

The design above is attempt 1. Two more guards were added once it had been measured; both are in
`drain_deferred`, where the profile of attempt 1 showed that what was left of an empty step was
mostly its `Work`'s own move and drop:

- **G10, attempt 2:** `drain_deferred` dropped its drained `Work` with `drop(work)`, which moved the
  whole struct (eight vectors and a token list, about 250 bytes) before dropping it: one `memcpy`
  of 30 instructions per step, three per run. It now drops in place at the end of the function,
  after `progress::bump` rather than before it, which nothing can observe: the `Work` holds nothing
  by then but, at most, a spare release buffer that goes back to the thread.
- **G11, attempt 3:** a drained `Work` whose parts never allocated (every vector's capacity 0, its
  tokens taken) is passed to `mem::forget` instead of being dropped, as dropping it would free
  nothing. This skips `Work::drop`'s nine emptiness tests (99 per run) and the drop glue of its nine
  empty parts (217 per run). On `deep` all three steps of a run end that way, as `after_poll`'s
  release buffer goes back to the thread's spare before the step ends. A `Work` dropped while
  unwinding, or one with a buffer, drops as before, so the panic path that carries out leftover
  work is unchanged.

Both keep the guarantees above: G10 changes only where a drained `Work` is dropped, and G11 skips
a drop that would have freed nothing and carried out nothing.

## Results

The change is commit `e756ba1`; [`change.diff`](change.diff) is `git diff 876162faeaea -- crates/`.

### Correctness gate

- `check.py full` passes: fmt, clippy (default, scaling bench, `--cfg lithia_loom`, each sweep
  lock), rustdoc, the workspace tests (289), the loom models with the fast path and without it (54
  each), the tool tests, the spec citations and mypy.
- TLA+: no model and no spec section changed. No guard adds, removes or reorders a step the models
  describe: a step that gathers nothing still takes and releases the same locks in the same order,
  a token count of zero was already a no-op in `Tokens::add`, and the models have no notion of a
  run's scope `OnceLock` or of a frame's batch storage. Their counts are therefore `BASE`'s;
  `tlc.py` was not rerun.

### Attempts, `deep`

Measured as in the profile: a harness build with line tables, callgrind at `--fixed 10` and `110`
on 1 CPU, `callgrind_cost.py`. Instructions per write, and per node (100 runs per write):

| attempt | guards | per write | per node | against BASE |
|---|---|---:|---:|---:|
| BASE | — | 802 402 | 8 024 | — |
| 1 | G1–G9 | 655 563 | 6 556 | −1 468 (−18.3%) |
| 2 | G1–G10 | 645 421 | 6 454 | −1 570 (−19.6%) |
| 3 | G1–G11 (committed) | 611 862 | 6 119 | −1 905 (−23.7%) |

Where it went, per run on `deep` (BASE against attempt 3, `callgrind_cost.py` phases):

| phase | BASE | branch | change | guards |
|---|---:|---:|---:|---|
| gathered work (`Work`) | 1 360 | 599 | −761 | G4, G10, G11 |
| lifetime and support | 657 | 104 | −553 | G1, G2, G3 |
| epoch tokens | 739 | 503 | −237 | G5, G6, G7 |
| run poll scaffolding | 944 | 717 | −227 | G9 (two of the three empty `Batch`es a run dropped) |
| run start | 594 | 501 | −93 | G8 (the `OnceLock` and its `Arc` clone) |
| fast path and run tasks | 949 | 923 | −26 | G4 (`IntoIter` of empty wakes) |
| every other phase | 2 781 | 2 772 | −9 | — |
| **total** | **8 024** | **6 119** | **−1 905** | |

What is left of an empty step: `drain_deferred`'s tests and its call (about 120 per step,
`after_poll`'s includes its one release), `Work::default` (about 20 per step), the one empty
`Batch` that `after_poll` still drops (62 per run), and `Tokens::append` and `Tokens`'s drop as
calls (137 and 81 per run).

### Instructions per iteration

From [`instructions/claude-cloud.json`](instructions/claude-cloud.json) (`instructions.py`, release
build without line tables, 1 CPU, every thread). "Nodes" as in the profile: the runs a write
makes; `avoidable` counts the node that runs and the 100 it settles; `create` 1 000 nodes per
iteration.

| case | nodes | BASE | branch | change | BASE per node | branch per node | per node |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep | 100 | 802 589 | 612 134 | −23.7% | 8 026 | 6 121 | −1 905 |
| broad | 1 000 | 9 541 875 | 7 576 052 | −20.6% | 9 542 | 7 576 | −1 966 |
| diamonds | 30 | 258 843 | 200 733 | −22.4% | 8 628 | 6 691 | −1 937 |
| tree | 8 | 74 401 | 58 896 | −20.8% | 9 300 | 7 362 | −1 938 |
| avoidable | 101 | 161 820 | 152 362 | −5.8% | 1 602 | 1 509 | −94 |
| create | 1 000 | 50 410 106 | 48 266 849 | −4.3% | 50 410 | 48 267 | −2 143 |

- Every case that runs its nodes saves 1 905–1 966 instructions per run, whatever its shape, as
  per-run fixed costs should.
- `broad`'s count carries the callgrind artefact (profile §6): more task spawns than a native run.
  Cheaper runs could change how many runs fit in the fast path's slice under valgrind, but its
  saving per node (1 966) is within 3% of `deep`'s, so the artefact moved little if at all; its
  smaller share (−20.6%) is the same saving over a larger cost per node.
- `avoidable` saves 94 per touched node. A profile of it (as for `deep`) puts 67 of that in
  "lifetime and support", G3: each `settle` drained an empty gated list. Its settling steps' `Work`s
  save only 7, as each holds a release and so allocates.
- `create` saves 2 143 per node, the same per-run saving; its sweeps (33 600 per node) are
  untouched.

### Time

From [`claude-cloud/ab.json`](claude-cloud/ab.json): `ab_time.py`, the two release builds
`instructions.py` left, interleaved, 5 repeats at 1 and 2 CPUs, the system allocator. Median of
the repeats' medians in µs per iteration, with the fastest and slowest sample over every repeat:

| case | CPUs | BASE | branch | ratio | BASE range | branch range |
|---|---:|---:|---:|---:|---|---|
| deep | 1 | 95.4 | 79.3 | 0.83 | 94.5–128.0 | 78.6–114.7 |
| deep | 2 | 185.7 | 159.2 | 0.86 | 100.5–306.1 | 81.6–465.0 |
| broad | 1 | 981.2 | 819.5 | 0.84 | 959.2–1 507.1 | 779.5–1 152.3 |
| broad | 2 | 1 207.0 | 1 033.4 | 0.86 | 944.0–1 961.6 | 732.8–1 719.8 |
| diamonds | 1 | 32.3 | 27.0 | 0.83 | 31.4–49.1 | 26.4–40.6 |
| diamonds | 2 | 109.6 | 102.3 | 0.93 | 36.5–149.3 | 87.5–136.2 |
| tree | 1 | 10.5 | 9.1 | 0.87 | 10.2–17.8 | 8.9–12.7 |
| tree | 2 | 54.8 | 51.2 | 0.93 | 16.5–74.0 | 11.0–72.8 |
| avoidable | 1 | 22.7 | 21.7 | 0.96 | 22.5–26.3 | 21.4–39.5 |
| avoidable | 2 | 83.6 | 82.7 | 0.99 | 56.9–122.2 | 72.6–127.5 |
| create | 1 | 6 836.4 | 6 496.0 | 0.95 | 6 384.1–9 955.1 | 6 222.7–9 972.7 |
| create | 2 | 14 783.5 | 14 846.8 | 1.00 | 6 780.9–19 151.5 | 11 874.0–19 492.2 |

- **By the protocol's rule every row is within noise**: each pair of fastest-to-slowest ranges
  overlaps. The slowest samples on this shared machine run 20–70% above the medians at 1 CPU and up
  to three times them at 2 CPUs.
- At 1 CPU the medians fall by 13–17% on `deep`, `broad`, `diamonds` and `tree`, inside the
  predicted 10–18%, and on each of these four the branch's median is below BASE's *fastest*
  sample. `deep` saves 16.1 µs per write, 0.16 µs per run: about 0.085 ns per instruction removed,
  against 0.12 ns per instruction on average, as the instructions removed were cheap ones (tests,
  stores and moves of empty collections that rarely miss).
- At 2 CPUs the medians fall by 7–14%, saving at least as much per write as at 1 CPU (`deep` 26
  against 16 µs, `broad` 174 against 162, `diamonds` 7.3 against 5.3, `tree` 3.6 against 1.4): a
  smaller share of times that the two hand-offs per write dominate. The 2-CPU ranges are so wide
  (`deep` 82–465 µs) that these medians say little on their own.
- `avoidable` and `create` barely move (−4.5% and −5.0% at 1 CPU), as their costs lie elsewhere:
  framing and settling, and sweeps.

## Conclusion

**Verdict: adopt.**

- **The hypothesis holds, by more than predicted.** Instructions per run fall by 1 905–1 966 on
  `deep`, `broad`, `diamonds` and `tree` (−20.6% to −23.7%), against a prediction of about 1 500
  (−15–20%) and a disproof threshold of 800 on `deep`. Attempt 1, the pre-registered guards alone,
  gave −1 468 on `deep` (−18.3%), inside the predicted range; G10 and G11 added the rest.
- **Time agrees but does not decide.** At 1 CPU the medians fall 13–17% on those four cases, inside
  the predicted 10–18%, but by the protocol's overlap rule every timing is within noise on this
  machine. The judgement rests on the instruction counts, which this hypothesis was to be judged
  by.
- **Nothing is given up.** No spec promise changes, `check.py full` passes, and no step the TLA+
  models describe moves. Every guard is local, in safe code, and tests only what the skipped code
  would have found empty.

For adoption into `nightly`, as one pull request with full verification:

- The two least obvious guards deserve a reviewer's eye: G6 (`Tokens` holds its list in
  `ManuallyDrop` and drops it by hand) and G11 (`mem::forget` of a drained `Work` that never
  allocated). Both are safe code; both rest on "an empty vector of capacity 0, or an empty inline
  `SmallVec`, owns nothing".
- cargo-mutants will find each early return's "guard never taken" mutant equivalent, as skipping a
  guard only costs time. Those need exclusions with reasons in `.cargo/mutants.toml`.
- No CHANGELOG or spec change is needed: behaviour does not change.

For the experiments after it:

- **H5** (one lock section and one `Work` per synchronous run) predicted −12–25% on top of this,
  partly from dropping two of the three `Work`s and their drains (about 800 per run in P3). After
  H4 an empty step costs about 140 (its tests, its call and `Work::default`), so H5's gain must now
  come mostly from fewer lock sections and fewer protocol steps, not from fewer `Work`s. Its
  estimate should be revised down before it runs.
- **H7** (no allocation per run) is untouched by this: the `spawns` vector, the `RunControl` and the
  value's `Arc` are still allocated per run.

Surprises:

- `drop(work)` at the end of `drain_deferred` copied the whole `Work`, about 250 bytes, before
  dropping it: 30 instructions per step, 90 per run, for an explicit drop that changed nothing.
- Dropping a drained, empty `Work` cost about 105 instructions (nine emptiness tests and the drop
  glue of nine empty parts), nearly as much as attempt 1's guards removed from each step's gathered
  work (about 120).
- `Tokens` lists were dropped empty about ten times per run, each `SmallVec` drop about 21
  instructions.
- Each instruction removed saved about 0.085 ns at 1 CPU, against 0.12 ns per instruction on
  average: the work removed was cheap work, so time falls by less than instructions do.
