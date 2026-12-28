\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastPriceBelow ----
\* With one more emission for a node at work: a scoped source that one handle holds, a node on it,
\* and a node on that one and on a source that stays held.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {}, {2, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 0>>, <<0, 0, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
