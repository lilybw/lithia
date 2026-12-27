\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingFail ----
\* Two reflows of an async node, the second once the first has settled, so that it waits for the first's run, and a write
\* that may fail the node's parent (resilience: NONE), which stops the run and lets the input that waits for it go.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{3}, {3}, {1}>>
MCDeferredBy == {<<1, 2>>}
====
