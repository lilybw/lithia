\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesFlickerFail ----
\* A node with two sub-nodes that stabilizes its state and may panic, under a write: one child reads the
\* state stamp, the other its sub-nodes by default. A failure is delivered with a stabilized change;
\* only the state's reader reruns for it.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<2, 1>>, <<2, 2>>}
MCReads == {<<3, 2, StateStamp>>}
====
