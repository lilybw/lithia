<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ports: hypotheses and culling

Round 1. Each entry: the idea, what it costs or saves, the guarantees at risk, the decision.

## PH1: one value, a version per port

A node's value is the product of its ports; a diff names the ports a commit changed; each port keeps
the stamp of its last change; a child reading some ports of a parent takes, from each release, only
the change of those ports. Prior art: Salsa's tracked fields, Bevy's change ticks
([survey](survey/literature.md)). At risk: glitch freedom and completeness (spec §7), which a filter
that drops too much breaks; plain nodes' cost. **Go** (experiments `parent-filter`, `versions`).

## PH2: a node per port

The cell's body writes one node per port. A body's writes are cut writers with epochs of their own
(spec §7.4), so a join of two ports of one cell would see them from different epochs; consistency
needs a commit of several nodes at once through framing, releases, carry, supersession and handover.
**Dropped**: it rebuilds the protocol for what PH1 gets from one value.

## PH3: projections

A derived node per port over the cell, compared with `equals`. Needs nothing from lithia; every write
runs every projection. **Reference**: measured beside every experiment (`variants`, `sweep`), and
lithion's fallback.

## PH4: status and failure as reserved ports

A node's status (ready, pending, failed, ghost) and its failure each a port of their own, reserved
past the value ports, which lithia keeps but does not expose as ports: lithion reads them as a cell's
`status` and `failure`. A reader of one runs when it changes and only then. At risk: what a failure's
release carries (spec §9.2), children reading a whole cell. **Go** (the maintainer, 2026-12-01:
"status as a reserved port, and a failure port too", kept by lithia without exposing them as
ports; experiment `reserved`).

## PH5: framing only readers of changed ports

A framed write to a source with ports frames every child, readers of unchanged ports included; for a
source the changed ports are known at the write. Under the walk cut-off (solo regions) uncounted
releases already open entries only for readers of changed ports. **Later**: measure on lita's graphs.

## PH6: one allocation per reader

A reader of some ports allocates twice at creation (its box and its reads); +7.5% on creating a
64-port cell with a reader per port. **Later**, with PH4's layout.

## PH7: how crates on top reach ports

Rust has no visibility between two crates short of public; whatever lithion calls, a user crate can
call. Options and the recommendation are in [`ADOPTION.md`](ADOPTION.md). **Decided in part** (the
maintainer, 2026-12-01): each crate built on lithia gets an access module of its own, named for
the crate, not for ports (`__lithion_access_<hash>`, later perhaps `__lita_access_<hash>`), whose name
changes with its surface, so any crate naming it, lithion included, breaks loudly; the hash is of
the module's outline rather than lithia's version, so it moves when the surface does and only then.
A script writes the module and a `__lithion_access!("<hash>")` macro that imports it or fails naming
both hashes, `check.py` fails when they are stale, a `lithion-access` feature compiles both, and ports
are named by types (`Port`, `PortSet`), not `u64`. Built in [`access`](experiments/access.md). No exact
pin (D, the maintainer, 2026-12-01): lithion's nightly runs on lithia's latest by default. Users may
use lithia, lithion and lita independently or together, as they see fit (the maintainer,
2026-12-01); where lithion's own macros expand to (E) is lithion's design.
