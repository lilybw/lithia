<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# tla-modeler memory

## Running TLC here
- `tlc.sh` gives Java 75% of memory: two TLC processes at once on a 7 GB container got one OOM-killed.
  Run one at a time, `--workers 1` when another job shares the machine.
- Local times on two shared cores, one worker, after 2026-12-01: MCReflow 49 min, MCAsyncChain 24 min,
  MCRecover and MCCreator 15 min, MCCreatorFramed 12 min, MCCreate 11 min, the rest under 10 min;
  MCWhole about 1 h 50 min before; MCCutAbsorb (3 writers) > 11 min, so extended.yml. MCSharedTarget
  (1.15 million states, 17 min on 4 CI workers) belongs on CI; MCDiamond never finishes (26 million in 4 h in CI), bounded.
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
- Open, not modelled: `commit` (graph/node.rs) replaces a value before taking its stamp, so a run can
  read a change and publish with a stamp older than it; then no stamp test can tell it absorbed the
  change. Loom shows it; the spec writes atomically. Needs a stamp taken before the value is visible
  without breaking "stamped <= ran_at => visible" (two stamps per change, or similar).

## Loom models
- A node body that waits on a flag deadlocks the initial `scope.flush()` unless the flag is armed
  only after it. `node!` captures flags by reference: `wait_for(flag)`, not `wait_for(&flag)`.
- `flush_batch`'s writer polls in a loop without yielding: a body blocking on another thread after
  delivery blows loom's branch limit. Block inside the batch closure instead; a nested
  `ModelScope::new().batch(..)` inside that closure delivers a third writer without a third thread.
- Three loom threads with spinning bodies ran > 25 min; two threads take seconds.
- Edge tests that rely on a worker running a successor are masked since rc.2's flush runs readied
  runs itself (fast path): W6's edge test stopped catching; use loom for such orderings.

## Practice
- The scratchpad is shared with other agents' runs: keep files in a subfolder of your own.
- Mutating Scheduling.tla in place for TLC: never edit the spec while such a run holds it.
- ChangesSeen makes TLC ~2x slower per state (MCCutChain 50 769 states in 85 s on one worker).
- The README row "Framing upgrades the uncounted entries and records it meets" (MCCutJoin 637,
  MCCutWriteBack 415): undoing FrameStep's unframed-entry branch and `Upgrade` together fails nothing
  on rc.2's spec or later; the row's mutation was something else. Find it before citing the row.
