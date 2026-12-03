<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# run-sections (H5)

Branch `research/scheduling/run-sections`, tip `e633071`, stacked on H4 (`e756ba1`); 2026-11-30.
Engine and TLA+ commit `88b05b8`.

## Question

If a synchronous run whose first poll ended with nothing to deliver ends in one section of its
node's scheduling lock instead of three, does it save about 600 instructions per run? After H4 the
estimate was revised down from H5's −12–25%: disproved if `deep` fell by less than 300
instructions per node against H4.

## Change

A new `end_first_poll` does `after_poll`'s snapshot and mark and `finalize`'s end in one section
with one `Work`; every other case takes the old path. A run's end now comes before the drain that
releases its children. The start merge C2 proposed was left out. TLA+: a constant `OneEnd`, off in
every old model, and a step `T_End`; ten new `…End` models passed, and three were left for CI. No
test was added.

## Results

claude-cloud, callgrind at 1 CPU, instructions per iteration:

- Against H4: `deep` 611 967 → 542 685 (−11.3%), `broad` −9.2%, `diamonds` −10.5%, `tree` −9.7%:
  693–710 fewer per run in every case.
- Against `BASE` (H4 and H5): `deep` −32.3%, `broad` −27.8%, `diamonds` −30.4%, `tree` −28.6%.
- Locked instructions per run on `deep`: 91.2 → 81.3.
- Time at 1 CPU: against H4, `deep` 79.4 → 71.4 µs per write, every case within noise; against
  `BASE`, `deep` 95.1 → 70.9, `diamonds` 31.6 → 24.3, `tree` 10.4 → 8.4 µs, beyond noise.

## Verdict

Adopt, on top of H4. rc.2 took it and added a test of the end's follow-up run (kept mutation W10);
[rc2-tla](rc2-tla.md) turned `OneEnd` on in every model and retired the twins.

## Found on the way

- No model reached the follow-up run at a one-step end: removing it failed nothing. ADOPTION.md
  made a model for it a condition (D2), which became `MCReflowSync`.
- Not waking the nodes a run gated fails `Terminates` on `MCCreatorEnd`.
- The `…End` models have one seventh of the states: `MCSupersede` 265 525, `MCSupersedeEnd`
  38 671.
- `deliver_into` of an empty batch cost 99 instructions per run.
- Another thread can now find a node idle while its run's release is on its way to its children;
  the maintainer accepted it (D1).
