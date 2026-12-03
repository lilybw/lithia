<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# h1h2-combined (H1 + H2)

Branch `research/scheduling/h1h2-combined`, tip `2ccef03`, from `BASE` `876162f` (not stacked);
2026-12-01. Combines H1 attempt 2 (`d4c1753`) with H2 attempt 4 (`68b703c`); adopted build attempt
4, `081ff87`.

## Question

Does H1 remove H2's drawbacks (hand-off noise, +2–4% at 1 CPU, extra CPU on `broad`), and does H2
fix H1's `diamonds` at 2 CPUs? The maintainer decided beforehand that if so, the combination goes
into rc.2 in place of H1 alone. Pre-registered: `diamonds` at 2 CPUs −55–75%; disproved below 40%
or within noise.

## Change

- The writer, like any task, keeps every run a step readies, with no 16-run cap. H1's `Writer` runs
  them under tokio's cooperative budget; H2's measured work and heavy hint spread them.
- Attempts 1 and 2 used H1 attempt 1: attempt 1 kept H2's rescue task per body, attempt 2 a watcher
  thread polling every 1 ms. Attempt 3 rebuilt on H1 attempt 2, with the watcher.
- Attempt 4 removed the stash, rescue and watcher under a §11 rule from the maintainer: bodies never
  wait on each other outside the graph; they coordinate through nodes.
- Tests: Case N restaged, its two bodies on separate runtimes, waiting only on gates the test
  opens; eight blocked-body tests replace the six held-runs deadlock tests; F8 retired. No TLA+
  change.

## Results

Attempt 4 against `BASE`, claude-cloud, µs per write, 5 interleaved repeats:

- 2 CPUs: `diamonds` 96.7 → 29.5 (−69.5%), `deep` 151.0 → 92.5 (−38.8%), `tree` 46.4 → 8.5
  (−81.8%), `avoidable` 64.9 → 20.6 (−68.2%), all beyond noise.
- 1 CPU: `tree` 10.3 → 8.5 (−17.9%), beyond noise; `diamonds` −6.8% and `avoidable` −8.9%, within
  noise. `broad` and `parallel` are within noise at both counts.
- CPU time per write at 2 CPUs: `diamonds` 111.2 → 29.2 µs (−73.7%); `broad` +1.0% over 9
  repeats, within noise.
- Against H1 attempt 2 (attempt 3's run): `diamonds` at 2 CPUs 105.0 → 30.0 µs (−71.4%).

## Verdict

Adopt attempt 4, in place of attempt 3 and of H1 alone. rc.2 took it, with the §11 rule and its
tests.

## Found on the way

- H2's rescue task does not fit a writer on `block_on`'s thread: each rescue wakes a worker through
  the inject queue, and attempt 1 made `diamonds` 41% slower at 1 CPU.
- A watcher rescues held runs at no cost per write, but needs a thread and a timer; the maintainer
  rejected the timer.
- Under the rule a body that blocks holds up the whole step its host keeps, where `BASE` held up one
  runner's share; siblings run in parallel only when measured work or the hint spreads them.
- The held-runs hang H1 and H2 found in `BASE` is settled by the rule, not by code.
- Time constants left, deciding only where runs go: `RUNS` (32) and `SLICE` (50 µs) from `BASE`,
  H2's `BEAT` (= `SLICE`) and `HEAVY` (20 µs).
