\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCRecoverPrevented ----
\* A node that may panic and its child (resilience: NONE) under a write, a reflow of the child, and a write that
\* waits for the reflow's window: a reflow the failure prevents is owed, though the node recovers to an equal value.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {3}, {1}>>
MCDeferredBy == {<<2, 3>>}
====
