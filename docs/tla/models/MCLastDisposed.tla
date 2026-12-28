\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastDisposed ----
\* With one more emission for a node at work: a source, a node on it and a node on both, the first two held,
\* either of which is disposed of while any of the three is at work.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1, 2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
