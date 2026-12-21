\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCTrialTrial ----
\* A support loop of two nodes, a source a and an effect e on a that writes a, with counted support:
\* a's and e's last handles drop on two threads, so each thread has a candidate in the loop and their
\* trials meet; a body may clone a out meanwhile.
EXTENDS Lifetimes
MCParents == <<{}, {1}>>
MCTargets == <<{}, {1}>>
MCCreator == <<0, 0>>
MCHold0 == <<<<1, 0>>, <<0, 1>>>>
MCLeased0 == <<<<0, 0>>, <<0, 0>>>>
====
