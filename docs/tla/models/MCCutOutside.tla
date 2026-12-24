\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutOutside ----
\* Case N under the cut-off from outside: a join of nodes 2 and 3 is created and linked while an
\* unframed write's wave is on its way to them, and its creation is delivered in a propagation window of its own.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
====
