<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# tla-modeler memory

## Running TLC here
- `tlc.sh` gives Java 75% of memory: two TLC processes at once on a 7 GB container got one OOM-killed.
  Run one at a time, `--workers 1` when another job shares the machine.
- Local times on two shared cores, one worker, after 2026-12-01: MCReflow 49 min, MCAsyncChain 24 min,
  MCRecover and MCCreator 15 min, MCCreatorFramed 12 min, MCCreate 11 min, the rest under 10 min;
  MCWhole about 1 h 50 min before; MCCutAbsorb (3 writers) > 11 min, so extended.yml. MCSharedTarget
  (1.15 million states, 27-48 min on 4 CI workers) belongs on CI; MCDiamond never finishes (13.9 million
  in 270 min in CI, 2026-11-29), bounded. CI times of one model vary 1.8x between runs.
- A bounded model passes in tlc.py whenever TLC's output has no error line: on 2026-12-01 MCDiamond's
  TLC stopped after 119 of 270 min (4.77 million states) and the job said `ok`. Check the states reached.
- A background command stops after 2 h: run a long TLC sweep as several commands, not one loop.

- Iterate with `tlc.py --tier quick --jobs 2` (counts.tsv's tiers; `MODEL/D` rows are depth-bounded
  on one worker, invariants plus NotStuck): about 12 min here, against hours for the ci tier. Record
  long models' counts from a CI log with `tlc.py --record-from LOG`. `tla_mutations.py` keeps the
  README's mutation tables as code: add a row there with each new rule, and `--tier quick` says whether
  the quick tier catches it (deepen that model's row if not).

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
  uses `ReadFrom`, `LaterWrite` counts landed writes. MCLanding 51 752 states, 85 s; with
  `ReadsStamped == FALSE` it fails on loom's exact trace (58 732 states, 92 s). Body writes to targets
  and reflows stay one step.

## TLC speed (research/tla-performance/survey/profile.md, 2026-12-02)
- A LET value used inside a quantifier or `[q \in Procs |-> ...]` in an action is recomputed at each
  use: TLC's cache check (`LazyValue.getCachedValue` -> `TLCState.isSubset`, ~40 % of all CPU) fails as
  the partial next state grows. Bind costly values once with `\E v \in {expr} :`; SweepEnd's `V == Vis`
  so bound made MCReturn 4.6x faster without properties. `-Dtlc2.value.impl.LazyValue.off=true` makes
  Lifetimes ~1000x slower: never.
- Scheduling's `\A p \in Procs : WF_vars(ProcNext(p))` is 60-68 % of a whole run (ENABLED per process
  per state, the action per process per transition); the cycle check is ~0 s, `-lncheck final` no help.
- Whole runs with Terminates are bimodal (JIT): MCCutChain 83 or 123 s, MCReturn 67 or 90 s; safety-only
  runs repeat within 4 %. Pin the jar (TLA_TOOLS; the round's is scratchpad/tla2tools-pinned.jar).
- JFR: `-XX:FlightRecorderOptions=stackdepth=2048 -XX:StartFlightRecording=filename=F,settings=profile`;
  read deep stacks by streaming `jfr print --events jdk.ExecutionSample` text (its JSON runs out of memory).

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
- The scratchpad is shared with other agents' runs: keep files in a subfolder of your own.
- Mutating Scheduling.tla in place for TLC: never edit the spec while such a run holds it.
- Where the time goes (MCCutChain, one worker, 2026-12-01): 84 s with Terminates, 56 s with one WF
  over all processes, 25 s without liveness, 20 s without invariants too. AbsorbedReleased/ChangesSeen
  costs ~1 s of that, not 2x (the old note timed liveness). MCSupersede and MCCutChain are the same
  state space (node 3 has no children; clock <= 4, nextE <= 5 hold in MCSupersede).
- Probes: copy docs/tla to a scratch folder; an MC module EXTENDS the model and the cfg swaps
  INVARIANTS/PROPERTIES. Count states by condition with TLCSet registers bumped in an invariant,
  `INIT Init0` (sets them to 0) and `POSTCONDITION Post` (PrintT), one worker. SANY alone needs the
  models dir's library path, so parse errors are easier to read from a TLC run.
- `-dump dot` writes ~10-15 KB per state (full labels): dump through a FIFO into a script (Tarjan SCC
  over `a -> b` lines) above a few thousand states. The 10 small models dumped have no cycles.
- The CPU lock is not FIFO: a profiling agent's short runs can starve queued probes for an hour.
  Queue one chain of probes, not several.
- The README row "Framing upgrades the uncounted entries and records it meets" (MCCutJoin 637,
  MCCutWriteBack 415): undoing FrameStep's unframed-entry branch and `Upgrade` together fails nothing
  on rc.2's spec or later; the row's mutation was something else. Find it before citing the row.
