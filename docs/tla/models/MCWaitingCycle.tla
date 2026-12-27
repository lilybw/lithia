\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingCycle ----
\* A write cycle between an async node, which writes the source its reader depends on, and that reader, which reflows
\* it: the reflow waits for the node's run, and a later write supersedes that run, which hands on the reflow's writers.
EXTENDS Scheduling
MCParents == <<{}, {}, {1}, {2}>>
MCTargets == <<{}, {}, {2}, {3}>>
MCBatches == <<{1, 2}, {1}>>
MCDeferredBy == {<<1, 2>>}
====
