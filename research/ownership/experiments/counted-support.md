<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `counted-support`: option B and inline drops in the engine

Branch `research/ownership/counted-support` (tip `ee2c107`) from BASE `af703d4`; pre-registered at
`a2da3f2`. Measured on `cloud`, two shared vCPUs, with `research/profiling/run.py`, the two engines timed in
turn; instructions, locked instructions and allocations are one iteration's, from callgrind and DHAT at one
CPU. Stages 1 and 2 were *unsound, measurement only* (`085b1b4`) until stage 3 built the model's repair.

**Hypothesis.** Support decided by a count per node, with local trial deletion for nodes that may lie on a
loop, keeps every rule of spec §10 without the sweep lock or a process-wide mode, and lets go more cheaply
where sweeps dominate. *Disproved* ([options.md](../design/options.md) §7) by any of: (1) a race between a
trial and an increment that only a process-wide lock closes; (2) `create` falling by less than 61% of its
instructions with a writer elsewhere; (3) more than one fall in ten starting a trial in graphs with loops,
or trials walking more nodes than sweeps; (4) 32 threads letting go of independent hubs waiting more than a
tenth of their time; (5) a validation case leaking under `live_nodes`.

## Change

- **Cases** (`9f9a68f`): `write-loop` (1 000 stores with a handle-less synchronizer each, half writing back
  into the store), `hub-drop` (a hub and 10 000 handle-less watchers), `rerun-children`, `create-writer`,
  `mesh-create` (16 sources bound by effects that write all the others through a captured `Vec`), and
  counters of falls, candidates, trials and rises.
- **Stage 1, counted support** (`7f51f48`; kept mutations `6854c05`): each node counts its support edges from
  supported nodes; its flags change only under its own scheduling lock, which applies ±1 to every node its
  edges reach; targets settle from a worklist, one lock at a time. Writers spread two marks; a looped fall
  makes a candidate; trials at the operation's end claim looped nodes and let go of what only the loop
  counts. The sweep lock, `SWEEPING`, `LET_GO`, `ANY_SCOPED`, searches and walks go.
- **Stage 2, drops inline** (`ad56066`): a payload drops where the thread first holds no lithia lock, under
  `catch_unwind`, in its node's runtime context; the drop threads and their watcher go.
- **Stage 3, the repair** (`4975979`, tests `84d246a`): [counted-model](counted-model.md)'s H1 and rise side,
  and trials flagged by increments that reach their claims; the trial's second read and H2 left out. The
  loom model `an_absorbed_rise_finishes_the_cascade_below_it` builds the model's race: it fails on stage 2
  (5 nodes live where 7 belong) and without the walk (kept mutation R3), and passes on stage 3.
- **Field paths** (`b3f27f6`): a dependency used only through field paths is classified by them, so
  `node!(|user.id| user.name.set(…))` gets a writer edge to `name` alone (kept mutation N2).

Stage 1's gate dropped two mutations no test caught: S4 (a scoped node still counting its in-edges) and R2
(a younger trial dropping its candidates). Stage 3 brought both back with the tests they lacked,
`a_scoped_writer_without_handles_supports_none_of_its_targets` and
`a_younger_trial_hands_over_a_loop_beyond_the_older_one`.

## Result

