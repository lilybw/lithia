\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWaitingRecovers ----
\* An async node and its parent (resilience: NONE), each step once the one before has settled: a reflow of the node, a write
\* that may fail the parent, a second reflow, which waits for the run of the first, and a write by which the parent recovers.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{3}, {1}, {3}, {1}>>
\* A writer begins once everything has settled, as the run of the first reflow is still suspended.
InTurn == \A i \in 1..Len(MCBatches) :
    LET p == <<"W", i>> IN
    loc[p] = InitLoc(p) /\ loc'[p] # loc[p] =>
        /\ scope = 0
        /\ \A j \in 1..(i - 1) : loc[<<"W", j>>] # InitLoc(<<"W", j>>)
        /\ i > 1 => run[3].on
        /\ i > 2 => byPar[3]
====
