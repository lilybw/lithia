\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutAsync ----
\* An async body writes its own parent (Case P) in each of two polls, beside a join: the writer is cut
\* in the propagation window it serves and in its later poll's child window, and the two cut reruns overlap its run.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1, 2}>>
MCTargets == <<{}, {1}, {}>>
MCBatches == <<{1}>>
====
