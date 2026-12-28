\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastPriceRates ----
\* With one more emission for a node at work: a scoped source and one that stays held, and a
\* node on both, which goes with the first though the second lives.
EXTENDS Lifetimes
MCParents == <<{}, {}, {1, 2}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
