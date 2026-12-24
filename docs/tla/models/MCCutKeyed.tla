\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutKeyed ----
\* Under the cut-off, a keyed node below the region's chain, which the run of node 2 created, is
\* reclaimed with new captures by the run of a second unframed write: its refresh seed frames the
\* wave again, so it waits for node 3 in that propagation window.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {<<2, 4>>}
====
