\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastKeyedMade ----
\* A maker and a keyed node it has made, both on a source that can be scoped. The maker runs again while the
\* made node is at work or over, and may be let go of before that run has let go of the node.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCCreator == <<0, 0, 2>>
MCHold0 == <<<<1, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0>>>>
====
