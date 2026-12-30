\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCOwedRun ----
\* A source a, held, and a node on a that a held maker's run made: the maker runs again and replaces it, so a supports it
\* and nothing reaches it, while a run of it comes due and a state reader outside takes the first handle on it.
EXTENDS Lifetimes
MCParents == <<{}, {}, {1}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 2>>
MCHold0 == <<<<1, 0, 0>>, <<0, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
MCStateRead == {3}
====
