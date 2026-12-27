\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastChain ----
\* With one more emission for a node at work: a source, a node on it and a node on that, held at both ends, whose
\* handles drop, and are cloned by the bodies, while any of the three is at work.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
