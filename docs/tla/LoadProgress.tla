\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
--------------------------- MODULE LoadProgress ---------------------------
(***************************************************************************)
(* A derived node whose parents may change for ever, faster than what its  *)
(* body hands over to be awaited (loads) lands. Every run emits the same,  *)
(* a run is over once its body has ended or panicked, and its loads go on, *)
(* as they do when it is superseded. Each output protects its own load:    *)
(* one that took the place of an earlier run's goes on through later runs, *)
(* whose loads for that output wait beside it, the newest alone. The       *)
(* states repeat, so what lands is checked as a temporal property under    *)
(* fairness.                                                               *)
(*                                                                         *)
(* OutputLoads.tla has what lands and what readers see. Left out here: the *)
(* values, windows and readers, and loads that fail.                       *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANTS
    Script,     \* what each run emits, in order: <<name, "value">>, <<name, "load">> or <<name, "items">>, a load
                \* whose code emits a value there and then awaits for ever
    Suspends,   \* TRUE: a body that has emitted awaits for ever, so only its supersession ends its run
    Hangs       \* names whose loads never resolve

Names == {Script[i][1] : i \in 1..Len(Script)}

VARIABLES
    due,        \* whether a change waits for a run
    at,         \* the next emit of the run in flight, past the last once it has emitted all; 0: none is in flight
    guarded,    \* whether that run took over from a superseded one and has emitted nothing yet: input waits for it
    takesOver,  \* whether the next run will have
    under,      \* the load each name awaits: "none", one of the "run" in flight or last, or of an "earlier" one
    protected,  \* the names whose load took the place of an earlier run's
    waits,      \* the names a load waits for beside a protected one
    spent,      \* the names whose load has emitted its item, and awaits for ever
    turn,       \* flips as a name's load is replaced by the next, which tells the two apart
    landed      \* what has landed since the last run started

vars == <<due, at, guarded, takesOver, under, protected, waits, spent, turn, landed>>
loadV == <<under, protected, waits, spent, turn, landed>>

Init == /\ due = TRUE /\ at = 0 /\ guarded = FALSE /\ takesOver = FALSE
        /\ under = [n \in Names |-> "none"] /\ protected = {} /\ waits = [n \in Names |-> "none"]
        /\ spent = {} /\ turn = [n \in Names |-> FALSE] /\ landed = {}

\* A run is superseded in flight: its body stops, and the loads it handed over go on.
Superseded == at' = 0 /\ guarded' = FALSE /\ takesOver' = TRUE /\ UNCHANGED loadV

ParentChanges ==
    /\ due' = TRUE
    /\ IF at # 0 /\ ~guarded THEN Superseded ELSE UNCHANGED <<at, guarded, takesOver, loadV>>

\* What is awaited is an earlier run's from now on.
Earlier(which) == [n \in Names |-> IF which[n] = "run" THEN "earlier" ELSE which[n]]
Start ==
    /\ due /\ at = 0 /\ due' = FALSE /\ at' = 1 /\ guarded' = takesOver /\ takesOver' = FALSE /\ landed' = {}
    /\ under' = Earlier(under) /\ waits' = Earlier(waits) /\ UNCHANGED <<protected, spent, turn>>

\* A value drops both loads. A load waits beside an earlier run's protected one, and else takes the place of what is
\* awaited: protected if that was an earlier run's, or as the one of its own run it replaces.
Emit ==
    /\ at \in 1..Len(Script) /\ at' = at + 1 /\ UNCHANGED <<due, guarded, takesOver>>
    /\ LET n == Script[at][1] IN
       IF Script[at][2] = "value"
       THEN /\ under' = [under EXCEPT ![n] = "none"] /\ protected' = protected \ {n}
            /\ waits' = [waits EXCEPT ![n] = "none"] /\ spent' = spent \ {n}
            /\ landed' = landed \cup {Script[at]} /\ UNCHANGED turn
       ELSE /\ UNCHANGED landed
            /\ IF under[n] = "earlier" /\ n \in protected
               THEN waits' = [waits EXCEPT ![n] = "run"] /\ UNCHANGED <<under, protected, spent, turn>>
               ELSE /\ under' = [under EXCEPT ![n] = "run"] /\ waits' = [waits EXCEPT ![n] = "none"]
                    /\ protected' = IF under[n] = "earlier" THEN protected \cup {n} ELSE protected
                    /\ spent' = spent \ {n} /\ turn' = [turn EXCEPT ![n] = ~@]

\* The body ends or panics, and with it the run, whatever its loads still await; or it is suspended, and input that waited for
\* it supersedes it.
PollEnds ==
    /\ at = Len(Script) + 1 /\ UNCHANGED due
    /\ IF ~Suspends THEN at' = 0 /\ guarded' = FALSE /\ UNCHANGED <<takesOver, loadV>>
       ELSE /\ guarded
            /\ IF due THEN Superseded ELSE guarded' = FALSE /\ UNCHANGED <<at, takesOver, loadV>>

\* A load lands, and the one that waited for it takes its place, unprotected. An item lands and its load goes on, but
\* protects nothing from then on.
Landing(n, kind) ==
    /\ under[n] # "none" /\ n \notin Hangs \cup spent /\ landed' = landed \cup {<<n, kind>>}
    /\ protected' = protected \ {n} /\ waits' = [waits EXCEPT ![n] = "none"]
    /\ under' = [under EXCEPT ![n] = IF waits[n] # "none" THEN waits[n] ELSE IF kind = "items" THEN @ ELSE "none"]
    /\ spent' = IF kind = "items" /\ waits[n] = "none" THEN spent \cup {n} ELSE spent
    /\ turn' = [turn EXCEPT ![n] = IF waits[n] # "none" THEN ~@ ELSE @]
    /\ UNCHANGED <<due, at, guarded, takesOver>>
Lands(n) == \E kind \in {"load", "items"} : <<n, kind>> \in {Script[i] : i \in 1..Len(Script)} /\ Landing(n, kind)

Next == ParentChanges \/ Start \/ Emit \/ PollEnds \/ \E n \in Names : Lands(n)
Spec == /\ Init /\ [][Next]_vars /\ WF_vars(Start) /\ WF_vars(Emit) /\ WF_vars(PollEnds)
        /\ \A n \in Names : \A t \in BOOLEAN : WF_vars(turn[n] = t /\ Lands(n))

\* What the run leaves standing or on its way: all but a load a later emit of the same run drops, and one that hangs.
Expected == {Script[i] : i \in {j \in 1..Len(Script) : Script[j][2] # "value" =>
                 Script[j][1] \notin Hangs /\ \A k \in (j + 1)..Len(Script) : Script[k][1] # Script[j][1]}}

\* However often the parents change, each emit a due run makes lands, if not that run's then a later one's.
EveryEmitLands == \A x \in Expected : due ~> x \in landed

\* Every change gets its run, though it may wait for the one in flight.
ChangeIsRun == due ~> ~due

\* The load that waits is the newest: none is awaited beside one of its own run.
WaitsBesideAnEarlierOne == \A n \in Names : waits[n] # "none" => under[n] = "earlier" /\ n \in protected
===========================================================================
