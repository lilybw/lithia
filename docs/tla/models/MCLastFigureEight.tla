\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastFigureEight ----
\* With one more emission for a node at work: two loops through one source, each of it and a body that reads and writes
\* it, held from outside at the source. One body's end leaves the other's loop.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {1}, {1}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
