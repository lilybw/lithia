\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCReflowSync ----
\* MCReflow with a synchronous middle node: a reflow reaching it while its run is in flight waits for
\* that run, which ends at its first poll in one step and must start the follow-up run.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {2}>>
====
