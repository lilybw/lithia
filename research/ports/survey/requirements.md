<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# What lithion and lita need from lithia

lithion's spec settles that ports are introduced by lithion, that their fundamentals live in lithia
without being offered to `node!`'s users, and that an input may depend on one port of a cell
(`adder.sum`) or on the whole cell (lithion P3). lita's processes are lithion cells whose outputs
are ports, and lita aims to be effectively real time. From lithia that asks for:

1. **One body, several outputs.** A run produces all of a cell's ports at once.
2. **Precision.** A child that reads some ports of a parent reruns only when one of those changed.
3. **Completeness.** Once a write has settled, every child has run on the latest value of each port
   it reads: no change is lost by the filtering.
4. **Consistency.** A child reading two ports of one cell, or a join below readers of different
   ports, never sees ports from different runs: the glitch freedom lithia gives whole nodes
   (spec §7) holds port by port.
5. **No cost for plain nodes.** rc.2 spent its effort on instruction counts; a feature only crates
   built on lithia use should not give that back.
6. **Status alongside.** A cell's status is itself a port to lithion (P3), and a failed cell fails
   all its ports (D5).

## What `cell!` would do with it

- **Ports and diff.** The struct `cell!` generates for a cell's outputs is the node's value; port *i*
  is field *i*, and the generated diff compares field by field. Equality per port is lithion's to
  choose (`PartialEq` by default, identity for a GPU buffer's handle in lita).
- **Reads.** `adder.sum` becomes a dependency on `adder` with the mask of `sum`; `adder` alone, the
  whole mask. Two inputs on ports of one cell merge into one parent with the union of their masks
  (`expand/create.rs`), as two handles of one node already make one dependency.
- **One read per parent per run.** `get()` returns the current value, not a value fixed for the run,
  so a body that reads two ports through two `get()` calls could see them from two commits. The
  generated accessors should take one `get()` per parent at the start of the run and project every
  port from it: the ports of one parent are then always from one commit.
- **Cheap ports.** A run commits the whole value, so a port should be cheap to clone (an `Arc`'d
  buffer rather than the buffer) when a body changes one port of many, as lita's will.
- **Source cells** (lithion P7) are source nodes with ports: `update` reads and replaces the value
  under the node's write lock, so two writers changing different ports never lose each other's
  change (the loom model writes this way), and readers see only the ports each write changed.

## Left for lithion and lita to settle

- **Status as a port.** Decided (the maintainer, 2026-12-01): a node's status and its failure are
  ports of their own, reserved past the value ports, which lithia keeps without exposing them as
  ports (PH4, experiment `reserved`).
- **Per-input cascade.** lithion P5 asks for `{ cascade: FAILURE | PENDING | READY }` per input;
  lithia's resilience is per node. That is lilybw/lithia#6's hook, independent of ports, though
  ports make "per input" mean "per port read" too.
- **Failing from outside, and a pending outcome.** lita may need to fail a process from outside
  (a lost device) and to report "pending" without a value. Both are status transitions lithia
  would expose to crates on top, like ports, through `__private`.
- **Framing.** A framed write still frames every child of a node with ports, readers of unchanged
  ports included; they settle unchanged without running. For a source the changed ports are known
  at the write, so framing could skip readers of unchanged ports; for a derived node they are not
  known until it runs. Under the walk cut-off (solo regions) uncounted releases already open
  entries only for readers of changed ports. Worth measuring once lita's graphs exist.
- **More than 64 ports.** The mask is a `u64`. A wider mask is a local change if a process ever
  needs one.
- **The API.** How lithion and lita reach ports without users adopting them: PH7, in
  [`ADOPTION.md`](../ADOPTION.md).
