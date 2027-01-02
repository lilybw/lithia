\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
----------------------------- MODULE LoadCycle -----------------------------
(***************************************************************************)
(* A ring of source nodes, each read by a body: a write cycle through      *)
(* values that are awaited (design spec 7, rule 6, and 7.4). The body      *)
(* calls `a.load(f)` on the next source, or hands its own output a value   *)
(* to be awaited, whose reader writes the next source. A load lands on the *)
(* chain it was made on, that body among the writers if the body wrote:    *)
(* in the windows its run served if its first step, which the run takes,   *)
(* has the value, and in children of those later. One that waited for an   *)
(* earlier run's takes its first step where that one lands, on the chains  *)
(* of both.                                                                *)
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
    load,       \* what each source or output awaits: the windows its load was made in, whether it is protected, and the
                \* windows of the load that waits; none if it was made in none
    left        \* writes left to come

vars == <<entries, load, left>>
Node == 1..N
After(i) == (i % N) + 1
NoLoad == [in |-> {}, protected |-> FALSE, waits |-> {}]
\* Windows `ws` as the chain continues them, with `i` among their writers.
Through(ws, i) == {[w EXCEPT !.writers = @ \cup {i}] : w \in ws}
\* Those `i` has not written on: on the others it is cut.
Uncut(ws, i) == {w \in ws : i \notin w.writers}

Init == entries = [i \in Node |-> {}] /\ load = [i \in Node |-> NoLoad] /\ left = Writes

\* A write from outside, on no chain and in a scope of its own, which drops what the source awaits.
Write(is) == /\ left > 0 /\ left' = left - 1
             /\ entries' = [i \in Node |-> entries[i] \cup IF i \in is THEN {[scope |-> left, writers |-> {}]} ELSE {}]
             /\ load' = [i \in Node |-> IF Handed \/ i \notin is THEN load[i] ELSE NoLoad]

\* A value lands in `ws` at source or output `i`: the body that reads it, or the reader that writes the next source, runs
\* there unless it is cut.
Reached(waiting, i, ws) == IF Handed THEN [waiting EXCEPT ![After(i)] = @ \cup Through(Uncut(ws, i), i)]
                           ELSE [waiting EXCEPT ![i] = @ \cup ws]

\* The body runs for every window that waits, but for those it wrote on, and takes the first step of its load, which may
\* have the value.
Run(i) ==
    /\ entries[i] # {} /\ UNCHANGED left
    /\ LET ran == [entries EXCEPT ![i] = {}]
           at == IF Handed THEN i ELSE After(i)
           ws == IF Handed THEN entries[i] ELSE Through(Uncut(entries[i], i), i)
       IN IF Handed /\ load[i].protected THEN entries' = ran /\ load' = [load EXCEPT ![i].waits = ws]
          ELSE IF ws = {} THEN entries' = ran /\ UNCHANGED load
          ELSE \/ /\ entries' = ran
                  /\ load' = [load EXCEPT ![at] = [in |-> ws, protected |-> Handed /\ @.in # {}, waits |-> {}]]
               \/ entries' = Reached(ran, at, ws) /\ load' = [load EXCEPT ![at] = NoLoad]

\* Where a load made in `origin` takes its first step if the one it waited for lands in `landing`: there, on the writers of
\* both, and in a child of each window it was made in of another scope.
FirstStepIn(landing, origin) ==
    {[w EXCEPT !.writers = @ \cup UNION {o.writers : o \in {x \in origin : x.scope = w.scope}}] : w \in landing}
    \cup {o \in origin : \A w \in landing : w.scope # o.scope}

\* A load lands later, and the one that waited takes its first step beside it, which may have the value.
Lands(i) ==
    /\ load[i].in # {} /\ UNCHANGED left
    /\ LET ws == load[i].in
           waits == load[i].waits
       IN \/ entries' = Reached(entries, i, ws) /\ load' = [load EXCEPT ![i] = [NoLoad EXCEPT !.in = waits]]
          \/ /\ waits # {} /\ entries' = Reached(entries, i, FirstStepIn(ws, waits))
             /\ load' = [load EXCEPT ![i] = NoLoad]

Engine == \E i \in Node : Lands(i) \/ Run(i)
Next == Engine \/ (\E i \in Node : Write({i})) \/ (Batched /\ Write(Node))
Spec == Init /\ [][Next]_vars /\ WF_vars(Engine)

\* The cycle ends where it began: once outside writes stop, nothing is awaited and no body has a run to make.
CycleEnds == <>[](\A i \in Node : entries[i] = {} /\ load[i] = NoLoad)

\* What waited and has its value as it takes its first step lands on every chain it and the load before it were made on,
\* unless the reader is cut there: `flush` and the writer check follow each of them through it.
ChainsKept == [][\A i \in Node : load[i].waits # {} /\ load'[i] = NoLoad =>
    LET made == load[i].waits \cup load[i].in IN
    \A w \in made : \/ \E o \in made : o.scope = w.scope /\ i \in o.writers
                    \/ \E e \in entries'[After(i)] : e.scope = w.scope /\ w.writers \subseteq e.writers]_vars
===========================================================================
