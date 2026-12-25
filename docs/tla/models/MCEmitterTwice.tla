\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCEmitterTwice ----
\* An async derived host-node with two outputs, and a reader of the first output and of a source of its own, each
\* source written once: a poll emits twice, and the reader's run for its own source may start between the emits.
EXTENDS Scheduling
MCParents == <<{}, {}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}, {2}>>
MCSubNodeSet == {<<3, 1>>, <<3, 2>>}
MCReads == {<<4, 3, 1>>}
====
