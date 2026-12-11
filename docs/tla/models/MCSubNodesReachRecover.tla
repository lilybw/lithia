\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesReachRecover ----
\* A child (resilience = NONE) of a node that may panic and of one sub-node of a source with two, under a
\* write and a second one its batch defers: once the failing parent recovers unchanged, the child
\* reruns only if its sub-node changed meanwhile, and is otherwise restored.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1, 2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<3, 1, 1>>}
====
