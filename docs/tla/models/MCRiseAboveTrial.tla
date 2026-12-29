\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCRiseAboveTrial ----
\* A chain of a source q, a node p on q, a node a on p, a node b on a that writes a, and a reader c of b, with counted
\* support: once q's last handle is gone, one thread drops a's and runs the trial of a and b, another raises q again out
\* of p's body, which raises p, and a third raises p out of a's body, which finds it raised, then drops its handle on c.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}, {3}, {4}>>
MCTargets == <<{}, {}, {}, {3}, {}>>
MCCreator == <<0, 0, 0, 0, 0>>
MCHold0 == <<<<0, 0, 1, 0, 0>>, <<1, 0, 0, 0, 0>>, <<0, 0, 0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0, 0>>, <<0, 0, 0, 0, 0>>, <<0, 0, 0, 0, 0>>>>
\* The outside actions, in this order: whose, and which count they move.
Script == \/ budget' = budget
          \/ budget = 5 /\ hold'[2][1] < hold[2][1]
          \/ budget = 4 /\ hold'[1][3] < hold[1][3] /\ Quiescent
          \/ budget = 3 /\ rising'[2] = 1
          \/ budget = 2 /\ rising'[3] = 2
          \/ budget = 1 /\ hold'[3][5] < hold[3][5]
====
