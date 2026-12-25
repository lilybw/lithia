\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSelfReflowAsync ----
\* MCSelfReflow's node async, polling twice, over a source and with one child, under a write: a reflow
\* of itself in a later poll goes through child windows, with the poll's item or alone, and its child
\* reruns for it.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {2}, {}>>
MCBatches == <<{1}>>
====
