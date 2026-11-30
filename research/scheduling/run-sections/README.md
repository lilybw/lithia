<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# run-sections

H5 in [`HYPOTHESES.md`](../HYPOTHESES.md), from P3 in [the profile](../survey/profile.md) and C2 in
[the code review](../survey/code.md). Round 1, wave 2.

**Parent:** H4 [`empty-bookkeeping`](../empty-bookkeeping/README.md), engine commit `e756ba1`, judged
*adopt*; it descends from `BASE` `876162faeaea`. This branch starts at `e756ba1`, so its own effect is
its difference from H4, and it is measured against both.

## Where a run's lock sections go today

On the parent, a synchronous run on the fast path takes its node's scheduling lock five times on the
worker, besides the writer's framing walk:

| section | where | what it does |
|---|---|---|
| release | the parent's step, `release_children` → `decide` | counts the release, decides the entry runnable, queues the run |
| start | `start_run` | takes over the ready entries, fills the run slot (§7.3 item 1) |
| snapshot | `after_poll`, first section | copies the served epochs (none for a first poll without a batch), reads `restart` and the cancel flag |
| mark | `after_poll`, second section | releases the records or folds them into entries opened meanwhile, closes the run's tokens (§7.3 item 2) |
| end | `finalize` | takes the run slot, lets go of the holdover, clears `PENDING`, queues a follow-up run, wakes gated nodes |

The mark's work is drained (the children are released) between the mark and the end, so a run also
builds three `Work`s: the start's, the mark's and the end's.

A profile of the parent (`deep`, 1 CPU, line tables, callgrind at `--fixed 10` and `110`, per run;
the parent costs 6 121 per run in all):

