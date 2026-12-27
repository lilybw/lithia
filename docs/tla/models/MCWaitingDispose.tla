\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingDispose ----
\* Two reflows of an async node that is disposed of from outside, maybe while the second waits for the first's run.
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{2}, {2}>>
====
