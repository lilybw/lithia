<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc.3 optimizations

Research into lithia's performance after 1.0.0-rc.2, by the scheduling research's method: profile,
hypotheses, culling, pre-registered experiments on branches, measured verdicts, one adoption pull
request. lita is performance sensitive and reaches lithia through lithion, so the aim is what a
control plane feels: the cost of a run, of creating and freeing nodes, and allocations and stalls on
paths taken every frame.

- [PROTOCOL.md](PROTOCOL.md): the procedure, the branch and folder rules, the measurement rules.
- [HYPOTHESES.md](HYPOTHESES.md): the candidates R1–R6 and O1–O21, and the culling decisions.
- [survey/profile.md](survey/profile.md): where `BASE` spends its instructions, beside rc.2.
- [survey/hotspots.md](survey/hotspots.md): cycles, locked instructions, allocation sites and kernel
  time, and where to work first.

## Direction for rc.3 (maintainer, 2026-12-02)

1. **Faster TLA+ models**, so development iterates quickly (`research/tla-performance/main`, under
   way); this hub merges its adopted models before round 1 starts.
2. **Cells through `node!`, if it fits.** If `node!` gains what lithion's cells have and nodes lack,
   multiple outputs and `emit`, cells merge back into lithia and `node!` provides both.
   `node!` takes none of the cells' constraints (scopes, restricted bodies, keyless identity), now or
   as a separate macro: lithia is for flexibility and ease of use, and constraining an established
   API is a bad idea. Optimizing constraints belong to lita's `process!` (the maintainer, 2026-12-03).
3. **Sub-nodes in place of stores.** Sub-nodes so easy to use that a dedicated store is never wanted: a
   "store" is any node with many sub-nodes, within the sub-nodes' limits (at most 62 today, no reactive
   nested fields).
4. **Performance** of all of it profiled and tested, beside O1–O10.

Items 2 and 3 need design evaluation and research before implementation: a design track of its own
in this round (survey of how other libraries do stores and multi-output nodes, then hypotheses with
the API and the cost of each), measured with the same method.

## Status

Round 1 was prepared once at rc.2's engine (2026-12-04) and is reset at rc.3's (2026-12-05), before any
experiment ran:

- Items 2 and 3 of the direction are built: rc.3's `node!` declares outputs and fields (spec §3.7), so the
  design track's API is settled; [design/node.md](design/node.md) is the record of how it was decided.
- `BASE` is `research-and-development` with rc.3's engine. The hub has merged it.
- The harness gained `store-outputs` and `cell-outputs`, the store and cell cases built with outputs,
  behind its `outputs` feature, which engines before rc.3 lack.
- The [profile](survey/profile.md) is of the new `BASE`, beside rc.2's; the [code survey](survey/code.md)
  gains a section on outputs; the [literature survey](survey/literature.md) holds as it was.
- [HYPOTHESES.md](HYPOTHESES.md) lists R1–R6, what rc.3 costs, and carries O1–O17 over; the first
  preparation's version is in its history.

Next:

1. Culled 2026-12-05, every entry as proposed.
2. `baseline` measured again at the new `BASE`; wave 1 under way (the index in [PROTOCOL.md](PROTOCOL.md)).
