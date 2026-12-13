\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesToldFail ----
\* A node with two sub-nodes that tells its status and may panic, under a write: one child reads the
\* status stamp, the other its sub-nodes by default. A failure is delivered with a told change;
\* only the status reader reruns for it.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<2, 1>>, <<2, 2>>}
MCReads == {<<3, 2, StatusStamp>>}
====
