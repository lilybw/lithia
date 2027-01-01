\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCTakenAtItsLast ----
\* A held source a, and a node on it, let go of in steps while a run of it is due or under way: a state reader takes a
\* handle on it before, as and after it is marked to end with its next emission.
EXTENDS Lifetimes
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCCreator == <<0, 0>>
MCHold0 == <<<<0, 1>>, <<1, 0>>>>
MCLeased0 == <<<<0, 0>>, <<0, 0>>>>
MCStateRead == {2}
====
