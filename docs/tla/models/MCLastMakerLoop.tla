\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastMakerLoop ----
\* With one more emission for a node at work: a source, a maker that reads it, and a node it makes that reads the source and
\* writes it, already made, so that the maker lies on a loop of its own: a trial walks the loop as the maker ends or runs
\* again.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {1}>>
MCCreator == <<0, 0, 2>>
MCHold0 == <<<<0, 1, 0>>, <<1, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
