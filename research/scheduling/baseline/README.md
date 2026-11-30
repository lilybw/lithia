<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# baseline

## Hypothesis

None: the engine at `BASE`, unchanged, measured exactly like every experiment so each has something
to be compared with on the same machine, core count and session.

## Design

The branch `research/scheduling/baseline` is `BASE` itself; `change.diff` is empty.

## Guarantees

All of the spec's, as at `BASE`.

## Results

Under `<host>/cpus-<n>/` once `run_all.py` has run on a machine, and in `comparisons/<host>/`.
