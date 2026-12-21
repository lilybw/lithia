\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesFlickerAsync ----
\* An async node with one sub-node, which stabilizes its state, under a write: its runs suspend, so
\* stabilized changes may raise the carries of releases between polls. One child reads the state stamp,
\* the other the value and the state stamp; each reruns only for a change of what it reads.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<2, 1>>}
MCReads == {<<3, 2, StateStamp>>, <<4, 2, 1>>, <<4, 2, StateStamp>>}
====
