\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastScoped ----
\* With one more emission for a node at work: a source, a node on it and a node on that, each held, whose middle one is
\* scoped to its handle, and has a change on its way or is at work as that handle drops.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 1, 0>>, <<0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
