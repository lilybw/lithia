\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastHeldConstant ----
\* With one more emission for a node at work: a source, a node on it and a node on that, both held: once the source is
\* disposed of, neither can change any more, one after the other. A run under way then is the last, whatever holds its node.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 1, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
