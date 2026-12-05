\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsReach ----
\* A source with two ports, a reader of each and their join, under a write and a second one its batch
\* defers: each write changes some of the ports, a reader reruns only when its port changed, and the
\* join, which frames the writes, sees consistent values.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCPortSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<3, 1, 2>>}
====
