\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCRecoverRunning ----
\* A node that may panic and its child (resilience: NONE) under two writes and a third the second defers: a failure
\* that reaches the child as it runs lets it go on, so it doesn't rerun once the node recovers to an equal value.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}, {1}>>
MCDeferredBy == {<<2, 3>>}
====
