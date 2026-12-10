\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsReachCut ----
\* A source with two ports and a reader of each, a solo region: the writes go unframed, and an
\* uncounted release opens a reader's entry only for a change of its port.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCPortSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<3, 1, 2>>}
====
