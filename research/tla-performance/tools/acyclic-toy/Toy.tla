\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE Toy ----
EXTENDS Naturals
CONSTANT Cyc
VARIABLES x
vars == <<x>>
Init == x = 0
\* With Cyc, 1 -> 2 -> 1 is a cycle; without, 2 can only stutter (A enabled only as a stutter).
A == \/ x = 0 /\ x' = 1
     \/ x = 1 /\ x' = 2
     \/ x = 2 /\ x' = IF Cyc THEN 1 ELSE 2
Next == A
Unfair == Init /\ [][Next]_vars
Acyclic == <>[][UNCHANGED vars]_vars
Progress == x = 0 \/ ENABLED <<A>>_vars
Loose == x = 0 \/ ENABLED A
====
