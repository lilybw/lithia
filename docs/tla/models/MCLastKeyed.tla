\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastKeyed ----
\* With one more emission for a node at work: a maker and a keyed node it makes, which reads the maker's source: the
\* maker ends while its run has yet to take the keyed node over, or its run ends without it.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 2>>
MCHold0 == <<<<1, 1, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
