<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# lazy-parallel (H2)

Branch `research/scheduling/lazy-parallel`, tip `2ca4a6b`, from `BASE` `876162f`; 2026-11-30.
Measured build: attempt 4, `68b703c`.

## Question

If a step keeps the runs it readies in one task, spreading them only once their measured work is
worth a beat (50 µs), does `diamonds` at 2 CPUs fall 15–30% while `parallel` holds? Disproved if it
did not fall beyond noise, or by less than 10%.

## Change

A step keeps every run it readies, with no 16-run cap; the budget reads the clock after the first
run and every 4 runs, and splits what it holds into runner tasks once it measures a beat's worth.
Attempt 2 added a stash and rescue task for runs held behind a body that blocks through
`block_in_place`; attempt 3 a one-bit `Heavy` hint (a run of 20 µs or more), so a small step with a
known-heavy run spreads at once; attempt 4 made the hint cheaper. No TLA+ change.

## Results

Attempt 4 against `BASE`, claude-cloud, 5 interleaved repeats:

- `diamonds` at 2 CPUs: 109.4 → 87.4 µs per write (−20.1%), within noise; it fell in all 7
  interleaved runs over the attempts.
- CPU time per write, same case: 116.6 → 91.5 µs (−21.5%), beyond noise.
- 1 CPU: `diamonds` +3.4%, `broad` +3.0%, within noise: the guard rails' cost.
- `parallel` within noise; `broad`'s CPU at 2 CPUs +16.0%, within noise.

## Verdict

Inconclusive: disproved by its own rule, though `diamonds` moved as predicted every time. Combine
with H1. rc.2 took the measured spreading and the hint through [h1h2-combined](h1h2-combined.md),
without the stash and rescue.

## Found on the way

- Keeping a step in one task deadlocked validation Case N, whose siblings meet through
  `block_in_place`; `BASE` does too on one worker. The README offered the rescue as a fix for
  `BASE`; h1h2-combined settled it by a §11 rule instead.
- Measured work misses small heavy fan-outs: two 5 ms siblings ran one after the other (10.1 ms
  against `BASE`'s 5.1 ms) until the hint.
- Reading the hint for 1 000 nodes on the writer's thread cost `broad` about 6 points at 2 CPUs, so
  only steps of at most 16 runs read it.
- `broad`'s extra CPU came from a rescue task per runner poll waking the parked worker.
