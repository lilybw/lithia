\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingFramed ----
\* An async node reads two sources, of which a node beside it writes the second as the first changes: framed again after
\* that change superseded its run, the entry outlasts the start of the successor, which takes over released windows only.
EXTENDS Scheduling
MCParents == <<{}, {}, {1}, {1, 2}>>
MCTargets == <<{}, {}, {2}, {}>>
MCBatches == <<{1}, {1}>>
MCDeferredBy == {<<1, 2>>}
====
