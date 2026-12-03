<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# writer-runs (H1)

Branch `research/scheduling/writer-runs`, tip `5f9dea5`, from `BASE` `876162f`; 2026-11-30. Engine
commits `3080d75` (attempt 1) and `d4c1753` (attempt 2).

## Question

If `flush` runs the synchronous runs its write readies on its own thread, instead of spawning the
first and sleeping until the last wakes it, do synchronous cases at 2 CPUs fall to near their 1-CPU
times? Disproved if at 2 CPUs `tree` or `avoidable` fell by less than 30%, or `deep` by less than
20%.

## Change

Attempt 1 gave the writer a budget of its own (no run cap, a 50 µs heavy window, 1 ms in all),
whose time constants the maintainer rejected. In attempt 2 `flush` awaits a `Writer` future: each
run spends one unit of tokio's cooperative budget, and once it is spent the writer yields and keeps
its runs for its next poll. It keeps one run at a time; a step's other runs go to runner tasks as
before. Three loom models, edge tests, kept mutations F6 and F7. No TLA+ change: `Scheduling.tla`
models runs per node, not the thread that hosts them.

## Results

Attempt 2 against `BASE`, claude-cloud, µs per write, 5 interleaved repeats:

- 2 CPUs: `deep` 179.2 → 92.0 (−48.6%), `tree` 56.9 → 8.3 (−85.4%), `avoidable` 87.1 → 20.1
  (−76.9%), all beyond noise.
- 1 CPU: `avoidable` −11.6%, beyond noise; `tree` −20.1%, within noise.
- `diamonds`, `broad` and `parallel` within noise; `diamonds` at 1 CPU is 9.5% slower than
  attempt 1.
- Instructions per iteration: `deep` −5.6%, `tree` −8.3%.

## Verdict

Adopt attempt 2. ADOPTION.md later put [h1h2-combined](h1h2-combined.md) into rc.2 in place of H1
alone, so rc.2 has this `Writer` and its budget but not the one-run rule.

## Found on the way

- `BASE` hangs when two sibling bodies meet through `block_in_place` on one worker: a runner task
  holds the second behind the first. The one-run rule fixed it for the writer; h1h2-combined
  settled it by a §11 rule.
- With a task's 32-run budget, attempt 1's `deep` at 2 CPUs was back at 176.6 µs: lifting the cap
  is what moves `deep`.
- tokio 1.54.1's `block_on` gives each poll the budget of 128 that a worker gives a task.
