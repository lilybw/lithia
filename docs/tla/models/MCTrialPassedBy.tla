---- MODULE MCTrialPassedBy ----
\* A support loop of a source a and a node b on a that writes a, and a reader c of b, with counted support: one thread runs
\* the trial of the loop, another raises b meanwhile, and a third raises a and then drops its handle on c.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {1}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>, <<0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>, <<0, 0, 0>>>>
\* The outside actions, in this order: whose, and which count they move.
Script == \/ budget' = budget
          \/ budget = 4 /\ hold'[1][1] < hold[1][1]
          \/ budget = 3 /\ rising'[2] = 2
          \/ budget = 2 /\ rising'[3] = 1
          \/ budget = 1 /\ hold'[3][3] < hold[3][3]
====
