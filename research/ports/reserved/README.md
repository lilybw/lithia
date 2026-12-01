<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# reserved

PH4 in [`HYPOTHESES.md`](../HYPOTHESES.md): a node's status and its failure as two reserved ports.
Round 1, a stacked experiment.

## Parent

[`versions`](../versions/README.md), engine commit `896b7d5`, judged *adopt*; it descends from the
round's `BASE` (`fe01e12`). Results are given against both.

## Hypothesis

lithion reads a cell's status and failure as ports of the cell (lithion P3, P5); lithia keeps them
without exposing them as ports. Two bits past the value ports, `STATUS` (bit 62) and `FAILURE`
(bit 63), each with a version of its own, which a reader names in its mask like any port:

- a reader of `STATUS` runs once each time the status its parent's children are told changes (ready,
  pending, failed, ghost, as `lithia::status` reports it when the parent releases them), and not for
  the passing `Pending` of a synchronous run;
- a reader of `FAILURE` runs once each time the failure changes: on failing, on recovering, and on
  failing again with a new failure;
- readers of value ports only, and plain readers of a node with ports, run exactly as on the parent,
  and plain nodes cost what they cost there (±0.5% instructions);
- a node with ports pays the bookkeeping only at its releases: a status test and, when it changed, one
  stamp; within +2% on the sweep's commit rows.

**Disproved** if a status or failure change can go unseen by a reader once the scope settles, if a
reader of value ports reruns for a status change, or if plain nodes move beyond ±0.5%.

## Design

- **Bits.** A node has at most 62 value ports; `PortVersions` keeps two more slots for the reserved
  bits. `Options::reads` names them like any port; a reader of the whole cell names whichever it
  wants (lithion's choice).
- **What the children are told.** A node with ports remembers the status and failure it last told
  its children. Wherever it releases them (settling an entry, a run's records at its first poll or
  end, a later item or failure through child epochs, a write to it), it compares `status()` with what
  it told; if the status changed it stamps `STATUS`, if the failure changed (compared as `Arc`s, so
  no reuse of an address can hide one) it stamps `FAILURE`, both with one fresh stamp, and raises the
  release's carry to it.
- **Readers.** The filter is unchanged: a reader takes the newest change of the bits it reads, capped
  at the carry, or none when that is older than the carry and seen. Raising the carry to the status
  stamp makes a status change a change for status readers, in the same epoch as the release that
  tells it, absorbed or not; value readers find their ports' change older than the carry and seen,
  so none.
- **Plain readers of a node with ports** get a reader entry for every value port, so a raised carry
  never reaches them as a change.
- **Values come from lithia:** a status reader's body reads `lithia::status(&parent)`, which already
  gives `Failed(failure)`. Nothing public changes.

## Guarantees

Spec §9.2 (failure and resilience) is unchanged for every node: phase bits and resilience still
decide failing through parents. A release that tells a failure now carries a stamp where it carried
none, but only to readers that name a reserved bit; spec §7 holds as on the parent.

## Verification

- **Edge tests** (`crates/test/tests/edge/ports.rs`):
  `readers_of_the_reserved_ports_run_when_status_or_failure_changes` (a cell with two ports and four
  readers: of `STATUS`, of `FAILURE`, of one value port, and plain; a value change, failing, failing
  anew and recovering each run exactly the readers they should) and
  `a_reader_of_status_sees_an_async_cell_pending_then_ready` (a status reader is told an async cell's
  suspended run as pending, then its item as ready, and nothing more).
- **Kept mutations** P5–P8: never stamping, plain readers unfiltered, a first poll's release not
  raised, a suspended run's pending not told; each caught by one of the two tests.
- **`check.py full`**: 321 tests, the 62 loom models with and without the fast path. One run of the
  plain `check.py` saw `support::a_new_writer_holds_again_what_support_let_go_of` count one live node
  too many; 36 runs of it alone and six of the whole edge suite since passed. It concerns support
  and sweeps, not ports, and is not in `docs/known_bugs.md`; worth a look on `BASE`.
- **TLA+: passed**, on `access` (`0850b22`, 2026-12-01). A `Tells` constant gives a node two
  reserved ports; `Tell` stamps them and raises the carry of any open obligation of the node (a
  run's or handover's unreleased record, an entry, a write's plan), and a solo write's uncounted
  release may carry a told stamp: a superset of the engine's release sites, with any change of
  status told at any of them. Every child of a node that tells reads only some ports. Four models
  (`MCPortsTold` 17 087 states, `MCPortsToldFail` 18 641, `MCPortsToldSource` 11 590,
  `MCPortsToldAsync` 459 593) pass `ScopeConsistent`, `PortsPrecise`, `AbsorbedReleased` and the
  rest; every old model keeps its count. Undoing the raise, the filter of a teller's children or
  their default reads fails `ScopeConsistent`, `PortsPrecise` or `AbsorbedReleased`.

## Results

From [`instructions/claude-cloud.json`](instructions/claude-cloud.json), this branch against `BASE` and
against its parent `versions` (`896b7d5`):

| case | BASE | reserved | against BASE | against `versions` |
| --- | --: | --: | --: | --: |
| deep | 419 378 | 424 059 | +1.12% | +0.05% |
| broad | 4 101 843 | 4 149 957 | +1.17% | +0.58% |
| diamonds | 152 721 | 153 916 | +0.78% | +0.15% |
| tree | 43 953 | 44 260 | +0.70% | +0.36% |
| avoidable | 9 865 | 9 908 | +0.43% | +0.58% |
| create | 47 043 609 | 47 188 646 | +0.31% | +0.13% |

Against its parent every case is within ±0.6%; what a plain node pays for the reserved ports is the
inlined test for ports at each release site. Against `BASE` the two experiments together come to
+0.3% to +1.2%, the parent's own share being +0.0% to +0.8% in its runs.

For nodes with ports, telling costs a lock of the told status and, on a change, one stamp: about 100
instructions per write (+0.4% to +1.8% on the sweep's rows, `P = 32` checked twice on both
engines: 19 058 for `versions`, 19 311 to 19 405 here). The 8-port cell with 4 readers per port:
29 845 instructions with one port changed and 143 738 with all, against 29 516 and 142 641 on the parent.
The sweep's 64-port rows are absent: two bits of the mask are reserved, so a node has at most 62
value ports.

## Conclusion

**Adopt** (the TLA+ gate passed on `access`). The engine tells status and failure to the readers that name
them, through the releases that already go out, at a cost within noise for plain nodes and about 100
instructions per write for nodes with ports; value readers and plain readers are untouched, as the
tests and mutations show. Open with it: whether lithion's whole-cell dependency (`adder`) names the
reserved bits, and what a status reader under `resilience = NONE` should do when its parent fails
(today it fails through its parents before it could read the status).
