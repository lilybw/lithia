\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastForeverMaker ----
\* A loop of a source, a maker that reads it and a node it makes that reads the source and writes it, whose bodies go on
\* for ever or hang while what the maker's next run lets go of, and what it makes, change the counts of the loop.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {1}>>
MCCreator == <<0, 0, 2>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
MCWorkIsBounded == FALSE
====
