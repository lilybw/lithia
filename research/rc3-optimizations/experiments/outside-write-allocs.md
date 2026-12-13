<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O6 `outside-write-allocs`: a write from outside lithia allocates nothing

Branch `research/rc3-optimizations/outside-write-allocs` (tip `271ca9e`, engine `e16c7e7`) from BASE
`8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator), with line tables.

**Hypothesis.** A write from a task is a batch of its own, delivered as a new root epoch, and DHAT names
seven allocations per such write in `avoidable`: the batch's list of writes, the root epoch, the live
written nodes (`upgrade_sorted`), the counted children per written node, `Work::keep`'s list, the first
run's `RunControl`, and the writer's queue of runs. Keeping the lists inline, holding a written node in
`Work::keep` only where the step's reference is its last, and reusing the control and the queue leaves the
epoch: 7 → 1, `avoidable` −10% instructions. *Disproved if* more than two allocations remain.

## Change

- `context.rs`: a batch's writes are a `SmallVec` of one; reflows stay a `Vec`, taken over without a
  copy when delivered (holding them inline too made `deep` +0.3%).
- `protocol/deliver.rs`: `upgrade_sorted` and the counted children are `SmallVec`s of one; written,
  reflowed, created and rerun nodes go to `Work::keep` one by one, held only where the reference is the
  last.
- `exec/fast_path.rs`, `run/control.rs`: a closing fast path keeps its emptied queue's buffer (up to 64
  entries); the reset control of its last run waits in a thread-local spare for the next run.

## Result

Gate: `check.py full` (351 tests, 69 loom models). TLC not run: no modelled step changes.

- DHAT, `avoidable`: 6.99 → 1.00 allocation per write, the root epoch alone.
- `avoidable` 9 987 → 8 721 instructions (**−12.7%**), the allocator 1 095 → 151 a write; `store-split`
  −6.1%, `store` −2.2%, `tree` −2.0%; `create` +0.2%, `cell` +0.3%.
- Allocations per write fall by 6 wherever a write readies one run at a time (`tree` 12.1 → 6.0, `store`
  17 → 11, `deep` 16.3 → 9.6), and by more where runner tasks start (`broad` 85.3 → 72.7 at one CPU,
  `parallel` 173 → 106 at two).
- Time: `avoidable` 0.92 at two CPUs beyond noise, 0.92 by the median at one; every other case within
  noise.

## Verdict

**Adopt**: one allocation left, under the bound of two; −12.7% on `avoidable`. Zero would need a different
representation of epochs, which weak references outlive.

**Decided** (2026-12-05): adopt; its per-thread leftovers are acceptable (a thread keeps its last reset
control, a weak node reference and its scope's `Arc`, until its next run, and an emptied queue buffer of
up to 64 entries). In `research-and-development` through merge `4242d12` (`d674c59`), 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/outside-write-allocs/` at `617fe7a`.
