\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastMakerLoop ----
\* With one more emission for a node at work: a source, a maker that reads it, a node it makes that reads the source and
\* writes it, already made, and a reader of that node. The source and what the maker made hold each other. The cycle ends as
\* the maker runs again and replaces its node, but not while something outside reads that one, here the reader: it needs its
\* parent, and the parent goes on. Then only `dispose` ends it, or the reader's end.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}, {3}>>
MCTargets == <<{}, {}, {1}, {}>>
MCCreator == <<0, 0, 2, 0>>
MCHold0 == <<<<0, 1, 0, 0>>, <<0, 0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
