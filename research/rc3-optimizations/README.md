<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc.3 optimizations

Research into lithia's performance after 1.0.0-rc.2, by the scheduling research's method: profile,
hypotheses, culling, pre-registered experiments on branches, measured verdicts, one adoption pull
request. lita is performance sensitive and reaches lithia through lithion, so the aim is what a
control plane feels: the cost of a run, of creating and freeing nodes, and allocations and stalls on
paths taken every frame.

- [PROTOCOL.md](PROTOCOL.md): the procedure, the branch and folder rules, the measurement rules.
- [HYPOTHESES.md](HYPOTHESES.md): the candidates O1–O10, with proposed decisions to cull.
- [survey/profile.md](survey/profile.md): where rc.2 spends its instructions, and the tools that
  measured it.

## Direction for rc.3 (maintainer, 2026-12-02)

1. **Faster TLA+ models**, so development iterates quickly (`research/tla-performance/main`, under
   way); this hub merges its adopted models before round 1 starts.
2. **Cells through `node!`, if it fits.** If `node!` gains what lithion's cells have and nodes lack,
   multiple outputs and `emit`, cells merge back into lithia and `node!` provides both.
   `node!` takes none of the cells' constraints (scopes, restricted bodies, keyless identity), now or
   as a separate macro: lithia is for flexibility and ease of use, and constraining an established
   API is a bad idea. Optimizing constraints belong to lita's `process!` (the maintainer, 2026-12-03).
3. **Ports in place of stores.** Ports so easy to use that a dedicated store is never wanted: a
   "store" is any node with many ports, within the ports' limits (at most 62 today, no reactive
   nested fields).
4. **Performance** of all of it profiled and tested, beside O1–O10.

Items 2 and 3 need design evaluation and research before implementation: a design track of its own
in this round (survey of how other libraries do stores and multi-output nodes, then hypotheses with
the API and the cost of each), measured with the same method.

## Status

Round 1 is ready for culling (2026-12-04):

- `BASE` is `research-and-development` at `a1030a6`: rc.2's engine with ports, the faster TLA+ models
  (item 1, done) and `node!` calling a named function. The hub has merged it; `baseline` is its branch.
- The harness gained the store cases (`store`, `store-all`, `store-split`, `store-projections`,
  `store-create`, `cell`), the `fields` series, and for every case the 99th and 99.9th percentile of
  single iterations and the allocations per iteration. Each library runs the store cases in its own
  idiom.
- Phase 1's three surveys are in [`survey/`](survey/): the [profile](survey/profile.md) of `BASE`, the
  [code survey](survey/code.md) of the port paths and of what stores and several outputs need, and the
  [literature survey](survey/literature.md) of stores and multi-output nodes elsewhere.
- [HYPOTHESES.md](HYPOTHESES.md) lists O1–O17 for the engine and D1–D6 for the design track, with
  proposed decisions, and the choices the design track needs from the maintainer.
- The scripts ran here: `instructions.py`, `ab_time.py` and `run_all.py`, which measured `baseline` on
  this machine (`baseline/cloud`, `reference/cloud`, `comparisons/cloud`).

Next:

1. Cull HYPOTHESES.md with the maintainer, and settle the design track's choices that wave 1 needs.
2. Start wave 1.
