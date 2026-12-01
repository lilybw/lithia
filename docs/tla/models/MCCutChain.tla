\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutChain ----
\* A source over a reader and its child under two writes, with the cut-off on: each write goes unframed, its
\* wave opening entries as it goes, and a reader keeping its value stops it at once.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
====
