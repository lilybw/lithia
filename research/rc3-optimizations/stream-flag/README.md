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
