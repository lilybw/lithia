<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# tla-modeler memory

- Branches (2026-12-03): work starts from `origin/research-and-development` and is compared with it;
  pull requests go into it, and only `research-and-development` goes to `nightly`, when the maintainer
  asks.

## Running TLC here
- `tlc.sh` fetches tlaplus' rolling `v1.8.0` only when `target/tla2tools.jar` is missing (no pin,
  the maintainer's choice): one older than 2026-11-27 lacks tlaplus #1523's liveness fix; delete
  it to refetch.
- `tlc.sh` gives Java 75% of memory: two TLC processes at once on a 7 GB container got one OOM-killed.
  Run one at a time, `--workers 1` when another job shares the machine.
- Local times, one worker, since the performance round (2026-12-03, verify/tla-performance): the quick
  tier 6 min; the 44 ci models 29 min in all, the largest MCDiamond 6 min (637 673 states), MCWhole 5
  min, MCReflow and MCAsyncChain under 1.5 min. Every model's search now finishes: MCCutKeyed 1 843 017
  states, depth 88, 17 min, kept in the extended tier (keep at least one model there, or extended.yml's
  TLC matrix is empty, which GitHub rejects). Record CI-only counts from job logs (`tlc.py
  --record-from LOG`; it also reads a CHANGED line or a finished bounded run's line).
- Since T10 `tlc.py` tells a finished bounded search (prints its figures for `--record`) from a TLC
  that died early (FAIL with exit status, memory, last lines). A SIGKILL ends TLC silently with exit
  137 through tlc.sh; an in-JVM out-of-memory prints `Error: Java ran out of memory`. Before T10 a
  complete MCDiamond search (4 770 513 states at BASE) passed as `no error within 270 min`.
- Iterate with `tlc.py --tier quick --jobs 2` (counts.tsv's tiers; `MODEL/D` rows are depth-bounded
  on one worker, invariants with `Progress`, no `Acyclic`). `tla_mutations.py` keeps the README's
  mutation tables as code: add a row there with each new rule, and `--tier quick` says whether the
  quick tier catches it (deepen that model's row if not; `--models MODEL/D` tries a bound first).
  It misses S5, S35, L2, L4 (deep) and T9's L12, L13, L16, L18 (SupportHolds/NoLeak below the
  lifetimes rows' depth 6-8); deepening those rows is open.
- Every model has at least one rule in `tla_mutations.py` (T9, S46-S59, L10-L20; S56 went into S42
  with MCPortsTold). A rule's old text must match the spec exactly once: a rewrite of a binding
  (LET to `\E x \in {e}`) or a re-indent breaks it; `tla_mutations.py --list` checks every row applies.

## The CPU lock and long chains (shared machine)
- Other agents share the scratchpad's `cpu.lock`; it is not FIFO and is often held for an hour. Run
  each TLC under `flock`, one worker. A background command's 2-hour limit counts the wait: give such
  chains `timeout` 7200000, keep each under about 90 minutes, and make them resumable (one output
  file per step, skipped once complete). Queue one uniquely named chain at a time (others pkill
  `chain1.sh`); if one dies (exit 144 seen once), requeue it.
- bash reads a script lazily: editing a running chain script can make it run a fragment. Write a new
  script instead. python under `| tee` buffers; read target/tlc logs for progress.
- Containers restart without warning: keep chain outputs in the scratchpad. The scratchpad is shared
  with other agents' runs: keep files in a subfolder of your own.
- Timing comparisons (BASE against a branch) run in CI (branch research/tla-performance/main,
  `research/tla-performance/ci_measure.py`); a CI row counts only outside 0.6-1.6 of the median ratio,
  the set outside 0.9-1.1.

## How the specs are checked (performance round, 2026-12-03)
- T1: models check `SPECIFICATION Unfair` (no fairness), the invariant `Progress` (quiet, or
  `ENABLED <<ProcNext(p)>>_vars` / `<<Internal>>_vars`) and the property
  `Acyclic == <>[][UNCHANGED vars]_vars`; `Spec` and `Terminates` stay as the statement. A new
  model's .cfg copies that. Use `ENABLED <<A>>_vars`, not `ENABLED A`: a toy where A can only stutter
  passes `ENABLED A` and fails the angle form, as weak fairness does. TLC checks an invariant with
  `ENABLED` (Progress runs everywhere). A spec change that adds a cycle (a retry loop) fails `Acyclic`
  even if it is fair-terminating: that model then needs fairness again, or a bound that breaks the cycle.
- T6: TLC re-evaluates an action's LET value at every use once a primed variable has been assigned
  (its cache compares the growing next state), even per element of `[q \in Procs |-> ...]`. Bind such
  values with `\E x \in {e} :` (same successors); a LET inside a plain expression or invariant is
  cached fine. Keep new actions in that style; the merged steps bind the work record they pass to
  `EndDrain` the same way.
  `SetToSeq` recurses on `CHOOSE y \in S : TRUE` (TLC's least): the same sequence as the old CHOOSE
  over injective functions. `-Dtlc2.tool.impl.SpecProcessor.aggressiveConstantCaching=true` gains nothing.
- T3: `Scheduling.tla` merges three bookkeeping steps into the step before them (`Closing`/`ScopeBack`
  for CloseEnd, `EndDrain`/`SetWKD` for DrainEnd, an empty T_Rec in T_Snap). A new step that leaves its
  process at a close or drain pc must go through them, or the model keeps a state the others never do.
  `HooksHeld` and `SpawnOnce` are why DrainEnd may move; a change to Settle's hooks or to who spawns
  must keep them (branch research/tla-performance/main, `research/tla-performance/tools/probe.py` with
  `count.tla`).
- Composing a step written as primed assignments: pass the post-step values (`w`, `sc`, `ow`, `lc`)
  to an operator; a later `x' = …` beside an `UNCHANGED x` silently disables the step, so move every
  variable the merged half writes out of the UNCHANGED lists. The loc a merged half reads is the first
  half's primed one (T_End sets `live = FALSE`: `loc'[p]`).
- `Quiet` is not stable: a ghost's spawned task can be picked from a quiet state (MCDispose). A
  reduction carries `<>[]Quiet` back, not `<>Quiet`; `Progress` with `Acyclic` imply both.
- With merged steps a depth-bounded row reaches further at the same D (a superset of the unmerged
  row): MCCutKeyed's quick row went from /40 to /33.
- T5: one model per state space (MCSupersede = MCCutChain, MCPortsTold ⊂ MCPortsToldFail: removed).
  `MaxEpochs` and `MaxHooks` are what an audit of every reachable state shows each model uses (branch
  research/tla-performance/main, `research/tla-performance/tools/audit.py`: an invariant recording max
  `nextE` and hook use via TLCSet/TLCGet, printed by a `POSTCONDITION`, from INIT/NEXT without
  PROPERTIES). A change to a model's behaviours must re-audit; `NoAnomaly` fails when an id or slot
  runs out.
- Removing a process, or anything that reorders successors, can change WHICH invariant TLC reports
  first for a mutation (S38: AbsorbedReleased before ScopeConsistent). Take the other invariant out
  of a scratch copy's .cfg to show the table's property still fails before calling a catch lost.
- A creator's release sweep fails nothing in MCGeneration (the released node shares its creator's
  only anchor as parent); its rule there is `Refs`' generation term (L14).

## Modelling lessons
- New features gate behind constants that are off in every existing .cfg; old counts then hold exactly.
- An undone rule that fails nothing means the model cannot reach it: MCKeyed needed its keyed node to
  depend on the creation edge alone; body reflows needed `reflowAt` set in T_Poll before ReflowRan saw them.
- ResilienceConsistent must allow transient windows (a failure, or a disposal's ghosts, not yet
  delivered): see FailUndelivered in Scheduling.tla.
- Engine bugs TLC found, each now a kept mutation: W5 a failure after a release told no child; W6 an
  absorbed change settled when its run was handed over (join_run, queue_whole); W7 framing waited on a
  ghost parent; W8 a run dropped at shutdown told no child. Also: a node disposed while being created
  kept support's self-reference (create.rs).
- 2026-12-01 (rc.2 review): `ChangesSeen` (AbsorbedReleased, DeferSeen) follows a write down chains of
  single synchronous parents. Carriers are judged by publication (`version[q] > C[parent]`), not run
  start: bodies read parents after `ranAt`. The deep clause holds only while no later outside write
  is made or delivered (`LaterWrite`, by epoch id: a reflow delivered later has an older stamp), and
  nodes with forced runs (created, keyed, reflowed, survivors) carry nothing; each of those gave false
  positives (MCReflowSync). It found W19 (uncounted release dropped though the child's version is
  newer) and W20 (`entry_carry`).
- 2026-12-01: `commit` replaced a value before taking its stamp, so a run could read a change and
  publish under an older stamp (loom `a_change_read_as_it_lands_reaches_the_end_of_the_chain`, W21).
  Fixed by stamping under the value cell's write lock (`ArcCell::replace_unique_then`/`swap_then`);
  a pre-stamp (two stamps per change) was rejected as more state for the same guarantee. TLA+:
  `Landing` splits outside writes and body items into land/stamp steps (`W_Stamp`, `T_Stamp`),
  `readAt` says from when a value may have been read, `ReadsStamped` is the engine's rule; `Carried`
  uses `ReadFrom`, `LaterWrite` counts landed writes. With `ReadsStamped == FALSE` MCLanding fails on
  loom's exact trace (S36). Body writes to targets and reflows stay one step.

## Loom models
- A node body that waits on a flag deadlocks the initial `scope.flush()` unless the flag is armed
  only after it. `node!` captures flags by reference: `wait_for(flag)`, not `wait_for(&flag)`.
- `flush_batch`'s writer polls in a loop without yielding: a body blocking on another thread after
  delivery blows loom's branch limit. Block inside the batch closure instead; a nested
  `ModelScope::new().batch(..)` inside that closure delivers a third writer without a third thread.
- Three loom threads with spinning bodies ran > 25 min; two threads take seconds.
- A window inside one engine operation (between two lock sections) needs no flags: a body that spins
  on `while *s.get() != 2 { yield_now() }` lets loom preempt the writer inside it (1 485 interleavings).
- `LITHIA_LOOM_FAST_PATH=off` is read at build time: the first run with it rebuilds (~10 min here).
- Edge tests that rely on a worker running a successor are masked since rc.2's flush runs readied
  runs itself (fast path): W6's edge test stopped catching; use loom for such orderings.

## Practice
- Cost of an engine change: `git archive BASE` and a copy of the tree into the scratchpad, a bench file
  added to each copy's crates/bench (`[[bench]] harness = false`), each built in its own target dir;
  callgrind `count CASE N` at two N for instructions, interleaved `time` runs for wall clock. A closure
  passed into a generic helper cost +16 instructions per commit until the helper was `#[inline(always)]`.
- Mutating Scheduling.tla in place for TLC: never edit the spec while such a run holds it.
- Combining experiment branches: `git diff BASE BRANCH -- docs/tla .github/scripts | git apply -3`;
  a path another branch deleted aborts the whole apply (exclude it with `':!path'`).
- Appending definitions to a module: insert before the line of `====`, not at `rindex("=====")`,
  which lands inside that line.
- The README row "Framing upgrades the uncounted entries and records it meets" (MCCutJoin 637,
  MCCutWriteBack 415): undoing FrameStep's unframed-entry branch and `Upgrade` together fails nothing
  on rc.2's spec or later; the row's mutation was something else. Find it before citing the row.
