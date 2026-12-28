\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastForever ----
\* A loop of a source and a body that reads and writes it, whose body goes on for ever or hangs: once the handle on the
\* source is gone the loop is culled all the same.
EXTENDS Lifetimes
MCParents == <<{}, {1}>>
MCTargets == <<{}, {1}>>
MCCreator == <<0, 0>>
MCHold0 == <<<<1, 0>>, <<0, 0>>>>
MCLeased0 == <<<<0, 0>>, <<0, 0>>>>
MCWorkIsBounded == FALSE
====
