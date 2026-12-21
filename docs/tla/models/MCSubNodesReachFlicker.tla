\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesReachFlicker ----
\* MCSubNodesReach with a source that stabilizes: a reader of one sub-node and its state, a reader of the
\* other sub-node, and their join, under a write and a second one its batch defers. A delivery that
\* stabilizes a state first reaches every child; one that stabilizes nothing, only the readers of its
\* sub-nodes.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<2, 1, StateStamp>>, <<3, 1, 2>>}
====
