<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->
# sub-nodes-as-parents: sub-nodes are nodes, and an emit is a write

## The maintainer's direction (2026-12-24)

Nodes are nodes, and so are sub-nodes. A child should not discern what a parent's sub-graph is: it reads a
host's output, or any node's state or error, as it reads any other parent. Every node body is an async iterator:
"Any node body of any chroma may or may not emit to any amount of outputs any amount of times." An emit is a
write, visible to every read at once, like `set`. A run that emits nothing is not a failure: it can be a filter,
such as a networked lookup deciding whether a parent's change goes any further. Simpler interactions come first;
optimizations this strips may return in a later pass, and performance does not decide until the rounds before
1.0.0.

## What changes

1. **Sub-nodes are parents.** Today a host-node keeps its outputs as sub-nodes in one record, with a change
   stamp per sub-node and the state and error stamps as two reserved ones; a child keeps one edge per parent
   with a 64-bit set of the sub-nodes it reads, and a release filters the parent's subscribers by it; a node has
   at most 62 change stamps, so outputs past the 60th share one (spec §3.7 rule 6, §7.6). Here the host stays one
   record, which holds its outputs, but each sub-node (outputs, the own value, the state and the error) has its
   own change stamp and its own subscribers. A child's edge names the node and the sub-node, as it names any
   parent: reading three outputs is three edges, reading a node's state is an edge to its state sub-node. A
   release walks the subscribers of each sub-node it changed; a child framed by several in one epoch runs once,
   as with several parents today. The sets of sub-nodes read (`SubNodeSet` in what a child keeps), the 62-stamp
   limit with its sharing, and the boxed sub-node record go: what a child reads becomes edges in its `Inputs`, a
   host's stamps and subscribers live in its `Outputs`.
2. **An emit is a write.** Each `emit { … }` statement commits at once, the outputs it names together, as `set`
   does (spec §6: "a write is visible to every read immediately; only the reruns it causes wait for a batch
   boundary"). No emit waits for the poll's end any more, a sync body's emits are visible one by one, and an emit
   from a run already superseded is refused when made. An emit ends a takeover run's protection as it commits.
3. **The own value is an output.** The reserved `node` sub-node is the body's own value as an output:
   `emit { node: v }` writes it anywhere in the body, and a returned value is the shorthand for emitting it as
   the body's last act. A body that returns nothing leaves the node's value as it was, so a run may publish
   nothing at all. The own value behaves as any output in every respect: its `init`, having no value yet,
   keeping its latest item when a run does not emit it.
4. **A run that emits nothing is a completed run.** It clears Pending and an earlier error like any other; only
   a run that is superseded or killed is not one.

## Spec

- §3.6 becomes "Bodies, items and changes()" and opens with the maintainer's sentence, "Any node body of any
  chroma may or may not emit to any amount of outputs any amount of times.", then the async-iterator baseline,
  the filter case and the shorthand.
- §1, Design philosophy, gains the maintainer's rule for the API, as its own bullet: explicit first, shorthand
  second. Every behaviour has an explicit, mildly verbose form, and a shorthand that reads like ordinary Rust may
  stand in for the common case, meaning exactly the explicit form (a returned value is `emit { node: value }`).
- §3.7, §6.1, §7.3, §7.6, §8 and §11.4 follow the changes; CHANGELOG rows per section group; the PDF reprinted.

## Scope beyond the record

The scheduling protocol changes: the TLA+ models of sub-nodes and emits (`Items`, `Feeds`, `Emitters` and the
sub-node models) are reworked, their counts move once and each move is explained; every model the changes do not
touch keeps its count. Loom follows. The access surface crates built on lithia use (`lithia::access`) changes as
named in full against the public outline; lita and linbo follow. The macro accepts `emit { node: … }` and a body
that returns nothing.

## Bars

- Behaviour: as the spec says after these changes, with a test for each change that fails without it, and kept
  mutations for the new rules.
- The validation cases and compile-error tests hold, changed only where these changes mean them to.
- The public API changes only as named.
- Runtime, build time and code size measured against the base and reported against the threshold; they do not
  decide. Bytes and allocations per kind reported against syntax-parts.

## Procedure

Branch from the adopted record (rc4/refactor/node-record-syntax-parts, merging research-and-development once it
lands there). Measure the parent. Build in steps that each compile and pass `check.py`: sub-nodes as parents;
emits as writes; the own value as an output; the spec and models alongside each. `check.py full` and the TLC
quick tier at the end, with every moved count recorded and explained. The write-up,
`research/node-size/sub-nodes-as-parents/README.md`, gives what changed and why, what was removed, the
measurements, every bar, and the questions left for the maintainer.
