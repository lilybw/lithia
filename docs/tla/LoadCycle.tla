\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
----------------------------- MODULE LoadCycle -----------------------------
(***************************************************************************)
(* A ring of source nodes, each read by a body: a write cycle through      *)
(* values that are awaited (design spec 7, rule 6, and 7.4). The body      *)
(* calls `a.load(f)` on the next source, or hands its own output a value   *)
(* to be awaited, whose reader writes the next source. A load lands on the *)
(* chain it was made on, that body among the writers if the body wrote:    *)
(* in the windows its run served if its first poll has the value, and in   *)
(* children of those later. One that waited for an earlier run's is first  *)
(* polled where that one lands, on the chains of both, and one that drops  *)
(* another before that was polled is first polled in the windows of both.  *)
(* Every value differs from the last, so nothing but the writer check ends *)
(* the cycle.                                                              *)
(*                                                                         *)
(* Left out: what a body cut there reruns for, which leaves alone what it  *)
(* wrote (Scheduling.tla), equal values, and everything within a window.   *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
    N,      \* sources 1..N, and as many bodies: body i reads source i, and it or its output's reader writes the next
    Handed, \* whether each body hands its load to its own output, where a rerun's waits for a protected one
    Batched,\* whether one batch may write every source, whose chains then meet at each body
    Writes  \* how many writes come from outside

VARIABLES
    entries,    \* the windows each body has yet to run for: the scope each belongs to and the writers on its chain
    load,       \* what each source or output awaits: the windows its load was made in, those of its first poll until
                \* that has ended, whether it is protected, the windows of the load that waits, and those
                \* that wait for it while the first poll is due; none if it was made in none
    left        \* writes left to come

vars == <<entries, load, left>>
Node == 1..N
After(i) == (i % N) + 1
NoLoad == [in |-> {}, first |-> {}, protected |-> FALSE, waits |-> {}, held |-> {}]
\* A load made in windows `ws`, first polled there and in those the load it drops was yet to be polled in.
Made(ws, dropped, protected) == [in |-> ws, first |-> ws \cup dropped, protected |-> protected, waits |-> {},
                                held |-> {}]
\* Windows `ws` as the chain continues them, with `i` among their writers.
Through(ws, i) == {[w EXCEPT !.writers = @ \cup {i}] : w \in ws}
\* Those `i` has not written on: on the others it is cut.
Uncut(ws, i) == {w \in ws : i \notin w.writers}

Init == entries = [i \in Node |-> {}] /\ load = [i \in Node |-> NoLoad] /\ left = Writes

\* A write from outside, on no chain and in a scope of its own, which drops what the source awaits.
Write(is) == /\ left > 0 /\ left' = left - 1
             /\ entries' = [i \in Node |-> entries[i] \cup IF i \in is THEN {[scope |-> left, writers |-> {}]} ELSE {}]
             /\ load' = [i \in Node |-> IF Handed \/ i \notin is THEN load[i] ELSE NoLoad]

\* The body runs for every window that waits, but for those it wrote on.
Run(i) ==
    /\ entries[i] # {} /\ entries' = [entries EXCEPT ![i] = {}] /\ UNCHANGED left
    /\ load' = IF Handed
               THEN [load EXCEPT ![i] = IF @.protected
                                        THEN [@ EXCEPT !.waits = entries[i],
                                                       !.held = IF load[i].first = {} THEN {} ELSE @ \cup entries[i]]
                                        ELSE Made(entries[i], @.first, @.in # {})]
               ELSE IF Uncut(entries[i], i) = {} THEN load
               ELSE [load EXCEPT ![After(i)] = Made(Through(Uncut(entries[i], i), i), {}, FALSE)]

\* Where a load made in `origin` is first polled if the one it waited for lands in `landing`: there, on the writers of
\* both, and in a child of each window it was made in of another scope.
FirstPolled(landing, origin) ==
    {[w EXCEPT !.writers = @ \cup UNION {o.writers : o \in {x \in origin : x.scope = w.scope}}] : w \in landing}
    \cup {o \in origin : \A w \in landing : w.scope # o.scope}

\* The first poll of a load ends without its value, and the windows of the one that waits for it wait no more.
Awaits(i) == load[i].first # {} /\ load' = [load EXCEPT ![i].first = {}, ![i].held = {}] /\ UNCHANGED <<entries, left>>

\* A load lands, in its first poll or later, and the body that reads it, or the reader that writes the next source, runs
\* there unless it is cut. The load that waited starts.
LandsIn(l) == IF l.first # {} THEN l.first ELSE l.in
Lands(i) ==
    /\ load[i].in # {} /\ UNCHANGED left
    /\ LET ws == LandsIn(load[i]) IN
       /\ load' = [load EXCEPT ![i] = IF @.waits = {} THEN NoLoad
                                      ELSE [Made(@.waits, {}, FALSE) EXCEPT !.first = FirstPolled(ws, load[i].waits \cup load[i].held)]]
       /\ entries' = IF Handed THEN [entries EXCEPT ![After(i)] = @ \cup Through(Uncut(ws, i), i)]
                     ELSE [entries EXCEPT ![i] = @ \cup ws]

Engine == \E i \in Node : Lands(i) \/ Awaits(i) \/ Run(i)
Next == Engine \/ (\E i \in Node : Write({i})) \/ (Batched /\ Write(Node))
Spec == Init /\ [][Next]_vars /\ WF_vars(Engine)

\* The cycle ends where it began: once outside writes stop, nothing is awaited and no body has a run to make.
CycleEnds == <>[](\A i \in Node : entries[i] = {} /\ load[i] = NoLoad)

\* What waited is first polled on every chain it and the load before it were made on: `flush` and the writer check follow
\* each of them through it.
Continued(w, ws) == \E f \in ws : f.scope = w.scope /\ w.writers \subseteq f.writers
ChainsKept == [][\A i \in Node : load[i].waits # {} /\ load'[i].waits = {} =>
    /\ \A w \in load[i].waits \cup load[i].held : Continued(w, load'[i].first)
    /\ \A w \in LandsIn(load[i]) : Continued(w, load'[i].first)]_vars

\* What a body hands over takes on each window that waits for the first poll of what it drops, on the chain that window
\* stands for. A load that a body brings by a call is polled in the call, so no window waits for it.
WindowsGoOn == [][\A i \in Node : Handed /\ Run(i) =>
    /\ \A w \in load[i].first : Continued(w, load'[i].first)
    /\ \A w \in load[i].held : Continued(w, load'[i].held)]_vars
===========================================================================
