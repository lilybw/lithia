\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastGivenInSteps ----
\* A chain of a source and its reader above a loop at work, the loop's nodes in steps: one thread lets go of the source and
\* tries the loop, one takes the reader back and waits for the trial, and one takes the source back, above that reader.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2, 4}, {}>>
MCTargets == <<{}, {}, {4}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 1>>, <<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
\* The outside actions, in this order: whose, and which count they move.
Script == \/ budget' = budget
          \/ budget = 5 /\ atwork' # atwork /\ Quiescent
          \/ budget = 4 /\ hold'[1][4] < hold[1][4] /\ Quiescent
          \/ budget = 3 /\ hold'[1][1] < hold[1][1] /\ Quiescent
          \/ budget = 2 /\ rising'[2] = 2
          \/ budget = 1 /\ rising'[3] = 1
====
