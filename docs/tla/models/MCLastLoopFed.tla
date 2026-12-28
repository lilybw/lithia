\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastLoopFed ----
\* With one more emission for a node at work: a loop of a source and a body that reads and writes it, held from outside
\* at the source, whose body also reads a second source that nothing holds, and may clone that one.
EXTENDS Lifetimes
MCParents == <<{}, {1, 3}, {}>>
MCTargets == <<{}, {1}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
