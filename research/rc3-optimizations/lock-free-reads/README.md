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

## As built

Engine commit `292c4a3`, measured; `1e7763c` shortens a doc comment in `word.rs`. [`change.diff`](change.diff)
against BASE (engine, loom models and tests; the kept mutations are in `.github/scripts/mutations.py`).
As designed, with these differences:

- `WordCell::store_then` returns only what `then` returns, not the word it replaced, which no caller used.
  A writer's load of its own word also made loom explore a single interleaving of the cell's model where
  it explores 32 without it.
- Output cells use the same `ValueCell`; an emit of a word equal to the current one allocates nothing to
  drop off the protocol.
- `Ref` is 32 bytes: the word (an enum of the 14 types, 16 bytes) and the `OnceLock` that keeps the `Arc`
  `as_arc` makes. A `Ref` of any other type is 32 bytes too, holding its `Arc`.
- **The quiet checks** (`exec/model.rs`'s `quiet`, which loom models wait on, and `testing/settled.rs`, behind
  `lithia::test::settled`) now test the waves first and then take each node's scheduling lock; they tested
  the nodes first. With the first build, loom model `a_node_an_unframed_write_has_yet_to_reach_is_not_quiet`
  failed: `c` read 3 after `quiet(&c)` had returned true, though `c`'s run had committed 13 and its epoch
  had settled before (a trace of the failing interleaving). So `quiet` must have found `c` idle under its
  lock before `b` released it, then the wave settled through its dropped epoch (`Weak::strong_count`, which
  neither loom nor a happens-before relation sees), and nothing
  ordered the model thread's read of `c` after `c`'s commit, and a read that takes no lock may then return
  the older word. BASE passed only because its reads lock the cell, which loom orders after the commit's
  unlock (BASE also passes at four preemptions, 249 834 interleavings). Taking the nodes' locks after the
  waves makes each lock follow the run that left its node idle. Kept mutation W12 is still caught.

**Orderings of the sequence count, each undone in turn** (`values.rs`'s two models and the landing model,
`LOOM_MAX_PREEMPTIONS=3`):

| undone | caught by | kept as |
|---|---|---|
| the write leaves the count even | `a_word_is_read_only_once_its_stamp_is_taken`, `a_change_read_as_it_lands_reaches_the_end_of_the_chain` | V1 |
| the reader's acquire fence | `a_word_is_read_only_once_its_stamp_is_taken` | V2 |
| the writer's release fence | `a_word_is_read_only_once_its_stamp_is_taken` | V3 |
| the reader's first count load relaxed | not caught | — |
| the writer's last count store relaxed | not caught | — |

The last two are needed under C11: without the first, a reader can pair an older word with a newer count
(an empty cell read as `Some(0)`); without the second, a reader that sees the final count need not see the
stamp. Loom 0.7 does not produce those reads: it tracks what a thread has seen per thread version, coarser
than C11, so both models pass without them. On x86 neither can happen (loads are not reordered with loads,
nor stores with stores). W21 is still caught by the landing model, now through the word cell.

## Results

