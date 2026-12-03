<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# empty-bookkeeping (H4)

Branch `research/scheduling/empty-bookkeeping`, tip `fb7623f`, from `BASE` `876162f`; 2026-11-30.
Engine commit `e756ba1`, the parent of the stacked experiments H5–H8 and H16.

## Question

About a fifth of a run's 8 000 instructions goes to collections that are empty in the common case.
If each is guarded so that an empty one costs a test and nothing more, do instructions per run fall
15–20%? Disproved if `deep` fell by less than 800 instructions per node.

## Change

Eleven local guards in safe code, G1–G11. They skip taking and merging an empty generation or keyed
set, draining empty gated lists, the empty parts of `drain_deferred`, appending and dropping empty
token lists, cloning the epoch of a record with no tokens, the scope `OnceLock` and empty frame
batches. A drained `Work` is dropped in place (G10), and one that never allocated is passed to
`mem::forget` (G11). Behaviour, spec and TLA+ models are unchanged.

## Results

claude-cloud, callgrind at 1 CPU, instructions per iteration against `BASE`:

- `deep` 802 589 → 612 134 (−23.7%, −1 905 per node); `broad` −20.6%, `diamonds` −22.4%, `tree`
  −20.8%. Every case that runs its nodes saves 1 905–1 966 per run.
- `avoidable` −5.8%, `create` −4.3%.
- Time at 1 CPU, µs per write: `deep` 95.4 → 79.3, `broad` 981.2 → 819.5, `diamonds` 32.3 → 27.0,
  `tree` 10.5 → 9.1. Every timing is within noise by the overlap rule, so the verdict rests on the
  instruction counts.

## Verdict

Adopt. rc.2 took it with the maintainer's hardening: `Work::allocates_nothing` destructures `Work`
with no `..`, `Tokens`'s list sits in a `Held` wrapper that cannot be assigned over, and unit tests
fill `Tokens` and `Work` with counted references; they catch kept mutations B1 and B2.

## Found on the way

- `drop(work)` copied a whole `Work`, about 250 bytes, before dropping it: 30 instructions per step.
- Dropping a drained, empty `Work` cost about 105 instructions, nearly what attempt 1's guards
  removed from each step.
- `Tokens` lists were dropped empty about ten times per run.
- Each instruction removed saved about 0.085 ns at 1 CPU, against 0.12 ns on average: cheap work.
- The README expected each guard's early return to give an equivalent mutant; rc.2 found that only
  the three `record.tokens > 0` guards do.
