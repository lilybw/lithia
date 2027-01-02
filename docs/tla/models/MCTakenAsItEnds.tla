\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCTakenAsItEnds ----
\* A chain of a source a, a node b on a and a reader c of b, let go of in steps: threads drop the handles on
\* all three, clone what the bodies of b and c captured, and take over a handle on b that a block held.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<0, 1, 0>>, <<1, 0, 0>>, <<0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 1, 0>>, <<0, 0, 0>>>>
====
