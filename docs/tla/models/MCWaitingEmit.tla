\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingEmit ----
\* Three writes into an async node without children whose polls may emit, two of them deferred by the first: a run that
\* suspends without an emit is protected, and input that settled meanwhile reruns the node once a later poll has emitted.
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{1}, {1}, {1}>>
MCDeferredBy == {<<1, 2>>, <<1, 3>>}
====
