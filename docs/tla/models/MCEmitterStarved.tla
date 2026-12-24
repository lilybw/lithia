\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCEmitterStarved ----
\* An async derived host-node on a source, under three writes, whose suspending polls emit its
\* values again: the third write waits for the run that took over at the second, whose poll releases first.
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{1}, {1}, {1}>>
====
