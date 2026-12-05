<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# tell-on-change (O12): reserved ports told only where a status can change

Branch `research/rc3-optimizations/tell-on-change`, from `BASE` (`8ecc78c`).

## Hypothesis

A node with ports tells its children its status through two reserved ports (spec §7.6): wherever it
releases them (seven sites: a write's delivery, `settle`, `close_served`, `after_poll`,
`end_first_poll`, `finalize`, `abandon`), `Header::tell` builds a `Told` from the phase word, cloning the
failure's `Arc` while failed, locks the `told` mutex and compares. Almost always nothing changed.

- **Evidence** (code survey 1.4, C2): about 100 instructions per write to a store, the lock taken although
  a plain source's status cannot change while it lives (no runs, no parents, no runtime to shut down:
  `Ready` until disposal, which tells through `close_served`), and although the store case has no reader
  of a reserved port; four of the sites lock `told` under the node's scheduling lock.
- **Expected:** −100 instructions per write to a source with ports (`store`, `store-all`, `store-outputs`);
  about −90 per release of a derived node with ports (`cell`, `cell-outputs`); one lock fewer per such
  release, under the scheduling lock at four sites. Cases without ports do not move.
- **Disproved** if `store` falls by less than 50 instructions per write, or a case without ports rises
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
  engine's sites, so a site dropped where it never finds a change keeps them; the ports models are run
  (`--tier quick`, `MCPorts`, `MCPortsAsync`, `MCPortsCut`, `MCPortsToldAsync`, `MCOutputsFeed`,
  `MCOutputsWhole`) and their counts must not move.
- **loom:** the lock-free test is new concurrency, so a model is added: two writers race a failing and a
  recovering input of a derived host-node whose output's reader records the status it is told; after
  both, the reader must see the node's final status.
