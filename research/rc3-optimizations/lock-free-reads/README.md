<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `lock-free-reads`: reads without a lock round trip (O19)

Branch `research/rc3-optimizations/lock-free-reads`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

`Node::read` takes and releases the value cell's reader-writer lock and clones the value's `Arc`; the
`Ref` it returns decrements that count when it drops. That is four locked instructions per `get()`:
the lock's acquire and release and the count's increment and decrement. Reads are the largest single
source of locked instructions ([hotspots](../survey/hotspots.md)): `Node::read` is 17.7% of them on
average across the 14 cases and `Node::commit` 11.5%; value storage and equality hold 31.7% of locked
instructions against 9.4% of instructions. `store-split` makes 765 locked instructions per iteration,
about 530 of them in its 132 reads of `u64` nodes (four readers' runs and the harness's sum over 128).

A value whose type is a primitive scalar of at most eight bytes, held in an atomic word that readers
read under a sequence count, costs a read no locked instruction at all: one load of the count, one of
the word, one more of the count. Its `Ref` holds the value itself, so no count moves either.

- **Moves:** up to four locked instructions fewer per read of such a value, and two to six fewer per
  commit of one (no read lock for the comparator's clone, no `Arc::get_mut` check, one write
  acquisition instead of a lock and unlock). In time at one CPU: `store-split` −10%, `store` and `cell`
  −5% (their 128 reads of `u64` readers; the `[u64; 32]` store itself keeps its `Arc`); every other
  case that reads `u64` nodes a little. More at many cores, where readers no longer write the cell's line.
- **Instructions** fall too, but less: a lock round trip and a clone are about 40 of a read's
  instructions; the sequence count and the word's tag cost some back.
- **Disproved** if `store-split`'s median time at one CPU falls by less than 5%, or if its locked
  instructions per iteration fall by less than 400.

The other two candidates of O19, measured against this one at the level of the cell (below): **(b)** a
read inside a body that borrows instead of cloning, and **(c)** a cell whose readers take no lock, epoch-
or hazard-based. Both keep the `Arc` count's increment and decrement as long as `get()` returns an owned
`Ref`, so their floor is two locked instructions per read where (a)'s is none; they are disproved
against (a) if their per-read cost at the cell level is not below (a)'s.

## Design

**(a) Words, in the engine.**

- `word.rs` (new): the word types, picked by `TypeId` as `drops_inline` picks its types: `u8`, `u16`,
  `u32`, `u64`, `usize`, `i8` to `i64`, `isize`, `f32`, `f64`, `bool` and `char`. Every one is `Copy`
  and at most eight bytes, so its value is its bits. Conversions to and from a `u64` go through `Any`,
  so no `unsafe` is needed and the compiler folds them per type.
- `sync.rs`: `WordCell`, a sequence lock over one `AtomicU64`. The count's low bit marks a write under
  way, the next an empty cell (a value taken by disposal under `disposed = FAIL`, or an output not yet
  emitted). A writer sets the low bit with one compare-and-swap, fences, stores the word, runs what
  must happen before readers see it (the stamp) and stores the next even count with release ordering.
  A reader loads the count with acquire ordering, waits while it is odd, loads the word, fences with
  acquire ordering and loads the count again, retrying if it moved. Under `lithia_loom` it is built
  from loom's atomics and fences, so the models see its every ordering.
- `ValueCell<K>`: a node's or an output's value, a `WordCell` for a word type, else the `ArcCell` of
  BASE, chosen at creation. Its operations return `Ref<K>` instead of `Arc<K>`.
- `Ref<K>`: an `Arc<K>`, or a word type's value itself. `Deref` and every trait go through the value as
  before. `into_arc` and `as_arc` make an `Arc` on demand for a word, kept in the `Ref` for `as_arc`.
  `ptr_eq` of two words compares their bits.
- `Node::commit`, `land_item`, a source write and an output's `land` read the current word without a
  lock and store the next in place under the sequence count, the stamp taken before the count is
  released (spec §11.4 step 5). Values of other types take BASE's path unchanged.
- No inlining changes: `Place::read_or_panic` and `Node::read` stay out of line, so the effect is the
  lock's and the clone's alone, separable from `inline-reads` (R2).

**(b) and (c), at the level of the cell.** In the engine, (b) needs `get()` to return a borrow tied to
the run (a `Ref` with a lifetime, an API change), and (c) needs deferred reclamation: `unsafe` code,
which the crate denies, or a new dependency. So a small program (`cells/`, outside the workspace)
times one read of a `u64` through each: BASE's cell (read lock, clone, drop), a borrow under the read
lock (`with`, the floor of (b)), `arc-swap`'s `load_full` (hazard-like debts) and `crossbeam-epoch`'s
pinned load and clone (epoch-based), and (a)'s word cell, at one thread and with a second thread reading.

## Guarantees

- **§6.1, every read sees the newest committed value.** Kept: a reader that overlaps a write waits for
  it, as it waited for the write lock, and otherwise reads the last word stored.
- **§11.4 step 5, no reader sees a value before its stamp is taken.** Kept: the stamp is taken while
  the count is odd, and a reader returns a word only between two equal even counts. The loom model
  `a_change_read_as_it_lands_reaches_the_end_of_the_chain` (its nodes hold `i32`, a word) and kept
  mutation W21 cover it; each ordering of the sequence count is mutated in turn to show the model
  fails without it.
- **§11.4 step 1, the value cell's lock in the lock order.** Kept in kind: a word cell's write section
  is taken last and held for a store and its stamp, as the write lock was; readers no longer lock, so
  a read inside `with` cannot wait behind a queued write (it copies the word out before calling `f`).
- **§10.5, reads of ghosts.** Kept: the ghost bit is tested first, as before; disposal under
  `disposed = FAIL` empties the word, and a read of an empty cell is `Ghosted`.
- **§3.3, `Ref`.** Changed for word types: `ptr_eq` compares bits, so two reads of an equal word are
  `ptr_eq` though written apart; `as_arc` and `into_arc` allocate; `Ref` grows from 8 bytes, and its
  impls require `K: 'static`, which every node value meets. The spec's "it costs nothing beside the
  `Arc`" would need new words.
- No TLA+ model describes how a value is stored: the specs abstract the cell to `ReadsStamped`, which
  this keeps.