Stage 2, counted support with drops inline, against BASE (stage 1's figures are in the full folder):

| case | time, 1 CPU | time, 2 CPUs | instructions | lifetime and support | allocations |
| --- | ---: | ---: | ---: | --- | ---: |
| create | 0.28× | 0.15× | −69.1% | 39.31 M → 5.30 M | 31 568 → 15 087 |
| create-writer | 0.28× | 0.15× | −69.0% | 39.23 M → 5.30 M | 31 569 → 15 086 |
| store-create | ≈0.37× | 0.64× | −8.4% | 0.77 M → 0.64 M | 2 148 → 2 255 |
| write-loop | ≈0.83× | ≈0.56× | +33.6% | 24.93 M → 41.32 M | 47 093 → 83 092 |
| hub-drop | 0.50× | 0.43× | −9.7% | 65.63 M → 49.06 M | 122 330 → 132 296 |
| rerun-children | ≈1.01× | ≈0.88× | +1.1% | 40.63 M → 41.35 M | 103 372 → 102 303 |
| mesh-create | ≈1.53× | ≈0.95× | +50.3% | 0.87 M → 2.88 M | 3 962 → 5 742 |
| deep, broad, store (controls) | ≈0.99–1.02× | ≈0.99–1.01× | −0.4% to −0.1% | | unchanged |

- **No loop, no trial.** Chains, stores, hubs and reruns let go by counts alone, and a writer elsewhere
  changes nothing, since no mode is process-wide.
- **Loops cost more.** `write-loop`: 20% of falls started a trial, as even the path synchronizer had a writer
  edge to `id` (`node!` captured the dependency whole); with the field-path fix 13.3%, two nodes walked a
  trial and two a rise against the sweeps' three, +12.2% instructions against BASE. `mesh-create`: 11.1% of
  falls, 17 nodes a trial against the sweeps' 1.5 a sweep, one trial for each of its 32 handles.
- **Inline drops** are what made `hub-drop` and `store-create` faster: the drop threads' wakes cost them
  more than their instructions (`hub-drop` 10.5 ms in the kernel and 13 982 switches an iteration at one CPU,
  none after).
- **Stage 3's walk** moved no time beyond noise; where writers register it cost what the sweeps did
  (`write-loop` 3.9 M instructions against the sweeps' 3.6 M), half of it a hashed visited set.

## Verdict

| threshold | verdict |
| --- | --- |
| 1. a race only a process-wide lock closes | not met at stage 3: the model's race was in stages 1 and 2, and the repair is per node |
| 2. `create` −61% with a writer elsewhere | not met: −69.0% |
| 3. trials in graphs with loops | **met**: `write-loop` 13.3% of falls, `mesh-create` 11.1% with 11 times the sweeps' walk; option C by the round's rule |
| 4. 32 threads letting go of hubs | not measured: needs 16 cores |
| 5. a leak | not met: none at any stage |

Without loops B does what it promised; with loops it pays more than sweeps wherever a loop's nodes lose
their handles one at a time. Inline drops stand on their own.

**Decided:** adopt B with its repair and inline drops, folded into the rc.3 optimization round (the
maintainer, 2026-12-10), replacing creation-sweeps' trust and drop-wakes' pool there: applied as `9e91be6`,
the walk's visited nodes in a list as `c02e6b4`, the cascade mark as `3b5ab30`, the field-path fix as
`f631d37`; merged into `research-and-development` as `4242d12`, 1.0.0-rc.3. Adopted with threshold 3 met; its
cost, `mesh-create`'s trials, is handed on below.

**Left at the end, and where it went:**

- The walk's hashed set and a "cascade in flight" bit: done in rc.3 (`c02e6b4`, `3b5ab30`).
- `mesh-create`'s trials, `write-loop`'s trials that end at an anchored neighbour, a `move` body's
  dependency still captured whole, and the scaling rows of threshold 4: `docs/known_bugs.md`, Performance.
  The scaling rows, named `let-go` since rc.3, from each engine's checkout:
  `LITHIA_BENCH=last-handle,let-go,let-go-10,let-go-100,let-go-kept,let-go-turns,churn
  LITHIA_BENCH_THREADS=1,2,4,8,16,32 LITHIA_BENCH_PIN=spread cargo bench -p lithia-bench --bench scaling`;
  at 32 threads, `1 − t(1) / t(32)` of a hub's drop is the share spent waiting.
- A payload still boxed to be gathered, which a drop that runs at once could skip: not taken further.

Full folder, with the README, `change.diff` (`git diff af703d4 b3f27f6 -- crates/`) and every profile:
`research/ownership/counted-support/` at `c6b5521`.
