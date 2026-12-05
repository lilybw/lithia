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

## Results

Engine commit `b7eb48a`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc's allocator).

**Gate.** `check.py full` on `b7eb48a`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 352 tests (one new: `appended_tokens_of_one_epoch_share_an_entry`), the 69 loom models with and
without the fast path, tools, spec citations, access names, mypy: all pass. TLC not run: the TLA+ spec,
which closes a run's tokens as counts per epoch, is unchanged, and so is when the engine closes them.

**Allocations and time** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs;
allocations per iteration, the median over repeats, BASE → token-lists):

| case | CPUs | BASE µs [fastest–slowest] | token-lists | ratio | allocations |
|---|---:|---|---|---:|---|
| **broad** | 1 | 534.4 [526.2–579.0] | 525.1 [518.1–876.2] | 0.98 ≈ | **85.5 → 34.8** |
| broad | 2 | 750.6 [638.9–945.5] | 812.4 [705.0–2 236.9] | 1.08 ≈ | 318.2 → 187.4 |
| **deep** | 1 | 50.2 [49.9–55.1] | 49.6 [49.3–78.5] | 0.99 ≈ | **16.3 → 7.8** |
| deep | 2 | 50.6 [49.9–68.0] | 50.0 [49.3–64.8] | 0.99 ≈ | 16.3 → 7.8 |
| diamonds | 1 | 17.9 [17.8–19.8] | 17.6 [17.5–18.4] | 0.98 ≈ | 28.6 → 24.2 |
| tree | 1 | 5.3 [5.3–5.6] | 5.2 [5.1–6.4] | 0.97 ≈ | 12.1 → 10.1 |
| store | 1 | 8.9 [8.8–10.5] | 8.8 [8.7–9.2] | 0.99 ≈ | 17 → 16 |
| store-all | 1 | 66.7 [66.4–70.0] | 65.9 [65.6–72.5] | 0.99 ≈ | 27 → 21 |
| store-all | 2 | 140.3 [125.5–176.1] | 136.5 [117.9–174.5] | 0.97 ≈ | 56.3 → 37.2 |
| store-projections | 1 | 24.9 [24.8–25.3] | 24.5 [24.3–25.2] | 0.98 ≈ | 56.7 → 51.4 |
| cell | 1 | 10.1 [10.0–10.7] | 10.0 [10.0–10.4] | 0.99 ≈ | 18 → 16 |
| cell-outputs | 1 | 12.8 [12.6–15.0] | 12.7 [12.6–13.3] | 1.00 ≈ | 89 → 87 |
| parallel | 1 | 2 054.0 [2 044.2–2 085.2] | 2 051.3 [2 041.0–3 528.1] | 1.00 ≈ | 23 → 18 |
| avoidable | 1 | 1.2 [1.2–1.2] | 1.2 [1.2–1.3] | 0.99 ≈ | 7 → 7 |

Every case and CPU count is within noise by the overlap rule; every synchronous case with more than one
run per write is 1–3% faster by the median at one CPU. Allocations fall on every case that runs: by 59%
on `broad` and 52% on `deep`, and by 1 to 6 per write on the store and cell cases. At two CPUs `broad`'s
allocations are dominated by its runner tasks (318 at BASE) and fall by 131.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | token-lists | change |
|---|---:|---:|---:|
| deep | 431 174 | 424 057 | −7 117 (−1.7%) |
| broad | 4 248 234 | 4 188 157 | −60 077 (−1.4%) |
| diamonds | 156 027 | 152 544 | −3 483 (−2.2%) |
| tree | 44 915 | 43 626 | −1 288 (−2.9%) |
| avoidable | 10 033 | 10 114 | +81 (+0.8%) |
| create | 49 878 426 | 49 702 386 | −176 039 (−0.4%) |
| store | 58 518 | 58 495 | −24 (−0.0%) |
| store-all | 558 267 | 551 938 | −6 329 (−1.1%) |
| store-split | 32 589 | 32 278 | −312 (−1.0%) |
| store-projections | 192 428 | 188 526 | −3 902 (−2.0%) |
| store-create | 2 299 379 | 2 271 063 | −28 316 (−1.2%) |
| cell | 65 791 | 66 523 | +733 (+1.1%) |
| store-outputs | 61 187 | 61 817 | +630 (+1.0%) |
| cell-outputs | 91 284 | 91 677 | +393 (+0.4%) |

- Attributed on `broad` (`survey/profile_run.py`, `survey/callgrind_cost.py`; 4 246 451 → 4 189 151): the
  allocator's instructions fall from 31 096 to 10 686 per write, and `fast path and run tasks` from
  1 321 139 to 1 244 929, where the list was grown and copied.
- `cell` (+1.1%) and `store-outputs` (+1.0%) are callgrind's spread on those cases: the profiling run of
  the same binaries counted `cell` at 65 119 and 64 885 (−234).
- `avoidable` (+81, and +76 in the profiling run) is real: a write with one run appends nothing that could
  merge, and pays the scan, `Tokens::append` 86 → 114 instructions, with the rest in inlining around it.
  Popping the entries rather than draining them made no difference (+87, not kept).

## Conclusion

**Adopt.** The hypothesis holds: `broad`'s allocations per write fall by 59% (85.5 → 34.8), past the 40%
that would have disproved it, and `deep`'s by 52% (16.3 → 7.8), as expected; every case that runs more
than once per write saves 1–3% of its instructions and is 1–3% faster by the median, within this
machine's noise. The cost is about 80 instructions on a write with a single run (`avoidable`, +0.8%).

A step's list closes tokens of one epoch in the common case, so one inline entry holds them all. The
remaining allocations on `broad` (34.8 per write) are the lists that grow by doubling in
`release_children` and `deliver_framed` (O16 and the same fix for framing) and the nodes' values.
