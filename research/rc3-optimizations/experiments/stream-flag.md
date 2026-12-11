<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# R5 `stream-flag`: an output's change wakes streams only where one exists

Branch `research/rc3-optimizations/stream-flag` (tip `025377f`, engine `6a6a833`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest.

**Hypothesis.** Each changed output locked its change sender to find no stream (`OutputCell::notify`). A
`streamed` flag on each output cell, as a node's header has, turns the lock into a load: about −30 to −40
instructions per changed output on `cell-outputs` and `store-outputs`, nothing else. *Disproved if* either
falls by less than 20 instructions an iteration, or any case rises beyond noise.

## Change

- `graph/outputs.rs`: `OutputCell` gains `streamed: AtomicBool`; `notify` returns before the lock while
  it is false. `changes.rs`: an output's stream sets its cell's flag under the sender's lock, before its
  first read, and no longer sets the host-node's.
- Safe by the node's order: a change stores the value under the cell's write lock and loads the flag
  after; a stream stores the flag and reads under the read lock after. A loom model
  (`a_stream_of_an_output_sees_a_write_that_races_its_subscription`, 21 interleavings) checks it.

## Result

Gate: `check.py full` (351 tests, 70 loom models). TLC not run: streams are not modelled.

| case | function | BASE | stream-flag | change |
|---|---|---:|---:|---:|
| cell-outputs | `Node::publish_host` | 18 420 | 18 411 | −9 |
| store-outputs | `Place::write` of a source output | 749 | 740 | −9 |

Whole cases within callgrind's 1% spread; time within noise on every case at 1 and 2 CPUs
(`store-outputs` 8.90 → 8.89 µs, `cell-outputs` 12.76 → 12.76 µs at one CPU); allocations unchanged. An
uncontended `parking_lot` lock and unlock over an empty slot costs little more than the load; what it
saves is two locked instructions per changed output.

Found on the way: at BASE an output's stream set its host-node's `streamed` flag, so every later change of
the host-node's own value took its sender's lock for nothing.

## Verdict

**Reject**, disproved by its own measure: 9 instructions, not 30 to 40. Sound and free where streams exist.

**Decided** (2026-12-05): rejected for its saving, but it may ride with emit-once, which touches the same
cell; the host-node flag found on the way is fixed at adoption. Only the fix went in: an output's stream
no longer flags its host-node (`2d55ace`, kept mutation E6), in `research-and-development` through merge
`4242d12`, 1.0.0-rc.3. The output cell keeps no flag of its own.

Full folder: `research/rc3-optimizations/stream-flag/` at `617fe7a`.
