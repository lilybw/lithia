\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastDiamond ----
\* With one more emission for a node at work: a source, two nodes on it, and a node on both, held: one side's last
\* value reaches the node while the other's run is still under way.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 0>>, <<0, 0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
