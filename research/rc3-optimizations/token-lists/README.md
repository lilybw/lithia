<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `token-lists`: token lists that never spill to the heap (O21)

Branch `research/rc3-optimizations/token-lists`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

The fast path gathers the epoch tokens its runs close in one list per task's poll (`Inline::closes`,
`exec/fast_path.rs`), a `SmallVec` of two entries, each an epoch and a count. Each run's tokens are moved
in by `Tokens::append` (`graph/epoch.rs`), which concatenates: a run that closes a token of the epoch the
list's last entry already holds adds an entry of its own rather than a count. The list then outgrows its
inline space and doubles on the heap: DHAT charges `Held::append` (`graph/epoch.rs:152`) with 50.7 of
`broad`'s 85.4 allocations per write and 8.6 of `deep`'s 16.3 ([hotspots](../survey/hotspots.md)).
`close_list` sorts the list by epoch and merges each epoch's counts before it closes them, so the extra
entries buy nothing.

Merging an appended entry into an entry of the same epoch already in the list keeps a step's list as long
as the number of epochs it closes tokens of, which in a write's step is one or two.

- **Moves:** allocations per write: `broad` 85 → about 35, `deep` 16 → about 8, the other synchronous
  cases by the spills they make; instructions down by the allocator's share of those (a few hundred per
  write on `deep`, a few thousand on `broad`), less the comparisons the merge adds (one pointer compare
  per appended entry). Time within noise or slightly down.
- **Disproved if** `broad`'s allocations per write fall by less than 40% (above 51).

## Design

- `graph/epoch.rs`: `Held::append` moves each of the other list's entries into this one, adding its
  count to an entry of the same epoch among this list's last four, or pushing it when there is none. The
  epoch's `Arc` of a merged entry drops there, a reference count the list's own entry outlives. Four,
  so a step that closes tokens of many epochs costs a bounded scan per entry, not one over the list.
- Nothing else: the list still closes in one step per epoch, in id order (`close_list`).
- A unit test: lists of one epoch appended one into another stay one entry, inline, and close every count.

## Guarantees

- Kept: spec §11.4 step 6 (tokens of one epoch that close together close in one step, and in epoch-id
  order; opens stay one at a time; a run task drops its node's references before closing its tokens:
  the list closes when and where it did). No count changes, only how they are kept until then.
- Weakened or dropped: none.
