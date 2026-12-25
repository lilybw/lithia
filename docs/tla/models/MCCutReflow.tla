\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutReflow ----
\* Under the cut-off, a body reflows a node of the unframed region in the write's propagation window: the seed
\* frames the wave again from its root before the reflowed node is decided.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {1}>>
MCTargets == <<{}, {}, {}, {2}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
====