Measured on `cloud` (the 2-vCPU KVM guest of the [profile](../survey/profile.md), glibc's allocator), engine
commit `292c4a3`, both binaries built with line tables.

**Gate.** `check.py full` at `292c4a3`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 354 tests (three new: word conversions and a word's `Ref`), the 71 loom models (two new) with and
without the fast path, tools, spec citations, access names, mypy: all pass. TLC not run: no model describes
how a value is stored, and the cell keeps `ReadsStamped`.

**Instructions and locked instructions per iteration** ([`instructions/cloud.json`](instructions/cloud.json);
[`cloud/deep-base.txt`](cloud/deep-base.txt) and [`cloud/deep-branch.txt`](cloud/deep-branch.txt) from
`survey/deep_run.py` and `survey/deep_cost.py`, which also estimate cycles at 20 a locked instruction):

| case | BASE | lock-free-reads | change | locked BASE | locked branch | change | estimated cycles |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep | 431 195 | 435 099 | +0.9% | 4 678 | 3 668 | −1 010 (−22%) | −3.0% |
| broad | 4 249 684 | 4 318 656 | +1.6% | 50 680 | 36 664 | −14 016 (−28%) | −4.0% |
| diamonds | 155 892 | 157 719 | +1.2% | 1 649 | 1 299 | −350 (−21%) | −2.6% |
| tree | 44 881 | 45 890 | +2.2% | 483 | 361 | −122 (−25%) | −0.6% |
| avoidable | 10 096 | 10 170 | +0.7% | 113 | 95 | −18 (−16%) | +5.1% |
| create | 49 812 076 | 46 631 614 | −6.4% | 750 735 | 737 726 | −13 009 (−2%) | −5.6% |
| store | 58 517 | 62 884 | +7.5% | 1 263 | 727 | −536 (−42%) | −8.2% |
| store-all | 557 693 | 568 531 | +1.9% | 6 540 | 5 257 | −1 283 (−20%) | −3.0% |
| **store-split** | **32 501** | **36 991** | **+13.8%** | **769** | **205** | **−564 (−73%)** | **−16.2%** |
| store-projections | 192 452 | 198 687 | +3.2% | 2 595 | 1 916 | −679 (−26%) | −3.2% |
| store-create | 2 282 993 | 2 257 451 | −1.1% | 21 348 | 19 630 | −1 718 (−8%) | −3.1% |
| cell | 64 923 | 70 807 | +9.1% | 1 433 | 761 | −672 (−47%) | −8.6% |
| store-outputs | 62 079 | 66 812 | +7.6% | 1 263 | 702 | −561 (−44%) | −8.0% |
| cell-outputs | 91 484 | 94 109 | +2.9% | 1 593 | 838 | −755 (−47%) | −9.9% |

- Locked instructions fall by four per read of a word and by about six per commit of one: `deep`'s 100
  runs, each a read and a commit, −1 010; `broad`'s 1 000 runs and 1 000 reads, −14 016; `store-split`'s
  132 reads and five commits, −564, past the 400 that would have disproved it.
- Instructions rise. Attributed on `store-split` (`survey/profile_run.py`, `survey/callgrind_cost.py`):
  `value storage and equality` 8 501 → 12 221 a iteration, the harness 1 640 → 2 779, `atomics and Arc
  counts` 2 685 → 1 963. By function, `Place::read_or_panic` 2 640 → 5 676 and `Node::read` 4 224 → 4 884:
  about 28 instructions more a read, nearly all of them moving the 32-byte `Ref` (with its `Result` around
  it) through two calls that are not inlined, where BASE moved a pointer. Probes, not committed, on
  `store-split` (`instructions.py --no-write`): with `inline-reads`' inlining of `Place::read`,
  `read_or_panic` and `Node::read` on top, 32 780 → 33 077 (+0.9% on BASE); with a 16-byte `Ref` as well
  (no `OnceLock`, so no `as_arc` for a word), 32 026 → 31 078 (−3.0%), and `store-outputs` −3.4%.
- `create` and `store-create` fall: a node of a word type allocates no `Arc` for its value.

**Time** ([`cloud/ab.json`](cloud/ab.json), `ab_time.py`, five interleaved repeats at 1 and 2 CPUs): 17 of
30 faster beyond noise, none slower.

| case | CPUs | BASE median [fastest–slowest] | lock-free-reads | ratio | allocations BASE / branch |
|---|---:|---|---|---:|---|
| **store-split** | 1 | 5.41 µs [5.39–5.83] | 3.29 µs [3.27–5.32] | **0.61** | 11 / 11 |
| store-split | 2 | 5.50 µs [5.43–11.5] | 3.31 µs [3.27–4.26] | 0.60 | 11 / 11 |
| store | 1 | 8.88 µs [8.78–9.08] | 6.84 µs [6.76–9.69] | 0.77 ≈ | 17 / 17 |
| store | 2 | 8.89 µs [8.74–9.90] | 6.86 µs [6.80–7.87] | 0.77 | 17 / 17 |
| cell | 1 | 10.2 µs [10.1–11.0] | 7.66 µs [7.60–7.79] | 0.75 | 18 / 18 |
| cell | 2 | 10.5 µs [10.1–15.0] | 7.99 µs [7.73–11.2] | 0.76 ≈ | 18 / 18 |
| store-outputs | 1 | 8.95 µs [8.81–9.10] | 6.69 µs [6.65–6.82] | 0.75 | 17 / 16 |
| cell-outputs | 1 | 12.8 µs [12.7–13.4] | 9.55 µs [9.43–11.0] | 0.75 | 89 / 53 |
| deep | 1 | 50.9 µs [49.8–52.5] | 46.0 µs [45.6–49.5] | 0.90 | 16.3 / 16.3 |
| broad | 1 | 537 µs [529–551] | 471 µs [463–508] | 0.88 | 85.3 / 85.4 |
| diamonds | 1 | 18.0 µs [17.8–21.1] | 16.5 µs [16.4–16.8] | 0.92 | 28.6 / 28.6 |
| tree | 1 | 5.33 µs [5.27–5.47] | 4.83 µs [4.79–4.91] | 0.91 | 12.1 / 12.1 |
| avoidable | 1 | 1.21 µs [1.20–1.23] | 1.16 µs [1.15–1.19] | 0.95 | 7 / 7 |
| store-all | 1 | 67.8 µs [66.6–71.0] | 61.3 µs [61.1–65.1] | 0.90 | 27 / 27 |
| store-projections | 1 | 24.9 µs [24.7–27.0] | 22.3 µs [22.1–22.5] | 0.89 | 56.7 / 56.6 |
| create | 1 | 6,482 µs [6,192–6,819] | 6,226 µs [5,914–8,570] | 0.96 ≈ | 31 569 / 30 569 |
| store-create | 1 | 610 µs [286–788] | 549 µs [289–767] | 0.90 ≈ | 2 148 / 2 020 |
| parallel | 1 | 2,052 µs [2,043–2,240] | 2,051 µs [2,040–2,150] | 1.00 ≈ | 23 / 23 |

At two CPUs every case's ratio is within 0.02 of its one-CPU ratio but `create` (0.92) and `store-all`
(0.85); those marked ≈ have an outlier in one range. By the protocol's rule a difference also needs instructions to move the same way, which they
do not; the change is aimed at locked instructions, which the rule's own note says to judge by time, and
locked instructions and estimated cycles move with time in every case. Allocations: `create` −1 000 an
iteration (an `Arc` a node), `store-create` −128, `cell-outputs` −36 (mostly its 32 emitted words, which
land without an `Arc`), `store-outputs` −1.

**The candidates against each other** (`cells/`, one read of a `u64` and its handle dropped;
[`cells/time-cloud.tsv`](cells/time-cloud.tsv), median of 7 runs of 20 million reads, and
[`cells/count-cloud.tsv`](cells/count-cloud.tsv), callgrind):

| cell | ns a read, 1 thread | ns a read, 2 threads | instructions a read | locked a read |
|---|---:|---:|---:|---:|
| BASE: read lock, `Arc` clone | 19.2 | 345 | 53 | 4 |
| (b) borrow under the read lock (`with`) | 14.1 | 206 | 41 | 2 |
| (c) `arc-swap`, `Arc` cloned out | 22.9 | 239 | 91 | 4 |
| (b)+(c) `arc-swap`'s guard, borrowed | 13.5 | 13.9 | 85 | 2 |
| (c) `crossbeam-epoch`, pinned, `Arc` cloned out | 17.6 | 188 | 71 | 3 |
| (b)+(c) `crossbeam-epoch`, pinned, borrowed | 7.2 | 10.9 | 64 | 1 |
| **(a) word cell** | **1.3** | **1.3** | **24** | **0** |

With a second thread reading the same cell, every cell whose readers write it (a lock or a count) slows
10 to 18 times as its line moves between the cores; the word cell and the two that only borrow do not.
Every read that hands out an owned value keeps the `Arc` count's two locked instructions, so (b) and (c)
reach (a)'s cost in neither instructions nor locked instructions; both are disproved against it. A first
callgrind run counted 1.00 locked instructions a read for the borrow; its code has two, both executed once
a read when counted per address, and the run recorded here counts 2.00.

## Conclusion

**Adopt, with `inline-reads`.** The hypothesis holds and goes past what it expected: `store-split` is 39%
faster at one CPU (3.29 against 5.41 µs, ranges apart), not 10%; `store`, `cell` and both outputs cases 23–25%
faster, not 5%; every case that reads a word is faster, the chains 5–12%; locked instructions fall by
16–73% in every case but the two that create nodes (−2%, −8%). The cell benchmark shows why and what more cores would see: a word's read costs
1.3 ns and no locked instruction, and does not slow when another core reads it, where BASE's read costs 19
ns alone and 345 ns beside a second reader. Instructions rise, by moving a 32-byte `Ref` through two calls;
`inline-reads` (adopted) takes nearly all of that back, and a 16-byte `Ref` the rest.

What needs the maintainer's word:

1. **`Ref` for word types (spec §3.3).** `ptr_eq` compares bits, `as_arc` and `into_arc` allocate, the impls
   need `K: 'static`, and "it costs nothing beside the `Arc`" no longer holds. Keeping `as_arc` costs the
   `OnceLock` and 16 bytes of every `Ref`; dropping it for words, or returning an `Arc` by value, gives the
   16-byte `Ref` of the probe.
2. **Reads take no lock, so a read sees a commit only through happens-before** (spec §6.1). The loom
   models found one place that relied on the cell's lock instead, the quiet checks, fixed here, which changes
   `lithia::test::settled` too; every other model passes as it is, so as far as they reach, the reads that
   must see a commit follow it.
3. **Two orderings loom cannot check** (the reader's first acquire, the writer's last release): argued from
   C11 above, harmless on x86; Miri or a weak-memory model checker could cover them.

Found on the way:

- An output's value lands before its stamp is taken, at BASE: `OutputCell::land` replaces the value under
  the cell's own lock and `place::write_output` and `Node::land_item` stamp afterwards. That is the order
  finding 3 of `docs/tla/README.md` fixed for a node's own value (`ReadsStamped`); whether a reader of an
  output can publish under an older stamp than the output's change, as `a_change_read_as_it_lands_reaches_the_end_of_the_chain`
  showed for nodes, is unchecked. This branch keeps BASE's order for outputs.
- Under loom 0.7, a relaxed load by a writer of a location only it writes cut a two-thread model from 32
  interleavings to one; models of lock-free cells should check their interleaving counts.
