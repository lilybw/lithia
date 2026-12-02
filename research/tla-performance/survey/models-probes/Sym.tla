\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE Sym ----
EXTENDS Scheduling
\* Writer symmetry through a view: the writers' local data as a bag, so states that differ only by
\* which writer is which are one state. Sound for invariants when the writers' batches are equal and
\* no deferred function names a writer.
Writers == {<<"W", i>> : i \in 1..Len(Batches)}
WData(p) == <<pc[p], fr[p], plan[p], rl[p], sp[p], hk[p], cl[p], cd[p], sd[p], ev[p], rs[p], loc[p]>>
WBag == LET D == {WData(w) : w \in Writers} IN [d \in D |-> Cardinality({w \in Writers : WData(w) = d})]
SymView == <<timeV, nodeV, epV, miscV, lifeV, newV, [p \in Procs \ Writers |-> WData(p)], WBag>>
====
