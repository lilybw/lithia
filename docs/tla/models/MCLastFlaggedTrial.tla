\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastFlaggedTrial ----
\* MCLastPriceLoop with three threads: one lets go of the source and tries the loop, one takes the source back from the
\* loop's body, and one the source the body writes. The trial is flagged as it gives the body its last emission.
EXTENDS Lifetimes
MCParents == <<{}, {1, 3}, {}>>
MCTargets == <<{}, {3}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>, <<0, 0, 0>>>>
\* The outside actions, in this order: whose, and which count they move.
Script == \/ budget' = budget
          \/ budget = 5 /\ scoped' # scoped /\ Quiescent
          \/ budget = 4 /\ atwork' # atwork /\ Quiescent
          \/ budget = 3 /\ hold'[1][1] < hold[1][1]
          \/ budget = 2 /\ rising'[2] = 1
          \/ budget = 1 /\ rising'[3] = 3
====
