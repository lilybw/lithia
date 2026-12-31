\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastRun ----
\* With one more emission for a node at work, and the tasks that run it: a source a and an effect e on it, whose last
\* handles drop, e scoped or not, while e's run is due, taken up by a task, started, declined or overtaken by the next
\* change, and e's body may clone a.
EXTENDS Lifetimes
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCCreator == <<0, 0>>
MCHold0 == <<<<1, 0>>, <<0, 1>>>>
MCLeased0 == <<<<0, 0>>, <<0, 0>>>>
====
