\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCTrialRiseInSteps ----
\* A support loop of two nodes and two edges, a source a and an effect e on a that writes a, with
\* counted support: one thread drops a's last handle and runs the trial; the other, at any point of
\* it, clones a out of e's body or creates an effect c on a.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {1}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
