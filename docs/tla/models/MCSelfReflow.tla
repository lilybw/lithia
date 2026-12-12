\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSelfReflow ----
\* A node whose body reflows itself (Case W), over a source, and a join of it and a second source,
\* under a write of each: the join reruns for the reflow, framed and released as for a source's write,
\* and the node is neither seeded nor cut by it and does not rerun for it.
EXTENDS Scheduling
MCParents == <<{}, {1}, {}, {2, 3}>>
MCTargets == <<{}, {2}, {}, {}>>
MCBatches == <<{1}, {3}>>
====
