<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# fewer-atomics (H6)

Branch `research/scheduling/fewer-atomics`, tip `ef7050e`, stacked on H4 (`e756ba1`); 2026-11-30.
Engine commit `89e131a`.

## Question

A run makes about 94 locked instructions at `BASE`, about 4.9 ns each uncontended. Does removing
reference-count changes and atomics where a borrow outlives the use cut time per run at 1 CPU by
10–25%, with instructions barely moving? The design removed a quarter, not H6's half, so it was
judged pro rata: disproved if `deep` at 1 CPU improved by less than 2.5% with at least 20 removed
per run.

## Change

Nine sites, A1–A9, each argued in a comment at the site: a run's control holds the only `Weak` to
its node and a fast-path run borrows the loop's strong reference (A1); one `Frame` per future (A2);
framing and `decide` move children instead of cloning them (A3, A4); releases name their epoch and
node by id (A5, A6); the stamp is loaded, not swapped (A7); `PENDING` is tested before it is
cleared (A8); `hand_on` passes the queue's `Weak` on (A9). No ordering was weakened; no TLA+ change.

## Results

claude-cloud, against H4:

- Locked instructions per run: `deep` 87.3 → 64.1 (−27%); `broad`, `diamonds` and `tree` −18% to
  −23%.
- Instructions: `deep` −1.2%, `tree` −3.7%, `avoidable` −6.3%.
- Time at 1 CPU: `deep` 79.0 → 66.8 µs per write; only `tree`, 9.0 → 8.1, is beyond noise. Each
  case saved 4–6 ns per locked instruction removed.
- Against `BASE` (H4 and H6) at 1 CPU, beyond noise: `deep` 95.1 → 67.0, `broad` 997.0 → 699.7,
  `diamonds` 31.6 → 22.8 µs. At 2 CPUs everything is within noise.

## Verdict

Adopt; combine with H5. rc.2 took it, keeping A5's epoch by id only for counted releases, since
H16's uncounted ones need the epoch ([rc2](rc2.md)).

## Found on the way

- The first locked-instruction counts were wrong: summed by address over every object, the entry
  of `__libc_malloc` landed on the offset of a tokio `lock cmpxchg`. Counted by object, `BASE` makes
  94.25 per run.
- Removing a locked instruction saved its whole cost, about 5 ns; H4's instructions saved 0.085 ns
  each.
- A `broad` median at 2 CPUs read +32%, then −8% on a recheck.
- The refactor left kept mutations W1 and W7 naming text that no longer existed.
