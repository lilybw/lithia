<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `inline-reads`: reads inline through the place (R2)

Branch `research/rc3-optimizations/inline-reads`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

rc.3 reads every handle through a `Place` (a node's own value, or an output of a host-node). `get()`
calls `Place::read_or_panic`, which is not inlined, which calls `Node::read`, which is not inlined either:
in `store`, 2 560 + 4 224 instructions for 128 reads against rc.2's 5 412, about 11 more per read
([profile](../survey/profile.md), finding 1). Inlining the place's match and the node's read into `get()`,
with the output arm and the panic out of line, gives those 11 back.

- **Moves:** `store-split` about −1.5 k instructions per iteration (128 reads), `store` and `cell` about
  −1.4 k, `store-outputs` and `cell-outputs` likewise for their 128 reads (through the output arm, so
  less); the other cases by about 11 instructions per read they make (`broad` 1 000 reads, `deep` one).
  Time within noise on most cases; the reads are a few percent of a write.
- **Disproved if** `store-split` falls by less than 1 k instructions per iteration.

## Design

- `place.rs`: `Place::read` and `Place::read_or_panic` are `#[inline]`. The node arm calls `Node::read`
  inline; the output arm is a function of its own, `#[inline(never)]`, so the match stays two words of
  code at each call. The panic of a read under `disposed = FAIL` moves to a `#[cold]` function that
  keeps `#[track_caller]`, so the message and its location stay as they are.
- `handles.rs`: `Node::read` is `#[inline]`; its ghost branch (a diagnostic or `Err(Ghosted)`) stays as
  it is, behind the one load of the phase.
- Nothing else changes: no type, no lock, no ordering.

## Guarantees

- Kept: spec §10.5 (a read of a disposed node fails, warns or reads as its `disposed` option says), the
  panic's message and caller location, §3.7 (an output reads its own cell), §11.4 (reads take the value
  cell's read lock only).
- Weakened or dropped: none. Only where the compiler places code changes.

## Results

Engine commit `3c25860`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc's allocator). [`instructions/cloud.json`](instructions/cloud.json)
names `32a0f44`, the commit whose tree, with this change not yet committed, it measured; the tree was
`3c25860`'s.

**Gate.** `check.py full`: fmt, clippy (with `lithia_loom`, scaling and the lock variants), rustdoc, 351
tests, the 69 loom models with and without the fast path, tools, spec citations, access names, mypy: all
pass. TLC not run: nothing the TLA+ models describe changed.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | inline-reads | change |
|---|---:|---:|---:|
| deep | 431 232 | 429 467 | −1 765 (−0.4%) |
| broad | 4 247 314 | 4 208 938 | −38 377 (−0.9%) |
| diamonds | 156 022 | 155 529 | −494 (−0.3%) |
| tree | 44 928 | 44 651 | −277 (−0.6%) |
| avoidable | 10 042 | 10 041 | −1 |
| create | 49 807 392 | 49 771 164 | −36 227 (−0.1%) |
| store | 58 167 | 55 516 | −2 651 (−4.6%) |
| store-all | 557 465 | 554 430 | −3 036 (−0.5%) |
| **store-split** | **32 380** | **29 837** | **−2 543 (−7.9%)** |
| store-projections | 192 459 | 189 233 | −3 227 (−1.7%) |
| store-create | 2 285 739 | 2 299 568 | +13 829 (+0.6%) |
| cell | 65 723 | 62 674 | −3 050 (−4.6%) |
| store-outputs | 62 500 | 59 593 | −2 907 (−4.7%) |
| cell-outputs | 92 776 | 89 764 | −3 011 (−3.2%) |

- Attributed with `survey/profile_run.py` and `survey/callgrind_cost.py` on `store-split`: `value storage
  and equality` falls from 8 511 to 1 119 per iteration, and the harness, into whose `sum` the read is now
  inlined, rises from 1 607 to 6 711; −2 288 net, about 9 instructions per read (the 128 reads of `sum` and
  the 128 of the readers' bodies). `Place::read_or_panic` and `Node::read` no longer appear as functions.
- `store-create`'s +0.6% is callgrind's own spread on that case: the profiling run of the same two
  binaries counted 2 298 223 for BASE and 2 274 397 here (−1.0%). Each of its iterations creates and frees
  129 nodes, and its count moves by about 1% from one callgrind run to the next.
- Every case that reads through `get()` falls by about 10 instructions per read; the output arm, kept out
  of line, costs no more than before (`store-outputs` and `cell-outputs` fall as `store` and `cell` do,
  their `sum` reading plain readers).

**Time** ([`cloud/ab.json`](cloud/ab.json), `ab_time.py`, five interleaved repeats at 1 and 2 CPUs):
within noise on every case and CPU count by the overlap rule. The cases the reads matter to most:

| case | CPUs | BASE median [fastest–slowest] | inline-reads | ratio |
|---|---:|---|---|---:|
| store-split | 1 | 5.44 µs [5.39–5.92] | 5.26 µs [5.21–5.43] | 0.97 ≈ |
| store-split | 2 | 5.46 µs [5.38–5.80] | 5.31 µs [5.24–7.91] | 0.97 ≈ |
| store | 1 | 8.84 µs [8.78–9.07] | 8.83 µs [8.67–9.60] | 1.00 ≈ |
| cell | 1 | 10.19 µs [10.10–10.43] | 9.97 µs [9.93–10.22] | 0.98 ≈ |
| store-outputs | 1 | 8.88 µs [8.83–9.30] | 8.73 µs [8.70–8.92] | 0.98 ≈ |
| cell-outputs | 1 | 12.77 µs [12.67–19.51] | 12.68 µs [12.57–16.73] | 0.99 ≈ |

`store-split` at one CPU misses the rule by 0.04 µs (the fastest BASE sample, 5.39, under the slowest
branch sample, 5.43). `broad` at 2 CPUs (1.10) and `store-create` at 2 CPUs (1.29) are the machine's
noise: their ranges are 20% and 120% wide on both sides. Allocations are unchanged on every case.

## Conclusion

**Adopt.** The hypothesis holds: `store-split` falls by 2 543 instructions per iteration, more than the
1.5 k expected and well past the 1 k that would have disproved it, and every case that reads falls by
about 10 instructions per read, which gives back rc.3's read cost against rc.2. Time moves the same
way on the read-heavy cases (−2 to −3%) but stays within this machine's noise. Nothing changes in
behaviour, and nothing in the spec. It combines with anything: it touches only `place.rs` and one
attribute in `handles.rs`.
