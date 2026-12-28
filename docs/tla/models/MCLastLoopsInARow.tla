\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastLoopsInARow ----
\* With one more emission for a node at work: two loops in a row, each of a source and a body that reads and writes it,
\* the second body on the first one too, held from outside at the first source.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {}, {2, 3}>>
MCTargets == <<{}, {1}, {}, {3}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
