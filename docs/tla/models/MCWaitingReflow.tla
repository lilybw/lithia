\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingReflow ----
\* A write into an async node defers a reflow of it: the reflow waits for the run to end, and holds no window open.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {2}>>
MCDeferredBy == {<<1, 2>>}
====
