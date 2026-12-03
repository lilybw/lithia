<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# baseline (reference)

Branch `research/scheduling/baseline`, tip `876162f`, which is `BASE` itself; 2026-11-30.

## Question

None. `BASE` is rc.1's engine with the research harness: the hub's protocol and scripts on top of
`verify/compare` 46c3b54 (nightly bae97ab plus the comparison harness). It was measured exactly
like every experiment, so each had something to be compared with on the same machine, core count
and session.

## Change

None: the branch is `BASE`, and its `change.diff` was empty.

## Results

- Its numbers are the `BASE` figures of every other file here, and the rc.1 side of [rc2](rc2.md).
- On claude-cloud (2 vCPUs, system allocator) `BASE`'s own 2-CPU medians moved between sessions,
  `deep` from 148.4 µs (run-sections) to 203.2 µs (settle-loop) per write. That is why every
  experiment timed `BASE` again, interleaved, beside itself.
- On minas-tirith (Ryzen 9 7950X3D, Windows 11, system allocator) `run_all.py` measured it at 1 to
  32 CPUs; every experiment's speed-up over it is in
  [comparisons/minas-tirith](../comparisons/minas-tirith/README.md).

## Verdict

Measurement only: the reference build of round 1.
