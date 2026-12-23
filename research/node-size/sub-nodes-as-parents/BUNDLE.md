<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->
# sub-nodes-as-parents: a child reads a sub-node as it reads any parent (queued after syntax-parts)

## The maintainer's direction (2026-12-24)

Nodes are nodes, and so are sub-nodes. A child should not discern what a parent's sub-graph is: it reads a
host's output, or any node's state or error, as it reads any other parent. Simpler interactions come first;
optimizations this strips may return in a later pass.

## What changes

- **Today:** a host-node keeps its outputs as sub-nodes in one record, with a change stamp per sub-node and
  the state and error stamps as two reserved ones. A child keeps one edge per parent with a 64-bit set of the
  sub-nodes it reads, and a release filters the parent's subscribers by that set. A node has at most 62 change
  stamps, so a host's outputs past the 60th share one (spec §3.7 rule 6, §7.6).
- **Here:** the host stays one record, which holds its outputs and commits them together. Each sub-node,
  outputs and the state and error stamps alike, has its own change stamp and its own subscribers. A child's
  edge names the node and the sub-node, as it names any parent; reading three outputs is three edges, and
  reading a node's state is an edge to its state sub-node. A release walks the subscribers of each sub-node it
  changed; a child framed by several of them in one epoch runs once, as with several parents today.
- **What goes:** the sets of sub-nodes read (`SubNodeSet` in what a child keeps), the 62-stamp limit and the
  sharing past the 60th output, and the boxed sub-node record, which dissolves: what a child reads goes into
  its `Inputs` as edges, and a host's stamps and subscribers into its `Outputs`.
- **What it may cost:** more edges for a child that reads many outputs of one host, and one walk per changed
  sub-node. Measured, not assumed.

## Scope beyond the record

This changes the scheduling protocol: the spec (§3.7, §7.6, §11.4), the TLA+ models of sub-nodes (their
counts are expected to move and each move is explained), loom, and the access surface crates built on lithia
use (`lithia::access`, whose change is named in full against the public outline; lita and linbo follow).

## Bars

The round's hard guards apart from the access surface, which may change as named; the significance threshold
for runtime, build time and code size against the base, reported for the maintainer to weigh against the
simpler protocol; bytes and allocations per kind against syntax-parts.

The procedure and the write-up follow syntax-parts'. It is fixed in full once syntax-parts reports.
