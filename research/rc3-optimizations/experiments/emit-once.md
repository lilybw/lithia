<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# R1 `emit-once`: an emit allocates once, and only for a value that changed

Branch `research/rc3-optimizations/emit-once` (tip `61d3b0a`, engine `e02a5c7`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest of the [profile](../survey/profile.md) (glibc's allocator).

**Hypothesis.** An emit boxed its value in an `Arc<dyn Any>`, the land unboxed and boxed it again in an
`Arc<T>`, and the comparator then found most emits equal and dropped the box: `cell-outputs`, whose 32
outputs are emitted every run and 31 of them equal, spent 25 241 of its 92 261 instructions in `outputs:
emit and land` and allocated 89 times an iteration. Landing the emitted box as it is and comparing at the
emit leaves one allocation per changed output: `cell-outputs` −15 to −20 k instructions, about 25
allocations. *Disproved if* `cell-outputs` saves less than 10 k instructions.

## Change

- `graph/outputs.rs`: the sink entered around each poll holds the host-node when it is derived; `emit`
  compares with the output's value there, on a clone and under a closure guard, and drops an equal emit
  unless rule 5's first emit or an emit already recorded in the same poll needs it. Every other emit is
  boxed once, and `OutputCell::land` lands the `Arc<T>` as it is.
- A source host-node still compares at the land, under the write lock: a write may come between its emit
  and the poll's end (rule 4, Case CB). `run/future.rs`, `expand/hosts.rs` enter the sink.
- A derived host-node's comparator now runs in the body's poll, outside the write lock; one that panics
  fails the run before anything publishes. Three edge tests pin BASE's behaviour (two emits of one output
  in a poll, rule 5 through unrecorded emits, an emit replacing a write made before its poll ended).

## Result

Gate: `check.py full` (354 tests, 69 loom models with and without the fast path); `MCOutputsFail`,
`MCOutputsFeed`, `MCOutputsWhole` at their recorded counts.

| case | BASE | emit-once | change |
|---|---:|---:|---:|
| **cell-outputs** instructions | 92 349 | 74 049 | **−18 300 (−19.8%)** |
| cell-outputs time, 1 CPU | 12.81 µs [12.73–13.96] | 10.57 µs [10.39–12.12] | **0.83** |
| cell-outputs time, 2 CPUs | 13.50 µs [13.08–31.78] | 11.01 µs [10.63–17.96] | 0.82 ≈ |
| cell-outputs allocations | 89.0 | 20.0 | |

- `outputs: emit and land` 25 212 → 7 196 an iteration, the allocator 15 684 → 3 733; an equal emit costs
  about 200 instructions against about 790. p99 at one CPU 28.5 → 24.9 µs.
- Every other case within ±0.6% (callgrind's spread) and within noise in time, allocations unchanged.
- Not met: `cell-outputs` does not fall below `cell` (74 049 against 65 553); the 32 emits' own cost
  (a borrow, a type check and a clone per compare) is what is left.

## Verdict

**Adopt**: 18 300 instructions saved, past the 10 k bound, and 17% of the time at one CPU beyond noise.

**Decided** (2026-12-05): adopt. Spec §3.7 says a derived host-node's `equals` runs at the emit, inside
the body's poll, and an `emit` inside a comparator panics; a source host-node compares at the land. The
two mutations (a second emit compared with the cell's value; a source host-node comparing at the emit)
are kept mutations E4 and E5. In `research-and-development` through merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/emit-once/` at `617fe7a`.
