\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE LRank ----
EXTENDS Lifetimes, Sequences
\* A measure every step lowers, lexicographically: outside steps spend budget, and lithia's own steps
\* free a node, advance a creation, end a disposal, drop a body, end a rise or advance a sweep.
Stage(s) == CASE s = "hold" -> 3 [] s = "register" -> 2 [] s = "orphan" -> 1 [] OTHER -> 0
Phase(t) == (IF queue[t] # {} THEN 4 ELSE 0) + (IF taken[t] # {} THEN 2 ELSE 0) + (IF keep[t] # {} THEN 1 ELSE 0)
Rank == <<budget, Cardinality(live), SumF(Thread, [t \in Thread |-> Stage(creating[t].step)]),
          Cardinality({t \in Thread : disposing[t] # {}}), Cardinality(bodies),
          Cardinality({t \in Thread : rising[t] # None}), SumF(Thread, [t \in Thread |-> Phase(t)])>>
RECURSIVE LexLess(_, _, _)
LexLess(a, b, i) == IF i > Len(a) THEN FALSE ELSE IF a[i] # b[i] THEN a[i] < b[i] ELSE LexLess(a, b, i + 1)
RankDown == [][LexLess(Rank', Rank, 1)]_vars
\* Terminates, as an invariant: with Rank every behaviour is finite, so a fair one ends where Internal is
\* disabled, and Terminates holds exactly when every such state is quiescent.
Progress == Quiescent \/ ENABLED Internal
====
