\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastTriangle ----
\* With one more emission for a node at work: a source, a node on it, and a node on both, held: the last node's run
\* clones the source again after the two above it were let go of at rest, and writes it.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1, 2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
