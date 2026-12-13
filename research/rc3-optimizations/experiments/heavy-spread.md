<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O8 `heavy-spread`: the heavy mark spreads steps of any size

Branch `research/rc3-optimizations/heavy-spread` (tip `fedb10b`, engine `0021f33`; the design as written
`b9b0607`) from BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest, and judged on minas-tirith
(AMD Ryzen 9 7950X3D, 16 cores and 32 threads, Windows 11, mimalloc, rustc 1.97.0).

**Hypothesis.** The fast path spreads a step at once when it readies a node marked heavy (a last timed run
of 20 µs or more), but only a step of at most 16 runs (`PACK`); a wider step of heavy runs, such as
`parallel`'s 64, waits for one whole run on the host first. On rc.2's 16-core sweep heavy fan-outs were
4–18% slower than rc.1 at 4 to 16 CPUs. Spreading steps of any size: `parallel` −5 to −15% at 8 CPUs.
*Disproved if*, on 8 or more cores, `parallel` at 8 CPUs is not faster beyond the overlap rule, or any
case of light nodes moves beyond noise.

## Change

- `pack` (`exec/fast_path.rs`) spreads a step whose first `PACK` runs include a heavy one, whatever its
  size, on a runtime with two or more workers; a step of at most `PACK` runs keeps BASE's rule.
- `b9b0607` spread on one worker too: `parallel` made 64 allocations an iteration against 23, and under
  callgrind `store-all`'s readers, about 50 times slower under valgrind, were marked heavy (+14.9%).
- Placement only (spec §11.4 step 4); no model describes it, no test added.

## Result

Gate: `check.py full` (351 tests, 69 loom models).

- `cloud`: instructions +0.0% to +0.4% (`store` +1.5%, `store-split` +1.4%, callgrind's spread); time within
  noise on all 30 case and CPU pairs; `parallel` at two CPUs −1.4%.
- minas-tirith, speed-up over BASE, every cell within noise (the comparison is
  [comparisons/minas-tirith](../comparisons/minas-tirith/README.md)):

| case | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| `parallel` | ≈1.00× | ≈1.04× | ≈0.99× | ≈1.10× | ≈1.07× |
| `width` at 10 000 | ≈1.01× | ≈1.01× | ≈1.00× | ≈1.01× | ≈1.01× |
| `work` at 0 | ≈0.97× | ≈0.98× | ≈0.98× | ≈1.00× | ≈0.95× |
| `broad` | ≈1.00× | ≈0.95× | ≈1.00× | ≈0.99× | ≈1.01× |
| `create` | ≈1.00× | ≈1.00× | ≈0.97× | ≈1.00× | ≈0.99× |
| `deep` | ≈1.00× | ≈0.99× | ≈0.92× | ≈0.95× | ≈0.97× |

`parallel`'s median falls 304 → 276 µs at 8 CPUs and 239 → 225 µs at 16, inside BASE's own spread.

## Verdict

**Reject**: disproved by its own measure on 16 cores. Sound and free on light cases; worth retrying only
with heavy steps wide or many enough to lift the gain above the spread. Found: under valgrind light nodes
are marked heavy, so callgrind sees spreads a native run never makes.

**Decided** (2026-12-10): rejected after the 16-core run. Not in 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/heavy-spread/` at `617fe7a`.
