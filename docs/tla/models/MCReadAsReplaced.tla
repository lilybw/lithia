\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCReadAsReplaced ----
\* A held source a, and a node on it that a held maker's run made: the maker runs again and replaces it, its run due or
\* not, and a state reader takes a handle on it.
EXTENDS Lifetimes
MCParents == <<{}, {}, {1}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 2>>
MCHold0 == <<<<1, 0, 0>>, <<0, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
MCStateRead == {3}
====
