<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O4 `records-by-reference`: releases and a step's work kept in place, not moved

Branch `research/rc3-optimizations/records-by-reference` (tip `58d4ca6`, engine `02b2545`) from BASE
`8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator), with line tables.

**Hypothesis.** Each protocol step gathers its deferred work in a `Work` of about 240 bytes, which
`drain_deferred` takes by value, moving each 120-byte `Release` out of its list before
`release_children` takes the children list by value. The profile put "collections and moves" at 32–38%
of every case. Keeping the work in place: −15–25% instructions per run. *Disproved if* `deep` falls by
less than 8% a run. A caveat written before measuring put the removable part at 3–6%.

## Change

Four versions counted on `deep`, `avoidable`, `store`, `tree`:

| version | what | deep | store |
|---|---|---:|---:|
| A, the design | releases inline in `Work`, walked by reference, drained through `&mut` | +0.4% | −0.1% |
| **B, measured** (`02b2545`) | releases in their `Vec` as at BASE, walked by reference, children drained in place | −1.0% | −1.5% |
| C | B, and `Work`'s rare parts boxed at first use | −1.1% | +0.0% |
| D | C, and the two run steps carry their `Work` out in place | +2.0% | −1.8% |

An inline `Release` made the copy of `Work` dearer than the thread-local spare it removed; dropping an
emptied `Work` by its fields costs more than BASE's copy and `mem::forget`.

## Result

Gate (B): `check.py full` (351 tests, 69 loom models). TLC not run: no step, lock or count changes.

- Instructions: `deep` 431 218 → 426 800 (−1.0%, 4 312 → 4 268 a run), `broad` −1.0%, `store-outputs`
  −2.0%, `cell-outputs` −1.9%; no case beyond 2%. B saves 43 instructions a run (each release's `Drain`
  dropped, 26; the moves of each record out of its list, 15).
- Time within noise on every case at 1 and 2 CPUs; allocations BASE's.

## Verdict

**Reject**: −1.0% on `deep`, not 8%. "Collections and moves" is mostly inlined collection and `Option`
code, not copies; a step's cost is in its protocol work (`release_children`, `start_run`,
`end_first_poll`), where O11 and O20 aim. Walking releases by reference is a small, safe saving for a
later change to `drain_deferred`.

**Decided** (2026-12-05): rejected. Not in 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/records-by-reference/` at `617fe7a`.
