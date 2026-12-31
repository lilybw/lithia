\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastRunReplaced ----
\* With one more emission for a node at work, and the tasks that run it: a source, a maker that reads it, a node it made that
\* reads it too, and a reader of that. The source is disposed of with a value on its way: the maker runs on that value and
\* replaces the node, whose own run on it is due. That run starts only where a reader still holds the node.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 2, 0>>
MCHold0 == <<<<1, 1, 0, 1>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
