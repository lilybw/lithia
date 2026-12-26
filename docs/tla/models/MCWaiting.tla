\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaiting ----
\* Three writes into an async node with a child, two of them deferred by the first: the last waits for a protected run,
\* settles its window at once, and reruns the node in a window of its own once that run has ended.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}, {1}>>
MCDeferredBy == {<<1, 2>>, <<1, 3>>}
====
