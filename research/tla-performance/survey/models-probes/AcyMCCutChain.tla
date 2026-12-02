\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE AcyMCCutChain ----
EXTENDS MCCutChain
Spec0 == Init /\ [][Next]_vars
\* Violated exactly by a behaviour that changes the state infinitely often: a cycle.
Acyclic == <>[][UNCHANGED vars]_vars
====
