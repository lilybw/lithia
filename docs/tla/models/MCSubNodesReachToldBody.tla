\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesReachToldBody ----
\* MCSubNodesReachTold's source written from a body: node 4, a child of a second source, writes node 1,
\* which tells, read through one sub-node and its status by node 2 and through the other by node 3.
\* The run's delivery tells first and then reaches every child, or tells nothing and filters.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}, {5}, {}>>
MCTargets == <<{}, {}, {}, {1}, {}>>
MCBatches == <<{5}>>
MCCreatedBy == {}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<2, 1, StatusStamp>>, <<3, 1, 2>>}
====
