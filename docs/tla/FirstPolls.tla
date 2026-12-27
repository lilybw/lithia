\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
----------------------------- MODULE FirstPolls -----------------------------
(***************************************************************************)
(* The propagation windows in which a node owes its children a release     *)
(* while the first polls of its loads are due (design spec 3.6, 7.2): the  *)
(* entries its parents' changes open, the records of the run that takes    *)
(* them, and those that wait for first polls alone. A change that a run    *)
(* read before it arrived needs no run of its own. It joins what the node  *)
(* owes: the run that has yet to release, or the first polls still due,    *)
(* the last of which releases it. The hand-over of a poll's loads counts   *)
(* as a first poll, so that nothing settles between the two.               *)
(*                                                                         *)
(* A window is open while someone holds a token of it or a child waits in  *)
(* it. A child waits for one release by the node, however the node comes   *)
(* to owe it, and for one by each load it waited for as that was taken in. *)
(*                                                                         *)
(* Each step is one lock section. Left out: what the loads and runs give   *)
(* (OutputLoads.tla), and supersession: input that changed after the run   *)
(* read it waits for that run to end (Scheduling.tla).                     *)
(***************************************************************************)
EXTENDS Integers, FiniteSets

CONSTANTS
    Windows,    \* the windows 1..Windows that changes come in
    Changes,    \* how many changes come
    Loads,      \* how many loads the runs hand over, 1..Loads, each with a window of its own for a later poll
    Polls,      \* how many polls a run takes at most
    Children,   \* the children linked at first
    Late,       \* those that link meanwhile
    Freed       \* whether the node may be freed

VARIABLES
    version,    \* how many changes its parents have made
    changed,    \* the last change made in each window
    entries,    \* each window's entry: "none", "framed" while its change is on its way, or "ready" for a run
    run,        \* the run in flight: how far its poll is, its polls so far, whether it has released, the tokens of its
                \* records, and the windows its hand-over keeps open
    read,       \* the version the last run read
    runs,       \* how many runs have started
    count,      \* the first polls due
    waits,      \* the tokens of the records that wait for those alone
    loads,      \* the loads yet to end their first poll: number, run, what it read, stage, windows, children that wait
    linked,     \* the children linked by now
    owes,       \* how many releases each child waits for in each window
    tokens,     \* the tokens of each window
    given,      \* how many loads have been handed over
    freed

vars == <<version, changed, entries, run, read, runs, count, waits, loads, linked, owes, tokens, given, freed>>

All == 1..(Windows + Loads)
Every == Children \cup Late
None == [w \in All |-> 0]
NoRun == [stage |-> "none", polls |-> 0, released |-> TRUE, records |-> None, kept |-> {}]
One(ws) == [w \in All |-> IF w \in ws THEN 1 ELSE 0]
Plus(a, b) == [w \in All |-> a[w] + b[w]]
Minus(a, b) == [w \in All |-> a[w] - b[w]]
In(records) == {w \in All : records[w] > 0}

Init == /\ version = 0 /\ changed = None /\ entries = [w \in All |-> "none"] /\ run = NoRun /\ read = 0 /\ runs = 0
        /\ count = 0 /\ waits = None /\ loads = {} /\ linked = Children /\ owes = [c \in Every |-> None]
        /\ tokens = None /\ given = 0 /\ freed = FALSE

InFlight == run.stage # "none"
RunOwes == InFlight /\ ~run.released
Entries == {w \in All : entries[w] # "none"}
\* The windows in which the node owes its children a release.
Owing == Entries \cup (IF RunOwes THEN In(run.records) ELSE {}) \cup In(waits)
\* The children of `cs` wait for `n` releases more in each of `ws`.
Waiting(cs, ws, n) == [c \in Every |-> [w \in All |-> owes[c][w] + IF c \in cs /\ w \in ws THEN n ELSE 0]]

\* A change is made in a new window or one still open, whose wave reaches the node and its children before it arrives.
Open(w) == tokens[w] > 0 \/ \E c \in Every : owes[c][w] > 0
Change(w) ==
    /\ ~freed /\ version < Changes
    /\ Open(w) \/ (changed[w] = 0 /\ \A v \in 1..(w - 1) : changed[v] > 0)
    /\ version' = version + 1 /\ changed' = [changed EXCEPT ![w] = version + 1]
    /\ entries' = [entries EXCEPT ![w] = "framed"]
    /\ tokens' = [tokens EXCEPT ![w] = @ + IF w \in Entries THEN 0 ELSE 1]
    /\ owes' = IF w \in Owing THEN owes ELSE Waiting(linked, {w}, 1)
    /\ UNCHANGED <<run, read, runs, count, waits, loads, linked, given, freed>>

\* The change arrives: it waits for a run, unless the last one has read it. Then it joins what the node still owes, or
\* settles (decide, join_run, settle).
Arrives(w) ==
    /\ entries[w] = "framed"
    /\ IF changed[w] > read
       THEN entries' = [entries EXCEPT ![w] = "ready"] /\ UNCHANGED <<run, waits, owes, tokens>>
       ELSE /\ entries' = [entries EXCEPT ![w] = "none"]
            /\ IF count = 0 /\ ~RunOwes
               THEN /\ owes' = Waiting(linked, {w}, -1) /\ tokens' = [tokens EXCEPT ![w] = @ - 1]
                    /\ UNCHANGED <<run, waits>>
               ELSE /\ IF RunOwes /\ (count = 0 \/ run.records[w] > 0)
                       THEN run' = [run EXCEPT !.records[w] = @ + 1] /\ UNCHANGED waits
                       ELSE waits' = [waits EXCEPT ![w] = @ + 1] /\ UNCHANGED run
                    /\ UNCHANGED <<owes, tokens>>
    /\ UNCHANGED <<version, changed, read, runs, count, loads, linked, given, freed>>

\* A run takes the entries that are ready, and the records that wait for the first polls of the last one's loads
\* (start_run).
Start ==
    LET ready == {w \in All : entries[w] = "ready"} IN
    /\ ~InFlight /\ ready # {}
    /\ entries' = [w \in All |-> IF w \in ready THEN "none" ELSE entries[w]]
    /\ run' = [stage |-> "polling", polls |-> 0, released |-> FALSE, records |-> Plus(One(ready), waits), kept |-> {}]
    /\ waits' = None /\ read' = version /\ runs' = runs + 1
    /\ UNCHANGED <<version, changed, count, loads, linked, owes, tokens, given, freed>>

\* A poll of the run ends, and may hand over a load, first polled in the windows the run has yet to release, or else in a
\* new one. The hand-over counts as a first poll (windows_of_a_poll).
PollEnds ==
    /\ run.stage = "polling"
    /\ \/ run' = [run EXCEPT !.stage = "delivers"] /\ UNCHANGED <<loads, count, tokens, given>>
       \/ /\ given < Loads /\ given' = given + 1 /\ count' = count + 1
          /\ LET ws == IF run.released THEN {Windows + given + 1} ELSE In(run.records) IN
             /\ run' = [run EXCEPT !.stage = "hands", !.kept = ws] /\ tokens' = Plus(tokens, One(ws))
             /\ loads' = loads \cup {[id |-> given + 1, run |-> runs, read |-> read, stage |-> "handed", in |-> ws,
                                      children |-> {}]}
    /\ UNCHANGED <<version, changed, entries, read, runs, waits, linked, owes, freed>>
\* The node takes the load in: its children wait for it as well (wait_in).
TakenIn(l) ==
    /\ l.stage = "handed" /\ count' = count + 1 /\ run' = [run EXCEPT !.stage = "handed"]
    /\ loads' = (loads \ {l}) \cup {[l EXCEPT !.stage = "due", !.children = linked]}
    /\ owes' = Waiting(linked, l.in, 1) /\ tokens' = Plus(tokens, One(l.in))
    /\ UNCHANGED <<version, changed, entries, read, runs, waits, linked, given, freed>>

\* One first poll less is due. With the last, the records that waited are the run's if it has yet to release, and else
\* released; `rs` are tokens to close with them (first_poll_is_due_no_more).
OneLess(rs, r) ==
    /\ count' = count - 1
    /\ IF count > 1 \/ waits = None THEN run' = r /\ tokens' = Minus(tokens, rs) /\ UNCHANGED <<waits, owes>>
       ELSE /\ waits' = None
            /\ IF RunOwes THEN run' = [r EXCEPT !.records = Plus(@, waits)] /\ tokens' = Minus(tokens, rs) /\ UNCHANGED owes
               ELSE /\ run' = r /\ owes' = Waiting(linked, In(waits) \ Entries, -1)
                    /\ tokens' = Minus(Minus(tokens, waits), rs)
HandedOver ==
    /\ run.stage = "handed" /\ OneLess(None, [run EXCEPT !.stage = "delivers"])
    /\ UNCHANGED <<version, changed, entries, read, runs, loads, linked, given, freed>>

\* What the poll did is delivered: a run releases its windows after its first poll. Then it is suspended, or over.
Delivers ==
    /\ run.stage = "delivers"
    /\ LET rs == IF run.released THEN None ELSE run.records IN  \* folded into an open entry of the window (release_or_fold)
       /\ owes' = Waiting(linked, In(rs) \ Entries, -1)
       /\ tokens' = Minus(Minus(tokens, rs), One(run.kept))
    /\ run' \in {NoRun} \cup (IF run.polls + 1 < Polls
                              THEN {[run EXCEPT !.stage = "polling", !.polls = @ + 1, !.released = TRUE, !.records = None,
                                                !.kept = {}]} ELSE {})
    /\ UNCHANGED <<version, changed, entries, read, runs, count, waits, loads, linked, given, freed>>

