\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutJoin ----
\* Case N under the cut-off: the run of node 2 that an unframed write released creates a join of
\* node 2 and its child 3 while the write's wave is on its way to 3; the link frames the wave again.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {<<2, 4>>}
====
