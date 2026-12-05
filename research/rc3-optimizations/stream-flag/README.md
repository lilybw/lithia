<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `stream-flag`: an output's change wakes streams only where one exists (R5)

Branch `research/rc3-optimizations/stream-flag`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

Each output that changes locks its change sender to find that no stream exists (`OutputCell::notify`),
once per changed output per item and per write of a source output
([profile](../survey/profile.md), finding 3). A node already skips that lock behind its header's
`streamed` flag, which a stream sets when it subscribes (`Header::notify_changes`). The same flag on each
output cell turns the lock into one load where no stream exists.

- **Moves:** about −30 to −40 instructions per changed output: `cell-outputs` (one changed output per
  write) and `store-outputs` (one written output per write) by that much, about −0.05%; nothing else.
  Too small to show in time, so it is judged by instructions, and by what it costs where streams exist
  (nothing more than a load).
- **Disproved if** `cell-outputs` or `store-outputs` falls by less than 20 instructions per iteration, or
  any case rises by more than its noise.

## Design

- `graph/outputs.rs`: `OutputCell` gains `streamed: AtomicBool`, false until a stream subscribes;
  `notify` returns before the lock when it is false.
- `changes.rs`: a stream of an output sets its cell's flag, under the sender's lock and before its first
  read of the value, as a stream of a node sets the header's; it no longer sets the host-node's flag,
  which only the host-node's own streams need.
- The order that makes it safe is the node's: a change stores the output's value under the value cell's
  write lock and loads the flag after; a stream stores the flag and reads the value under the same cell's
  read lock after. Whichever takes the cell's lock second sees the other: the stream reads the new value,
  or the change sees the flag and wakes the stream.
- A loom model: a stream subscribes to an output while a write of that output lands; the stream's values
  end with the written value.

## Guarantees

- Kept: spec §3.7 rule 1 (an output is a stream of items: a stream that subscribes while an item lands
  either reads that item as its current value or is woken for it), §3.6 (`changes()` yields the current
  value first, then each change), §11.4 step 1 (the stream sender is taken under the write lock, where
  it is taken at all).
- Weakened or dropped: none.

## Results

Engine commit `6a6a833`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md)).

**Gate.** `check.py full` on `6a6a833`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 351 tests, 70 loom models with and without the fast path, tools, spec citations, access names,
mypy: all pass. TLC not run: streams are not in the TLA+ models, and their spec is unchanged.

The new loom model, `a_stream_of_an_output_sees_a_write_that_races_its_subscription`
(`crates/test/tests/loom/outputs.rs`, 21 interleavings at the default preemption bound of 3), subscribes to
a source output while another thread writes it, and checks that the stream's last value is the write's.
It passes at BASE and here, and fails ("the stream missed the write") when the stream never sets the flag,
so it sees a change that lands after the stream's first read.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | stream-flag | change |
|---|---:|---:|---:|
| deep | 431 154 | 431 226 | +72 (+0.0%) |
| broad | 4 250 241 | 4 250 043 | −199 (−0.0%) |
| diamonds | 155 857 | 155 897 | +41 (+0.0%) |
| tree | 44 921 | 44 907 | −15 (−0.0%) |
| avoidable | 10 065 | 10 014 | −51 (−0.5%) |
| create | 49 710 774 | 49 689 330 | −21 444 (−0.0%) |
| store | 58 263 | 57 910 | −353 (−0.6%) |
| store-all | 558 037 | 557 953 | −85 (−0.0%) |
| store-split | 32 541 | 32 778 | +238 (+0.7%) |
| store-projections | 192 455 | 192 441 | −14 (−0.0%) |
| store-create | 2 270 795 | 2 294 197 | +23 402 (+1.0%) |
| cell | 65 628 | 65 818 | +190 (+0.3%) |
| store-outputs | 62 252 | 61 961 | −291 (−0.5%) |
| cell-outputs | 92 371 | 92 175 | −196 (−0.2%) |

Every difference here, but for the few instructions below, is callgrind's spread between runs, about 1%
on the store cases (`store`, which this change does not touch, moves by −353). The change itself is
too small for this table, so it was measured where it is, with `survey/profile_run.py` and
`survey/callgrind_cost.py`, inclusive of the functions the notify is inlined into:

| case | function | BASE | stream-flag | change |
|---|---|---:|---:|---:|
| cell-outputs | `Node::publish_host` (one changed output per write) | 18 420 | 18 411 | −9 |
| store-outputs | `Place::write` of a source output (one per write) | 749 | 740 | −9 |

So an output's change without a stream saves 9 instructions, not 30 to 40: an uncontended lock and
unlock of `parking_lot`'s mutex over an empty slot costs little more than the load that replaces it. It
also saves the two locked instructions of that lock and unlock, which cost about 20 cycles each
uncontended and more when another core has the line.

**Time** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs): within noise on
every case and CPU count.

| case | CPUs | BASE median [fastest–slowest] | stream-flag | ratio |
|---|---:|---|---|---:|
| store-outputs | 1 | 8.90 µs [8.82–9.08] | 8.89 µs [8.78–9.04] | 1.00 ≈ |
| store-outputs | 2 | 9.01 µs [8.79–11.20] | 8.95 µs [8.82–9.61] | 0.99 ≈ |
| cell-outputs | 1 | 12.76 µs [12.67–12.99] | 12.76 µs [12.69–12.93] | 1.00 ≈ |
| cell-outputs | 2 | 13.80 µs [13.30–47.91] | 13.73 µs [13.11–51.41] | 1.00 ≈ |

Allocations are unchanged on every case.

## Conclusion

**Reject.** The hypothesis is disproved by its own measure: a changed output saves 9 instructions, not
30 to 40, and neither `cell-outputs` nor `store-outputs` falls by the 20 instructions per iteration that
would have kept it. Nothing moves in time.

The change is sound (the loom model above) and costs nothing where streams exist, and it does save a
lock round trip, two locked instructions, per changed output. That matters only where many outputs
change per item, or at many cores; if emit-once is adopted, the flag can go with it at no risk, since
the two touch the same cell. The maintainer's call; on this evidence it does not earn a place of its own.

Found on the way: at BASE a stream of an output set its host-node's `streamed` flag, though it
subscribes to the output's own sender, so every later change of the host-node's own value took its
sender's lock for nothing. This branch sets the output's flag instead.
