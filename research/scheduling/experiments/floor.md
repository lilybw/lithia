<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# floor (H3)

Branch `research/scheduling/floor`, tip `134d41a`, from `BASE` `876162f`; 2026-11-30. Measured at
`135d9f5`. Unsound, measurement only.

## Question

How much of a write's cost would any thread-safe engine pay, and how much is lithia's ordering and
machinery? `unordered` was to decide H11, and `sweep`'s floor on `deep` at 1 CPU (0.3 µs per node
or less) whether H5–H7 were worth combining.

## Change

Two builds behind `--cfg lithia_floor`; the default build is unchanged. `sweep` runs an outside
batch of writes as one topological sweep on the writer's thread, keeping per node the locks, the
comparator, the value swap and the stamp, and dropping entries, tokens, releases, `Work`s, tasks
and the fast path. `unordered` is today's protocol without the framing walk or release counting.
Both drop glitch freedom; both passed the harness's checks of every final value. No TLA+ work.

## Results

claude-cloud, callgrind at 1 CPU:

- `sweep`: `deep` 8 027 → 1 398 instructions per node (−82.6%); 95.0 → 23.0 µs per write at 1 CPU
  (0.23 µs per node), and 23.1 µs at 2.
- `unordered`: `deep` −5.5% per node; `avoidable` 161 640 → 15 698 instructions per write and 22.8
  → 3.4 µs at 1 CPU; `diamonds` +90.1% in instructions, 1.71× the time at 1 CPU and 3.03× at 2.
- Sycamore on the same machine: `BASE` takes 21× its time on `deep`, `sweep` 5.1×.

## Verdict

Measurement only. H5–H7 are worth combining; H11 stays later, and a cut-off before the framing walk
(C4) is the cheaper option to weigh first, which H16 ([walk-cutoff](walk-cutoff.md)) took up. rc.2
took no code from it.

## Found on the way

- Ordering pays for itself where paths rejoin: without it `diamonds` made 63 run starts per write,
  not 30.
- Only not walking helps `avoidable`: `sweep` still paid about 730 instructions per node it skipped.
- About 76% of a run's time at 1 CPU and 83% of its instructions are lithia's machinery.
- `sweep` takes the same time at 2 CPUs as at 1: the 2-CPU penalty comes from splitting a write
  across threads, not from the work per node.
