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

## As built

Engine commit `a497a37`, in two steps:

1. `9eba49b` raised `IN_PLACE_LIMIT` to 1 KiB as designed. Allocations fell as predicted, but
   instructions did not (`store` +1.3%, `cell` +1.9%, within the spread of counts): attributed with
   `survey/profile_run.py` and `survey/callgrind_cost.py` on `store`, the allocator saved 158 instructions
   per write and `memcpy` cost 147 more, the 256-byte value moved out of the `Arc`, into
   `Displaced::discarded` and on to `drop_owned`, about five copies of what had been a pointer.
2. `a497a37` overwrites a value that has no drop glue (`!needs_drop`), through a new
   `ArcCell::overwrite_unique_then`: `get_mut` under the write lock, then `*current = value`, which drops
   nothing; the old value is never moved out. A value with drop glue that drops inline (a `String`, a
   `Vec<u8>`: all at most 24 bytes) keeps the swap of `BASE`. Attributed again on `store`: the allocator
   −136 per write, `memcpy` unchanged (1 151 → 1 146).

An edge test (`a_value_a_reader_holds_is_never_replaced_in_place`, `crates/test/tests/edge/values.rs`)
writes a `[u64; 64]` while a reader holds its `Ref` and checks the reader keeps the old value, and that
unshared writes in between still land.

## Results

`check.py full` passed on both builds (352 tests; loom 69 and 69). Not a part TLA+ models.

**Allocations per iteration** ([cloud/ab.json](cloud/ab.json)), as predicted: `store` 17 → 16, `store-all`
27 → 26, `store-projections` 56.7 → 55.7, `cell` 18 → 17; nothing else moved (`store-outputs` and
`cell-outputs` write `u64` outputs, `store-create` creates its store once per iteration and never writes it).

**Instructions per iteration** ([instructions/cloud.json](instructions/cloud.json)): `store` 57 810 →
57 230 (−1.0%), `store-all` −0.1%, `store-projections` −0.1%, `store-create` −0.7%, `cell` +0.5%, the rest
−0.1% to +0.5%: the saving is about 136 per write (attributed above), a quarter of a percent of these cases,
under the spread of whole-case counts.

**Time** ([cloud/ab.json](cloud/ab.json)): every case within noise at 1 and 2 CPUs (`store` 8.9 → 8.8 µs,
`cell` 10.2 → 10.1 µs, `store-all` 66.7 → 66.7 µs).

## Conclusion

**Adopt.** A store write now allocates as a plain write does, the hypothesis's expected effect, and the
instructions it saves are the allocation's, about 136 per write; it was disproved only below 60. The
first build shows why the move matters as much as the limit: replacing a large value by moving the old one
out costs in copies what the allocation saved, so the value must be overwritten, which is possible only
for values without drop glue. The cell's write lock is now held for one copy of up to 1 KiB where it
was held for a pointer swap.

Found on the way:

- Spec §11.4 step 1 ("held only for a clone, or for a swap and the stamp") and §15's "no write holds the
  cell for longer than a pointer swap" already were not exact at `BASE`, which moved values of up to 32
  bytes in place; with this change they should say "a swap, or a copy of at most 1 KiB".
- Values with drop glue that does not drop inline (a `Vec<String>`, a store with heap fields) still take a
  new `Arc` per write, and their writes clone the whole value first; spec §6.1's persistent collections
  remain the answer there.
