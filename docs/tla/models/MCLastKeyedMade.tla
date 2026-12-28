\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastKeyedMade ----
\* With one more emission for a node at work: a maker and a keyed node it has made, both on a source that alone is held. The
\* maker runs again and is let go of at rest, with the made node still at work, before that run has let go of the node.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 2>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
