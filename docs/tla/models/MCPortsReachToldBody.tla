\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsReachToldBody ----
\* MCPortsReachTold's source written from a body: node 4, a child of a second source, writes node 1,
\* which tells, read through one value port and its status by node 2 and through the other by node 3.
\* The run's delivery tells first and then reaches every child, or tells nothing and filters.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}, {5}, {}>>
MCTargets == <<{}, {}, {}, {1}, {}>>
MCBatches == <<{5}>>
MCCreatedBy == {}
MCPortSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<2, 1, StatusPort>>, <<3, 1, 2>>}
====
