\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCHubRise ----
\* With counted support, a source a and a derived hub h on a, which only support holds, with effects
\* c1 and c2 on h: one thread takes a handle on h from zero out of c1's body while h is supported,
\* the other may drop a's last handle meanwhile. With nothing in flight the rise walks h alone.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 0, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
