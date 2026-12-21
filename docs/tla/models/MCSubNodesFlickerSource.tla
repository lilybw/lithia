\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesFlickerSource ----
\* A source with two sub-nodes that stabilizes its state, under a write and a second one its batch defers:
\* one child reads the state stamp, the other its sub-nodes by default. Stabilized changes raise the carries
\* of its writes' releases as well; only the state's reader reruns for them.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, StateStamp>>}
====
