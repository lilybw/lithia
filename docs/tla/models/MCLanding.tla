\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLanding ----
\* A source over a reader and its child under two writes, each commit landing its value a step before
\* its stamp: a run of the reader may read the second write while it lands, and publish before its stamp.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
====
