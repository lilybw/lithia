<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc.3 optimizations: experiments

One summary per experiment of the round ([PROTOCOL.md](../PROTOCOL.md)), condensed from the folders that held
each experiment's README, diff and results: hypothesis, change, result, verdict and the maintainer's
decision, with the commits they cite. Every experiment branched from BASE `8ecc78c` and was measured on
`cloud`, the 2-vCPU KVM guest, unless its summary says otherwise.

| experiment | hypothesis | verdict | result |
|---|---|---|---|
| [baseline](baseline.md) | none: the reference | measurement only | BASE on `cloud` at 1 and 2 CPUs and on minas-tirith at 1 to 16 |
| [emit-once](emit-once.md) | R1 | adopt | `cell-outputs` −19.8% instructions, 89 → 20 allocations, 0.83 in time |
| [inline-reads](inline-reads.md) | R2 | adopt | about 10 instructions less a read, `store-split` −7.9% |
| [record-size](record-size.md) | R3 | adopt | the record back to rc.2's 984 bytes, `create` −5.6%; its bound later set aside |
| [reader-stamp](reader-stamp.md) | R4 | reject alone | `store-outputs` −1.8 k, short of 2 k; adopted on O11 in combine-subnode-path |
| [stream-flag](stream-flag.md) | R5 | reject | 9 instructions a changed output, not 30–40; the host-node flag it found was fixed |
| [creation-sweeps](creation-sweeps.md) | O1 | adopt, then replaced | `create` −61% instructions, 0.34 in time; counted support replaced it before the merge |
| [plain-call](plain-call.md) | O3 | adopt | `deep` −15.5% a run, 0.91 in time |
| [records-by-reference](records-by-reference.md) | O4 | reject | `deep` −1.0%, not 8% |
| [outside-write-allocs](outside-write-allocs.md) | O6 | adopt | 7 → 1 allocation an outside write, `avoidable` −12.7% |
| [heavy-spread](heavy-spread.md) | O8 | reject | `parallel` ≈1.10× at 8 of 16 cores, within noise |
| [subnode-readers](subnode-readers.md) | O11 | adopt | `store` −36.9% instructions, 8.9 → 5.7 µs |
| [tell-on-change](tell-on-change.md) | O12 | combine | about −100 instructions a write, below noise alone |
| [whole-version](whole-version.md) | O13 | adopt | a whole reader of 62 sub-nodes −6.7%, no slope per sub-node |
| [subnode-allocs](subnode-allocs.md) | O14 | adopt, for creation | `store-create` −385 allocations, −4.6% instructions |
| [in-place](in-place.md) | O15 | adopt | a store write allocates as a plain write, about −136 instructions |
| [children-reserve](children-reserve.md) | O16 | adopt | one allocation a release, `broad` 85.3 → 77.3 a write |
| [second-cpu](second-cpu.md) | O17 | measurement only | the guest's two vCPUs, mostly, not lithia's placement |
| [drop-wakes](drop-wakes.md) | O18 | adopt, then replaced | `store-create` 0.49 at one CPU, kernel 29% → 1.4%; inline drops replaced it before the merge |
| [lock-free-reads](lock-free-reads.md) | O19 | adopt, with inline-reads | `store-split` 0.61 in time, locked instructions −73% |
| [subscriber-list](subscriber-list.md) | O20 | combine | `store` −1.6%, short of 5%; adopted in combine-children |
| [token-lists](token-lists.md) | O21 | adopt | `broad` 85.5 → 34.8 allocations a write, `deep` 16.3 → 7.8 |
| [erased-bodies](erased-bodies.md) | O22 | adopt | compiler instructions per `node!` −24% to −44%, −81% for a source |
| [combine-subnode-path](combine-subnode-path.md) | O12, R4 on O11, O13 | adopt O12 and R4 | `store` −38.1%, `store-outputs` −42.7%, `cell` +2.4% |
| [combine-children](combine-children.md) | O20 on O16, O11 | adopt O20 | `store` −4.6% on its partners, −40.0% against BASE |
| [combined](combined.md) | every adopted experiment | measurement only | `store` 0.35×, `create` 0.25×, `deep` 0.78× at one CPU |
| [baseline-adopted](baseline-adopted.md) | the merged engine `4242d12` | measurement only | as `combined`; `mesh-create` +49.7%, `hub-drop` +6.3% allocations |

## Outcome

Every adopted experiment reached `research-and-development` through `verify/rc3-adoption`, merged as
`4242d12` after the full verification, and ships in 1.0.0-rc.3: R1, R2, R3, O3, O6, O11 with O12, O13 and R4,
O14, O15, O16 with O20, O19, O21 and O22, and the fixes found on the way (an output's stamp order, the output
stream's flag, a primitive's lock-free write against a new stream, a dependency used only through field
paths). O1's trusted starting points and O18's lingering drop threads were adopted and then replaced on the
same branch by the ownership round's counted support, with its repair and cascade mark, and drops made
inline. Against BASE, at one CPU, the merged engine runs `create` in 0.25× the time and `store` in 0.32×,
and `deep` with 17.6% fewer instructions ([baseline-adopted](baseline-adopted.md)).

Moving on to rc.4: `mesh-create`'s trials (+49.7% instructions, one trial per node let go, quadratic in
the mesh) and `hub-drop`'s extra allocations (a one-element `Vec` per node support lets go), recorded on
`research/ownership/main`; the profiling report's "in" column, which names the wrong case for a function
some cases lack; and the node record's size (1 024 bytes), `research/node-size`.

## Where the rest is

The experiment folders, `baseline`, `baseline-adopted`'s reports and logs, `combined`'s reports, the
cloud comparison of the round's first preparation and the survey's `report.html` and `summary.json` are in
the hub's history at `617fe7a`, as are the round's frozen scripts: `run_all.py`, `instructions.py`,
`ab_time.py` and `charts.py`, which built `crates/compare`'s harness as it was then.
[research/profiling](../../profiling/README.md) measures now: `run.py --against BASE` times two engines in
turn and traces their instructions. The experiment branches are listed in [PROTOCOL.md](../PROTOCOL.md)'s
index; their tips are in each summary.
