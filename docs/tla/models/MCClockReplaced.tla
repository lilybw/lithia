\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCClockReplaced ----
\* A clock its maker's next run replaces, whatever bodies do, and two readers made outside. The clock goes on for the one
\* that has a handle, until that is dropped or the reader disposed of; the other, which may be at work for ever, doesn't
\* keep it.
EXTENDS Lifetimes
MCParents == <<{}, {}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 1, 0, 0>>
MCHold0 == <<<<1, 0, 1, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>>>
MCWorkIsBounded == FALSE
====
