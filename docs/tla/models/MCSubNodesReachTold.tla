\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesReachTold ----
\* MCSubNodesReach with a source that tells: a reader of one sub-node and its status, a reader of the
\* other sub-node, and their join, under a write and a second one its batch defers. A delivery that
\* tells a status first reaches every child; one that tells nothing, only the readers of its sub-nodes.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<2, 1, StatusStamp>>, <<3, 1, 2>>}
====
