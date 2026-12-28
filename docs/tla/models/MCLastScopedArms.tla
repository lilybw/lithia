\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastScopedArms ----
\* With one more emission for a node at work: a scoped source, a node on it, a node on that, and one that reads the source
\* and the last of these: the source's last value comes round the longer way after the source itself is gone.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}, {1, 3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
