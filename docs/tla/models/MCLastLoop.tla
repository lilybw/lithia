\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastLoop ----
\* With one more emission for a node at work: a loop of a source and a body that reads and writes it, held from
\* outside at the source. The handle drops while the loop is at work or at rest, and the body clones the source again.
EXTENDS Lifetimes
MCParents == <<{}, {1}>>
MCTargets == <<{}, {1}>>
MCCreator == <<0, 0>>
MCHold0 == <<<<1, 0>>, <<0, 0>>>>
MCLeased0 == <<<<0, 0>>, <<0, 0>>>>
====
