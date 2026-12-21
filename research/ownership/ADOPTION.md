<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ownership: adoption

## The maintainer's decisions (2026-12-05, evening)

- **Option D is out**: no budget per call. **Option B** (counted support with local trial deletion) is the
  direction: it removes the global sweep lock, and lithia should keep no global state. Next: an experiment
  measuring B against the base, and its TLA+ model.
- **Sub-nodes die with their host** (withdrawn 2026-12-19, below). A host-node holds its sub-nodes (its outputs and fields); when the host
  goes, each sub-node that nothing else holds goes with it, even if a parent outside could still change it,
  as a field of a struct goes with the struct. A sub-node's handle cloned out of the bundle keeps that
  sub-node, as a value moved out of a struct survives the struct's drop, so sub-nodes stay counted. This is
  an explicit rule for sub-nodes only: elsewhere lithia keeps a node while something can still make it run.

## The maintainer's decision (2026-12-10)

Fold B into the rc.3 optimization round: once its combined branch is built, B with its repair (eager edges
and the rise side, [counted-model](experiments/counted-model.md)) and drops made inline by the thread that
lets go go onto it, replacing creation-sweeps' trust and drop-wakes' pool, then the full verification
before the merge (`research/rc3-optimizations/ADOPTION.md`, the maintainer's review of 2026-12-10).

## Adopted, in 1.0.0-rc.3

`verify/rc3-adoption`, merged into `research-and-development` as `4242d12` after the full verification, and
released in 1.0.0-rc.3:

| change | spec | commits |
|---|---|---|
| counted support with local trial deletion in place of sweeps, with the repair | §10.1, §11.4, §12 | `9e91be6`; TLA+ `effff09` |
| a rise's walk keeps the nodes it visited in a list, not a hashed set | §10.1 | `c02e6b4` |
| the cascade mark: a rise walks below a node only while a cascade of its is in flight | §10.1 | `3b5ab30`; TLA+ `64edbab` |
| drops on the thread that let the value go, with no drop threads | §10.3 | `9e91be6` |
| a dependency used only through field paths is classified by them | §4.2 | `f631d37` |

Their rows are in `CHANGELOG.md`'s 1.0.0 table, found by "the ownership round".

## Withdrawn

- **Sub-nodes die with their host** (question 1), never built: withdrawn by the maintainer on 2026-12-19. A
  host-node has no ownership of its sub-graph; sub-nodes are nodes as much as the host is, and each is kept
  as any node is (spec §10.1).
