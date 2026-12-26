\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---------------------------- MODULE OutputLoads ----------------------------
(***************************************************************************)
(* One host-node whose outputs are nodes, each with a state, an error and  *)
(* a value of its own, and the values its body hands over to be awaited    *)
(* (loads), each in a task of its own: the host-node's runs and their      *)
(* supersession and protection (design spec 7.3 item 4), its body's emits, *)
(* the loads' landings and failures, writes, loads and disposals from      *)
(* outside, its parents' failures (9.2), and the readers of each output's  *)
(* value and state, released in propagation windows (7.2).                 *)
(*                                                                         *)
(* Each step is one lock section: the scheduling lock's, or the write      *)
(* lock's, which all outputs of a node share. A write's number is its      *)
(* value, so a value says which write stands.                              *)
(*                                                                         *)
(* A reader compares what it reads with what it last read, where the       *)
(* engine compares stamps, and a window is framed in the step that opens   *)
(* it: Scheduling.tla has the stamps, framing, the window tree and writer  *)
(* sets. AsyncBlock.tla has keyed refreshes. Also left out: reflow, the    *)
(* error beside the state, lifetimes and shutdown.                         *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Names,      \* the nodes the body feeds: 0, its own value, and its outputs
    Derived,    \* whether its parents rerun the body; a source node's block runs once
    Values,     \* the names it may emit a plain value for
    Awaited,    \* the names it may emit a load for
    Always,     \* the names every run emits before its body ends
    Reads,      \* what each reader reads: <<reader, name, "value">> or <<reader, name, "state">>
    Changes,    \* how many times a parent changes
    Writes,     \* how many writes, loads and disposals come from outside
    Emits,      \* how many emits a run makes at most
    Polls,      \* how many polls a body takes at most
    Equal,      \* whether a value may equal the one it would replace
    BodyPanics, LoadPanics, ParentFails,    \* what may fail
    Disposable, \* the names that may be disposed
    \* Choices the emit rules leave open.
    EqualWriteStands,       \* an equal write from outside is a write: it drops what the node awaits
    PanicDropsLoads,        \* a body's panic drops what each node it feeds awaits
    ProtectedUntil,         \* a replacement run is protected until its first "item", or until its "loads" have landed
    WaitingInputSettles,    \* input that waits for a protected run settles its window, and reruns in one of its own
    ParentsFailOutputs,     \* a parent's failure fails each output with the host-node
    UnfinishedReruns        \* a node whose last run was stopped reruns once its parents recover, though none changed

VARIABLES
    out,        \* each name: its value, phase, what it awaits, whether a run has yet to decide it, the state shown
    standing,   \* the rule, not the engine: what each name's latest write leaves it with
    loads,      \* the loads' tasks: number, name, the run that owns it or 0, whether it fails, its input, its stage
    host,       \* the run in flight
    entries,    \* windows whose change has reached the node and no run has taken
    handed,     \* what a superseded run left its successor: whether there is one, and the windows
    rerun,      \* whether a run is due in a window of its own
    parent,     \* how often the parents have changed, and whether they fail the node
    unfinished, \* whether the last run was stopped before all it emitted had landed
    stopped,    \* whether a write to a source node's own value has stopped its block
    writeLock,  \* 0, or the load that compares its value
    writer,     \* the names a write from outside changed and has yet to deliver
    owed,       \* windows the node has yet to release
    waiting,    \* <<window, reader>>: a reader framed in a window
    relay,      \* <<window, reader>>: a release on its way
    twice,      \* whether a window was released twice
    seen,       \* what each reader last read
    left        \* what may still come from outside

vars == <<out, standing, loads, host, entries, handed, rerun, parent, unfinished, stopped, writeLock, writer, owed,
          waiting, relay, twice, seen, left>>
dueV == <<entries, handed, rerun>>
windowV == <<owed, waiting, relay, twice>>

Readers == {r[1] : r \in Reads}
Reach(names) == {r[1] : r \in {q \in Reads : q[2] \in names}}
NoLoad == [t |-> 0, by |-> 0]
Idle == [id |-> 0, stage |-> "none", first |-> FALSE, cancelled |-> FALSE, protected |-> FALSE, item |-> FALSE,
         emitted |-> {}, emits |-> 0, polls |-> 0, input |-> 0, serves |-> {}, changed |-> {}]
NothingHanded == [on |-> FALSE, windows |-> {}]

Init ==
    /\ out = [n \in Names |-> [val |-> 0, phase |-> "ready", awaits |-> NoLoad, due |-> TRUE, shown |-> "pending",
                               input |-> 0]]
    /\ standing = [n \in Names |-> [val |-> 0, phase |-> "ready"]]
    /\ loads = {} /\ host = Idle
    /\ entries = {1} /\ handed = NothingHanded /\ rerun = FALSE
    /\ parent = [input |-> 1, failed |-> FALSE] /\ unfinished = FALSE /\ stopped = FALSE
    /\ writeLock = 0 /\ writer = {}
    /\ owed = {1} /\ waiting = {<<1, c>> : c \in Readers} /\ relay = {} /\ twice = FALSE
    /\ seen = [r \in Reads |-> IF r[3] = "value" THEN 0 ELSE "pending"]
    /\ left = [changes |-> Changes, writes |-> Writes]

\* What a read of a disposed node gives: no write's number.
Gone == 1000
\* The smallest number not in `used`: a write, a run or a window takes one that nothing refers to any more, so
\* histories that differ in their numbers alone are one.
Unused(used) == CHOOSE i \in 1..(Cardinality(used) + 1) : i \notin used /\ \A j \in 1..(i - 1) : j \in used
Number == Unused({host.id} \cup (UNION {{out[n].val, out[n].awaits.t, out[n].awaits.by, standing[n].val} : n \in Names})
                 \cup (UNION {{l.t, l.by} : l \in loads}) \cup {seen[r] : r \in {q \in Reads : q[3] = "value"}})
Window == Unused(owed \cup {x[1] : x \in waiting})

IsGhost(n) == out[n].phase = "ghost"
InFlight == host.stage # "none"

(* An output's state, given the run in flight. *)
\* What `x` awaits belongs to a run that has been superseded.
Dropped(x, r) == x.awaits.by # 0 /\ (r.id # x.awaits.by \/ r.cancelled)
\* A run has yet to decide `x`: the one under way, or a superseded one's successor.
Undecided(x, r) == x.due \/ Dropped(x, r)
State(x, r) == IF x.phase = "ghost" THEN "ghost"
               ELSE IF x.phase # "ready" THEN "failed"
               ELSE IF Undecided(x, r) \/ x.awaits.t # 0 THEN "pending" ELSE "ready"
\* A run's Pending passes, unseen, until a poll leaves the run suspended.
Passes(x, r) == x.phase = "ready" /\ Undecided(x, r) /\ (r.stage = "none" \/ r.cancelled \/ r.first)
\* What a release stabilizes.
Stabilized(o, r) == [n \in Names |-> [o[n] EXCEPT !.shown = IF Passes(o[n], r) THEN @ ELSE State(o[n], r)]]
\* `r` is in flight for what it emitted and has yet to land.
AwaitsLoads(o, r) == \E n \in Names : o[n].awaits.t # 0 /\ o[n].awaits.by = r.id

(* Propagation windows. *)
\* The node releases `es`: each reader framed there has its release on the way.
Release(es) == /\ owed' = owed \ es /\ twice' = (twice \/ ~(es \subseteq owed))
               /\ relay' = relay \cup {x \in waiting : x[1] \in es} /\ UNCHANGED waiting
\* `names` changed: their readers are framed in a new window, and released there.
Deliver(names) == LET framed == {<<Window, c>> : c \in Reach(names)} IN
    /\ waiting' = waiting \cup framed /\ relay' = relay \cup framed /\ UNCHANGED <<owed, twice>>

(* Supersession. *)
Superseded(r) == IF r.stage = "none" THEN r ELSE [r EXCEPT !.cancelled = TRUE]
\* A superseded run's loads are dropped: until its successor writes, each name keeps the value it has.
StandingAfter(r) == [n \in Names |-> IF Dropped(out[n], r) /\ ~Dropped(out[n], host)
                                     THEN [val |-> out[n].val, phase |-> "ready"] ELSE standing[n]]
\* A replacement run is protected no more once its first item is released, or all it awaits has landed: input that
\* waited for it supersedes it (protection_ends).
ProtectionEnds(o, r) ==
    LET ends == IF ProtectedUntil = "item" THEN r.item ELSE r.emitted # {} /\ ~AwaitsLoads(o, r) IN
    IF r.protected /\ ends THEN [r EXCEPT !.protected = FALSE, !.cancelled = @ \/ entries # {} \/ rerun] ELSE r

(* The host-node's parents. *)
\* A change is due at the node: it supersedes the run in flight, or waits for a protected one (decide).
ParentChanges ==
    /\ Derived /\ ~IsGhost(0) /\ left.changes > 0
    /\ left' = [left EXCEPT !.changes = @ - 1]
    /\ parent' = [input |-> parent.input + 1, failed |-> FALSE]
    /\ LET e == Window
           framed == {<<e, c>> : c \in Readers}
           waits == InFlight /\ host.protected /\ ~host.cancelled
       IN /\ waiting' = waiting \cup framed /\ UNCHANGED twice
          /\ IF waits /\ WaitingInputSettles
             THEN rerun' = TRUE /\ relay' = relay \cup framed /\ UNCHANGED <<entries, owed>>
             ELSE entries' = entries \cup {e} /\ owed' = owed \cup {e} /\ UNCHANGED <<rerun, relay>>
          /\ host' = IF waits THEN host ELSE Superseded(host)
    /\ standing' = StandingAfter(host')
    /\ UNCHANGED <<out, loads, handed, unfinished, stopped, writeLock, writer, seen>>

\* A parent fails the node, protected or not, which stops its run and settles the window (fail_by_parents).
ParentsFail ==
    /\ ParentFails /\ ~parent.failed /\ ~IsGhost(0) /\ left.changes > 0
    /\ left' = [left EXCEPT !.changes = @ - 1]
    /\ parent' = [parent EXCEPT !.failed = TRUE]
    /\ host' = Superseded(host) /\ standing' = StandingAfter(host')
    /\ LET fails == IF ParentsFailOutputs THEN Names ELSE {0} IN
       out' = Stabilized([n \in Names |-> IF n \in fails /\ out[n].phase = "ready"
                                          THEN [out[n] EXCEPT !.phase = "parents"] ELSE out[n]], host')
    /\ Deliver(Names)
    /\ UNCHANGED <<loads, dueV, unfinished, stopped, writeLock, writer, seen>>

\* It fails it no more, and has not changed: the node is restored without a run, unless one is due (Case BT).
ParentsRecover ==
    /\ parent.failed /\ ~IsGhost(0)
    /\ parent' = [parent EXCEPT !.failed = FALSE]
    /\ LET changed == host.input # parent.input \/ (UnfinishedReruns /\ unfinished)
           due == InFlight \/ entries # {} \/ handed.on \/ rerun \/ changed IN
       /\ rerun' = (rerun \/ (changed /\ ~InFlight))
       /\ out' = Stabilized([n \in Names |-> IF out[n].phase = "parents"
                                 THEN [out[n] EXCEPT !.phase = "ready", !.due = due, !.awaits = IF due THEN @ ELSE NoLoad]
                                 ELSE out[n]], host)
    /\ Deliver(Names)
    /\ UNCHANGED <<standing, loads, host, entries, handed, unfinished, stopped, writeLock, writer, seen, left>>

(* The run. *)
\* Takes over what is due (start_run). Every output is Pending until the run emits it or its body ends; what was
\* loaded into it from outside stays awaited.
Start ==
    /\ ~InFlight /\ ~IsGhost(0) /\ (entries # {} \/ handed.on \/ rerun)
    /\ entries' = {} /\ handed' = NothingHanded /\ rerun' = FALSE
    /\ IF parent.failed \/ stopped
       THEN Release(entries \cup handed.windows) /\ UNCHANGED <<out, standing, host, unfinished>>
       ELSE LET own == IF rerun THEN {Window} ELSE {} IN
            /\ unfinished' = FALSE
            /\ host' = [Idle EXCEPT !.id = Number, !.stage = "polling", !.first = TRUE, !.protected = handed.on,
                                    !.input = parent.input, !.serves = entries \cup handed.windows \cup own]
            /\ out' = [n \in Names |-> IF IsGhost(n) THEN out[n]
                           ELSE [out[n] EXCEPT !.due = TRUE, !.phase = "ready",
                                               !.awaits = IF @.by = 0 THEN @ ELSE NoLoad]]
            /\ standing' = [n \in Names |-> IF out[n].awaits.t # 0 /\ out[n].awaits.by = 0 THEN standing[n]
                                            ELSE [standing[n] EXCEPT !.phase = "ready"]]
            /\ owed' = owed \cup own
            /\ waiting' = waiting \cup {<<e, c>> : e \in own, c \in Readers} /\ UNCHANGED <<relay, twice>>
    /\ UNCHANGED <<loads, parent, stopped, writeLock, writer, seen, left>>

\* Within `Emits`, what is left of which suffices for what every run emits.
CanEmit(n) == /\ host.stage = "polling" /\ ~host.cancelled /\ writeLock = 0
              /\ host.emits + Cardinality(Always \ (host.emitted \cup {n})) < Emits
Emitted(n, value) == [host EXCEPT !.emits = @ + 1, !.emitted = @ \cup {n}, !.item = @ \/ value, !.changed = @ \cup {n}]

\* A write by the body: it lands at once, and drops what the name awaited, equal or not.
EmitValue(n) ==
    /\ CanEmit(n) /\ n \in Values /\ ~IsGhost(n)
    /\ host' = Emitted(n, TRUE)
    /\ \E v \in {Number} \cup (IF Equal THEN {out[n].val} ELSE {}) :
       /\ out' = [out EXCEPT ![n] = [@ EXCEPT !.val = v, !.phase = "ready", !.awaits = NoLoad, !.due = FALSE,
                                              !.input = host.input]]
       /\ standing' = [standing EXCEPT ![n] = [val |-> v, phase |-> "ready"]]
    /\ UNCHANGED <<loads, dueV, parent, unfinished, stopped, writeLock, writer, windowV, seen, left>>

\* A load `n` awaits from now on, for the run `by` or from outside: a write whose value lands later.
Load(n, by, o) ==
    \E fails \in {FALSE} \cup (IF LoadPanics THEN {TRUE} ELSE {}) :
       /\ loads' = loads \cup {[t |-> Number, n |-> n, by |-> by, fails |-> fails, input |-> host.input,
                                stage |-> "running"]}
       /\ out' = [o EXCEPT ![n] = [@ EXCEPT !.phase = "ready", !.awaits = [t |-> Number, by |-> by], !.due = FALSE]]

