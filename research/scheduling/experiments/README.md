<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Round 1 experiments

These files record round 1 of the scheduling research ([PROTOCOL.md](../PROTOCOL.md)), one per
experiment, condensed from the folders that held each experiment's README, diffs and raw results.
The experiment branches may be deleted: the adopted work reaches `nightly` with 1.0.0-rc.2, the
folders stay in the history at `25fa4ad`, and the core sweep on minas-tirith stays in
[comparisons](../comparisons/minas-tirith/README.md).

The scripts that made these figures (`run_all.py`, `ab_time.py`, `instructions.py`, `charts.py`,
`marketing.py` and the survey's `callgrind_cost.py`) are in the history at `4ae34a2`, the commit before
their removal; they built `crates/compare`'s harness as it was then. [research/profiling](../../profiling/README.md)
measures now: `run.py --against BASE` times two engines in turn and traces their instructions by phase.
The survey's `handoffs.py` stays: it still runs on lithia-bench's runner, and pins threads, which the
suite does not.

| experiment | hypothesis | verdict | outcome |
|---|---|---|---|
| [baseline](baseline.md) | none: the reference | measurement only | rc.1's engine with the harness, the base of every comparison |
| [writer-runs](writer-runs.md) | H1 | adopt attempt 2 | at 2 CPUs `deep`, `tree` and `avoidable` take their 1-CPU times; in rc.2 through h1h2-combined |
| [lazy-parallel](lazy-parallel.md) | H2 | inconclusive | `diamonds` at 2 CPUs −20.1% in time, within noise, and −21.5% in CPU time; combined with H1 |
| [floor](floor.md) | H3 | measurement only | a floor of 0.23 µs per node: H5–H7 worth combining, H11 later, C4 first |
| [empty-bookkeeping](empty-bookkeeping.md) | H4 | adopt | 1 905–1 966 fewer instructions per run; in rc.2 |
| [run-sections](run-sections.md) | H5 | adopt | 693–710 fewer instructions per run, TLA+ `OneEnd`; in rc.2 |
| [fewer-atomics](fewer-atomics.md) | H6 | adopt | locked instructions per run on `deep` 87.3 → 64.1; in rc.2 |
| [run-reuse](run-reuse.md) | H7 | adopt | 0.3 allocations per chain run instead of 3.2; in rc.2 |
| [settle-loop](settle-loop.md) | H8 | adopt, later a candidate | `avoidable` −8.9% in instructions, H8 as stated disproved; not in rc.2 |
| [h1h2-combined](h1h2-combined.md) | H1 + H2 | adopt attempt 4 | `diamonds` at 2 CPUs 96.7 → 29.5 µs under a new §11 rule; in rc.2 in place of H1 |
| [walk-cutoff](walk-cutoff.md) | H16 | adopt | a write cut short by `equals` costs a constant; in rc.2 |
| [rc2](rc2.md) | H4–H7, H1 + H2, H16 | adopt: rc.2's engine | about half rc.1's time at 1 CPU; `avoidable` 22.7 → 1.2 µs |
| [rc2-tla](rc2-tla.md) | H5 + H16, TLA+ | adopt | `OneEnd` and `CutOff` on in every model, the `…End` twins deleted |
