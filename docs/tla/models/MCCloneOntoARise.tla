\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCloneOntoARise ----
\* A node a, a scoped node s it may write, a reader b of s and a reader c of b: one thread drops the
\* last handle on s, and two others clone it in a body of a while b and c fall. Each looks for itself: the second
\* never waits for the first, nor takes a node the first hasn't brought in line yet for one that is.
EXTENDS Lifetimes
MCParents == <<{}, {}, {2}, {3}>>
MCTargets == <<{2}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<0, 1, 0, 0>>, <<1, 0, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
\* The outside actions, in this order: whose, and which count they move.
Script == \/ budget' = budget
          \/ budget = 4 /\ scoped' # scoped
          \/ budget = 3 /\ hold'[1][2] < hold[1][2] /\ Quiescent
          \/ budget = 2 /\ rising'[2] = 2
          \/ budget = 1 /\ rising'[3] = 2
====