\* The first poll of a load ends: the children that waited for it do so no more, and then it is due no more
\* (poll_has_ended).
Polled(l) ==
    /\ l.stage = "due" /\ loads' = (loads \ {l}) \cup {[l EXCEPT !.stage = "polled"]}
    /\ owes' = Waiting(l.children, l.in, -1)
    /\ UNCHANGED <<version, changed, entries, run, read, runs, count, waits, linked, tokens, given, freed>>
DueNoMore(l) ==
    /\ l.stage = "polled" /\ loads' = loads \ {l}
    /\ IF freed THEN tokens' = Minus(tokens, One(l.in)) /\ UNCHANGED <<run, count, waits, owes>>
       ELSE OneLess(One(l.in), run)
    /\ UNCHANGED <<version, changed, entries, read, runs, linked, given, freed>>

\* A child links: it waits in each window where the node owes its children a release (link_entries).
Links(c) ==
    /\ c \notin linked /\ ~freed /\ linked' = linked \cup {c}
    /\ owes' = Waiting({c}, Owing, 1)
    /\ UNCHANGED <<version, changed, entries, run, read, runs, count, waits, loads, tokens, given, freed>>

\* The node is freed, which nothing refers to any more: its open work closes (end_scheduling).
Frees ==
    /\ Freed /\ ~freed /\ freed' = TRUE /\ run.stage \in {"none", "polling"}
    /\ tokens' = Minus(Minus(Minus(tokens, One(Entries)), run.records), waits)
    /\ entries' = [w \in All |-> "none"] /\ run' = NoRun /\ waits' = None /\ count' = 0
    /\ UNCHANGED <<version, changed, read, runs, loads, linked, owes, given>>