\* The rule: the latest write is the load's, whose value stands once it has landed.
LoadStands(st) == [st EXCEPT ![(CHOOSE l \in loads' \ loads : TRUE).n] =
    LET l == CHOOSE l \in loads' \ loads : TRUE IN
    IF l.fails THEN [val |-> out[l.n].val, phase |-> "failed"] ELSE [val |-> l.t, phase |-> "ready"]]

EmitLoad(n) ==
    /\ CanEmit(n) /\ n \in Awaited /\ ~IsGhost(n)
    /\ host' = Emitted(n, FALSE)
    /\ Load(n, host.id, out) /\ standing' = LoadStands(standing)
    /\ UNCHANGED <<dueV, parent, unfinished, stopped, writeLock, writer, windowV, seen, left>>

\* An emit to a disposed output is dropped, and the body goes on.
EmitToGhost(n) ==
    /\ CanEmit(n) /\ IsGhost(n) /\ host' = [host EXCEPT !.emits = @ + 1, !.emitted = @ \cup {n}]
    /\ UNCHANGED <<out, standing, loads, dueV, parent, unfinished, stopped, writeLock, writer, windowV, seen, left>>

\* A poll ends: the body is suspended, has ended or panicked, or finds its run superseded, which decides nothing. A
\* first poll releases the windows the run serves; a later one, or the first of a run whose windows an earlier one all
\* released, delivers what it changed in a window of its own (after_poll).
PollEnds ==
    /\ host.stage = "polling"
    /\ \E how \in IF host.cancelled THEN {"superseded"}
                  ELSE (IF host.polls + 1 < Polls THEN {"suspended"} ELSE {})
                       \cup (IF Always \subseteq host.emitted THEN {"ended"} ELSE {})
                       \cup (IF BodyPanics /\ writeLock = 0 THEN {"panicked"} ELSE {}) :
       LET live == {n \in Names : ~IsGhost(n)}
           o == CASE how = "ended" -> [n \in Names |-> [out[n] EXCEPT !.due = FALSE]]
                  [] how = "panicked" -> [n \in Names |-> IF n \notin live THEN out[n]
                         ELSE [out[n] EXCEPT !.due = FALSE, !.phase = "failed", !.awaits = IF PanicDropsLoads THEN NoLoad ELSE @]]
                  [] OTHER -> out
           r == [host EXCEPT !.stage = IF how = "suspended" THEN "suspended" ELSE "ended", !.polls = @ + 1,
                             !.first = @ /\ how = "superseded", !.changed = {},
                             !.serves = IF how = "superseded" THEN @ ELSE {}]
           after == Stabilized(o, r)
           moved == host.changed \cup {n \in Names : after[n].shown # out[n].shown}
       IN /\ out' = after
          /\ IF host.first /\ how = "superseded" THEN UNCHANGED windowV
             ELSE IF host.first /\ host.serves # {} THEN Release(host.serves) ELSE Deliver(moved)
          /\ host' = IF how = "superseded" THEN r ELSE ProtectionEnds(after, r)
          /\ standing' = IF how = "panicked"
                         THEN [n \in Names |-> IF n \in live THEN [val |-> out[n].val, phase |-> "failed"] ELSE standing[n]]
                         ELSE [n \in Names |-> IF Dropped(after[n], host') /\ ~Dropped(out[n], host)
                                               THEN [val |-> out[n].val, phase |-> "ready"] ELSE standing[n]]
    /\ UNCHANGED <<loads, dueV, parent, unfinished, stopped, writeLock, writer, seen, left>>

Resume ==
    /\ host.stage = "suspended" /\ ~host.cancelled /\ host' = [host EXCEPT !.stage = "polling"]
    /\ UNCHANGED <<out, standing, loads, dueV, parent, unfinished, stopped, writeLock, writer, windowV, seen, left>>

\* A superseded run hands its windows to its successor, or closes them if a write stopped it. Any other ends once its
\* body has ended and its loads have landed or been dropped (finalize).
RunEnds ==
    /\ \/ host.cancelled /\ host.stage \in {"suspended", "ended"}
       \/ ~host.cancelled /\ host.stage = "ended" /\ ~AwaitsLoads(out, host)
    /\ host' = [Idle EXCEPT !.id = IF host.cancelled THEN host.id ELSE 0, !.cancelled = host.cancelled,
                             !.input = IF ParentFails THEN host.input ELSE 0]
    /\ unfinished' = (ParentFails /\ host.cancelled)
    /\ IF host.cancelled /\ ~stopped
       THEN handed' = [on |-> TRUE, windows |-> host.serves] /\ UNCHANGED windowV
       ELSE Release(host.serves) /\ UNCHANGED handed
    /\ UNCHANGED <<out, standing, loads, entries, rerun, parent, stopped, writeLock, writer, seen, left>>

(* A load's task. *)
\* `l` is what its name awaits, and its run has not been superseded.
IsCurrent(l) == out[l.n].awaits.t = l.t /\ ~Dropped(out[l.n], host)

\* It has its value, or has panicked, and takes the write lock, under which `equals` runs.
LoadResolves(l) ==
    /\ l.stage = "running" /\ IsCurrent(l) /\ writeLock = 0
    /\ writeLock' = l.t /\ loads' = (loads \ {l}) \cup {[l EXCEPT !.stage = "compared"]}
    /\ UNCHANGED <<out, standing, host, dueV, parent, unfinished, stopped, writer, windowV, seen, left>>

\* Those a later write, a superseded run or a disposal has dropped. They can do nothing more, so they go first.
Dead == {l \in loads : l.stage = "running" /\ ~IsCurrent(l)}
DeadGo ==
    /\ Dead # {} /\ loads' = loads \ Dead
    /\ UNCHANGED <<out, standing, host, dueV, parent, unfinished, stopped, writeLock, writer, windowV, seen, left>>

\* It lands, or fails its name alone, if it is still current: its run may have been superseded while it compared.
LoadLands(l) ==
    /\ l.stage = "compared" /\ writeLock' = 0
    /\ IF IsCurrent(l)
       THEN /\ loads' = (loads \ {l}) \cup {[l EXCEPT !.stage = "landed"]}
            /\ \E v \in IF l.fails THEN {out[l.n].val} ELSE {l.t} \cup (IF Equal THEN {out[l.n].val} ELSE {}) :
               /\ out' = [out EXCEPT ![l.n] = [@ EXCEPT !.val = v, !.awaits = NoLoad, !.due = FALSE,
                                                        !.phase = IF l.fails THEN "failed" ELSE "ready",
                                                        !.input = IF l.fails THEN @ ELSE l.input]]
               /\ standing' = [standing EXCEPT ![l.n].val = IF @ = l.t THEN v ELSE @]
       ELSE loads' = loads \ {l} /\ UNCHANGED <<out, standing>>
    /\ UNCHANGED <<host, dueV, parent, unfinished, stopped, writer, windowV, seen, left>>

\* It delivers in a window of its own, after which its run may be protected no more.
LoadDelivers(l) ==
    /\ l.stage = "landed" /\ loads' = loads \ {l}
    /\ out' = Stabilized(out, host) /\ Deliver({l.n})
    /\ host' = IF l.by # 0 /\ l.by = host.id /\ InFlight /\ ~host.cancelled
               THEN ProtectionEnds(out, [host EXCEPT !.item = TRUE]) ELSE host
    /\ standing' = StandingAfter(host')
    /\ UNCHANGED <<dueV, parent, unfinished, stopped, writeLock, writer, seen, left>>

(* Writes, loads and disposals from outside. *)
Comes == /\ writer = {} /\ left.writes > 0 /\ left' = [left EXCEPT !.writes = @ - 1] /\ writeLock = 0

\* What the write to `n` stops: the block and every load it emitted, if `n` is a source node's own value. Each output
\* the block has yet to decide keeps the value it has.
Stopping(n) == n = 0 /\ ~stopped
AfterStop(n) == IF ~Stopping(n) THEN out
                ELSE [m \in Names |-> [out[m] EXCEPT !.due = FALSE, !.awaits = IF @.by = 0 THEN @ ELSE NoLoad]]
StandingStop(n) == IF ~Stopping(n) THEN standing
                   ELSE [m \in Names |-> IF out[m].awaits.by # 0 THEN [val |-> out[m].val, phase |-> "ready"] ELSE standing[m]]
Stops(n) == /\ stopped' = (stopped \/ n = 0) /\ host' = IF n = 0 THEN Superseded(host) ELSE host
            /\ writer' = IF Stopping(n) THEN Names ELSE {n}

Write(n) ==
    /\ ~Derived /\ Comes /\ ~IsGhost(n)
    /\ \E v \in {Number} \cup (IF Equal THEN {out[n].val} ELSE {}) :
       /\ standing' = [StandingStop(n) EXCEPT ![n] = [val |-> v, phase |-> "ready"]]
       /\ IF v = out[n].val /\ ~EqualWriteStands
          THEN UNCHANGED <<out, host, stopped, writer>>
          ELSE /\ out' = [AfterStop(n) EXCEPT ![n] = [@ EXCEPT !.val = v, !.phase = "ready", !.awaits = NoLoad, !.due = FALSE]]
               /\ Stops(n)
    /\ UNCHANGED <<loads, dueV, parent, unfinished, writeLock, windowV, seen>>

\* `a.load(f)`: a write at the call.
LoadFromOutside(n) ==
    /\ ~Derived /\ Comes /\ ~IsGhost(n)
    /\ Load(n, 0, AfterStop(n)) /\ standing' = LoadStands(StandingStop(n)) /\ Stops(n)
    /\ UNCHANGED <<dueV, parent, unfinished, writeLock, windowV, seen>>

\* Disposing an output ends it alone, disposing the host-node each: its run and its windows are closed (retire).
Dispose(n) ==
    /\ n \in Disposable /\ Comes /\ ~IsGhost(n)
    /\ LET gone == IF n = 0 THEN Names ELSE {n} IN
       /\ out' = [m \in Names |-> IF m \in gone THEN [out[m] EXCEPT !.phase = "ghost", !.awaits = NoLoad, !.due = FALSE]
                                  ELSE out[m]]
       /\ writer' = gone
    /\ IF n = 0
       THEN /\ host' = [Idle EXCEPT !.id = host.id, !.cancelled = TRUE] /\ Release(owed)
            /\ entries' = {} /\ handed' = NothingHanded /\ rerun' = FALSE
       ELSE UNCHANGED <<host, dueV, windowV>>
    /\ UNCHANGED <<standing, loads, parent, unfinished, stopped, writeLock, seen>>

WriteDelivers ==
    /\ writer # {} /\ writer' = {} /\ out' = Stabilized(out, host) /\ Deliver(writer)
    /\ UNCHANGED <<standing, loads, host, dueV, parent, unfinished, stopped, writeLock, seen, left>>

(* A reader is released, and runs if what it reads is no longer what it last read. *)
Reading(r) == IF r[3] = "state" THEN out[r[2]].shown ELSE IF IsGhost(r[2]) THEN Gone ELSE out[r[2]].val
ReaderReleased(x) ==
    /\ x \in relay /\ relay' = relay \ {x} /\ waiting' = waiting \ {x}
    /\ seen' = [r \in Reads |-> IF r[1] = x[2] THEN Reading(r) ELSE seen[r]]
    /\ UNCHANGED <<out, standing, loads, host, dueV, parent, unfinished, stopped, writeLock, writer, owed, twice, left>>

\* What lithia does without waiting for anything that is awaited.
WithoutAwaiting ==
    \/ Start \/ PollEnds \/ RunEnds \/ WriteDelivers
    \/ \E n \in Names : EmitValue(n) \/ EmitLoad(n) \/ EmitToGhost(n)
    \/ \E l \in loads : LoadLands(l) \/ LoadDelivers(l)
    \/ \E x \in relay : ReaderReleased(x)
Engine == WithoutAwaiting \/ Resume \/ \E l \in loads : LoadResolves(l)
Outside ==
    \/ ParentChanges \/ ParentsFail \/ ParentsRecover
    \/ \E n \in Names : Write(n) \/ LoadFromOutside(n) \/ Dispose(n)

Next == DeadGo \/ Engine \/ Outside
DeadGoFirst == Dead # {} => DeadGo  \* an action constraint of every model
Spec == Init /\ [][Next]_vars

(* Safety. *)
Settled(n) == ~IsGhost(n) /\ out[n].phase # "parents"

\* Nothing is left to do: every run and load has ended, every window is closed, and each node has the value and the
\* state its latest write leaves it with.
AtRest == Dead = {} /\ (~ENABLED Engine) =>
    /\ ~InFlight /\ loads = {} /\ owed = {} /\ waiting = {}
    /\ \A n \in Names : Settled(n) => out[n].val = standing[n].val /\ State(out[n], host) = standing[n].phase

\* What lands is the latest write, and what fails a node is its latest write or its body's panic.
LatestStands == [][\A n \in Names : /\ out'[n].val # out[n].val => out'[n].val = standing'[n].val
                                    /\ out'[n].phase = "failed" /\ out[n].phase # "failed" => standing'[n].phase = "failed"]_vars

\* What a body emits in every run is of one run at rest, the last, but for an output that failed (spec 8).
OfOneRun == Dead = {} /\ (~ENABLED Engine) /\ Derived /\ ~parent.failed =>
    \A n \in Always : Settled(n) /\ out[n].phase = "ready" => out[n].input = parent.input

\* A write, a load that lands or fails and a disposal change their own node alone, and no write to an output stops the
\* block; the exception is a write to the host-node's own value, or its disposal.
Touched(n) == LET x == out[n]  y == out'[n] IN x.val # y.val \/ x.phase # y.phase \/ x.awaits # y.awaits \/ x.due # y.due
ItsOwn == [][/\ (writer = {} /\ writer' # {} /\ 0 \notin writer') => host' = host /\ \A n \in Names : Touched(n) => n \in writer'
             /\ \A l \in loads : l.stage = "compared" /\ l \notin loads' => \A n \in Names : Touched(n) => n = l.n]_vars

\* A write to a source node's own value stops its block and all the block awaits.
BlockStops == stopped => (InFlight => host.cancelled) /\ \A n \in Names : out[n].awaits.by = 0 /\ ~out[n].due

\* What was on its way to a disposed output is dropped.
DisposedStays == [][\A n \in Names : IsGhost(n) => out'[n].phase = "ghost"]_vars

\* A Pending node has something under way for it: its load, or a run.
PendingHasCause == \A n \in Names : State(out[n], host) = "pending" =>
    \/ \E l \in loads : l.n = n /\ IsCurrent(l)
    \/ host.stage \in {"polling", "suspended"} \/ (InFlight /\ host.cancelled)
    \/ entries # {} \/ handed.on \/ rerun

(* Windows. *)
\* `flush` returns while loads and suspended bodies are awaited: they hold no window open.
FlushReturns == Dead = {} /\ (~ENABLED WithoutAwaiting) => owed = {} /\ waiting = {}

\* No release is lost: with every window closed, each reader has read what stands, but for what is yet to be delivered.
Undelivered == writer \cup {l.n : l \in {k \in loads : k.stage = "landed"}} \cup host.changed
ReadersCurrent == owed = {} /\ waiting = {} =>
    \A r \in Reads : r[2] \notin Undelivered =>
        /\ seen[r] = Reading(r)
        /\ r[3] = "state" => Passes(out[r[2]], host) \/ out[r[2]].shown = State(out[r[2]], host)

ReleasedOnce == ~twice

\* No behaviour changes the state for ever, so each ends at rest.
Acyclic == <>[][UNCHANGED vars]_vars
===========================================================================
