\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingGhost ----
\* Two reflows of an async node whose parent is disposed of from outside: the failure (disposed: FAIL, resilience: NONE)
\* comes before, while and after the second waits for the first's run.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{3}, {3}>>
====
