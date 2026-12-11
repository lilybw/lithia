<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O12, R4 on O11, O13 `combine-subnode-path`: telling only on change and a reader's told slot, on filtered writes and one version per node

Branch `research/rc3-optimizations/combine-subnode-path` (tip `fb7c7dd`) from BASE `8ecc78c`, in three
steps: **P** `104dfa3` (subnode-readers O11 and whole-version O13, with TLA+ mutations S64–S70),
**P + O12** `46249af` (tell-on-change), **P + O12 + R4** `b1f3d51` (reader-stamp). Measured on `cloud`, the
2-vCPU KVM guest, shared with another experiment throughout; each step with the profiling suite
(`run.py --stages times,trace`, three interleaved repeats) against the step before.

**Hypothesis.** P composes as its partners did alone (`store` and `store-outputs` −37% to −41%); O12 on P
takes `Header::tell_ports` off the sub-node paths, about −100 instructions a write; R4 on P + O12 keeps its
saving only where O11 filters nothing, `cell-outputs` −1.5 to −2.5 k and `cell` +0.3 to +0.9 k. *Disproved*
as a composition if `store` or `store-outputs` falls by less than 30%; O12 if `tell_ports` stays on the
path or `store` saves less than 50; R4 if `cell-outputs` saves less than 1 k or `store-outputs` more than
1 k.

## Change

- P applied without conflict; O13's `WHOLE` mask reaches O11's subscriber entries unchanged.
- O12 on P, `deliver_framed`: a plain source's write neither tells nor widens to every child, so it always
  filters (O12's argument: its status is `Ready` until disposal); any other written node tells and reaches
  every child. The models' telling delivery of a source is now wider than the engine's, as
  `docs/tla/README.md` says.
- R4 on P + O12, `PortVersions`: four slots after the value sub-nodes (status, failure, version, told);
  `newest` returns the version for a `WHOLE` read before R4's loop.

## Result

Gate at every step: `check.py full` (353–354 tests, 69–70 loom models); `tlc.py --tier quick` 69 of 69 on P
and on the last step; no count moved beyond O11's.

- **P** as O11 alone where it filters (`store`'s `Ports::stamp_for` 7 168 → 236, `release_children` 10 517 →
  721). Found: O13's compare costs 3 instructions per release of every reader where O11 filters nothing
  (`cell`, `cell-outputs` +384).
- **O12 on P**: `Ports::tell` leaves all four sub-node cases, about −130 instructions a write and −120 a
  release; nothing moves in time.
- **R4 on P + O12**: `stamp_for` in `cell-outputs` 11 142 → 9 094 (−2 048), `cell` +384, `store-outputs` −64,
  `store` +12.
- **The whole against BASE** (median of three counts; time from five interleaved repeats):

| case | instructions | time, 1 CPU | time, 2 CPUs | p99, 1 CPU | allocations a write |
|---|---:|---:|---:|---:|---:|
| store | −38.1% | 8.8 → 5.7 µs (0.65) | 8.9 → 5.8 µs (0.65 ≈) | 12.0 → 8.2 µs | 17 → 12 |
| store-outputs | −42.7% | 8.9 → 5.9 µs (0.66) | 11.3 → 5.7 µs (0.51) | 16.1 → 8.0 µs | 17 → 12 |
| create | −5.4% | ≈ | ≈ | | |
| cell-outputs | −1.6% | 12.8 → 12.7 µs ≈ | 16.3 → 14.6 µs ≈ | | |
| cell | **+2.4%** | 10.1 → 10.2 µs ≈ | 10.9 → 11.1 µs ≈ | | |

- Guard variables worse: `cell` +2.4% instructions (O13's compare +384, R4's test +384, O11's
  `deliver_framed` +194), time within noise; at two CPUs the p99 of `cell`, `cell-outputs` and
  `store-projections` rose inside BASE's own range over the round, `deep`'s (88.6 → 96.9 µs) just above
  it; at two CPUs `broad`'s allocations 317.8 → 373.9.

## Verdict

**P composes; adopt O12; adopt R4 by its pre-registered rule.** R4's retry premise did not hold: O11 leaves
it nothing to save on `store-outputs`, and its gain is the derived host-node read through outputs. If an
output's reader needed only the failure sub-node (spec §3.7 rules 5 and 7), two stamps would do with no
slot. No case slower beyond noise.

**Decided** (2026-12-10): adopt tell-on-change (O12) and reader-stamp (R4), both, on subnode-readers and
whole-version. In `research-and-development` through merge `4242d12` (`e0abaea`), 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/combine-subnode-path/` at `617fe7a`.
