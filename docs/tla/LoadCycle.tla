\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
----------------------------- MODULE LoadCycle -----------------------------
(***************************************************************************)
(* A ring of source nodes, each read by a body that calls `a.load(f)` on   *)
(* the next: a write cycle through values that are awaited (design spec 7, *)
(* rule 6, and 7.4). A load made in a body carries the writers of the      *)
(* chain it was made on, that body among them, into the window it lands    *)
(* in, as a write of a later poll does. Every value differs from the last, *)
(* so nothing but the writer check ends the cycle.                         *)
(*                                                                         *)
(* Left out: what a body cut there reruns for, which leaves alone what it  *)
(* wrote (Scheduling.tla), equal values, and everything within a window.   *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
    N,      \* sources 1..N, and as many bodies: body i reads source i and loads the next
    Writes  \* how many writes come from outside

VARIABLES
    entries,    \* the windows each body has yet to run for, each as the writers on its chain
    load,       \* what each source awaits: the writers its load carries, in a set, or none
    left        \* writes left to come

vars == <<entries, load, left>>
Node == 1..N
After(i) == (i % N) + 1

Init == entries = [i \in Node |-> {}] /\ load = [i \in Node |-> {}] /\ left = Writes

\* A write from outside, on no chain, which drops what the source awaits.
Write(i) == /\ left > 0 /\ left' = left - 1
            /\ entries' = [entries EXCEPT ![i] = @ \cup {{}}] /\ load' = [load EXCEPT ![i] = {}]

\* The body runs for a window, unless it wrote on its chain: then it is cut.
Run(i, writers) ==
    /\ writers \in entries[i] /\ entries' = [entries EXCEPT ![i] = @ \ {writers}] /\ UNCHANGED left
    /\ load' = IF i \in writers THEN load ELSE [load EXCEPT ![After(i)] = {writers \cup {i}}]

\* A load lands in a window of its own, on the chain it was made on.
Lands(i) == /\ load[i] # {} /\ load' = [load EXCEPT ![i] = {}] /\ UNCHANGED left
            /\ entries' = [entries EXCEPT ![i] = @ \cup load[i]]

Engine == \E i \in Node : Lands(i) \/ \E writers \in SUBSET Node : Run(i, writers)
Next == Engine \/ \E i \in Node : Write(i)
Spec == Init /\ [][Next]_vars /\ WF_vars(Engine)

\* The cycle ends where it began: once outside writes stop, nothing is awaited and no body has a run to make.
CycleEnds == <>[](\A i \in Node : entries[i] = {} /\ load[i] = {})
===========================================================================
