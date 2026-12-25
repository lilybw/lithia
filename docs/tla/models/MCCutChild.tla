\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutChild ----
\* Case N under the cut-off with one parent: the run of node 2 that an unframed write released
\* creates a child of node 3, seeded into the write's propagation window while the wave is on its way to node 3.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {<<2, 4>>}
====
