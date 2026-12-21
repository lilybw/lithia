\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCFlickerFail ----
\* Under the cut-off, a node that may panic, under two writes, over a child under resilience =
\* NONE and a grandchild under PARTIAL: an uncounted release still tells them of a failure or recovery.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
====
