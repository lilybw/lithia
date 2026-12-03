\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE STS ----
EXTENDS Naturals, Sequences, FiniteSets, TLC
SetToSeq(S) == CHOOSE f \in [1..Cardinality(S) -> S] : \A i, j \in DOMAIN f : i # j => f[i] # f[j]
RECURSIVE SetToSeqR(_)
SetToSeqR(S) == IF S = {} THEN <<>> ELSE LET x == CHOOSE y \in S : TRUE IN <<x>> \o SetToSeqR(S \ {x})
RECURSIVE SetToSeqD(_)
SetToSeqD(S) == IF S = {} THEN <<>> ELSE LET x == CHOOSE y \in S : TRUE IN SetToSeqD(S \ {x}) \o <<x>>
Recs == {[n |-> a, wr |-> w] : a \in 1..3, w \in SUBSET {1, 2}}
Tups == {<<e, w>> : e \in 1..3, w \in SUBSET {1, 2}}
Uw == {[s |-> a, e |-> b, ca |-> c] : a \in 1..2, b \in 1..2, c \in 0..1}
Tags == {<<"T", n, k>> : n \in 1..2, k \in 1..2} \cup {<<"W", i>> : i \in 1..2} \cup {<<"H", 1>>}
Check(Sets, k) == \A S \in Sets : Cardinality(S) <= k =>
    IF SetToSeq(S) = SetToSeqR(S) THEN TRUE ELSE IF SetToSeq(S) = SetToSeqD(S) THEN Print(<<"desc", S>>, FALSE) ELSE Print(<<"neither", S>>, FALSE)
ASSUME PrintT(<<SetToSeq({3,1,2}), SetToSeqR({3,1,2}), SetToSeqD({3,1,2})>>)
ASSUME PrintT(<<"ints", Check(SUBSET (1..5), 5)>>)
ASSUME PrintT(<<"tups", Check(SUBSET Tups, 4)>>)
ASSUME PrintT(<<"recs", Check(SUBSET Recs, 3)>>)
ASSUME PrintT(<<"uw", Check(SUBSET Uw, 3)>>)
ASSUME PrintT(<<"tags", Check(SUBSET Tags, 4)>>)
VARIABLE x
Init == x = 0
Next == UNCHANGED x
====
