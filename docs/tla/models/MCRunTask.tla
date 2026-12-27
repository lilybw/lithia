\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCRunTask ----
\* A source a and an effect e on a, with counted support: a's and e's last handles drop, e scoped or not, while tasks
\* start and end e's runs, and e's body may clone a, raising it again.
EXTENDS Lifetimes
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCCreator == <<0, 0>>
MCHold0 == <<<<1, 0>>, <<0, 1>>>>
MCLeased0 == <<<<0, 0>>, <<0, 0>>>>
====
