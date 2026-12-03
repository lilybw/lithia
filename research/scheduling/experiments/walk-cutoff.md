<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# walk-cutoff (H16)

Branch `research/scheduling/walk-cutoff`, tip `1f79d81`, stacked on H4 (`e756ba1`); 2026-12-01.
Engine and TLA+ commit `e26de61`.

## Question

If writes below a source with no join under it go unframed, and a release opens a child's entry
only when it carries a change, does a write cut short by `equals` cost a constant? Disproved if
`avoidable` fell by less than 40% in instructions against H4, or cost more than twice as much with
10 000 nodes below the reader as with 100.

## Change

A source keeps a monotone *solo* flag, cleared when a join or `batches = WHOLE` node is linked below
it. A batch of writes only reaches a solo region unframed: it records a wave on the source and sends
uncounted releases. A link or seed under a wave still under way frames it again (Case N). TLA+: a
constant `CutOff`, off in the old models, and eleven `MCCut…` models, five of them left for CI. A
loom model of Case N (kept mutation W9).

## Results

claude-cloud, against H4:

- `avoidable` 152 268 → 13 107 instructions per write (−91.4%), below `floor`'s `unordered`
  ceiling of 15 698; 21.6 → 3.4 µs per write at 1 CPU, 92.6 → 29.3 µs at 2.
- At 1 CPU, 3.27, 3.26 and 3.30 µs per write with 100, 1 000 and 10 000 nodes below the reader; H4
  took 21.4 µs, 182 µs and 2.29 ms.
- `deep` −7.1% in instructions, its time at 1 CPU outside noise (0.92); other cases within noise.

## Verdict

Adopt once the extended TLC run passes (README and index), which it did. Run 46546263737 put 18
models in one job and hit the 5-hour limit without output; rerun as ten parallel runs, every old
model kept its count, the new ones gave MCCutOutside 2 098 476, MCCutMixed 1 036 869,
MCCutJoinBeside 856 267 and MCCutChildBeside 582 043 states, MCDiamond found no error in 270
minutes (13.46 million states), and MCCutKeyed was cancelled at 300. rc.2 took the engine change;
[rc2-tla](rc2-tla.md) combined its models.

## Found on the way

- C4's "no diamond below" flag is unsound: a second seed of the same epoch can reach a join whose
  other parent lies outside the region.
- Clearing the flag alone is unsound (a glitch on `MCCutChild` in 396 states); the seed rule is
  needed on its own (`MCCutKeyed`).
- TLC found a real race, fixed in model and engine: a seed upgraded a runnable entry, which ran
  before its children were framed.
- Two resilience edge tests showed that an uncounted release must open an entry under `PARTIAL` or
  `NONE`.
- Under `CutOff`, `NoGlitch` is judged by values.
