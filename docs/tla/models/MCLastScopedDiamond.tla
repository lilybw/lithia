\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastScopedDiamond ----
\* With one more emission for a node at work: a scoped source, two nodes on it and a node on both, held at the source: its
\* handle drops with a value at either side, and one side may end before the other's last value reaches the node below.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
