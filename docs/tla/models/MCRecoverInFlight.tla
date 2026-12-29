\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCRecoverInFlight ----
\* A node whose value changes and that may panic and its async child (resilience: NONE), under three writes, two of them once
\* the first has settled: the parent can fail and recover while the child's run is suspended.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}, {1}>>
MCDeferredBy == {<<1, 2>>, <<1, 3>>}
====
