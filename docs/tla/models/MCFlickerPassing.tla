\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCFlickerPassing ----
\* An async node whose runs may panic, suspend or end, under three writes, the second made once the first's propagation
\* window has settled: a rerun after a failure is superseded within its first poll, which ends or suspends, and the node
\* shows its failure until the next run decides (spec 7.3 item 4, 7.6).
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{1}, {1}, {1}>>
MCDeferredBy == {<<1, 2>>}
====
