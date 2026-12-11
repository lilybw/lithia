<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O3 `plain-call`: a synchronous body runs as a plain call, not a polled future

Branch `research/rc3-optimizations/plain-call` (tip `af3746f`; engine `a656a8a` and `89654f6`) from BASE
`8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator), both harness binaries built
with line tables.

**Hypothesis.** A synchronous body cannot suspend, yet each run on the fast path was built and driven as a
`RunFuture`: a control renewed, a frame, two frame entries under `catch_unwind`, a drop gather, an open
attempt, a downcast, the run's state machine. The profile put the fast path and run tasks at 23–33% of
every synchronous case. Calling the body directly in the host's loop: −20–30% instructions per run on
`deep`, `broad`, `diamonds`, `tree`, `store-all`. *Disproved if* `deep` falls by less than 10% a run.

## Change

- `AnyNode::run_here` runs a synchronous body through `Node::run_plain`: start the run, clone the body,
  enter the frame once and call it under `catch_unwind` with the fast path paused, publish under a second
  `catch_unwind`, end with `end_poll`, hand the tokens to the fast path's list. Async bodies, generators
  and a run task's first run keep the future; a body found not synchronous falls back to it
  (`RunState::Started`).
- The drop gather moves from each run to the host's poll. Beyond the design (the first build gave
  `deep` −9.8%): `pause` clears the fast path's flag instead of moving its state out (131 → 37
  instructions a run); a run that recorded nothing moves no 150-byte batch; `keep` pushes a single readied
  run and extends for several.

## Result

Gate: `check.py full` (352 tests, 69 loom models). TLC not run: no step the Scheduling spec models moved.

| case | instructions BASE → plain-call | change | time at one CPU |
|---|---|---:|---:|
| **deep** (100 runs) | 431 290 → 364 629 | **−15.5%** | 50.3 → 45.9 µs, **0.91** |
| broad (1 000 runs) | 4 248 388 → 3 623 709 | −14.7% | 543.5 → 490.4 µs, 0.90 |
| store-all (128 runs) | 556 972 → 477 462 | −14.3% | 66.8 → 61.2 µs, 0.92 |
| diamonds | 155 994 → 136 493 | −12.5% | 0.93 ≈ |
| tree | 44 911 → 39 734 | −11.5% | 0.93 |
| store-projections | 192 537 → 169 975 | −11.7% | 0.94 |
| store, cell, avoidable | | −4.8%, −5.3%, −4.6% | ≈ |

- `deep` is also 0.91 at two CPUs beyond noise; no case slower beyond noise; allocations BASE's.
- A synchronous run paid about 670 of its 4 300 instructions for being a future, not 1 300–1 700: the
  profile's fast-path phase held the run's end too. What is left is the protocol's own steps
  (`drain_deferred` 325 a run, `end_first_poll` 269, `start_run` 248, `release_children` 174).

## Verdict

**Adopt**: −15.5% per run on `deep` against a 10% bound, 6–10% faster beyond noise on five cases at one
CPU, below the −20–30% expected.

**Decided** (2026-12-05): adopt; spec wording follows with no change in behaviour (§11.4 step 4, a paused
host's runs wait where they are; §10.3, drops gathered per host poll). In `research-and-development`
through merge `4242d12` (`8aaaee6`), 1.0.0-rc.3, where with drops made inline the host's gather runs its
drops rather than queueing them.

Full folder: `research/rc3-optimizations/plain-call/` at `617fe7a`.
