---- MODULE MCTrialBelow ----
\* A support loop of two nodes, a source a and a node b on a that writes a, a reader c of b and a reader d of c, with
\* counted support: one thread drops a's last handle and runs the trial, the other raises a out of b's body meanwhile, and
\* then drops its handle on d.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}, {3}>>
MCTargets == <<{}, {1}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 0>>, <<0, 0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
\* The outside actions, in this order: whose, and which count they move.
Script == \/ budget' = budget
          \/ budget = 3 /\ hold'[1][1] < hold[1][1]
          \/ budget = 2 /\ rising'[2] = 1
          \/ budget = 1 /\ hold'[2][4] < hold[2][4]
====
