\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsReachTold ----
\* MCPortsReach with a source that tells: a reader of one value port and its status, a reader of the
\* other value port, and their join, under a write and a second one its batch defers. A delivery that
\* tells a status first reaches every child; one that tells nothing, only the readers of its ports.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCPortSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<2, 1, StatusPort>>, <<3, 1, 2>>}
====
