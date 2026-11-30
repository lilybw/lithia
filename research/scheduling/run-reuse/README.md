<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# run-reuse

H7 in [`HYPOTHESES.md`](../HYPOTHESES.md), from P8 in [the profile](../survey/profile.md) and C6 and
C7 in [the code review](../survey/code.md). Round 1, wave 2.

## Parent

A stacked experiment on H4, [`empty-bookkeeping`](../empty-bookkeeping/README.md), judged *adopt*:
the branch starts at H4's engine commit `e756ba1`, which descends from `BASE` `876162faeaea`. Its
own effect is the difference from `e756ba1`; it is measured against both.

## Hypothesis

A synchronous run along a chain allocates three times and frees three times, besides the tokio
task cells it shares with about 32 other runs:

- its `RunControl` (`RunFuture::new`, about 170 bytes with two mutexes, two once cells and two
  `Arc`/`Weak` fields), made, dropped and freed for every run;
- the `spawns` vector its parent's step pushes it into (`decide`), grown from empty and freed by
  `dispatch`;
- a new `Arc<K>` for the value it publishes (`Node::commit`), while the previous one is freed.

Publishing also clones the current value's `Arc` only to compare against it (`load_full` in
`publish`), and the `RunControl` clones its node's `Scope` `Arc`, a count every run of the scope
shares, to drop it again at the end of the run.

Recycling the `RunControl` through the thread's fast path, giving `spawns` a thread spare like the
release buffer's, and replacing the value in place when nothing else holds it should:

- cut allocations per run on a chain (`allocs`, `chain`) from about 3.2 to at most 0.5, and per
  child run on a fan-out from about 2.9 to at most 1.1;
