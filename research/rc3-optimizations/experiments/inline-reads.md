<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# R2 `inline-reads`: reads inline through the place

Branch `research/rc3-optimizations/inline-reads` (tip `7b8e582`, engine `3c25860`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator).

**Hypothesis.** rc.3 reads every handle through a `Place`; `get()` called `Place::read_or_panic`, then
`Node::read`, neither inlined: about 11 instructions more a read than rc.2. Inlining both, with the output
arm and the panic out of line, gives them back: `store-split` (128 reads) about −1.5 k instructions.
*Disproved if* `store-split` falls by less than 1 k.

## Change

- `place.rs`: `Place::read` and `read_or_panic` `#[inline]`; the output arm `#[inline(never)]`; the
  panic of a read under `disposed = FAIL` in a `#[cold]` function that keeps `#[track_caller]`.
- `handles.rs`: `Node::read` `#[inline]`. No type, lock or ordering changes.

## Result

Gate: `check.py full` (351 tests, 69 loom models). TLC not run: nothing modelled changed.

| case | BASE | inline-reads | change |
|---|---:|---:|---:|
| **store-split** | 32 380 | 29 837 | **−2 543 (−7.9%)** |
| store | 58 167 | 55 516 | −2 651 (−4.6%) |
| cell | 65 723 | 62 674 | −3 050 (−4.6%) |
| store-outputs | 62 500 | 59 593 | −2 907 (−4.7%) |
| cell-outputs | 92 776 | 89 764 | −3 011 (−3.2%) |
| broad | 4 247 314 | 4 208 938 | −38 377 (−0.9%) |

- About 10 instructions less a read in every case that reads through `get()`; `store-create`'s +0.6% is
  callgrind's spread on that case.
- Time within noise everywhere: `store-split` 5.44 → 5.26 µs at one CPU (0.97, missing the overlap rule
  by 0.04 µs), `cell` 0.98, `store-outputs` 0.98. Allocations unchanged.

## Verdict

**Adopt**: −2 543 instructions on `store-split`, past the 1 k bound; rc.3's read cost against rc.2 given
back, no change in behaviour or spec.

**Decided**: adopted with lock-free-reads, which needs it for a 16-byte `Ref` to pay. In
`research-and-development` through merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/inline-reads/` at `617fe7a`.
