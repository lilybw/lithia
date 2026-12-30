\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastPriceLoop ----
\* With one more emission for a node at work: a scoped source that one handle holds, and a cycle of a
\* body that reads it and a source the body reads and writes. No handle need reach the cycle for it to stay: it ends as the
\* scoped source is let go of, or as the body is disposed of.
EXTENDS Lifetimes
MCParents == <<{}, {1, 3}, {}>>
MCTargets == <<{}, {3}, {}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
