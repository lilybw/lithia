\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastRunMaker ----
\* With one more emission for a node at work, and the tasks that run it: a maker and two nodes it makes, one of which
\* reads the other, and the other a source outside. The other's run is due, taken up or started as the maker ends for
\* good, or as its next run releases what it made.
EXTENDS Lifetimes
MCParents == <<{}, {}, {1}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 2, 2>>
MCHold0 == <<<<1, 1, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
