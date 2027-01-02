\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCClockReplaced ----
\* A clock its maker's next run replaces, whatever bodies do, and two readers made outside. The clock, started through its
\* handle, goes on without it for the reader that has one, until that is dropped or the reader disposed of; the other,
\* which may be at work at every tick, doesn't keep it.
EXTENDS Lifetimes
MCParents == <<{}, {}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 1, 0, 0>>
MCHold0 == <<<<1, 1, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>>>
MCWorkIsBounded == FALSE
====
