<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc2 (H4–H7, H1 + H2, H16)

Branch `research/scheduling/rc2`, tip `d5f4709`, from `BASE` `876162f`; 2026-12-01. Measured on
claude-cloud at `add53ac`, on minas-tirith at `d5f4709`.

## Question

Do the adopted engine changes compose when combined from `BASE` and verified and measured as one?
`BASE`'s engine is rc.1's, so `BASE` against this branch is rc.1 against rc.2.

## Change

- Nine commits, each passing `check.py`: H4, H4's hardening, H5, H6, H7 rebuilt on H6,
  h1h2-combined attempt 4, H16 without its TLA+ (`add53ac`), `lithia::test::settled` keeping rc.1's
  promise, and H16's rules tied to tests. Not in: H8 and the research-only builds.
- Added for adoption: kept mutations B1, B2, C1 and W10–W15, each caught by a test, and
  `.cargo/mutants.toml` exclusions. TLA+, spec and docs were left to others; the models are
  [rc2-tla](rc2-tla.md).
- Five later commits are not described in its README. Their subjects: waves pruned in linear time;
  a comparator compares a clone, outside the value cell's lock; `RunControl::reset` names every
  field; doc comments of at most two lines; `flush` waits for the nodes below a change a run
  absorbed (spec §7.2).

## Results

claude-cloud, rc.1 against rc.2:

- Instructions per iteration: `deep` −47.8%, `broad` −56.8%, `diamonds` −41.0%, `tree` −40.6%,
  `avoidable` −93.9%, `create` −6.7%.
- µs per write at 1 CPU, beyond noise: `deep` 95.1 → 47.7, `broad` 985.5 → 505.5, `tree` 10.5 →
  5.1, `avoidable` 22.7 → 1.2; `diamonds` 31.6 → 17.5 is within noise through one slow sample.
- At 2 CPUs, beyond noise: `deep` 161.1 → 48.4, `diamonds` 96.9 → 17.4, `tree` 47.1 → 5.1,
  `avoidable` 66.2 → 1.2. `broad`, `create` and `parallel` are within noise.
- CPU time at 2 CPUs: `diamonds` −84.2%, `broad` −29.3%. Allocations per chain run 3.2 → 0.1. A
  write cut short by `equals` costs 1.17–1.22 µs whatever the region below.

minas-tirith, 1 to 32 CPUs (ADOPTION.md): every synchronous case is faster at every core count
(`deep` 2.2–2.7×, `diamonds` 2–4×, `tree` 2.8–5.7×, `avoidable` 18–33×, `broad` 1.5–1.9×). Heavy
fan-outs are slower at 4 to 16 CPUs: 30–300 nodes of 20 000 rounds +4–17%, 64 nodes of
10 000–20 000 rounds +3–18%. `parallel` is +15% at 8 CPUs, which ADOPTION.md calls just beyond
noise and the [comparisons table](../comparisons/minas-tirith/README.md) marks within noise.

## Verdict

Adopt: this is 1.0.0-rc.2's engine. Follow-up named in ADOPTION.md: remember a node's measured
weight across writes.

## Found on the way

- Under H16, `settled` stopped waiting for an unframed write still above the node; a wave check
  restores it.
- H16's re-framing took a wave off its root's list before framing anything, a window loom found
  (W12); the wave now stays listed.
- H6's A5 (releases name their epoch by id) does not fit H16's uncounted releases, which hold it.
- Kept mutations W1, W7 and F4 had gone stale unnoticed: `check.py` does not run `mutations.py`.
- On mimalloc, Dioxus is level with rc.2 on `deep` (32.3 against 32.9 µs) and `tree`, and ahead on
  `diamonds`.
