<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# tell-on-change (O12): status stamps told only where a status can change

Branch `research/rc3-optimizations/tell-on-change`, from `BASE` (`8ecc78c`).

## Hypothesis

A node with sub-nodes tells its children its status through two status stamps (spec §7.6): wherever it
releases them (seven sites: a write's delivery, `settle`, `close_served`, `after_poll`,
`end_first_poll`, `finalize`, `abandon`), `Header::tell` builds a `Told` from the phase word, cloning the
failure's `Arc` while failed, locks the `told` mutex and compares. Almost always nothing changed.

- **Evidence** (code survey 1.4, C2): about 100 instructions per write to a store, the lock taken although
  a plain source's status cannot change while it lives (no runs, no parents, no runtime to shut down:
  `Ready` until disposal, which tells through `close_served`), and although the store case has no reader
  of a status stamp; four of the sites lock `told` under the node's scheduling lock.
- **Expected:** −100 instructions per write to a source with sub-nodes (`store`, `store-all`, `store-outputs`);
  about −90 per release of a derived node with sub-nodes (`cell`, `cell-outputs`); one lock fewer per such
  release, under the scheduling lock at four sites. Cases without sub-nodes do not move.
- **Disproved** if `store` falls by less than 50 instructions per write, or a case without sub-nodes rises
  beyond noise.

## Design

- **A plain source tells nothing at its writes.** `deliver_framed` skips `tell` for a written node of
  `Kind::Source` (a plain source or a source host-node whose body ran at its creation): only disposal
  changes its status, and `retire` tells that through `close_served`, as for every node.
- **Elsewhere, a lock-free test first.** The `Ports` box keeps an atomic copy of the status kind last
  told, written under the `told` lock whenever the record changes. `Header::tell` computes the kind it
  would tell from the phase word alone (ghost, failed, pending, ready, as `Header::told` does), and returns
  no stamp without locking when that kind equals the copy and is not `Failed`. A failed node still locks
  and compares the failure's `Arc`, since failing anew changes the failure but not the kind; a node that
  was failed and recovers differs from the copy and locks.
- `Ports::tell` is unchanged otherwise: the record and the stamps change only under the lock.

## Guarantees

- **§7.6, every release carries a told change.** Kept. The lock-free test returns nothing only when the
  kind last told under the lock equals the kind now, and that kind is not `Failed`; with no failure in
  either `Told`, the locked compare would have found nothing either. The copy is written inside the lock,
  so the test reads a kind some locked compare could have read at that moment: it orders like a locked
  compare taken at the copy's load, which `BASE`'s order of lockers already allows (each site builds its
  `Told` before it locks, so two tellers may lock in either order). A source's write that races its
  disposal is told by the disposal's `close_served` instead of by its own release, as a disposal with
  no write racing it always is.
- **§11.4 step 1:** one leaf lock fewer under the scheduling lock in the common case; the order is
  unchanged where it is still taken.
- **TLA+:** the models' `Tell(n)` may tell at any open obligation of a node that tells, a superset of the
  engine's sites, so a site dropped where it never finds a change keeps them; the sub-nodes models are run
  (`--tier quick`, `MCPorts`, `MCPortsAsync`, `MCPortsCut`, `MCPortsToldAsync`, `MCOutputsFeed`,
  `MCOutputsWhole`) and their counts must not move.
- **loom:** the lock-free test is new concurrency, so a model is added: two writers race a failing and a
  recovering input of a derived host-node whose output's reader records the status it is told; after
  both, the reader must see the node's final status.

## As built

Engine commit `7cc500c`. `Ports` gains `told_kind`, an `AtomicU32` (loom's under `lithia_loom`) beside
`told`; `Ports::tell` stores the new kind in it inside the lock. `Header::tell` computes the kind from the
phase word (`told_kind`, inlined), returns `Stamp::NONE` through `Ports::told_already` when it matches and
is not `FAILED`, and otherwise calls `tell_ports`, which loads the failure only for `FAILED` and locks as at
`BASE`. `deliver_framed` skips `tell` for a written node of `Kind::Source`.

The loom model (`a_reader_of_an_output_is_told_its_hosts_last_status`, `crates/test/tests/loom/outputs.rs`)
explores 5 432 interleavings. It fails, as it should, when telling is turned off (`told_already` always
true). It does not fail when the copy is written outside the lock, after `tell_ports` returns: in this
model, and in the engine's sites generally, two tells of one node do not race (a node's runs are
exclusive, and four of the seven sites hold its scheduling lock), so the lock-free test's interleavings
with a concurrent teller are covered by the argument under Guarantees, not by the model.

## Results

`check.py full` passed (351 tests; loom 70 and 70, the new model included). TLC: `--tier quick` 63 of 63
at their recorded counts; `MCPorts` 7 293, `MCPortsAsync` 24 257, `MCPortsCut` 105 321,
`MCPortsToldAsync` 110 908, `MCOutputsFeed` 613 346 and `MCOutputsWhole` 45 073 states, all as recorded.
No TLA+ file changed.

**Instructions per iteration** ([instructions/cloud.json](instructions/cloud.json)): `store` 58 536 → 58 196
(−0.6%), `store-outputs` −0.5%, `cell` 65 415 → 64 776 (−1.0%), `cell-outputs` −0.2%; cases without sub-nodes
−0.2% to +0.8%. All within the spread repeated counts show on these cases (about 1%).

**Attribution** (`survey/profile_run.py`, `survey/callgrind_cost.py`): at `BASE`, `Header::tell_ports` is 64
instructions per iteration exclusive in both `store` (the source's write) and `cell` (the derived node's
release), plus the `Told` its caller builds and drops inline; on the branch it is never called in either
case. That is the predicted −100 or so per write and per release, and one `told` lock and unlock fewer,
under the scheduling lock at the release sites; it is a tenth of the noise of a whole-case count.

**Time** ([cloud/ab.json](cloud/ab.json)): every case within noise at 1 and 2 CPUs (`store` 8.9 → 8.8 µs,
`cell` 10.2 → 10.2 µs, `store-outputs` 8.9 → 9.0 µs); allocations unchanged.

## Conclusion

**Combine.** The change does what it predicted where it can be seen, the telling call and its lock gone
from the paths of `store` and `cell`, and nothing else moves; but about 100 instructions per write is below
what this machine resolves in a whole case, and a lock taken without contention costs its true price only
across cores. It is sound (TLA+ counts kept, a loom model added, the argument for the lock-free test
under Guarantees) and small, so it belongs in the measured combination of the sub-node-path changes with
`whole-version` (O13) and `reader-stamp` (R4), and its lock is worth timing on a machine with real cores.

Found on the way:

- Spec §11.4 step 1 still does not list the `told` lock (HYPOTHESES.md, Also found); after this change it
  is taken only when a status changes or the node is failed.
- A failed node with sub-nodes still locks at every release, since only the lock's compare sees a failure
  replaced by another; a generation counter on `Header::failure` would let the test skip that too.
