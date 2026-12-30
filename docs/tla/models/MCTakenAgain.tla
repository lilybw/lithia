\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCTakenAgain ----
\* The graph of MCCloneOntoARise: one thread drops the last handle on s, and before it settles that, another clones s in a
\* body of a, drops the clone and clones it again.
EXTENDS Lifetimes
MCParents == <<{}, {}, {2}, {3}>>
MCTargets == <<{2}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<0, 1, 0, 0>>, <<1, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
\* The outside actions, in this order: whose, and which count they move.
Script == \/ budget' = budget
          \/ budget = 5 /\ scoped' # scoped
          \/ budget = 4 /\ hold'[1][2] < hold[1][2] /\ Quiescent
          \/ budget \in {1, 3} /\ rising'[2] = 2
          \/ budget = 2 /\ hold'[2][2] < hold[2][2]
====
