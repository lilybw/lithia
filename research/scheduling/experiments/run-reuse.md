<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# run-reuse (H7)

Branch `research/scheduling/run-reuse`, tip `21ded03`, stacked on H4 (`e756ba1`); 2026-11-30.
Engine commit `632f26b` (attempt 2).

## Question

A synchronous run allocates its `RunControl`, its parent step's `spawns` vector and a new `Arc` for
its value. Does recycling them cut allocations per chain run from about 3.2 to at most 0.5, and
`deep` by 550–800 instructions per node? Disproved above 1.2 allocations per chain run, or if `deep`
fell by less than 300 instructions per node against H4.

## Change

- R: an ended run's control, proven unique by `Arc::get_mut` and reset, passes along the fast
  path's loop to the next run.
- S: `Work::spawns` is a `SmallVec` with room for one.
- V: `commit` compares against the value in place and, for values of at most 32 bytes that drop
  inline (§10.3) and that nothing else holds, replaces it inside the existing `Arc`.

Attempt 1 kept the control and a spare `spawns` buffer in thread state instead. Two tests, among
them `the_run_after_a_superseded_one_publishes`; no TLA+ change.

## Results

claude-cloud:

- Allocations per chain run 3.2 → 0.3, per fan-out child run 2.5 → 0.5.
- Instructions per iteration against H4: `deep` −7.4% (−455 per node), `tree` −8.6%, `diamonds`
  −4.3%, `broad` −1.1%.
- Time at 1 CPU against H4: medians fall 4–7% (`deep` 79.4 → 74.0 µs per write), within noise.
  Against `BASE` (H4 and H7): `diamonds` 31.7 → 25.5, `tree` 10.4 → 8.6, `avoidable` 22.6 → 21.6
  µs, beyond noise.

## Verdict

Adopt, on top of H4; combine with H5. rc.2 rebuilt it on H6's run future, as an `Option<Frame>`
from which an ended run's control is taken, and carried the reuse into the writer's loop.

## Found on the way

- A superseded run's control does reach its successor; only the reset of its cancel flag keeps the
  flag away (§7.3 item 4). The test above fails without it; rc.2 keeps that as mutation C1.
- About 110 of the 565 instructions per run removed on `deep` come back as the code that avoids the
  allocations.
- Callgrind hides R on `broad` (−1.1% in instructions, −4% in time): under valgrind the fast path's
  budget runs out early.
- A fan-out child allocated 2.5 times on H4, not the 2.9 `docs/BENCHMARKS.md` records.
