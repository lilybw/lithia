\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesReachReflow ----
\* MCCutReflow with sub-nodes and ParentFilter: a source with two sub-nodes, a reader of each, and a child of
\* the first reader; the second reader's body reflows the first in the propagation window of an unframed write.
\* The seed frames the write's wave again through the readers it reached, which may leave out the
\* node it seeds.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {1}>>
MCTargets == <<{}, {}, {}, {2}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<4, 1, 2>>}
====
