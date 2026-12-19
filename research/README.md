<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Research

Each folder is a concluded research round: its protocol, hypotheses and surveys, one outline per
experiment in `experiments/`, and `ADOPTION.md`, what reached `nightly`. A round runs on its hub, the
branch `<release>/research/<round>/main`, with one branch per experiment beside it. When it ends, its
experiment folders are condensed into outlines and the hub's folder moves here, on
`research-and-development`, by a merge that keeps the hub's history, so the commits the outlines cite
stay reachable after the branches are deleted
([Closing a round](OPTIMIZATION_PROTOCOL.md#closing-a-round)).

| round | question | outcome |
|---|---|---|
| [scheduling](scheduling/experiments/README.md) | where rc.1's scheduling spends its time | round 1's adopted changes reached `nightly` in 1.0.0-rc.2 ([ADOPTION](scheduling/ADOPTION.md)) |
| [ports](ports/ADOPTION.md) | ports in rc.2 (spec §7.6) | access, reserved and versions adopted, in rc.2; parent-filter rejected |
| [tla-performance](tla-performance/README.md) | how much faster TLC can check the same models | T1, T3, T5, T6, T9 and T10 in `nightly` (PR #9), 0.176 of the time; T7 adds `-checkpoint 0`, the pinned jar declined |
| [rc3-optimizations](rc3-optimizations/experiments/README.md) | where rc.3's engine spends its time, and how to cut it | 16 hypotheses adopted in 1.0.0-rc.3 (4242d12), two more replaced by counted support and inline drops: `create` 0.25×, `store` 0.32×, `deep` 0.79× at one CPU; `mesh-create` 1.49×, open for rc.4 ([ADOPTION](rc3-optimizations/ADOPTION.md)) |
| [ownership](ownership/README.md) | how nodes are let go and their values dropped without sweeps or drop threads, and whether a host-node should hold its sub-nodes | option B, counted support with local trial deletion, its repair and cascade mark, and inline drops, in 1.0.0-rc.3 (4242d12); D declined; the host as holder decided, not built; `mesh-create`'s trials and the rest in `docs/known_bugs.md` ([ADOPTION](ownership/ADOPTION.md)) |

Running: node size, for rc.4, on `rc4/research/node-size/main` (set up, not started).

## Starting a round

An optimization round follows [the optimization protocol](OPTIMIZATION_PROTOCOL.md), from the survey of
its base to the summaries that close it.

[profiling](profiling/README.md) is not a round but every round's start: one command that profiles an
engine on lithia-bench's cases, draws where its time goes, and compares two engines.

- **Base.** The hub names the commit the round starts from in its `BASE` file.
- **Baseline.** The suite's report of that commit, made on the hub at its base:
  `python3 research/profiling/run.py --label base --publish research/<round>/survey/profile/<machine>`.
  Its findings and heatmaps are where the round's hypotheses start.
- **Experiments.** Each experiment, on its own branch from the base, measures itself against it:
  `python3 research/profiling/run.py --against <BASE> --publish research/<round>/<name>/profile/<machine>`
  times the two engines in turn and traces both, and its diff is the result. With `--stages times` or
  `--stages trace` it answers one of the two in minutes.
- **New measures** go into the suite, so the next round has them too. A round on the TLA+ models times
  TLC with [tla-performance](tla-performance/README.md)'s `measure.py` instead.