Engine == \/ \E w \in 1..Windows : Arrives(w)
          \/ Start \/ PollEnds \/ HandedOver \/ Delivers \/ \E l \in loads : TakenIn(l) \/ Polled(l) \/ DueNoMore(l)
Next == Engine \/ Frees \/ (\E w \in 1..Windows : Change(w)) \/ \E c \in Late : Links(c)
Spec == Init /\ [][Next]_vars

\* Each child waits, in each window, for one release by the node if that owes one, and for one by each load it waited
\* for: so it is released there once, after all of them, whether it was linked before or meanwhile.
ReleasedOnce == \A c \in linked : \A w \in All :
    owes[c][w] = (IF w \in Owing THEN 1 ELSE 0) + Cardinality({l \in loads : l.stage = "due" /\ w \in l.in /\ c \in l.children})

\* Each window has the tokens of those that hold it, no fewer.
HeldOpen == \A w \in All : tokens[w] =
    (IF w \in Entries THEN 1 ELSE 0) + run.records[w] + waits[w] + (IF w \in run.kept THEN 1 ELSE 0)
    + Cardinality({l \in loads : l.stage # "handed" /\ w \in l.in})

\* `flush` returns: with nothing left to do, no window is open.
FlushReturns == (~ENABLED Engine) => \A w \in All : ~Open(w)

\* A change that a run read settles only once the first polls of the loads that run handed over have ended, so its
\* children run once for both. In a load's own windows, those linked as it was taken in wait for it.
TakenInWaits == [][\A w \in All : \A c \in linked : owes[c][w] > 0 /\ owes'[c][w] = 0 =>
    \A l \in loads : l.run = runs /\ l.stage \in {"handed", "due"} /\ l \in loads' /\ w \notin l.in => changed[w] > l.read]_vars

\* No behaviour changes the state for ever, so each ends at rest.
Acyclic == <>[][UNCHANGED vars]_vars
===========================================================================
