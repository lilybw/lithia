\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWorkWriter ----
\* A source, a body on it made while the model runs, which writes a second source, and a node on that one, held: work
\* that reaches a target as its writer registers, and the drops of every handle.
EXTENDS Lifetimes
MCParents == <<{}, {}, {1}, {2}>>
MCTargets == <<{}, {}, {2}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 1, 0, 0>>, <<0, 0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
