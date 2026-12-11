<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O15 `in-place`: values over 32 bytes replaced in place when unshared

Branch `research/rc3-optimizations/in-place` (tip `5337abb`, engine `a497a37`; first build `9eba49b`) from
BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator).

**Hypothesis.** A commit replaced a value inside its `Arc` only when unshared, dropping inline and at most
32 bytes (`IN_PLACE_LIMIT`); any larger value got a new `Arc`, so every write of a store of more than four
`u64` fields allocated. Raising the bound: `store`, `store-all`, `store-projections` and `cell` (256-byte
values) −1 allocation and about −120 instructions an iteration. *Disproved if* they keep their
allocations or fall by less than 60 instructions.

## Change

- `9eba49b` raised `IN_PLACE_LIMIT` to 1 KiB. Allocations fell, but moving the old value out cost about
  five 256-byte copies: the allocator saved 158 instructions a write and `memcpy` cost 147 more.
- `a497a37` overwrites a value without drop glue in place (`ArcCell::overwrite_unique_then`: `get_mut`
  under the write lock, then `*current = value`); a value with inline drop glue keeps BASE's swap.
- An edge test, `a_value_a_reader_holds_is_never_replaced_in_place`, writes a `[u64; 64]` while a reader
  holds its `Ref`.

## Result

Gate: `check.py full` (352 tests, 69 loom models); not modelled in TLA+.

- Allocations an iteration as predicted: `store` 17 → 16, `store-all` 27 → 26, `store-projections`
  56.7 → 55.7, `cell` 18 → 17; nothing else moved.
- Instructions: `store` 57 810 → 57 230 (−1.0%), the rest −0.7% to +0.5%; about 136 a write, under the
  spread of whole-case counts.
- Time within noise at 1 and 2 CPUs (`store` 8.9 → 8.8 µs, `cell` 10.2 → 10.1 µs).
- The value cell's write lock is held for one copy of up to 1 KiB where it was held for a pointer swap;
  spec §11.4 step 1 and §15 were already inexact at BASE's 32 bytes.

## Verdict

**Adopt**: a store write allocates as a plain write does, about 136 instructions saved, above the 60
bound. The value must be overwritten, not moved out, for the saving to stay.

**Decided** (2026-12-05): adopt; spec §11.4 step 1 and §15 name the in-place copy under the value cell's
lock and its 1 KiB bound. In `research-and-development` through merge `4242d12`, 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/in-place/` at `617fe7a`.
