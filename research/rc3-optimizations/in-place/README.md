<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# in-place (O15): values over 32 bytes replaced in place when unshared

Branch `research/rc3-optimizations/in-place`, from `BASE` (`8ecc78c`).

## Hypothesis

A commit replaces a node's value inside its `Arc` only if no reader holds that `Arc`, the value drops
inline (no drop glue, or a string or byte buffer) and it is at most 32 bytes (`IN_PLACE_LIMIT`,
`graph/node.rs`); any other value gets a new `Arc`, allocated before the cell's lock is taken, and the old
one is freed after it. Every write of a store of more than four `u64` fields therefore allocates.

- **Evidence** (code survey 1.2, C6): a `[u64; 8]` store write allocates once more than a `[u64; 4]`
  one and costs 146 instructions more, about 120 of them the `Arc`'s allocation and free; a write to a
  store, no reader, makes 6 allocations at P = 8 and 62 against 5 at P = 4.
- **Expected:** writes of unshared values up to the new bound allocate as plain writes do: one allocation
  fewer and about −120 instructions per such commit. In the harness: `store`, `store-all` and
  `store-projections` (a `[u64; 32]` source, 256 bytes, written once per iteration) and `cell` (a
  `[u64; 32]` derived node, committed once per run) each −1 allocation per iteration and about −120
  instructions; cases whose values are at most 32 bytes do not move.
- **Disproved** if those four cases keep their allocation counts, or fall by less than 60 instructions per
  iteration.

## Design

`IN_PLACE_LIMIT` rises from 32 bytes to 1 KiB. The other two conditions stay: the value must be
unshared, which `ArcCell::replace_unique_then` proves under the cell's write lock with `Arc::get_mut`
(no other `Arc` or `Weak`), and it must drop inline. The old value is moved out of the `Arc` under that
lock and returned as `Displaced::discarded`, which `Displaced::release` drops after the lock with
`drop_owned`, as for a value of up to 32 bytes today. 1 KiB covers every store of up to 62 `u64` or `f64`
fields (496 bytes) with room to spare; the move under the lock is then at most two copies of 1 KiB,
about what the allocation it replaces costs outside the lock, so the lock is still held for a short,
bounded time. A larger value keeps a new `Arc`.

## Guarantees

- **§6.1, values are replaced, never mutated where readers can see them.** Kept: in place only when
  `Arc::get_mut` finds no other reference under the cell's write lock, which every reader's clone takes
  the read lock for, so no reader can hold or acquire the old value during the move.
- **§11.4 step 1, a value cell's lock is held only for a clone, or a swap and its stamp.** Weakened in
  degree, as at `BASE` for values of up to 32 bytes: the write lock is held for a move of up to 1 KiB
  each way and the stamp. §15's "no write holds the cell for longer than a pointer swap" would need the
  same words. A read waits at most that long behind it.
- **§10.3, values with drop glue that may run user code drop off the writer's thread.** Kept: only values
  that drop inline are replaced in place, so the old contents dropped on the writer's thread run no user
  code; a value that does not drop inline still gets a new `Arc` and its old one goes to the drop threads.
- No TLA+ model covers where a value is stored; the loom models (the engine's value cell is loom's under
  `lithia_loom`) run under `check.py full`.
