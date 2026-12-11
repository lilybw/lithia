\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesReachLink ----
\* Case N with sub-nodes and ParentFilter: a source with two sub-nodes, a reader of each, and their join,
\* created and linked from outside while an unframed write's wave is on its way: the wave is framed
\* again through the readers of the sub-nodes the write changed, and only they are released.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<3, 1, 2>>}
====
