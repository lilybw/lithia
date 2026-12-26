\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
--------------------------- MODULE LoadProgress ---------------------------
(***************************************************************************)
(* A derived node whose parents may change for ever, faster than what its  *)
(* body hands over to be awaited (loads) lands. Every run emits the same,  *)
(* a run is over once its body has ended, and each output protects its own *)
(* load: one that took over from a load a rerun dropped goes on through    *)
(* later runs, whose loads for that output wait beside it, the newest      *)
(* alone. The states repeat, so what lands is checked as a temporal        *)
(* property under fairness.                                                *)
(*                                                                         *)
(* OutputLoads.tla has what lands and what readers see. Left out here: the *)
(* values, windows and readers, and loads that fail.                       *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANTS
    Script,         \* what each run emits, in order: <<name, "value">> or <<name, "load">>
    Suspends,       \* TRUE: a body that has emitted awaits for ever, so only its supersession ends its run
    Hangs           \* names whose loads never resolve

Names == {Script[i][1] : i \in 1..Len(Script)}

VARIABLES
    due,        \* whether a change waits for a run
    at,         \* the next emit of the run in flight, past the last once it has emitted all; 0: none is in flight
    guarded,    \* whether that run took over from a superseded one and has emitted nothing yet: input waits for it
    takesOver,  \* whether the next run will have
    load,       \* what each name awaits: "none", a "plain" load or a "protected" one
    own,        \* the names whose load the run in flight emitted
    waits,      \* the names a load waits for beside a protected one, emitted by the last run
    dropped,    \* the names a load of which a rerun has dropped, until a body that ends has emitted another
    turn,       \* flips as a name's load is replaced by the next, which tells the two apart
    landed      \* what has landed since the last run started

vars == <<due, at, guarded, takesOver, load, own, waits, dropped, turn, landed>>

Init == /\ due = TRUE /\ at = 0 /\ guarded = FALSE /\ takesOver = FALSE
        /\ load = [n \in Names |-> "none"] /\ own = {} /\ waits = {} /\ dropped = {}
        /\ turn = [n \in Names |-> FALSE] /\ landed = {}

\* A run superseded in flight takes its own loads with it, running or waiting; an earlier run's protected one goes on.
Superseded ==
    /\ at' = 0 /\ guarded' = FALSE /\ takesOver' = TRUE
    /\ load' = [n \in Names |-> IF n \in own THEN "none" ELSE load[n]]
    /\ dropped' = dropped \cup own \cup waits /\ own' = {} /\ waits' = {} /\ UNCHANGED turn

ParentChanges ==
    /\ due' = TRUE /\ UNCHANGED landed
    /\ IF at # 0 /\ ~guarded THEN Superseded
       ELSE UNCHANGED <<at, guarded, takesOver, load, own, waits, dropped, turn>>

\* A rerun drops what the last run still awaits, but for a protected load.
Start ==
    /\ due /\ at = 0 /\ due' = FALSE /\ at' = 1 /\ guarded' = takesOver /\ takesOver' = FALSE /\ landed' = {}
    /\ load' = [n \in Names |-> IF load[n] = "plain" THEN "none" ELSE load[n]]
    /\ dropped' = dropped \cup waits \cup {n \in Names : load[n] = "plain"}
    /\ waits' = {} /\ own' = {} /\ UNCHANGED turn

\* A value drops both loads. A load waits beside an earlier run's protected one, and else runs, in the place of one
\* the same run emitted.
Emit ==
    /\ at \in 1..Len(Script) /\ at' = at + 1 /\ UNCHANGED <<due, guarded, takesOver>>
    /\ LET n == Script[at][1] IN
       IF Script[at][2] = "value"
       THEN /\ load' = [load EXCEPT ![n] = "none"] /\ own' = own \ {n} /\ waits' = waits \ {n}
            /\ dropped' = dropped \ {n} /\ landed' = landed \cup {Script[at]} /\ UNCHANGED turn
       ELSE /\ UNCHANGED <<dropped, landed>>
            /\ IF load[n] = "protected" /\ n \notin own
               THEN waits' = waits \cup {n} /\ UNCHANGED <<load, own, turn>>
               ELSE /\ load' = [load EXCEPT ![n] = IF n \in dropped THEN "protected" ELSE "plain"]
                    /\ own' = own \cup {n} /\ turn' = [turn EXCEPT ![n] = ~@] /\ UNCHANGED waits

\* The body ends, and with it the run, whatever its loads still await; or it is suspended, and input that waited for
\* it supersedes it.
PollEnds ==
    /\ at = Len(Script) + 1 /\ UNCHANGED <<due, landed>>
    /\ IF ~Suspends
       THEN /\ at' = 0 /\ guarded' = FALSE /\ own' = {} /\ dropped' = {} /\ UNCHANGED <<takesOver, load, waits, turn>>
       ELSE /\ guarded
            /\ IF due THEN Superseded
               ELSE guarded' = FALSE /\ UNCHANGED <<at, takesOver, load, own, waits, dropped, turn>>

\* A load lands, and the one that waited for it starts, unprotected.
Lands(n) ==
    /\ load[n] # "none" /\ n \notin Hangs /\ landed' = landed \cup {<<n, "load">>}
    /\ load' = [load EXCEPT ![n] = IF n \in waits THEN "plain" ELSE "none"]
    /\ own' = IF n \in waits /\ at # 0 THEN own \cup {n} ELSE own \ {n}
    /\ waits' = waits \ {n} /\ turn' = [turn EXCEPT ![n] = IF n \in waits THEN ~@ ELSE @]
    /\ UNCHANGED <<due, at, guarded, takesOver, dropped>>

Next == ParentChanges \/ Start \/ Emit \/ PollEnds \/ \E n \in Names : Lands(n)
Spec == /\ Init /\ [][Next]_vars /\ WF_vars(Start) /\ WF_vars(Emit) /\ WF_vars(PollEnds)
        /\ \A n \in Names : \A t \in BOOLEAN : WF_vars(turn[n] = t /\ Lands(n))

\* What the run leaves standing or on its way: all but a load a later emit of the same run drops, and one that hangs.
Expected == {Script[i] : i \in {j \in 1..Len(Script) : Script[j][2] = "load" =>
                 Script[j][1] \notin Hangs /\ \A k \in (j + 1)..Len(Script) : Script[k][1] # Script[j][1]}}

\* However often the parents change, each emit a due run makes lands, if not that run's then a later one's.
EveryEmitLands == \A x \in Expected : due ~> x \in landed
===========================================================================