- `after_poll` costs 2 547 inclusive, of which its drain (the child's release, decision and
  dispatch) is 1 083 and `finalize` 441. Of the remaining 1 023, the record's release and its
  children list are 368 (`release_or_fold` 171, `address_releases` 197) and stay; the rest is the
  snapshot (two vectors collected and dropped, 85), `deliver_into` of an empty batch (99, mostly the
  empty `Batch`'s drop), token-list appends (78 here, 62 more in `poll_run`), a token add, a copy
  and `after_poll`'s own 295 instructions, both sections' locking included.
- `finalize` costs 441 inclusive: its own 259 (a third lock section, the slot taken and matched, the
  restart and cancel tests, the lineage, `PENDING`, the follow-up test, `wake_gated`), an empty
  drain (81), the run slot's move (30), the served list's iterator and drop (36), `address_releases`
  with nothing to address (17), the empty holdover (12).
- `start_run` costs 646 inclusive, 81 of them its empty drain.

## Hypothesis

**Ending a run in one section.** A run whose first poll returned (`Outcome::Ended`) with nothing to
deliver (its frame recorded no batch) ends in one section of its node's scheduling lock instead of
three: the snapshot, the mark and the end are done together, in that order, with one `Work` and one
drain instead of two. This should:

- remove about 600 instructions per run (450–700): the snapshot and its lock section, the empty
  `Batch` and `deliver_into`, `finalize`'s lock section, call, empty drain, slot move and iterator,
  one `Work`, and two token-list appends;
- so cut instructions per node on top of H4 by 7–11% on `deep` (6 121 per node), and by about the
  same absolute amount on `broad`, `diamonds` and `tree`, 6–10.5% of their larger costs per node;
- remove two of the five sections of a run's own lock, so about four locked instructions per run,
  and one more pair (an epoch's `Arc` cloned into the token list and the record's dropped);
- cut time at 1 CPU by about as much as instructions, 5–12% on those four cases, with the same
  absolute saving at 2 CPUs;
- leave `avoidable` and `create` within 2%: `avoidable` runs one node per write, and `create`'s cost
  per node (48 267) is mostly sweeps.

**Disproved** if `deep` falls by less than 300 instructions per node (5%) against H4.

**Why smaller than H5 as written.** `HYPOTHESES.md` expected −12–25% on top of H4 and set the
disproof at 10%. That estimate came from P3 and C2, made against `BASE`, where each of the two
`Work` drains this removes cost about 400 and their drop glue more (about 800 per run). H4 cut an
empty step to about 140 instructions, so dropping a `Work` now saves 140–200, not 400. And C2's
start merge (below) is left out, which takes about 200 more off the estimate. The original 10% rule
is reported beside the revised one.

## Design

### E: one section at the end of a run (`protocol/lifecycle.rs`, `run/future.rs`, `context.rs`)

1. **`Frame::take_recorded`** hands over the frame's batch only if the poll recorded one, so the
   common case builds and drops no empty `Batch`.
2. **`poll_run`** calls the new **`end_first_poll`** when the outcome is `Ended`, the run has not
   finished a poll before, and the frame recorded nothing (or only an empty batch). Every other
   poll, and every case `end_first_poll` declines, goes to `after_poll` as today, with
   `after_poll`, `finalize`, `abandon` and `retire` unchanged.
3. **`end_first_poll`** takes the node's scheduling lock once. It declines, changing nothing, unless
   the slot holds this run, the run is neither superseded (`restart`) nor cancelled, and its item,
   if it published one, need not reach epochs an earlier run released already (which takes child
   epochs, outside the lock, as `after_poll` does). Otherwise, in one section and in this order:
   - as `after_poll`'s mark: it marks the run's first poll done, takes the run slot, and for each
     served record not yet released raises its carry to the item's stamp and releases it or folds
     it into an entry opened meanwhile; it moves each record's tokens into the step's closes, so the
     epoch's `Arc` moves instead of being cloned; it addresses the releases to the node's
     subscribers;
   - as `finalize` for a run that ended without a successor: it lets go of the holdover, rotates the
     lineage, marks the node releasing if that released anything, clears `PENDING`, queues a
     follow-up run if an entry became ready meanwhile (unless `batches = WHOLE` still waits),
     wakes the nodes it gated, and records the run as under way.

   It then drains the one `Work`, clears the releasing mark as `finalize` does, and returns the
   token closes, which the caller closes once it holds no strong reference to the node.
4. **The start is unchanged.** `start_run` already is one section in the run's own task.

What the merged section skips is only what the three sections did for nothing in this case: the
snapshot (nothing to deliver into), the restart and cancel tests `finalize` repeats, the records'
second walk (all released, no tokens left), and an empty drain.

### What moves

The end's own steps (taking the slot, `PENDING`, the follow-up, waking gated nodes) used to run
after the mark's drain had released the children; now they run in the mark's section, before that
drain. Work carried out after unlocking keeps the drain's order (spec §11.4 step 1): releases,
diagnostics, cut reruns, the step's references and released generations, spawns with resumes,
wakes, then the token closes handed back. The children's spawns and a follow-up run now go out in
one dispatch, in `NodeId` order, and a released holdover goes before both, as §7.2 (Generations)
asks of a step.

So another thread can now find the node idle, its run ended, while that run's release is still
under way to its children. The spec allows that: a release is under way from the moment it is
gathered until each child has it (§7.2), children count per epoch what each parent owes them, and
§11.4 step 3 lets a later epoch run a node once its earlier run has finished. A second epoch that
becomes ready in that window queues a fresh run where it used to supersede a run that had released
already; either way the next run serves it.

### C2's start merge: considered, not attempted

C2 (a) would start a run in the release section that readies it. It is left out:

- it is not a merge of steps in their order: it starts the run before the rest of the releasing
  step is carried out (that step's other releases and its spawns), in another task's step, and
  entries that become ready before the run's first poll would supersede it instead of joining it at
  its start;
- the fast path would have to carry started runs, with their `RunControl`, through `dispatch`,
  packing and hand-on, and the TLA+ model would have to start runs inside `Decide`;
- on the parent it would save about 200 per run: `start_run`'s empty drain (81), its second
  `parent_failures` (21) and `take_generation` (19), a lock section and the `queued` flag.

### TLA+

`docs/tla/Scheduling.tla` models one step per lock section. The merged end is not a sequence of the
model's existing steps: in the model, as in the old engine, `T_Fin` comes only after the drain of
`T_Mark`'s releases. So the model changes, behind a new constant:

- **`OneEnd`** (`FALSE` in every existing model's `.cfg`, so they keep their counts exactly).
- **`T_End`**, enabled at `t_snap` when `OneEnd` holds and the first poll ended with nothing to
  deliver (no writes, reflows or creations), by a run in flight that is neither superseded nor
  cancelled, whose item need not reach released epochs. It does what `T_Snap`, `T_Rec` (with
  nothing to deliver), `T_Mark` and `T_Fin` do, in that order, in one step, and goes to `t_fdrain`,
  whose drain carries out the mark's releases and the end's spawns and resumes together. `T_Snap`
  is disabled in that case, as the engine always takes the merged path then.
- **New models** with `OneEnd = TRUE` on the graphs most at risk: `MCSupersedeEnd` (supersession
  and handover on a chain), `MCAbsorbEnd` (a join under two writers), `MCCreatorEnd` (creator order:
  the end wakes gated nodes before its children are released), and the small ones that cost
  seconds (`MCWriteBackEnd`, `MCBindingEnd`, `MCReflowBackEnd`, `MCDeferEnd`, `MCShutdownEnd`). The
  `OneEnd` versions of `MCDiamond`, `MCSharedTarget` and `MCWhole` are left for CI.

## Guarantees

None is meant to change.

- **§7.3 items 1–2.** The start is untouched. At the first item the run releases the same records,
  with the same carries and writer sets, to the subscribers it has under the lock; a record whose
  epoch the node was framed in again meanwhile is folded into that entry, which inherits the run's
  stamp and writers, exactly as `after_poll` did. The run closes its entries once it has ended.
- **§7.2, Creator order and `batches = WHOLE`.** Both are decided at a run's start, in `start_run`,
  which does not change. At the end, the follow-up test (`whole_epochs_wait`) and `wake_gated` run
  under the same lock as before, only earlier relative to the children's releases; the gated nodes'
  resumes are still carried out after the releases, in the drain.
- **§11.4 step 1.** The merged section takes no other scheduling lock: it touches the node's own
  state, its subscriber list and its lineage's record (a leaf, which `finalize` already took inside
  this lock). Nothing gathered is carried out under it.
- **§11.4 step 6.** The run's tokens go back to the caller and close after the drain has released
  the children, and after the run task has dropped its strong references, as before.
- **§7.3 item 4, §9.1.** A superseded, cancelled or torn-down run, a panic, a poll with a batch and
  any later poll take today's path unchanged.

## Results

The engine change is commit `88b05b8`. [`change.diff`](change.diff) is `git diff 876162faeaea --
crates/` (H4's change and this one); [`change-from-parent.diff`](change-from-parent.diff) is
`git diff e756ba1 -- crates/`, this experiment's own: `end_first_poll` in `protocol/lifecycle.rs`,
`end_poll` in `run/future.rs`, through which every poll ends, and `Frame::take_recorded`
in `context.rs`. The design was built as pre-registered, in one attempt. A line-table profile of
it on `deep` (5 403 per run, against the parent's 6 121) led to one refinement before the gate: the
end of a run whose body was taken already (`RunState::Done` after `prepare`) goes through `end_poll`
too, so the engine takes the one-section end exactly where the model does.

### Correctness gate

- `check.py full` passes: fmt, clippy (default, scaling bench, `--cfg lithia_loom`, each sweep
  lock), rustdoc, the workspace tests (289), the loom models with the fast path and without it (54
  each), the tool tests, the spec citations and mypy.
- No test was added. Every synchronous run in the tests now ends through `end_first_poll`, and the
  loom models already race a second write against a chain whose runs end on the worker
  (`an_inline_chain_races_a_second_write`, `a_write_during_a_run_is_never_lost`,
  `a_change_published_before_a_supersede_reaches_the_children`), so they explore the new window in
  which a node is idle while its release is still on its way. Creator order at the end is explored
  by `a_creator_decides_its_child_before_it_runs` and the other models in `creation.rs`.

### TLA+

**Why the model had to change.** The merged section is not a sequence of the model's existing
steps with nothing in between. In `Scheduling.tla`, as in the old engine, `T_Mark` goes to
`t_mdrain`, whose `DrainEnd` waits until every release `T_Mark` gathered has been carried out by a
`ReleaseStep`, and only then do `T_AfterMark` and `T_Fin` run. The engine now ends the run before
that drain. So the existing model is no longer an over-approximation of the engine, and the change
is modelled behind a new constant, `OneEnd`.

**`T_End`, action by action.** It is enabled at `t_snap` exactly when `OneEndCase(p)` holds:
`OneEnd`, a first poll, the outcome `end`, no writes or reflows (`ws = {}`) and no creations or
refreshes (`cs = {}`), the run in flight (`r.on`), neither superseded nor cancelled (`~r.restart`,
`~r.cx`), and not an item owed to epochs released already. These are the engine's conditions:
`end_poll` tests the outcome, the first poll and an empty batch, and `end_first_poll` the slot, its
`restart`, the cancel flag and the released records, under the lock. In that case `T_Snap` is
disabled, as the engine never takes the old path then. `T_End` does what these steps do in turn:

1. `T_Snap`, on its `r.on` branch: sets `snap`, `rel`, `cx = FALSE` (as `r.restart` and `r.cx` are
   false), `done` and `prot`.
2. `T_Rec`, on its first branch (`ws = {}` and `cs = {}`): only moves on to `t_mark`.
3. `T_Mark`, on its last branch. Its first branch needs an item and released epochs, which
   `OneEndCase` excludes; its second a yield; its third `cx`. So: each record not released is
   released with the item's stamp (`sv2`), into the entry opened meanwhile (`toEnt`) or as a release
   in `rl[p]` (`toRel`); every token goes into `cl[p]`; `relAt[n] = ranAt[n]`.
4. `T_AfterMark` with outcome `end`: on to `t_fin`.
5. `T_Fin`, that is `Fin(n, p, FALSE)` on the run `T_Mark` left: `r.on` and `~r.restart`, so its
   second branch, whose unreleased set is empty (step 3 released every record) and whose closes
   add nothing (step 3 took every token). It clears the run, wakes the gated nodes (`rs[p]`),
   queues a follow-up run if an entry is ready and `WholeWait` does not hold, sets `live = FALSE`
   and goes to `t_fdrain`.

The only difference from these five steps back to back is where the drain falls: the mark's
releases and the end's resumes and spawns are carried out together at `t_fdrain`, after the end,
instead of the releases at `t_mdrain` before it. `T_End` changes no other variable.

**Old models keep their counts.** Where `OneEnd` is false, `OneEndCase` is false: `T_End` is never
enabled and the conjunct added to `T_Snap` is true, so the next-state relation of every existing
model is the one it had. Every Scheduling model's `.cfg` sets `OneEnd = FALSE`. Rerun here, six keep
their recorded counts exactly (below); the rest were not rerun, as the relation is unchanged.

| model | `OneEnd` | states | depth | time (1 worker, shared) |
|---|---|---:|---:|---:|
| `MCSupersede` | off | 265 525 (as recorded) | 77 | 11 min |
| `MCBinding`, `MCDefer`, `MCReflowBack`, `MCShutdown`, `MCWriteBack` | off | 1 145, 935, 1 278, 1 718, 2 645 (as recorded) | | 3–5 s each |
| `MCSupersedeEnd` | on | 38 671 | 49 | 68 s |
| `MCAbsorbEnd` | on | 38 671 | 49 | 71 s |
| `MCCreatorEnd` | on | 273 555 | 63 | 12 min |
| `MCAsyncChainEnd` | on | 466 741 | 91 | 13 min |
| `MCGeneratorEnd` | on | 200 947 | 69 | 5 min |
| `MCWriteBackEnd`, `MCBindingEnd`, `MCReflowBackEnd`, `MCDeferEnd`, `MCShutdownEnd` | on | 1 277, 935, 651, 850, 1 037 | | 3–5 s each |

Left for CI (`extended.yml`): `MCDiamondEnd` (bounded, 270 min, as `MCDiamond`), `MCSharedTargetEnd`
and `MCWholeEnd`, with no recorded counts yet (`tlc.py` reports them as new and passes them if they
find no error; `--record` then records them). None of the `…End` models is in `ci.yml`'s matrix
yet; adoption should add them.

Undoing `T_End`'s rules, one at a time:

- Not waking the nodes the run gated fails `Terminates` on `MCCreatorEnd` in 3 minutes, so the
  model reaches a one-step end of a creator with a node gated on it.
- Not queuing a follow-up run fails nothing on `MCSupersedeEnd`, `MCAsyncChainEnd`, `MCGeneratorEnd`
  or the five small `…End` models. In none of them is an entry left waiting on a synchronous run
  that ends at its first poll: that needs the node reflowed while its run is in flight, or a third
  epoch reaching a protected replacement run. The rule is `finalize`'s, copied unchanged, but no
  model here checks it at a one-step end; adoption should add one that does.

### Instructions per iteration

Release builds without line tables, 1 CPU, every thread, callgrind at `--fixed 10` and `110`. Against
the parent, from [`instructions/claude-cloud-parent.json`](instructions/claude-cloud-parent.json):
H4's harness binary and this branch's, counted one after the other with `instructions.py`'s
`per_iteration`. "Nodes" as in the profile: the runs a write makes; `avoidable` counts the node
that runs and the 100 it settles; `create` makes 1 000 nodes per iteration.

| case | nodes | parent | branch | change | parent per node | branch per node | per node |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep | 100 | 611 967 | 542 685 | −11.3% | 6 120 | 5 427 | −693 |
| broad | 1 000 | 7 614 957 | 6 916 504 | −9.2% | 7 615 | 6 917 | −698 |
| diamonds | 30 | 201 194 | 180 014 | −10.5% | 6 706 | 6 000 | −706 |
| tree | 8 | 58 210 | 52 543 | −9.7% | 7 276 | 6 568 | −708 |
| avoidable | 101 | 152 428 | 151 705 | −0.5% | 1 509 | 1 502 | −7 |
| create | 1 000 | 48 293 558 | 47 583 873 | −1.5% | 48 294 | 47 584 | −710 |

Against `BASE`, from [`instructions/claude-cloud.json`](instructions/claude-cloud.json)
(`instructions.py --machine claude-cloud`), so H4 and H5 together:

| case | BASE | branch | change | BASE per node | branch per node | per node |
|---|---:|---:|---:|---:|---:|---:|
| deep | 802 259 | 542 848 | −32.3% | 8 023 | 5 428 | −2 595 |
| broad | 9 554 317 | 6 898 645 | −27.8% | 9 554 | 6 899 | −2 655 |
| diamonds | 258 770 | 180 050 | −30.4% | 8 626 | 6 002 | −2 624 |
| tree | 74 494 | 53 199 | −28.6% | 9 312 | 6 650 | −2 662 |
| avoidable | 161 849 | 151 634 | −6.3% | 1 602 | 1 501 | −101 |
| create | 50 387 261 | 47 602 182 | −5.5% | 50 387 | 47 602 | −2 785 |

- **Every run saves about 700 instructions** (693–710), whatever the graph's shape and including
  `create`'s runs, as a fixed cost per run should. That is at the top of the predicted 450–700. As
  shares: −11.3% on `deep`, just above the predicted 7–11%; −9.2% to −10.5% on the other three,
  within their predicted 6–10.5%.
- `avoidable` saves 7 per touched node: its one run per write saves about 700, and its 100 settled
  nodes do not run.
- **Repeatability.** The branch was counted twice, once for each file: `deep`, `diamonds`,
  `avoidable` and `create` agree within 0.05%, `broad` within 0.3%, and `tree` differs by 1.2%
  (656 per write). The parent's `tree` also differs from H4's own count (58 896) by 1.2%. `tree` is
  8 runs per write, so one task spawned more or less under valgrind (the fast path's budget, profile
  §6) moves it that much. Paired within one file, as above, its saving per run is the same as
  elsewhere.
- **Where it went** on `deep`, from line-table profiles of the parent and the branch
  (`callgrind_cost.py`, per run; `end_first_poll` is not in its phase table, so its own code counts
  in "run poll scaffolding"): "delivery after a poll" 438 → 0 and "run end" 322 → 0, against "run
  poll scaffolding" 717 → 985 (+268); gathered work 599 → 518 (one empty drain fewer); epoch tokens
  503 → 416 (two token-list appends and an `Arc` clone fewer); the writer's delivery 580 → 539 (no
  `deliver_into` of an empty batch); releases and decide 735 → 718. Without its drain,
  `end_first_poll` costs 747, where `after_poll` and `finalize` cost 1 383 without theirs.
- **Locked instructions** (`lock`-prefixed or `xchg`, executions summed per address from callgrind's
  `--dump-instr=yes` against `objdump -d` of each binary, as the profile counted them; `deep`, per
  run): 91.2 on the parent, 81.3 on the branch, −9.9, against about −6 predicted.

### Time

Medians of the repeats' medians in µs per iteration, with the fastest and slowest sample over every
repeat; the system allocator; the two release builds `instructions.py` left (the branch's built at
`88b05b8`, its tree dirty only with research files). Against the parent, from
[`claude-cloud/ab.json`](claude-cloud/ab.json) (`ab_time.py`, interleaved, 5 repeats):

| case | CPUs | parent | branch | ratio | parent range | branch range | by the overlap rule |
|---|---:|---:|---:|---:|---|---|---|
| deep | 1 | 79.4 | 71.4 | 0.90 | 78.6–89.4 | 70.7–86.5 | within noise |
| deep | 2 | 162.8 | 120.6 | 0.74 | 83.1–213.9 | 72.9–273.4 | within noise |
| broad | 1 | 820.6 | 751.0 | 0.92 | 786.6–937.5 | 715.9–974.6 | within noise |
| broad | 2 | 1 234.3 | 1 123.4 | 0.91 | 742.5–1 596.1 | 934.4–1 541.0 | within noise |
| diamonds | 1 | 26.7 | 24.4 | 0.91 | 26.4–43.4 | 24.1–28.0 | within noise |
| diamonds | 2 | 101.7 | 106.4 | 1.05 | 33.2–153.5 | 29.8–142.2 | within noise |
| tree | 1 | 9.1 | 8.5 | 0.94 | 9.0–10.2 | 8.4–13.1 | within noise |
| tree | 2 | 52.0 | 52.1 | 1.00 | 11.1–64.1 | 24.2–77.8 | within noise |
| avoidable | 1 | 21.6 | 21.7 | 1.00 | 21.3–26.4 | 21.5–28.9 | within noise |
| avoidable | 2 | 91.9 | 88.3 | 0.96 | 62.2–114.1 | 62.2–105.8 | within noise |

Against `BASE`, from [`claude-cloud/ab-base.json`](claude-cloud/ab-base.json) (3 repeats; H4 and
H5 together):

| case | CPUs | BASE | branch | ratio | BASE range | branch range | by the overlap rule |
|---|---:|---:|---:|---:|---|---|---|
| deep | 1 | 95.1 | 70.9 | 0.75 | 94.3–97.8 | 70.4–80.6 | **apart** |
| deep | 2 | 148.4 | 121.1 | 0.82 | 146.6–239.6 | 118.9–195.0 | within noise |
| broad | 1 | 968.4 | 722.2 | 0.75 | 956.7–1 070.8 | 708.8–1 075.2 | within noise |
| broad | 2 | 924.2 | 717.8 | 0.78 | 858.7–1 405.4 | 668.0–1 020.9 | within noise |
| diamonds | 1 | 31.6 | 24.3 | 0.77 | 31.4–36.4 | 24.1–24.7 | **apart** |
| diamonds | 2 | 100.0 | 89.4 | 0.89 | 71.4–122.2 | 82.6–102.2 | within noise |
| tree | 1 | 10.4 | 8.4 | 0.81 | 10.3–11.1 | 8.3–8.7 | **apart** |
| tree | 2 | 46.4 | 42.7 | 0.92 | 37.4–49.0 | 38.9–53.1 | within noise |
| avoidable | 1 | 22.6 | 21.6 | 0.96 | 22.4–28.9 | 21.5–22.9 | within noise |
| avoidable | 2 | 66.2 | 63.8 | 0.96 | 55.5–79.4 | 53.5–83.0 | within noise |

- **Against the parent every row is within noise** by the protocol's rule, as H4's were against
  `BASE`. At 1 CPU the medians fall 6–10% on `deep`, `broad`, `diamonds` and `tree`, inside the
  predicted 5–12%, and on all four the branch's median is below the parent's fastest sample.
  `deep` saves 8.0 µs per write, 0.08 µs per run: about 0.115 ns per instruction removed, the
  machine's average (H4's cheaper instructions saved 0.085 ns each).
- At 2 CPUs the medians move from −26% (`deep`) to +5% (`diamonds`), with ranges up to three times
  their medians wide; they say nothing on their own.
- **Against `BASE`**, H4 and H5 together take 19–25% off `deep`, `broad`, `diamonds` and `tree` at
  1 CPU, and on `deep`, `diamonds` and `tree` the ranges no longer overlap.

## Conclusion

**Verdict: adopt**, on top of H4.

- **The hypothesis holds.** Ending a run whose first poll returned with nothing to deliver in one
  lock section saves 693–710 instructions per run on `deep`, `broad`, `diamonds`, `tree` and
  `create`'s runs, at the top of the predicted 450–700 and more than twice the disproof threshold
  (300 on `deep`). It takes `deep` −11.3%, `diamonds` −10.5%, `tree` −9.7% and `broad` −9.2%
  against H4. By H5's original rule (disproved under 10%), `deep` and `diamonds` pass and `broad`
  and `tree` fall just short; that rule assumed the `Work` savings H4 had already taken. It also
  removes 9.9 of the parent's 91.2 locked instructions per run on `deep`.
- **Time agrees but does not decide.** At 1 CPU the medians fall 6–10% on those four cases, each
  below the parent's fastest sample, but by the protocol's overlap rule every timing against the
  parent is within noise. Against `BASE`, H4 and H5 together now separate on `deep`, `diamonds` and
  `tree` at 1 CPU (−19% to −25%).
- **Nothing in the spec is given up, but the protocol's order changes.** A run's end (its slot
  taken, `PENDING` cleared, a follow-up queued, gated nodes woken) now comes before the drain that
  releases its children, not after it. The spec allows it (a release is under way until each child
  has it, §7.2; pipelining, §11.4 step 3), and the start, the release itself, and the token close
  after the drain (§11.4 step 6) are unchanged. The TLA+ model did not allow it, so it gained
  `OneEnd` and `T_End`; every existing model keeps its count with `OneEnd` off, and ten new
  `…End` models pass with it on.

For adoption into `nightly`, as one pull request with full verification:

- **TLA+.** Run `MCDiamondEnd`, `MCSharedTargetEnd` and `MCWholeEnd` in `extended.yml` and record
  the last two; add the `…End` models to `ci.yml`'s matrix. Since the engine now always takes the
  one-section end, consider turning `OneEnd` on in every model and recording the moved counts
  instead of keeping both sets. Write a model that leaves an entry waiting on a synchronous run that
  ends at its first poll (a reflow of a node whose run is in flight, or a third epoch reaching a
  protected replacement run): no model here reaches the end's follow-up run.
- **Spec and changelog.** `docs/tla/README.md` is updated here; the spec is not. §11.4 step 8's
  list of what TLC checks still holds; the CHANGELOG needs a row for the model's new step (found by
  "research H5"). No behaviour a user sees changes, so no other spec section moves.
- **Tests.** No new test: every synchronous run in the suite now ends through `end_first_poll`, and
  the loom models race second writes and creators against it. A loom model naming the new window (a
  node idle, its release not yet delivered, while a second write frames it) would document it.
- **Mutants.** `end_first_poll`'s declining conditions (`restart`, the cancel flag, released
  epochs with an item) each fall back to the old path, so a mutant that always declines only costs
  time and will survive; exclude it with a reason, as H4's guards.
- **Combining.** H6 and H7 change code next to this (`after_poll`, `finalize`, `poll_run`, the
  run's `Arc`s); taken from H4 too, they will conflict here and should be rebased onto it.

Surprises:

- The saving per run is the same, about 700, in every case, `create` included: the merged end is
  a fixed cost per run that no shape changes.
- `deliver_into` of an empty batch cost 99 instructions per run on the parent, mostly the drop of
  an empty `Batch` that `poll_run` built only to hand over.
- The `…End` models have one seventh of the states of the chain models they copy (`MCSupersede`
  265 525 → 38 671): a run's end goes from five steps with a drain between them to one.
- `MCSupersedeEnd` and `MCAbsorbEnd` have the same count, 38 671 at depth 49, as `MCSupersede` and
  `MCAbsorb` share 265 525 at depth 77.
- No model reaches the follow-up run at a one-step end: removing it fails nothing.
- `tree`'s instruction count varies by 1.2% between runs of one binary, not 0.1%: 8 runs per write
  are few enough that one task spawned more or less under valgrind shows.
