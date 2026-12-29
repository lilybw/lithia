\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCRaisedInItsFall ----
\* A chain of a source a, a node b on a and a reader c of b, with counted support and each fall in steps: one thread drops
\* b's only handle, another raises b while it falls, and a third raises a, which finds b as it was, and drops its handle
\* on c.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<0, 1, 0>>, <<0, 0, 0>>, <<0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>, <<0, 0, 0>>>>
====
