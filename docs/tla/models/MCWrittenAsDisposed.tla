\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWrittenAsDisposed ----
\* With one more emission for a node at work, and the tasks that run it: a source, a block that reads it, writes a second
\* source it captured and may be disposed of by what it runs, and an effect on that source. The run under way goes on.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {}, {3}>>
MCTargets == <<{}, {3}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 1, 0, 0>>, <<0, 0, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
