\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
--------------------------- MODULE LoadProgress ---------------------------
(***************************************************************************)
(* A derived node whose parents may change for ever, faster than what its  *)
(* body hands over to be awaited (loads) lands: supersession and the       *)
(* protection of a replacement run (design spec 7.3 item 4). Every run     *)
(* emits the same names. The states repeat, so each load's landing is      *)
(* checked as a temporal property under fairness.                          *)
(*                                                                         *)
(* OutputLoads.tla has what lands and what readers see. Left out here: the *)
(* values, windows and readers, a body that suspends, and a load that      *)
(* never resolves.                                                         *)
(***************************************************************************)
EXTENDS FiniteSets

CONSTANTS
    Values,         \* the names every run emits a plain value for
    Awaited,        \* the names every run emits a load for
    ProtectedUntil  \* a replacement run is protected until its first "item", or until its "loads" have landed

VARIABLES
    due,        \* whether a change waits for a run
    replaces,   \* whether the next run takes over from a superseded one
    running,    \* whether a run is in flight
    protected,  \* whether input waits for it
    awaits,     \* the names whose loads it still awaits
    landed      \* the names whose loads have landed since it started

vars == <<due, replaces, running, protected, awaits, landed>>

Init == due = TRUE /\ replaces = FALSE /\ running = FALSE /\ protected = FALSE /\ awaits = {} /\ landed = {}

\* The run in flight goes on, with what it still awaits, or ends for want of it.
GoesOn(left, guarded) ==
    /\ awaits' = left /\ running' = (left # {}) /\ protected' = (guarded /\ left # {}) /\ replaces' = FALSE
\* It is superseded, and its loads are dropped.
Superseded == awaits' = {} /\ running' = FALSE /\ protected' = FALSE /\ replaces' = TRUE

ParentChanges ==
    /\ due' = TRUE /\ UNCHANGED landed
    /\ IF running /\ ~protected THEN Superseded ELSE UNCHANGED <<replaces, running, protected, awaits>>

\* A run starts and its body ends: its values have landed, its loads are on their way.
Start ==
    /\ due /\ ~running /\ due' = FALSE /\ landed' = {}
    /\ GoesOn(Awaited, replaces /\ ~(ProtectedUntil = "item" /\ Values # {}))

Lands(n) ==
    /\ n \in awaits /\ landed' = landed \cup {n} /\ UNCHANGED due
    /\ LET guarded == protected /\ ProtectedUntil = "loads" IN
       IF protected /\ ~guarded /\ due /\ awaits # {n} THEN Superseded ELSE GoesOn(awaits \ {n}, guarded)

Next == ParentChanges \/ Start \/ \E n \in Awaited : Lands(n)
Spec == Init /\ [][Next]_vars /\ WF_vars(Start) /\ \A n \in Awaited : WF_vars(Lands(n))

\* A run is in flight for as long as it awaits something.
InFlightWhileAwaiting == running <=> awaits # {}

\* However often its parents change, every load a run is due to emit lands, if not that run's then a later one's.
EveryLoadLands == \A n \in Awaited : due ~> n \in landed
===========================================================================
