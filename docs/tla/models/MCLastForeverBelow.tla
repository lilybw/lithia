\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastForeverBelow ----
\* A body that gives the node below it changes for ever, or hangs: whatever bodies do, what no handle reaches is let go of in
\* the end. The node below is held at first, as is the source.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
MCWorkIsBounded == FALSE
====
