\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutChildBeside ----
\* Case N under the cut-off with one parent: a run released by an unframed write creates a
\* child of node 3, seeded into the write's propagation window while the wave is on its way to node 3.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {1}, {3}>>
MCTargets == <<{}, {}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {<<4, 5>>}
====
