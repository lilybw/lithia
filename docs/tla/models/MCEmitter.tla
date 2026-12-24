\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCEmitter ----
\* An async derived host-node on a source, under two writes, whose suspending polls emit, changing its
\* value or not: the emits of a replacement run end its protection, so later input supersedes it.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
====
