\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCRecoverOwn ----
\* A node that may panic and its child (resilience: NONE), which may too, under a reflow of the child, a write, and
\* another once that has settled: a child that failed by itself, and which its parent then fails as well, runs again as
\* that recovers to an equal value.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{3}, {1}, {1}>>
MCDeferredBy == {<<2, 3>>}
====
