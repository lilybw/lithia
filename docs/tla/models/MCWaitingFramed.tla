\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingFramed ----
\* An async node reads a source, and through a derived node another, which a node beside it writes as the first changes:
\* framed again after that change superseded its run, its entry waits for the derived node while the successor starts,
\* which takes over released windows only.
EXTENDS Scheduling
MCParents == <<{}, {}, {1}, {2}, {1, 4}>>
MCTargets == <<{}, {}, {2}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCDeferredBy == {<<1, 2>>}
====