- cut instructions per node against the parent by 550–800 on `deep`, `diamonds` and `tree`
  (about −9% to −13% of H4's 6 100–7 400), and by 350–600 on `broad`, whose children ready no
  runs and so build no `spawns` vector;
- leave `avoidable` within ±1% and move `create` by about −1% (each first run's control and value);
- cut time at 1 CPU by 5–10% on `deep`, `broad`, `diamonds` and `tree`, with at least the same
  absolute saving at 2 CPUs, where two fewer changes per run to the scope's shared count also
  remove traffic between cores.

**Disproved** if the branch still makes more than 1.2 allocations per chain run (H7's own figure),
or if `deep` falls by less than 300 instructions per node against the parent.

## Design

Three parts, each measured on its own where the numbers allow (instructions on `deep` by
callgrind, allocations by `allocs`):

| part | where | what changes |
|---|---|---|
| R: reused `RunControl` | `run/control.rs`, `run/future.rs`, `exec/fast_path.rs` | A run that ends (its state `Done`) hands its control to the fast path's state on its thread, `Inline`, if the fast path is open there. `Arc::get_mut` must succeed, proving that no other `Arc` or `Weak` to it is left, and the control must hold nothing a run set up beyond the plain case: no lineage or creation counts, no suppress list, no waker. Under that exclusive borrow it is reset to a fresh control's state: run id `NONE`, cancel flag, `first_done` and `yielded` clear, stamp `NONE`, its epoch scope unset. The next `RunFuture::new` on that thread takes it, proves it unique again with `Arc::get_mut` and renews its node fields: the node's `Weak` and id only if it is another node, its home `Scope` only if the node's scope is another one, and the expected run id. The spare lives only while the fast path is open: `Open`'s drop drops it, so no control, node or scope outlives the task poll that ran it, and a run task's first run still allocates one. Otherwise a control is dropped as now. |
| S: spare `spawns` buffer | `protocol/work.rs`, `protocol/propagate.rs`, `protocol/lifecycle.rs`, `exec/fast_path.rs` | `Work::spawn` pushes into this thread's spare buffer when the step has none yet, as `Work::release` does for releases. `dispatch` and `pack` drain the vector instead of consuming it, and `drain_deferred` hands the emptied buffer back to the thread if it holds at most 16. |
| V: value in place | `graph/node.rs`, `run/future.rs`, `handles.rs`, `sync.rs` | `commit` compares against the value in place, under the cell's read lock (`ArcCell::with_arc`), instead of on a clone `publish` and `write` took for it, and notes whether the cell's `Arc` was shared. When it was not, and `K` drops inline (spec §10.3: no drop glue, or a string or byte buffer) and is at most 32 bytes, the new value replaces the old one inside the existing `Arc` under the cell's write lock, once `Arc::get_mut` proves the cell holds the only reference. The old value, if it needs dropping at all, is dropped after the write lock is released, as now. Otherwise, or if a reader cloned the value meanwhile, a new `Arc` is swapped in as now. `write` drops the clone it computed the new value from before committing, so writes can reuse too. |

Rules for every part:

- Reuse rests on `Arc::get_mut` alone: a stale holder of a control or a value, anywhere, makes
  the reuse fail and the old path run. Nothing is reused that another reference could still see.
- No new lock is taken on any path, and no lock section grows by more than a pointer-sized store
  and one compare-and-swap on a line the holder already has.
- Parts that are not listed do not change: no lock order, protocol step or token count moves.

What H7 lists and this does not try: reading the comparator without the `equals` mutex (C7 (a)),
as it needs either a second copy of the comparator or a change to how reclaiming creations replace
it; and fewer atomics inside `commit` beyond the clone, which H6 (`fewer-atomics`) covers.

The design may be revised after measuring; each attempt and its numbers are recorded under
**Results**, and this pre-registration stays as written.

## Guarantees

None is meant to change.

- **§7.3 item 4** (a superseded run's cancel flag must not reach its successor): a control is
  reset and reused only after `Arc::get_mut` succeeds, that is when no `RunSlot`, wake list,
  frame, yielder, `kill_run` or `retire` copy, or any other `Arc` or `Weak`, refers to it. Every
  holder's last access (a `cancel`, a `wake`) happens before its reference is dropped, and the
  drop's release ordering and `get_mut`'s acquire make those accesses happen before the reset. The
  reset clears the flag before the next run's `start_run` publishes the control in its `RunSlot`
  under the scheduling lock, so no thread can see the old flag on the new run. The run id is reset
  too, and every protocol check still compares it with the node's count.
- **§11.3** (a run's scope): `RunControl::scope()` returns the same scope as before in every case.
  The home scope is kept only when it is the very `Arc` of the new run's node (`Arc::ptr_eq`), and
  the epoch scope is unset by the reset, so a reused control never carries another run's scope.
- **§6.4** (equality): the comparator is called with the same two values as before, now the
  current one borrowed in the cell instead of a clone of it, under a closure guard as before. The
  cell's read lock is recursive, so a comparator that reads the node does not wait, and no writer
  of the cell can be waiting, as all hold the node's write lock that the commit holds. A panicking
  comparator still leaves the value unchanged and fails the write or the run.
- **§10.3** (drops off the protocol): only values that §10.3 drops inline anyway are replaced in
  place, and the old value is dropped only after the write lock is released, as before. Values
  with drop glue take the old path and still go to the drop threads.
- **§3.3** (a `Ref` is left as it is by later writes) and **§11** (Reads): a held `Ref` keeps the
  cell's `Arc` shared, so `get_mut` fails and the value is never changed under a reader. The write
  lock is held for a compare-and-swap and a store of at most 32 bytes, about a pointer swap.
- **§10.1** (lifetimes): a spare control holds a `Weak` to its last node and an `Arc` of its
  scope only until the fast path closes at the end of the task's poll, which is no longer than
  that task held them before.
- **TLA+:** the models describe each run with a fresh record, its cancel flag included, and no
  allocation or identity of controls, values or buffers. The design keeps that abstraction exact (a
  reused control is indistinguishable from a fresh one), so no model changes and no count moves.

## Results

The engine change kept is attempt 2, commit `632f26b`. [`change.diff`](change.diff) is `git diff
876162faeaea -- crates/` (H4's change and this one); [`change-from-parent.diff`](change-from-parent.diff)
is `git diff e756ba1 -- crates/`, this experiment's own. The measurements below are of `632f26b`
unless they name another build. Allocation counts are from `cargo bench -p lithia-bench --bench
allocs` with the system allocator; instruction counts are callgrind's, per iteration as
`instructions.py` counts them; times are from `ab_time.py`, system allocator.

### Attempts

| attempt | commit | R: reused `RunControl` | S: `spawns` without an allocation | V: value in place |
|---|---|---|---|---|
| 1 | `057abac` | as designed: an ended run leaves its reset control in the fast path's thread state (`Inline`), which `Open`'s drop drops | as designed: a thread spare vector (`SPARE_SPAWNS`, kept up to 16), drained by `dispatch` and `pack` | as designed |
| 2 | `632f26b` | the control moves along `Open::run`'s loop as a local: `run_here` takes the control the run before it left and leaves its own; a run task's poll hands its ended control to the loop it opens; no thread-local per run | `Work::spawns` is a `SmallVec<[NodeRef; 1]>`, P8's other option: a step that readies one run allocates nothing, a step that readies two or more allocates as before | unchanged |

Attempt 2 departs from the pre-registered design in two places. R's spare is no longer thread
state but a local of the loop, so it lives a shorter time than designed (until `Open::run`
returns, inside the `Open`). S has no thread spare. Both attempts reset a control and renew it as
designed: `Arc::get_mut` proves the reference unique on both sides, a control that created,
suppressed or holds a waker is never reused, and the reset clears the run id, the cancel flag,
`first_done`, `yielded`, the stamp and the epoch scope.

Attempt 1 against the parent, from
[`instructions/claude-cloud-attempt1.json`](instructions/claude-cloud-attempt1.json) (the branch
counted after the restart; the parent's counts are those of
[`claude-cloud-parent.json`](instructions/claude-cloud-parent.json)):

| case | nodes | parent | attempt 1 | change | per node | attempt 2 per node |
|---|---:|---:|---:|---:|---:|---:|
| deep | 100 | 611 840 | 572 955 | −6.4% | −389 | −455 |
| broad | 1000 | 7 610 761 | 7 523 828 | −1.1% | −87 | −86 |
| diamonds | 30 | 201 216 | 192 026 | −4.6% | −306 | −288 |
| tree | 8 | 60 148 | 55 584 | −7.6% | −570 | −649 |
| avoidable | 101 | 152 398 | 152 206 | −0.1% | −2 | −2 |
| create | 1000 | 48 315 249 | 47 904 530 | −0.9% | −411 | −484 |

Attempt 2 saves 66 more per run on `deep` and 73 more on `create`, where every run hands its
control to the next; elsewhere the two agree within each case's noise (`tree` varies by about 80
per node between counts of one binary, `broad` by up to about 20). Attempt 1 makes 0.2 allocations
per chain run, attempt 2 0.3 (below); the bench prints one decimal, and the difference was not
traced. Attempt 2 is kept: cheaper per run, and no thread-local spares to reason about. Attempt 1
was not put through the gate.

### Correctness gate

- `check.py full` passes on `632f26b`: fmt, clippy (default, scaling bench, `--cfg lithia_loom`,
  each sweep lock), rustdoc, the workspace tests (291: the parent's 289 and two new ones), the loom
  models with the fast path and without it (54 each), the tool tests, the spec citations and mypy.
  It was run by the session before the restart, after the commit and with `crates/` as committed;
  no engine file has changed since, so it was not run again.
- Two tests were added. `the_run_after_a_superseded_one_publishes` (`edge/propagation.rs`) has a
  run superseded by a write from a plain thread and checks that the run after it, on the same
  thread, publishes (spec §7.3 item 4). It guards the reset: with `reset` not clearing the cancel
  flag, it fails (the rerun after supersession publishes nothing: `left == right` failed at
  `propagation.rs:741`), so the superseded run's control does reach its successor and the reset is
  what keeps its flag away. `a_held_ref_keeps_its_value_while_the_node_moves_on` (`edge/values.rs`)
  holds `Ref`s of a `u64`, a `String` and a source across writes and checks that they keep their
  values while the nodes move on, then that writes with no `Ref` held still read right (spec §3.3).
- **TLA+:** no model changed and none was run. The models give each run a fresh record and have no
  identity of controls, values or buffers, so the change is outside what they describe.

### Allocations

From [`claude-cloud/allocs.json`](claude-cloud/allocs.json) and, for attempt 2 with one part turned
off, [`claude-cloud/parts.json`](claude-cloud/parts.json):

| build | per chain run | per fan-out child run | per detached write with one child | per derived node created |
|---|---:|---:|---:|---:|
| `BASE` `876162f` | 3.2 | 2.5 | 11.0 | 10.6 |
| parent `e756ba1` | 3.2 | 2.5 | 11.0 | 10.6 |
| attempt 1 `057abac` | 0.2 | 0.5 | 8.0 | 9.7 |
| **attempt 2 `632f26b`** | **0.3** | **0.5** | **8.0** | **9.7** |
| attempt 2 without R | 1.2 | 1.6 | 8.0 | 10.6 |
| attempt 2 without S | 1.3 | 0.5 | 9.0 | 9.7 |
| attempt 2 without V | 1.3 | 1.5 | 10.0 | 9.7 |

- A chain run makes 0.3 allocations instead of 3.2 (predicted at most 0.5; disproved above 1.2),
  and a fan-out's child run 0.5 instead of 2.5 (predicted from about 2.9 to at most 1.1; the parent
  makes 2.5, not the 2.9 `docs/BENCHMARKS.md` records).
- Each part removes the allocation it was meant to: R one per run that follows another on a
  thread (chain, fan-out, and 0.9 per node `create` makes, whose first runs follow each other); S
  one per chain run and per detached write, none on a fan-out, whose children ready nothing; V one
  per published value (two per detached write: the source's and its child's).

### Instructions per iteration

Release builds without line tables, 1 CPU, every thread, callgrind at `--fixed 10` and `110`. Against
the parent, from [`instructions/claude-cloud-parent.json`](instructions/claude-cloud-parent.json): H4's
harness binary and this branch's, counted one after the other with `instructions.py`'s
`per_iteration`. "Nodes" as in the profile: the runs a write makes; `avoidable` counts the node
that runs and the 100 it settles; `create` makes 1 000 nodes per iteration.

| case | nodes | parent | branch | change | parent per node | branch per node | per node |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep | 100 | 611 840 | 566 353 | −7.4% | 6 118 | 5 664 | −455 |
| broad | 1000 | 7 610 761 | 7 525 181 | −1.1% | 7 611 | 7 525 | −86 |
| diamonds | 30 | 201 216 | 192 568 | −4.3% | 6 707 | 6 419 | −288 |
| tree | 8 | 60 148 | 54 954 | −8.6% | 7 518 | 6 869 | −649 |
| avoidable | 101 | 152 398 | 152 240 | −0.1% | 1 509 | 1 507 | −2 |
| create | 1000 | 48 315 249 | 47 831 014 | −1.0% | 48 315 | 47 831 | −484 |

Against `BASE`, from [`instructions/claude-cloud.json`](instructions/claude-cloud.json)
(`instructions.py --machine claude-cloud`), so H4 and H7 together:

| case | BASE | branch | change | BASE per node | branch per node | per node |
|---|---:|---:|---:|---:|---:|---:|
| deep | 802 688 | 566 319 | −29.4% | 8 027 | 5 663 | −2 364 |
| broad | 9 515 044 | 7 514 376 | −21.0% | 9 515 | 7 514 | −2 001 |
| diamonds | 259 458 | 192 561 | −25.8% | 8 649 | 6 419 | −2 230 |
| tree | 72 675 | 55 619 | −23.5% | 9 084 | 6 952 | −2 132 |
| avoidable | 161 836 | 152 132 | −6.0% | 1 602 | 1 506 | −96 |
| create | 50 415 264 | 47 826 098 | −5.1% | 50 415 | 47 826 | −2 589 |

What each part saves per node, as the count of attempt 2 with that part turned off (the edits in
[`parts.json`](claude-cloud/parts.json)) less attempt 2's; a negative figure is a part that costs:

| part turned off | deep | broad | diamonds |
|---|---:|---:|---:|
| R (`ended_control` keeps nothing) | 577 212: 109 | 7 473 677: −52 | 195 057: 83 |
| S (`SmallVec<[NodeRef; 0]>`) | 586 432: 201 | 7 500 520: −25 | 198 919: 212 |
| V (no replacement in place; the comparison stays in place) | 581 172: 148 | 7 627 314: 102 | 197 106: 151 |

- **`deep` saves 455 per run** (−7.4%): below the predicted 550–800 (−9% to −13%), above the
  disproof threshold of 300. The three parts add up to it (458). `tree` saves 649 per run, inside
  its prediction; `diamonds` 288 and `broad` 86, below theirs. `avoidable` (−0.1%) and `create`
  (−1.0%) are as predicted.
- **Where it went** on `deep`, from line-table profiles of the parent and the branch (the
  `lines-parent` and `lines-a2` binaries, `callgrind_cost.py`, per run): the allocator 652 → 222
  (`malloc` 3.66 → 0.85 calls per run under callgrind, which spawns more tasks than a native run)
  and `memcpy` 234 → 179; by phase, "fast path and run tasks" 924 → 690 (the control made and
  dropped), "value storage and equality" 418 → 282, "releases and decide" 735 → 611 (the `spawns`
  vector), against "gathered work" 600 → 675 (+75, the `SmallVec`'s handling in `Work` and
  `drain_deferred`), "run poll scaffolding" 721 → 742 and locks and once cells 75 → 109 by kind.
  The phases that lost the allocations save 565 per run, but about 110 of it comes back as the
  code that avoids them: the reset and renewal of a control, the
  `SmallVec`'s inline checks, and the cell's read lock held over the comparison.
- **`diamonds`** (per run: allocator 771 → 452, "fast path and run tasks" −180, "value storage and
  equality" −136, against "gathered work" +84 and "run poll scaffolding" +42) saves less than
  `deep` because a diamond's top readies two runs in one step, which still allocate. Its parts add
  up to more than the whole (446 against 288): turning S off with an inline capacity of 0 makes
  every spawn grow a buffer one run at a time, which costs more than the parent's `Vec`, so the
  parts are each measured against attempt 2, not against the parent.
- **`broad`** gains only V. Its leaves ready no runs, so S has nothing to save, and its source's
  step readies 1 000 runs, which allocate as before (S's −25 is within `broad`'s noise). R costs 52
  per run under callgrind: the fast path's budget of 50 µs runs out after a few runs under
  valgrind, after which each remaining leaf is handed a task of its own (`hand_on` after heavy
  runs), whose run makes a new control and resets its own for no run to take. Natively the leaves
  run 16 to a runner within the budget, and R removes 1.1 allocations per fan-out child (above), so
  `broad`'s count understates what R does natively; only time can tell, below.

### Time

Medians of the repeats' medians in µs per iteration, with the fastest and slowest sample over every
repeat; the system allocator; the branch binary `instructions.py` left (built at `632f26b`, its tree
dirty only with research files). Against the parent, from [`claude-cloud/ab.json`](claude-cloud/ab.json)
(`ab_time.py`, interleaved, 5 repeats):

| case | CPUs | parent | branch | ratio | parent range | branch range | by the overlap rule |
|---|---:|---:|---:|---:|---|---|---|
| deep | 1 | 79.4 | 74.0 | 0.93 | 78.6–89.1 | 73.5–98.2 | within noise |
| deep | 2 | 171.0 | 163.7 | 0.96 | 138.8–207.5 | 76.4–194.5 | within noise |
| broad | 1 | 814.6 | 779.8 | 0.96 | 794.7–1 226.7 | 761.7–932.8 | within noise |
| broad | 2 | 1 196.8 | 1 093.6 | 0.91 | 860.3–1 486.4 | 720.0–1 333.2 | within noise |
| diamonds | 1 | 26.6 | 25.6 | 0.96 | 26.4–28.5 | 25.2–40.8 | within noise |
| diamonds | 2 | 112.1 | 111.4 | 0.99 | 33.4–127.6 | 86.1–151.9 | within noise |
| tree | 1 | 9.0 | 8.7 | 0.96 | 9.0–10.4 | 8.6–9.3 | within noise |
| tree | 2 | 56.0 | 56.5 | 1.01 | 42.9–61.7 | 43.5–75.8 | within noise |
| avoidable | 1 | 21.6 | 21.5 | 1.00 | 21.4–26.2 | 21.3–32.6 | within noise |
| avoidable | 2 | 93.2 | 92.1 | 0.99 | 70.4–119.4 | 71.0–104.8 | within noise |
| create | 1 | 6 523.0 | 6 473.2 | 0.99 | 6 180.2–7 250.3 | 6 149.7–8 865.2 | within noise |
| create | 2 | 15 266.1 | 15 044.0 | 0.99 | 12 505.3–20 510.7 | 7 237.9–18 259.9 | within noise |

Against `BASE`, from [`claude-cloud/ab-base.json`](claude-cloud/ab-base.json) (3 repeats; H4 and
H7 together):

| case | CPUs | BASE | branch | ratio | BASE range | branch range | by the overlap rule |
|---|---:|---:|---:|---:|---|---|---|
| deep | 1 | 96.1 | 74.1 | 0.77 | 94.8–144.2 | 73.6–97.7 | within noise |
| deep | 2 | 175.6 | 152.1 | 0.87 | 149.8–215.2 | 124.1–176.7 | within noise |
| broad | 1 | 985.1 | 797.2 | 0.81 | 955.7–1 024.4 | 753.1–1 123.6 | within noise |
| broad | 2 | 1 417.3 | 1 082.0 | 0.76 | 924.1–1 608.2 | 683.7–1 196.4 | within noise |
| diamonds | 1 | 31.7 | 25.5 | 0.80 | 31.4–41.0 | 25.3–26.3 | **apart** |
| diamonds | 2 | 121.4 | 111.7 | 0.92 | 81.9–145.7 | 65.7–141.0 | within noise |
| tree | 1 | 10.4 | 8.6 | 0.83 | 10.3–10.9 | 8.6–10.0 | **apart** |
| tree | 2 | 60.8 | 43.1 | 0.71 | 13.5–77.3 | 10.3–63.9 | within noise |
| avoidable | 1 | 22.6 | 21.6 | 0.95 | 22.4–29.8 | 21.4–22.0 | **apart** |
| avoidable | 2 | 81.3 | 94.3 | 1.16 | 56.6–112.3 | 62.2–125.0 | within noise |
| create | 1 | 6 671.7 | 6 352.0 | 0.95 | 6 356.1–8 030.9 | 6 098.0–6 821.4 | within noise |
| create | 2 | 14 920.3 | 14 224.3 | 0.95 | 8 070.6–19 249.9 | 8 191.5–17 134.6 | within noise |

- **Against the parent every row is within noise** by the protocol's rule. At 1 CPU the medians fall
  7% on `deep` (predicted 5–10%) and 4% on `broad`, `diamonds` and `tree` (below the prediction);
  on all four the branch's median is below the parent's fastest sample. `deep` saves 5.4 µs per
  write, 54 ns per run: 0.12 ns per instruction removed, the machine's average, so the allocator
  calls removed cost no more per instruction than the rest. `broad` falls 4% at 1 CPU where its
  instructions fall 1.1%, as R's native effect, which callgrind does not see, would have it.
- At 2 CPUs the medians move from −9% (`broad`) to +1% (`tree`), with slowest samples up to four
  times the fastest; they say nothing on their own, and nothing about traffic between cores.
- **Against `BASE`**, H4 and H7 together take 17–23% off `deep`, `broad`, `diamonds` and `tree` at
  1 CPU; on `diamonds`, `tree` and `avoidable` the ranges no longer overlap.

## Conclusion

**Verdict: adopt**, on top of H4, and combine with H5 (`run-sections`).

- **The hypothesis holds on allocations and falls short on instructions.** A synchronous run on a
  chain allocates 0.3 times instead of 3.2 and a fan-out's child run 0.5 times instead of 2.5,
  inside the predictions, and each part removes the allocation it aimed at. Instructions per run
  fall by 455 on `deep` (−7.4%), 649 on `tree`, 288 on `diamonds` and 86 on `broad`, against a
  prediction of 550–800 (350–600 on `broad`); neither disproof condition is met (0.3 allocations,
  not more than 1.2; 455, not less than 300). About 110 of the 565 instructions per run the
  change removes on `deep` come back as the code that avoids the allocations.
- **Time agrees but does not decide.** At 1 CPU the medians fall 4–7% on `deep`, `broad`,
  `diamonds` and `tree`, each below the parent's fastest sample, but every timing against the
  parent is within noise. Against `BASE`, H4 and H7 together separate on `diamonds`, `tree` and
  `avoidable` at 1 CPU.
- **Nothing in the spec is given up.** Every reuse rests on `Arc::get_mut`, so no stale holder of a
  control or a value can see it change (§7.3 item 4, §3.3); a test fails if the reset leaves the
  cancel flag; values with drop glue take the old path to the drop threads (§10.3); and the
  comparator is called with the same values, under the cell's recursive read lock (§6.4).

For the combination with H5 and adoption into `nightly`:

- **Conflicts with H5.** H7 changes `poll_run` throughout, but only mechanically: `shared` becomes
  an `Option` taken by `ended_control`, so `self.shared` and `self.state` are split borrows of the
  fields, and `prepare` and `stop` lose `self`. H5 changes `after_poll`, `finalize` and `poll_run`'s
  end. Rebasing H7 onto H5 should keep H5's logic and redo H7's renames; no step of H5's protocol
  touches the control's identity, but `end_first_poll` takes the control out of the slot, and it
  must drop it before `ended_control` runs, or R never reuses.
- **R** should hand a control on only when a run follows (`take_next` non-empty, or a runner's
  queue): that would remove the 52 per run R costs `broad` under callgrind, where most runs end
  with nothing to follow them. With that, consider whether R's ~110 per run on chains and its new
  `Option` in `RunFuture` are worth keeping, which time at more cores should decide.
- **S** costs 75–84 per run in `Work`'s handling of the `SmallVec`; a step's single readied node in
  its own field, beside a `Vec` for the rest (C6's other option), would likely keep its saving
  without that.
- **Tests, loom and mutants.** The two new tests stay. No loom model was added; one in which a
  wake list or a `retire` copy still holds a control when its run ends would document that reuse
  falls back. `reset`'s refusals and `ended_control`'s fallback only cost time when mutated to
  refuse always and will survive cargo-mutants; exclude them with a reason. Without the cancel
  flag's reset, `the_run_after_a_superseded_one_publishes` fails, so that mutant is killed.
- **Spec and changelog.** No behaviour a user sees changes. §10.3 could say that a value replaced
  in place drops as a discarded one does; the CHANGELOG needs no row.

Surprises:

- `broad` barely moves under callgrind (−1.1%) yet falls 4% in time: callgrind's slowness spends
  the fast path's budget early, so its count misses what reusing a control saves when leaves run
  together in a runner.
- The three parts add up exactly on `deep` (458 against 455) and not on `diamonds` (446 against
  288): a `SmallVec` with no inline room grows one run at a time and costs more than the `Vec` it
  replaces.
- The fan-out allocates 2.5 times per child run on the parent, not the 2.9 `docs/BENCHMARKS.md`
  records, and `create` loses 0.9 allocations per node: a chain being created runs each node right
  after the one before it, so its first runs reuse controls too.
- Attempt 1's thread spare for `spawns` and its control kept in thread state saved 66 fewer
  instructions per run on `deep` than attempt 2's inline run and loop-local control, though it
  allocated no more (0.2 against 0.3 per chain run).
