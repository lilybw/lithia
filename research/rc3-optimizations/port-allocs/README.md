<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# port-allocs (O14): port records allocate once

Branch `research/rc3-optimizations/port-allocs`, from `BASE` (`8ecc78c`).

## Hypothesis

A node with ports and a reader of some of a parent's ports pay allocations that hold nothing
long-lived (code survey 1.1, 1.5, C4, C5):

- **A node with ports** makes 3 allocations beside its record: the `Ports` box, the `Arc` of
  `PortVersions`, and the boxed slice inside it, which every `newest` and `set` reaches through one
  more pointer.
- **A partial reader** makes 4: the `Vec` `Options::reads` copies its masks into, the `merged`
  vector `new_node` folds them into (both freed at once), the slice of `Read`, and the `Ports` box,
  56 bytes, 32 of them a `told` slot only a node with ports uses. A reader of an output builds a
  `hosted` vector of masks the same way.

Expected (HYPOTHESES.md O14):

- −1 allocation per node with ports, −2 to −3 per partial reader, −1 dependent load per reader per
  release, −32 bytes per reader's box.
- `store-create` (a 32-port store and 128 readers of one port each, created, flushed and dropped per
  iteration) −3–5% instructions, about −385 of its 2 148 allocations (1 + 3 × 128).
- **Disproved** if `store-create` moves by less than 2%.
- The release paths (`store`, `cell`, `store-outputs`) may gain a little from the shorter chain to
  the stamps; cases without ports should not move.

## Design

- **Versions and `told` in one `Arc`.** `PortVersions` becomes an unsized record: the value port
  count, the `told` mutex and the stamps, a slice. It is built at the smallest of a few fixed slot
  counts that holds P + 2 and unsized to `Arc<PortVersions>`, a pointer and a length, so the stamps sit
  in the `Arc`'s own allocation (one allocation where there were two, one dependent load fewer), and
  `told` moves out of the `Ports` box into the record only a node with ports has. Its children's
  `Read`s share the same `Arc`, as before; only the node itself locks `told`.
- **A reader's box holds its reads inline.** `Ports::reads` keeps up to one parent's `Read` inline (a
  `SmallVec`), so a reader of one parent with ports allocates only its box, now without the `told`
  slot.
- **No temporary masks.** `Options::reads` keeps up to two masks inline instead of copying them into a
  `Vec`; `new_node` builds each parent's `Read` with an empty mask and folds every dependency's mask into
  its parent's by binary search, so neither the `merged` nor the `hosted` vector exists. The masks are
  the ones `BASE` computes: given ones intersected with the parent's ports, an output's port and the
  reserved ones for a dependency on an output, the own port and the reserved ones for one on a
  host-node, and every value port otherwise.
- The access module's surface (`lithia_access::reads(options, &[PortSet])`) is unchanged.

## Guarantees

None at risk: the same masks, the same stamps, the same telling under the same lock (spec §7.6); only
where they are stored changes. `told` stays a leaf lock taken by the node alone. A node's failure, held by
`told` while told, now lives in an `Arc` its readers share, so it is freed with the last of the node and
its readers instead of with the node; a `Failure` owns no user data, so where it drops does not matter
(spec §10.3). No TLA+ model covers allocation; the loom models run under `check.py full`.
