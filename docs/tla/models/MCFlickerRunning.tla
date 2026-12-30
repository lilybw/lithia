\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCFlickerRunning ----
\* A node that may panic, its async child and that one's own (both resilience: NONE), under two writes, with flicker
\* suppression: a failure that reaches the child in its first poll shows as that releases, and the reader fails with it.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
====
