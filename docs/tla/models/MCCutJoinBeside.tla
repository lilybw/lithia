\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutJoinBeside ----
\* Case N under the cut-off: a run of node 4, released by an unframed write, creates a join of
\* nodes 2 and 3 while the write's wave is on its way to them; the link frames the wave again.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {<<4, 5>>}
====
