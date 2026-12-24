<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Tools kept from the experiments

Scripts and probe specs a later change to `docs/tla` would rerun. Each needs Java and a TLC jar named
in `TLA_TOOLS` (`target/tla2tools.jar` after any `docs/tla/tlc.sh` run, or `docs/tla/tlc.sh --jar` once
T7's pin is in), runs TLC on one worker, and works on a scratch copy, never on the tree it reads. Run
them from the repository root.

- [`audit.py`](audit.py) (T5): the bounds a Scheduling model reaches, over every reachable state:
  `TLA_TOOLS=JAR python3 research/tla-performance/tools/audit.py TREE MODEL...` prints states, depth,
  the largest `nextE` and clock, and whether a cut-rerun hook was ever made. States and depth must equal
  `counts.tsv`; then `MaxPropagationWindows` is the largest `nextE` less one, and `MaxHooks` 0 where no hook was made.
  Rerun when a change alters a model's behaviours; to find a bound a model now needs, raise its
  `MaxPropagationWindows` first (`NoAnomaly` fails a run that runs out of ids). Bounded models never finish.
- [`probe.py`](probe.py) with [`count.tla`](count.tla) (T3): appends definitions to a scratch
  `Scheduling.tla` and checks them on models, `PROPERTIES` dropped:
  `TLA_TOOLS=JAR python3 research/tla-performance/tools/probe.py TREE research/tla-performance/tools/count.tla Count,HooksHeld,SpawnOnce MODEL...`
  checks `HooksHeld` and `SpawnOnce`, which the `DrainEnd` merge rests on, and prints `count.tla`'s
  registers (states with a process before a close end, frame end, drain end or empty `T_Rec` with
  nothing left), the sizing of a merge. `PROPS=QuietStays` adds that action property; `WORK` names the
  scratch folder (default `/tmp/probe-work`). Rerun after a change to `hk`, `sp`, `hooks`, `spawned` or a
  merged step.
- [`settoseq/`](settoseq) (T6): `STS.tla` checks that `SetToSeq`'s recursion on TLC's least element
  equals TLC's `CHOOSE` over `[1..n -> S]` on every set shape the specs pass. From that folder,
  `java -cp JAR tlc2.TLC -workers 1 -metadir "$(mktemp -d)" STS` prints `TRUE` for `ints`, `tups`, `recs`,
  `uw` and `tags`; a `desc` or `neither` line names a set where they differ. Rerun when the jar moves.
- [`acyclic-toy/`](acyclic-toy) (T1): `Toy.tla` with four configurations, from that folder
  `java -cp JAR tlc2.TLC -workers 1 -metadir "$(mktemp -d)" -config C.cfg Toy`. Expected: `ATRUE` fails
  `Acyclic` (a two-state cycle), `AFALSE` holds it (a state that only stutters), `P` fails `Progress`
  (`ENABLED <<A>>_vars` is false where `A` can only stutter), `L` holds `Loose` (`ENABLED A` is true
  there). Rerun when the jar moves: `Progress` and `Acyclic` rest on these semantics.

Not kept (in the experiment folders at 691afd7): T5's `s38.py` (a one-off: S38 with `AbsorbedReleased`
dropped), T7's `startup.py` (JVM start-up flags, rejected), T10's `test.sh` (scratch clones; its cases
are in [bounded-check](../experiments/bounded-check.md)), T3's `quiet.tla` (`<>[]Quiet`, superseded by
T1), T1's baseline row lists, and the survey's probe modules.
