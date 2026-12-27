\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastMaker ----
\* With one more emission for a node at work: a maker and two nodes it makes, one of which reads the other, and the
\* other a source outside: the maker ends for good, or its next run releases them.
EXTENDS Lifetimes
MCParents == <<{}, {}, {1}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 2, 2>>
MCHold0 == <<<<1, 1, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
