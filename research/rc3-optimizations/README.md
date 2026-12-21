<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc.3 optimizations

Research into lithia's performance after 1.0.0-rc.2, by the
[optimization protocol](../OPTIMIZATION_PROTOCOL.md): profile, hypotheses, culling, pre-registered
experiments on branches, measured verdicts, one adoption. lita is performance sensitive and reaches lithia
through lithion, so the aim was what a control plane feels: the cost of a run, of creating and freeing
nodes, and allocations and stalls on paths taken every frame. Concluded.

## Question

Where rc.3's engine (BASE `8ecc78c`: rc.2's with outputs and fields, spec §3.7) spends its time,
instructions and allocations, and which of R1–R5 (what rc.3 itself costs) and O1–O22 (carried over and
found in the hotspots) cut them without crossing the project's boundaries.

## Outcome

Adopted and merged into `research-and-development` as `4242d12`, 1.0.0-rc.3: emit-once (R1), inline-reads
(R2), record-size (R3), plain-call (O3), outside-write-allocs (O6), subnode-readers (O11) with tell-on-change
(O12), whole-version (O13) and reader-stamp (R4), subnode-allocs (O14), in-place (O15), children-reserve (O16)
with subscriber-list (O20), lock-free-reads (O19), token-lists (O21) and erased-bodies (O22). creation-sweeps
(O1) and drop-wakes (O18) were adopted, then replaced on the adoption branch by the ownership round's counted
support and inline drops, which the maintainer folded into this round. Rejected: stream-flag (R5, its fix
kept), records-by-reference (O4) and heavy-spread (O8); second-cpu (O17) was a measurement.

Against BASE, at one CPU, the merged engine runs `create` in 0.25× the time, `store` and `store-outputs` in
0.32×, `store-split` in 0.49× and the chains in 0.75–0.82×, and allocates far less (`deep` 16.3 → 1 a write,
`broad` 85.5 → 14, `cell-outputs` 89 → 6). Worse: `mesh-create` (+49.7% instructions) and `write-loop`
(+5.7%) from counted support, and `hub-drop`'s allocations (+6.3%). These, the profiling report's wrong
"in" column and the node record's size move on to rc.4 ([ADOPTION.md](ADOPTION.md), Still open).

## Where things are

- [experiments/](experiments/README.md): one summary per experiment, with the index and the outcome.
- [ADOPTION.md](ADOPTION.md): the maintainer's decisions, what reached `research-and-development` and what
  is still open.
- [PROTOCOL.md](PROTOCOL.md): the round's procedure and measurement rules, and the index of experiments.
- [HYPOTHESES.md](HYPOTHESES.md): R1–R6 and O1–O22 with their evidence, and the culling decisions.
- [survey/](survey/profile.md): the profile of BASE beside rc.2, the [hotspots](survey/hotspots.md), the
  [code](survey/code.md) and [literature](survey/literature.md) surveys.
- [design/node.md](design/node.md): how `node!`'s outputs and fields were decided (the direction's items
  2 and 3, built in rc.3 before the round started).
- [comparisons/minas-tirith](comparisons/minas-tirith/README.md): heavy-spread against BASE on 16 cores.
- [reference/](reference/): Leptos, Dioxus and Sycamore on `cloud`, measured with the hub's harness at the
  round's first preparation.

The experiment folders and the round's scripts (`run_all.py`, `instructions.py`, `ab_time.py`,
`charts.py`, and the survey's `profile_run.py`, `callgrind_cost.py`, `deep_run.py`, `deep_cost.py` and
`handoffs.py`, which drive the hub's frozen harness) are in the hub's history at `617fe7a`. The new baseline, `4242d12`, is the next rounds' base.

## Direction for rc.3 (maintainer, 2026-12-02)

1. **Faster TLA+ models**, so development iterates quickly: a round of its own,
   [tla-performance](../tla-performance/README.md).
2. **Cells through `node!`, if it fits.** If `node!` gains what lithion's cells have and nodes lack,
   multiple outputs and `emit`, cells merge back into lithia and `node!` provides both. `node!` takes none
   of the cells' constraints (scopes, restricted bodies, keyless identity), now or as a separate macro;
   optimizing constraints belong to lita's `process!` (the maintainer, 2026-12-03).
3. **Sub-nodes in place of stores.** A "store" is any node with many sub-nodes, within the sub-nodes'
   limits (at most 62, no reactive nested fields).
4. **Performance** of all of it profiled and tested, beside O1–O10.

Items 2 and 3 were built in rc.3's `node!` (spec §3.7) before the round's experiments, and the round was
reset at that engine on 2026-12-05.
