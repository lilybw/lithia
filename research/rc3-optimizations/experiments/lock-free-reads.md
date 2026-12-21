<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O19 `lock-free-reads`: reads without a lock round trip

Branch `research/rc3-optimizations/lock-free-reads` (tip `f95e17f`; engine `aa49121` and `292c4a3`,
`1e7763c` a doc comment) from BASE `8ecc78c`. Measured on `cloud`, the 2-vCPU KVM guest (glibc's
allocator), with line tables.

**Hypothesis.** `Node::read` took and released the value cell's lock and cloned the `Arc`, and the `Ref`
dropped the count: four locked instructions per `get()`, the largest source of locked instructions. A
primitive of at most eight bytes held in an atomic word under a sequence count costs a read none:
`store-split` −10% in time, `store` and `cell` −5%. Two other candidates, a borrow under the lock (b) and
an epoch- or hazard-based cell (c), are compared at the cell level. *Disproved if* `store-split` falls by
less than 5% at one CPU, or its locked instructions by fewer than 400 an iteration.

## Change

- `word.rs`: the 14 word types (`u8`–`u64`, `usize`, `i8`–`i64`, `isize`, `f32`, `f64`, `bool`, `char`),
  picked by `TypeId`, converted through `Any` with no `unsafe`. `sync.rs`: `WordCell`, a sequence lock
  over one `AtomicU64`; a writer takes the stamp while the count is odd.
- `ValueCell<K>` is a `WordCell` for a word type, else BASE's `ArcCell`; `Ref<K>` holds an `Arc` or the
  word (32 bytes as built, with a `OnceLock` for `as_arc`). Node and output cells both use it.
- The quiet checks (`exec/model.rs`, `lithia::test::settled`) test waves first, then each node's lock: a
  loom model found BASE passing only through the cell's lock (`292c4a3`).
- Kept mutations V1–V3, one per ordering of the sequence count loom catches; two orderings (the reader's
  first acquire, the writer's last release) loom 0.7 cannot exercise.

## Result

Gate: `check.py full` (354 tests, 71 loom models). TLC not run: the specs abstract the cell to
`ReadsStamped`, which holds.

| case | instructions | locked instructions | time at one CPU |
|---|---:|---:|---:|
| **store-split** | +13.8% | 769 → 205 (**−73%**) | 5.41 → 3.29 µs, **0.61** |
| store | +7.5% | −42% | 8.88 → 6.84 µs, 0.77 ≈ |
| cell | +9.1% | −47% | 10.2 → 7.66 µs, 0.75 |
| store-outputs, cell-outputs | +7.6%, +2.9% | −44%, −47% | 0.75, 0.75 |
| deep, broad | +0.9%, +1.6% | −22%, −28% | 0.90, 0.88 |
| create | −6.4% | −2% | 0.96 ≈ |

- 17 of 30 case and CPU pairs faster beyond noise, none slower. Allocations: `create` −1 000 an iteration
  (no `Arc` per word value), `store-create` −128, `cell-outputs` 89 → 53.
- Instructions rise by moving the 32-byte `Ref` through two calls not inlined (about 28 a read). Probes:
  with inline-reads 32 780 on `store-split` (+0.9% on BASE), with a 16-byte `Ref` as well −3.0%.
- One read of a `u64` at the cell level: BASE 19.2 ns alone and 345 ns beside a second reader; the word
  cell 1.3 ns either way, no locked instruction. (b) and (c) keep the `Arc` count's two locked
  instructions (`crossbeam-epoch` borrowed 7.2 ns and 10.9 ns), disproved against (a).
- Found: at BASE an output's value landed before its stamp was taken, the order fixed for a node's own
  value.

## Verdict

**Adopt, with inline-reads**: `store-split` 39% faster, past its 5% bound and the 10% expected; reads of
words no longer slow when another core reads them.

**Decided** (2026-12-05): adopt; for the 14 primitive types `Ref` drops `as_arc` and `into_arc` and holds
the value itself, 16 bytes (spec §3.3). The output stamp order found here was fixed at adoption (`9d0728e`,
kept mutation E7), and a primitive's lock-free write ordered against a new stream's flag (`61ae408`). In
`research-and-development` through merge `4242d12` (`51c52ba`), 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/lock-free-reads/` at `617fe7a`.
