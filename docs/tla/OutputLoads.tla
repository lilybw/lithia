\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---------------------------- MODULE OutputLoads ----------------------------
(***************************************************************************)
(* One host-node whose outputs are nodes, each with a state, an error and  *)
(* a value of its own, and the values its body hands over to be awaited    *)
(* (loads): the host-node's runs and their supersession (design spec 7.3   *)
(* item 4), its body's emits, the loads' first steps, tasks, landings and  *)
(* failures, writes, loads, refreshes and                                  *)
(* disposals from outside, its parents' failures (9.2), and the readers of *)
(* each output's value and state, released in propagation windows (7.2).   *)
(*                                                                         *)
(* An output is an independent node (9.2). The body writes it, and a       *)
(* failure of the host-node reaches it only by its `resilience`: the run,  *)
(* its panic, its end and its Pending are the host-node's own. It is       *)
(* Pending until its first value, which is compared with what it held as   *)
(* any other is, and while it awaits a load.                               *)
(*                                                                         *)
(* A failure is a state, and ends nothing: the run and the loads go on. A  *)
(* node's own lasts until its next write. One it inherits, the host-node   *)
(* from its parents and such an output from the host-node, lasts as long   *)
(* as they fail it, whatever is written meanwhile; the node then shows     *)
(* what it does by itself.                                                 *)
(*                                                                         *)
(* A load is a run of its output: it goes on however the body's run that   *)
(* emitted it ends, fails or is replaced, until a later write to that      *)
(* output drops it. The host-node's own is its body's: a keyed refresh and *)
(* the end of a later run that gave it nothing drop it as well.            *)
(* One that took the place of an earlier run's is protected: a later run's *)
(* load waits beside it.                                                   *)
(*                                                                         *)
(* A poll takes the first step of each load it hands over itself: once the *)
(* body's poll is over and before anything of it is delivered, one load    *)
(* after another, those that a load's own code then hands over with them.  *)
(* A value there by then is written as an emit is, and delivered with the  *)
(* poll's other changes; any other load goes on in a task of its own.      *)
(*                                                                         *)
(* Each step is one lock section: the scheduling lock's, or the write      *)
(* lock's, which all outputs of a node share. A write's number is its      *)
(* value, so a value says which write stands.                              *)
(*                                                                         *)
(* A reader compares what it reads with what it last read, where the       *)
(* engine compares stamps, a window is framed in the step that opens it,   *)
(* and a change reaches the node as it is made: Scheduling.tla has the     *)
(* stamps, framing, the window tree and writer sets. Also left out:        *)
(* reflow, the error beside the state, lifetimes and shutdown.             *)
(***************************************************************************)
EXTENDS Integers, FiniteSets, Sequences

CONSTANTS
    Names,      \* the nodes the body feeds: 0, its own value, and its outputs
    Derived,    \* whether its parents rerun the body; a source node's block runs once
    HandsOver,  \* whether the body is a block that emits nothing, whose own value is a load that its start hands over
    Values,     \* the names it may emit a plain value for
    Awaited,    \* the names it may emit a load for
    Always,     \* the names every run emits before its body ends
    Reads,      \* what each reader reads: <<reader, name, "value">> or <<reader, name, "state">>
    Changes,    \* how many times a parent changes
    Writes,     \* how many writes, loads, refreshes and disposals come from outside
    Emits,      \* how many emits a run makes at most
    LoadEmits,  \* how many emits the code of a load the body emitted makes at most
    Unstarted,  \* the outputs that a block which ran as the node was made handed loads over for: its run starts them
    Elsewhere,  \* the names that the code of the others' loads may emit to; that of their own emits nothing
    Polls,      \* how many polls a body takes at most
    Equal,      \* whether a value may equal the one it would replace
    Keyed,      \* whether a keyed refresh may give a source node another block
    BodyPanics, LoadPanics, ParentFails,    \* what may fail
    ParentsEnd, \* whether the parent that changes may be disposed of, and then the other one, while it fails the node
    Disposable, \* the names that may be disposed
    FailWithHost,   \* the outputs with `resilience: NONE`, which fail as the host-node does; the others withstand it
    GhostFails      \* whether a disposed host-node counts as failed (`disposed: FAIL`), or not (`MASK`, `PEND`)

VARIABLES
    out,        \* each name: its value and the run's input behind it, whether anything has given it one, the phase it has
                \* by itself, whether its parents or its host-node fail it, whether its Pending may be stabilized, the
                \* state shown, and what it awaits: the loads under way, whose they are, whether they are protected, and
                \* the load that waits beside them
    standing,   \* the rule, not the engine: what each name's latest write leaves it with by itself
    loads,      \* the loads: number, name, stage, whether it panics, its run's input, the poll it is polled in, how many
                \* emits its code has left, and what the poll under way in its own task changed and has yet to deliver
    host,       \* the run in flight
    entries,    \* windows whose change has reached the node and no run has taken
    handed,     \* what a superseded run left its successor: whether there is one, and the windows
    rerun,      \* whether a run is due in a window of its own
    parent,     \* how often the parents have changed, whether they fail the node, whether they do for good, and the last
                \* item of the one that changes: its value while it is "living", then "kept" for the node, or "gone"
    stopped,    \* whether a write to a source node's own value has stopped its block
    refresh,    \* how far a keyed refresh has come
    writeLock,  \* 0, or the load that compares its value
    writer,     \* what a write from outside changed and has yet to deliver: <<name, "value" or "state">>
    owed,       \* windows the node has yet to release
    waiting,    \* <<window, reader>>: a reader framed in a window
    twice,      \* whether a window was released twice
    seen,       \* what each reader last read
    left,       \* what may still come from outside
    brings      \* the rule, not the engine: <<window, input>>, the change each open window came with, if not with a failure

vars == <<out, standing, loads, host, entries, handed, rerun, parent, stopped, refresh, writeLock, writer,
          owed, waiting, twice, seen, left, brings>>
dueV == <<entries, handed, rerun>>
windowV == <<owed, waiting, twice>>
blockV == <<stopped, refresh>>

Readers == {r[1] : r \in Reads}
\* What a reader may read of `names`, and who reads any of `parts`.
Parts(names) == names \X {"value", "state"}
Reach(parts) == {r[1] : r \in {q \in Reads : <<q[2], q[3]>> \in parts}}
NoneWaits == [t |-> 0, by |-> "none"]
NoLoads == [under |-> <<>>, by |-> "none", protected |-> FALSE, waits |-> NoneWaits]
Idle == [stage |-> "none", first |-> FALSE, cancelled |-> FALSE, protected |-> FALSE, emitted |-> {},
         emits |-> 0, polls |-> 0, input |-> 0, serves |-> {}, changed |-> {}]
NothingHanded == [on |-> FALSE, windows |-> {}]

\* The smallest number not in `used`: a write or a window takes one that nothing refers to any more, so histories that
\* differ in their numbers alone are one.
Unused(used) == CHOOSE i \in 1..(Cardinality(used) + 1) : i \notin used /\ \A j \in 1..(i - 1) : j \in used
Held(x) == {x.held.under[i] : i \in DOMAIN x.held.under}
Number == Unused((UNION {{out[n].val, out[n].held.waits.t, standing[n].val} \cup Held(out[n]) : n \in Names})
                 \cup {l.t : l \in loads} \cup {seen[r] : r \in {q \in Reads : q[3] = "value"}})
Window == Unused(owed \cup {x[1] : x \in waiting})

IsGhost(n) == out[n].phase = "ghost"
InFlight == host.stage # "none"
InAPoll == {"polling", "returned", "panicked"}

\* The polls a load may be polled in: the body's run's, that of a call from outside, and a load's task's, by its number.
TheRun == 0
TheCall == -1

(* What a node awaits. A load is the "run"'s that is in flight or was last, an "earlier" run's, or from "outside". *)
Awaits(x) == x.held.under # <<>>
LatestBy(x) == IF x.held.waits.t # 0 THEN x.held.waits.by ELSE x.held.by
OfTheBody(x) == Awaits(x) /\ LatestBy(x) # "outside"
\* Load `t` takes its place: beside the protected one of an earlier run, or in that of all there are, protected if they
\* were an earlier run's, or as what it stands in for (AwaitedLoads::place).
Placed(h, t, by) ==
    LET ofARerun == h.under # <<>> /\ h.by = "earlier" /\ by = "run" IN
    IF ofARerun /\ h.protected THEN [h EXCEPT !.waits = [t |-> t, by |-> by]]
    ELSE [under |-> <<t>>, by |-> by, waits |-> NoneWaits,
          protected |-> ofARerun \/ (h.under # <<>> /\ h.protected /\ h.by = by)]
\* The place of load `t` among those under way.
PlaceOf(h, t) == CHOOSE i \in DOMAIN h.under : h.under[i] = t
\* The code of load `by` hands `t` over: it takes the place of what that code handed over before (place_beside).
Beside(h, by, t) == [h EXCEPT !.under = Append(SubSeq(@, 1, PlaceOf(h, by)), t)]
\* Load `t` gave its "last" value, gave an "item", or ended with "nothing" more. A value drops what the load's
\* code handed over before it, and ends the protection; what waits then takes the place of all. One that fails gives no
\* value, and what its code handed over goes on, as what a body did (gave).
Gave(h, t, how) ==
    LET at == PlaceOf(h, t)
        under == CASE how = "last" -> SubSeq(h.under, 1, at - 1)
                   [] how = "item" -> SubSeq(h.under, 1, at)
                   [] OTHER -> SubSeq(h.under, 1, at - 1) \o SubSeq(h.under, at + 1, Len(h.under))
        protected == h.protected /\ how = "nothing"
    IN IF (~protected \/ under = <<>>) /\ h.waits.t # 0
       THEN [under |-> <<h.waits.t>>, by |-> h.waits.by, protected |-> FALSE, waits |-> NoneWaits]
       ELSE IF under = <<>> THEN NoLoads ELSE [h EXCEPT !.under = under, !.protected = protected]
\* A later write is to come: the load that waited, or one its code handed over; for the host-node's own value, what a run
\* after the load's own gives (load_gave).
WaitsOn(n, h, after, how) == \/ h.waits.t # 0
                             \/ after.under # <<>> /\ how = "nothing"
                             \/ n = 0 /\ h.by = "earlier"

\* A load for `n` of a run with `input`, numbered `t`, which poll `in` hands over.
ANewLoad(t, n, in, input, emits, fails) ==
    [t |-> t, n |-> n, stage |-> "handed", fails |-> fails, input |-> input, in |-> in, emits |-> emits, changed |-> {}]

Init ==
    \* The loads of a block that ran as the node was made are numbered as their outputs are.
    /\ out = [n \in Names |-> [val |-> 0, input |-> 0, given |-> n = 0, phase |-> "pending", inherits |-> FALSE,
                               showable |-> FALSE, shown |-> "pending", held |-> IF n \in Unstarted THEN Placed(NoLoads, n, "run")
                                                             ELSE NoLoads]]
    /\ standing = [n \in Names |-> IF n \in Unstarted THEN [val |-> n, phase |-> "ready"]
                                    ELSE [val |-> 0, phase |-> IF n = 0 THEN "ready" ELSE "pending"]]
    /\ loads = {[ANewLoad(n, n, TheRun, 1, 0, FALSE) EXCEPT !.stage = "unstarted"] : n \in Unstarted} /\ host = Idle
    /\ entries = {1} /\ handed = NothingHanded /\ rerun = FALSE
    /\ parent = [input |-> 1, failed |-> FALSE, forGood |-> FALSE, item |-> "living"]
    /\ stopped = FALSE /\ refresh = "none"
    /\ writeLock = 0 /\ writer = {}
    /\ owed = {1} /\ waiting = {<<1, c>> : c \in Readers} /\ twice = FALSE
    /\ seen = [r \in Reads |-> IF r[3] = "value" THEN 0 ELSE "pending"]
    /\ left = [changes |-> Changes, writes |-> Writes]
    /\ brings = {<<1, 1>>}

UnderWay(l) == l.t \in Held(out[l.n])
IsCurrent(l) == UnderWay(l) \/ out[l.n].held.waits.t = l.t
\* Whether its first step is yet to end.
StepsFirst(l) == l.in # l.t /\ l.stage # "stepped"
\* No load under way has taken its first step: until one has, none says that its node is Pending. One that takes it in a
\* poll of a load of the same node, which it waited for or whose code handed it over, follows one that had.
FirstStepIsDue(x, ls) == Awaits(x) /\ \A l \in ls : l.t \in Held(x) => StepsFirst(l) /\ \A k \in ls : <<k.t, k.n>> # <<l.in, l.n>>

(* What a node shows. *)
In(x, phase) == [x EXCEPT !.phase = phase, !.showable = @ /\ phase = "pending"]
\* Its Pending may be stabilized from now on (show_pending).
Showing(x, ls) == [x EXCEPT !.showable = @ \/ (x.phase = "pending" /\ ~FirstStepIsDue(x, ls))]
\* It awaits what `held` says from now on, and shows no Pending it does not show yet until the first step of that has
\* ended, not even one that a failure hid (await_load).
Awaiting(x, held) == [In(x, "pending") EXCEPT !.held = held, !.showable = FALSE]
State(x) == IF x.inherits THEN "failed" ELSE x.phase
\* A Pending that may yet pass unseen.
Passes(x) == State(x) = "pending" /\ ~x.showable
\* What a stabilization shows.
Stabilized(o) == [n \in Names |-> [o[n] EXCEPT !.shown = IF Passes(o[n]) THEN @ ELSE State(o[n])]]

\* What a write of `v`, or its emit, makes of a node: equal to the value there or not, it is the latest write, ends as
\* Ready by itself and drops what the node awaits.
Written(x, v) == [In(x, "ready") EXCEPT !.val = v, !.given = TRUE, !.held = NoLoads]
\* The value there, which a write may give once more: a first one what an output holds from `init` or its default.
Same(n) == IF Equal THEN {out[n].val} ELSE {}
\* What a write of `v` to `n` changes. An equal one propagates to nobody, but for the readers of the state where it ends
\* a wait or a failure.
Changed(n, v) == IF v # out[n].val THEN Parts({n}) ELSE IF out[n].phase # "ready" THEN {<<n, "state">>} ELSE {}

(* Propagation windows. *)
Framed(w, parts) == {<<w, c>> : c \in Reach(parts)}
\* The node releases `es`.
Release(es) == owed' = owed \ es /\ twice' = (twice \/ ~(es \subseteq owed)) /\ UNCHANGED waiting
\* `parts` changed: their readers are framed in a new window, and released there.
Deliver(parts) == waiting' = waiting \cup Framed(Window, parts) /\ UNCHANGED <<owed, twice>>

(* A failure of the host-node, by its body's panic, its own load, its parents or its disposal, fails the outputs that *)
(* do not withstand it, as long as it lasts. It is no parent of theirs: nothing else of it reaches them (9.2).        *)
Falls(n) == n \in FailWithHost /\ ~IsGhost(n)
Inherited(o, fails) == [n \in Names |-> IF Falls(n) THEN [o[n] EXCEPT !.inherits = fails] ELSE o[n]]
\* The nodes that what happens to `n` alone may change.
With(n) == {n} \cup IF n = 0 THEN FailWithHost ELSE {}
\* A step has given `n` something, or failed it, and left the nodes as `o`: where that is the host-node's own value, the
\* outputs follow by what it leaves the host-node as, which is still Pending where a later write is to come
\* (outputs_follow_the_host).
Followed(n, o) == IF n # 0 THEN o ELSE Inherited(o, State(o[0]) = "failed")

(* The host-node's parents. *)
Superseded(r) == IF r.stage = "none" THEN r ELSE [r EXCEPT !.cancelled = TRUE]

\* The parents fail the node no more, and it is due a run, which ends that failure as it begins; while one in flight goes on
\* until then, the node shows what it does by itself (decide).
FailsNoMore == IF InFlight THEN Followed(0, [out EXCEPT ![0].inherits = FALSE]) ELSE out
\* The node is due a run in a new window: it supersedes the run in flight, whose loads go on, or waits for a protected one,
\* holding no window open once that has released (decide, settle_waiting_input).
Due ==
    /\ waiting' = waiting \cup Framed(Window, Parts(Names)) /\ UNCHANGED twice
    /\ LET waits == InFlight /\ host.protected /\ ~host.cancelled IN
       /\ out' = IF waits /\ ~host.first THEN Stabilized(FailsNoMore) ELSE FailsNoMore
       /\ IF waits /\ ~host.first
          THEN rerun' = TRUE /\ UNCHANGED <<entries, owed>>
          ELSE entries' = entries \cup {Window} /\ owed' = owed \cup {Window} /\ UNCHANGED rerun
       /\ host' = IF waits THEN host ELSE Superseded(host)
\* The parents' step leaves the nodes as `o`, and reruns nothing. Its window waits with those that the run in flight or its
\* successor has yet to release, or else settles at once (join_run, settle).
Settles(o) ==
    LET joins == IF InFlight /\ host.serves # {} THEN "run" ELSE IF handed.windows # {} THEN "successor" ELSE "nothing"
    IN /\ host' = IF joins = "run" THEN [host EXCEPT !.serves = @ \cup {Window}] ELSE host
       /\ handed' = IF joins = "successor" THEN [handed EXCEPT !.windows = @ \cup {Window}] ELSE handed
       /\ out' = IF joins = "nothing" THEN Stabilized(o) ELSE o
       /\ owed' = IF joins = "nothing" THEN owed ELSE owed \cup {Window}
       /\ waiting' = waiting \cup Framed(Window, Parts(Names)) /\ UNCHANGED twice

ParentChanges ==
    /\ Derived /\ ~IsGhost(0) /\ left.changes > 0 /\ parent.item = "living"
    /\ left' = [left EXCEPT !.changes = @ - 1]
    /\ parent' = [parent EXCEPT !.input = @ + 1, !.failed = FALSE]
    /\ Due
    /\ UNCHANGED <<standing, loads, handed, blockV, writeLock, writer, seen>>

\* A parent fails the node, and with it the outputs that do not withstand that. The run in flight goes on, as what it read
\* had not failed, and so does every load (fail_by_parents).
ParentsFail ==
    /\ ParentFails /\ ~parent.failed /\ ~IsGhost(0) /\ left.changes > 0
    /\ left' = [left EXCEPT !.changes = @ - 1]
    /\ parent' = [parent EXCEPT !.failed = TRUE]
    /\ Settles(Inherited([out EXCEPT ![0].inherits = TRUE], TRUE))
    /\ UNCHANGED <<standing, loads, entries, rerun, blockV, writeLock, writer, seen>>

\* Whether the node has yet to run on its parents' last change, or failed by itself, with nothing under way to mend that
\* (last_run_stands).
FailedByItself == out[0].phase = "failed" \/ \E n \in FailWithHost : out[n].phase = "failed"
OwesARun == host.input # parent.input \/ (~InFlight /\ FailedByItself)
\* It fails it no more, and has not changed: each node shows what it does by itself, without a run, unless the node owes
\* one (decide). One whose other parent's last item is gone is failed by that from then on.
ParentsRecover ==
    /\ parent.failed /\ ~parent.forGood /\ parent.item # "gone" /\ ~IsGhost(0)
    /\ parent' = [parent EXCEPT !.failed = FALSE]
    /\ IF OwesARun THEN Due /\ UNCHANGED handed
       ELSE Settles(Followed(0, [out EXCEPT ![0].inherits = FALSE])) /\ UNCHANGED <<entries, rerun>>
    /\ UNCHANGED <<standing, loads, blockV, writeLock, writer, seen, left>>

\* The parent that changes is disposed of. That is no change; the node keeps its last item (expect), and another disposal
\* does nothing, as the first closed the parent (expect_no_more).
ParentEnds ==
    /\ ParentsEnd /\ parent.item = "living" /\ ~IsGhost(0) /\ parent' = [parent EXCEPT !.item = "kept"]
    /\ UNCHANGED <<out, standing, loads, host, dueV, blockV, writeLock, writer, windowV, seen, left>>
ParentEndsAgain ==
    /\ ParentsEnd /\ parent.item = "kept" /\ parent' = parent
    /\ UNCHANGED <<out, standing, loads, host, dueV, blockV, writeLock, writer, windowV, seen, left>>
\* The other one is, while it fails the node: that can't recover any more (may_recover).
FailingParentEnds ==
    /\ parent.item = "kept" /\ parent.failed /\ ~parent.forGood /\ parent' = [parent EXCEPT !.forGood = TRUE]
    /\ UNCHANGED <<out, standing, loads, host, dueV, blockV, writeLock, writer, windowV, seen, left>>
\* The node lets go of the item once it has nothing under way, unless a failure that may end holds it back from a run on
\* it, which it makes as it recovers (come_to_rest, is_held_back_from).
HeldBack == parent.failed /\ ~parent.forGood /\ OwesARun
LetsGo ==
    /\ parent.item = "kept" /\ ~HeldBack /\ ~IsGhost(0) /\ ~InFlight /\ entries = {} /\ ~handed.on /\ ~rerun
    /\ \A l \in loads : ~IsCurrent(l) /\ l.stage = "running"
    /\ parent' = [parent EXCEPT !.item = "gone"]
    /\ UNCHANGED <<out, standing, loads, host, dueV, blockV, writeLock, writer, windowV, seen, left>>

(* The run. *)
\* Another load, for `n`, of a run with `input`, which poll `in` hands over.
NewLoad(n, in, input, emits) ==
    {ANewLoad(Number, n, in, input, emits, fails) : fails \in {FALSE} \cup (IF LoadPanics THEN {TRUE} ELSE {})}
\* The rule: the latest write is the load's, whose value stands once it has landed.
LoadStands(l) == [val |-> l.t, phase |-> IF l.fails THEN "failed" ELSE "ready"]
\* It ends without a value: what its code handed over is the later write, and else the value there.
StandsAfter(l, stands) ==
    LET under == out[l.n].held.under  at == PlaceOf(out[l.n].held, l.t) IN
    IF stands # LoadStands(l) THEN stands
    ELSE IF at < Len(under) THEN [val |-> under[at + 1], phase |-> "ready"]
    ELSE IF l.fails THEN stands ELSE [val |-> out[l.n].val, phase |-> "ready"]

\* The loads that a block which never ran had handed over take their first step all the same, in the poll of a run that is
\* over as it begins (take_over_loads_of_outputs, start_without_a_run).
TakeTheirStep == {IF l.stage = "unstarted" THEN [l EXCEPT !.stage = "handed"] ELSE l : l \in loads}
RunOfTheirs == [Idle EXCEPT !.stage = "returned", !.cancelled = TRUE]

\* The host-node is Pending until its body ends, failed no more, and an output as it was; the loads they await go on, an
\* earlier run's from now on.
Begun ==
    LET earlier(by) == IF by = "run" THEN "earlier" ELSE by
        unstarted(x) == \E l \in loads : l.stage = "unstarted" /\ l.t \in Held(x)
        aged(x) == IF unstarted(x) THEN x
                   ELSE [x EXCEPT !.held = [@ EXCEPT !.by = earlier(@), !.waits = [@ EXCEPT !.by = earlier(@)]]]
    IN Followed(0, [n \in Names |-> IF n # 0 THEN aged(out[n])
                                    ELSE [aged(out[0]) EXCEPT !.phase = "pending", !.inherits = FALSE,
                                                              !.showable = @ /\ ~out[0].inherits]])
\* Takes over what is due (start_run). While its parents fail the node there is no run, and all that is due is released. A
\* block that a write put an end to has none either, but for the loads it handed over to outputs as the node was made, if it
\* had yet to start: each is its output's latest write.
Start ==
    /\ ~InFlight /\ ~IsGhost(0) /\ (entries # {} \/ handed.on \/ rerun)
    /\ entries' = {} /\ handed' = NothingHanded /\ rerun' = FALSE
    /\ IF parent.failed \/ (stopped /\ \A l \in loads : l.stage # "unstarted")
       THEN /\ Release(entries \cup handed.windows) /\ out' = Stabilized(out)
            /\ UNCHANGED <<standing, loads, host>>
       ELSE IF stopped
       THEN /\ host' = [RunOfTheirs EXCEPT !.first = TRUE, !.serves = entries \cup handed.windows]
            /\ loads' = TakeTheirStep /\ UNCHANGED <<out, standing, windowV>>
       ELSE LET own == IF rerun THEN {Window} ELSE {}
                begun == Begun
            IN
            /\ owed' = owed \cup own /\ UNCHANGED twice
            /\ waiting' = waiting \cup UNION {Framed(e, Parts(Names)) : e \in own}
            /\ host' = [Idle EXCEPT !.stage = "polling", !.first = TRUE, !.protected = handed.on,
                                    !.input = parent.input, !.serves = entries \cup handed.windows \cup own,
                                    !.emitted = IF HandsOver THEN {0} ELSE {},
                                    !.emits = IF HandsOver THEN Emits ELSE 0]
            /\ IF HandsOver
               THEN \E l \in NewLoad(0, TheRun, parent.input, 0) :
                    /\ out' = [begun EXCEPT ![0].held = Placed(@, l.t, "run")] /\ loads' = TakeTheirStep \cup {l}
                    /\ standing' = [standing EXCEPT ![0] = LoadStands(l)]
               ELSE out' = begun /\ loads' = TakeTheirStep /\ UNCHANGED standing
    /\ UNCHANGED <<parent, blockV, writeLock, writer, seen, left>>

CanEmit(n) == /\ host.stage = "polling" /\ ~host.cancelled /\ writeLock = 0
              /\ host.emits + Cardinality(Always \ (host.emitted \cup {n})) < Emits
Emitted(n, parts) == [host EXCEPT !.emits = @ + 1, !.emitted = @ \cup {n}, !.changed = @ \cup parts]

\* A write by the body: it lands at once, and drops what the name awaits, protected or not, and what waits.
EmitValue(n) ==
    /\ CanEmit(n) /\ n \in Values /\ ~IsGhost(n)
    /\ \E v \in {Number} \cup Same(n) :
       /\ host' = Emitted(n, Changed(n, v))
       /\ out' = Followed(n, [out EXCEPT ![n] = [Written(@, v) EXCEPT !.input = host.input]])
       /\ standing' = [standing EXCEPT ![n] = [val |-> v, phase |-> "ready"]]
    /\ UNCHANGED <<loads, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* A load for `n`: a write whose value lands later, or as the body's poll ends.
EmitLoad(n) ==
    /\ CanEmit(n) /\ n \in Awaited /\ ~IsGhost(n)
    /\ host' = Emitted(n, {<<n, "state">>})
    /\ \E l \in NewLoad(n, TheRun, host.input, IF n \in Elsewhere THEN 0 ELSE LoadEmits) :
       /\ out' = Followed(n, [out EXCEPT ![n] = Awaiting(@, Placed(@.held, l.t, "run"))])
       /\ standing' = [standing EXCEPT ![n] = LoadStands(l)]
       /\ loads' = loads \cup {l}
    /\ UNCHANGED <<dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* An emit to a disposed output is dropped, and the body goes on.
EmitToGhost(n) ==
    /\ CanEmit(n) /\ IsGhost(n) /\ host' = [host EXCEPT !.emits = @ + 1, !.emitted = @ \cup {n}]
    /\ UNCHANGED <<out, standing, loads, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* The body panics, and the node fails by itself at once. Its poll has yet to end, and a load of an earlier run may land
\* before it does (body_failed). The panic of a run superseded by then is nobody's failure.
BodyFails ==
    /\ BodyPanics /\ host.stage = "polling" /\ ~host.cancelled /\ writeLock = 0
    /\ host' = [host EXCEPT !.stage = "panicked"]
    /\ out' = Followed(0, [out EXCEPT ![0] = In(@, "failed")])
    \* A load of this run lands yet, and is the later write.
    /\ standing' = IF Awaits(out[0]) /\ LatestBy(out[0]) # "earlier" THEN standing
                    ELSE [standing EXCEPT ![0] = [val |-> out[0].val, phase |-> "failed"]]
    /\ UNCHANGED <<loads, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

(* The first steps: poll `p` takes those of the loads it hands over once it is over itself, before it delivers anything. *)
\* The body's poll is over: it is suspended, has ended or panicked.
HowItEnds == IF host.cancelled THEN {"superseded"} ELSE IF host.stage = "panicked" THEN {"panicked"}
             ELSE (IF host.polls + 1 < Polls THEN {"suspended"} ELSE {})
                  \cup (IF Always \subseteq host.emitted THEN {"ended"} ELSE {})
BodyReturns ==
    /\ host.stage = "polling" /\ HowItEnds # {} /\ \E l \in loads : l.stage = "handed" /\ l.in = TheRun
    /\ host' = [host EXCEPT !.stage = "returned"]
    /\ UNCHANGED <<out, standing, loads, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>
LoopRuns(p) == CASE p = TheRun -> host.stage \in {"returned", "panicked"}
                 [] p = TheCall -> TRUE
                 [] OTHER -> \E l \in loads : l.t = p /\ l.stage \in {"landed", "stepped"}
LoopIsOver(p) == \A l \in loads : l.in = p => ~StepsFirst(l)
Giving == {"gave", "gaveElsewhere"}
\* It is the turn of load `l`: one that is under way is polled, even if the run that handed it over has been superseded or
\* its host-node disposed of.
InTurn(l) == l.stage = "handed" /\ LoopRuns(l.in) /\ \A k \in loads : k.in = l.in => k.stage \notin {"compared"} \cup Giving
Polled(l) == UnderWay(l) /\ writeLock = 0 /\ (l.stage = "running" \/ InTurn(l))
\* A poll of load `l` is over without the load's end: what its node awaits is Pending for those that look. One that waits for
\* a protected load is not polled yet.
StepEnds(l) ==
    /\ l.stage \in Giving \/ InTurn(l)
    /\ loads' = (loads \ {l}) \cup {IF l.t = out[l.n].held.waits.t THEN [l EXCEPT !.stage = "waiting", !.in = l.t]
                                   ELSE [l EXCEPT !.stage = "stepped"]}
    /\ out' = [out EXCEPT ![l.n] = Showing(@, loads')]
    /\ UNCHANGED <<standing, host, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>
\* Load `l` has changed `parts`, which the poll it is polled in delivers, and leaves the loads as `ls`. One that waited for
\* it takes its first step in that poll.
Notes(l, parts, ls) ==
    /\ host' = IF l.in = TheRun THEN [host EXCEPT !.changed = @ \cup parts] ELSE host
    /\ loads' = {IF k.stage = "waiting" /\ k.t \in Held(out'[k.n]) THEN [k EXCEPT !.stage = "handed", !.in = l.in]
                 ELSE IF k.t = l.in THEN [k EXCEPT !.changed = @ \cup parts] ELSE k : k \in ls}
\* Poll `p` delivers: the loads it handed over whose value was not there go on in tasks of their own.
GoOn(p) == {IF l.in = p /\ l.stage = "stepped" THEN [l EXCEPT !.stage = "running", !.in = l.t, !.changed = {}] ELSE l
            : l \in loads}

\* What the end of a poll makes of the host-node's own value. Once the body has ended it is Ready, unless it failed or
\* awaits a load; what an earlier run left it goes (body_ended).
OwnValue(x, how) ==
    LET over == IF LatestBy(x) = "earlier" THEN [x EXCEPT !.held = NoLoads] ELSE x IN
    CASE how = "ended" /\ over.phase = "pending" /\ ~Awaits(over) -> In(over, "ready")
      [] how \in {"ended", "panicked"} -> Showing(over, loads)
      [] OTHER -> Showing(x, loads)
\* A poll ends. A run superseded by then decides nothing. What the poll and the first steps in it changed is delivered in
\* the windows that the run serves, if it is its first, or in a new one (after_poll).
PollEnds ==
    /\ host.stage \in InAPoll /\ LoopIsOver(TheRun)
    /\ \E how \in HowItEnds :
       LET first == host.first
           shown == [n \in Names |-> IF n = 0 THEN out[0] ELSE Showing(out[n], loads)]
           o == IF host.cancelled THEN shown ELSE Followed(0, [shown EXCEPT ![0] = OwnValue(@, how)])
           after == Stabilized(o)
           moved == host.changed \cup ({n \in Names : after[n].shown # out[n].shown} \X {"state"})
           ends == host.protected /\ how = "suspended" /\ host.emitted # {}
           settles == IF host.protected /\ how = "suspended" /\ host.emitted = {} THEN entries ELSE {}
           released == settles \cup IF first /\ ~host.cancelled THEN host.serves ELSE {}
       IN /\ out' = after /\ loads' = GoOn(TheRun)
          /\ owed' = owed \ released /\ twice' = (twice \/ ~(released \subseteq owed))
          /\ waiting' = waiting \cup IF first THEN {} ELSE Framed(Window, moved)
          \* Input that waited for a protected run supersedes it once it has emitted, and else goes on without a window.
          /\ entries' = entries \ settles /\ rerun' = (rerun \/ settles # {})
          /\ host' = [host EXCEPT !.stage = IF how = "suspended" THEN "suspended" ELSE "ended", !.polls = @ + 1,
                          !.first = @ /\ host.cancelled, !.changed = {},
                          !.protected = @ /\ how = "suspended" /\ ~ends,
                          !.cancelled = @ \/ (ends /\ (entries # {} \/ rerun)),
                          !.serves = IF host.cancelled THEN @ ELSE {}]
          \* A load of this run lands yet, and is the later write.
          /\ standing' = IF host.cancelled \/ how = "suspended" \/ Awaits(after[0]) THEN standing
                         ELSE [standing EXCEPT ![0] = [val |-> after[0].val, phase |-> after[0].phase]]
    /\ UNCHANGED <<handed, parent, blockV, writeLock, writer, seen, left>>

Resume ==
    /\ host.stage = "suspended" /\ ~host.cancelled /\ host' = [host EXCEPT !.stage = "polling"]
    /\ UNCHANGED <<out, standing, loads, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* A superseded run hands its windows to its successor, or closes them if a write stopped it. Any other is over once its
\* body has ended, whatever it handed over to be awaited (finalize).
RunEnds ==
    /\ host.stage = "ended" \/ (host.stage = "suspended" /\ host.cancelled)
    /\ host' = [Idle EXCEPT !.input = IF ParentFails THEN host.input ELSE 0]
    /\ IF host.cancelled /\ ~stopped /\ ~IsGhost(0)
       THEN handed' = [on |-> TRUE, windows |-> host.serves] /\ UNCHANGED windowV
       ELSE Release(host.serves) /\ UNCHANGED handed
    /\ UNCHANGED <<out, standing, loads, entries, rerun, parent, blockV, writeLock, writer, seen, left>>

(* A load's polls, the first of which another poll may take. *)
\* It has its value, or has panicked, and takes the write lock, under which `equals` runs.
LoadResolves(l) ==
    /\ Polled(l) /\ writeLock' = l.t /\ loads' = (loads \ {l}) \cup {[l EXCEPT !.stage = "compared"]}
    /\ UNCHANGED <<out, standing, host, dueV, parent, blockV, writer, windowV, seen, left>>

\* A load that something dropped is polled no more. It does nothing more, so it goes first, unless a poll of code that
\* emits is under way: that goes on for a while, and nothing it emits lands.
PollsOn(l) == l.stage = "running" /\ l.emits > 0 /\ Elsewhere # {}
Dead == {l \in loads : ~IsCurrent(l) /\ ~PollsOn(l) /\ l.stage \in {"unstarted", "handed", "waiting", "running"}}
DeadGo ==
    /\ \/ Dead # {} /\ loads' = loads \ Dead
       \/ \E l \in loads : ~IsCurrent(l) /\ PollsOn(l) /\ loads' = loads \ {l}
    /\ UNCHANGED <<out, standing, host, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* What load `l`, under way, gave its node, whose value is `v` from now on (load_gave). One that gave "nothing" ends no
\* failure of the body that handed it over; any other does, and leaves the node Pending where a later load waits. One of an
\* earlier run ends no wait for the run after it, nor the failure of that.
Given(x, l, how, v) ==
    LET held == Gave(x.held, l.t, IF l.fails THEN "nothing" ELSE how)
        waitsOn == WaitsOn(l.n, x.held, held, how)
        phase == CASE how = "nothing" -> IF waitsOn \/ x.phase = "failed" THEN x.phase ELSE "ready"
                   [] l.fails -> IF waitsOn THEN x.phase ELSE "failed"
                   [] OTHER -> IF x.held.waits.t # 0 THEN "pending" ELSE IF waitsOn THEN x.phase ELSE "ready"
    IN [In(x, phase) EXCEPT !.held = held, !.val = v, !.input = IF how = "nothing" THEN @ ELSE l.input,
                            !.given = @ \/ how = "item" \/ (how = "last" /\ ~l.fails)]

\* What a write of load `l` changes, beside what follows its node.
Brings(l) == Parts(With(l.n))
\* It lands, or fails its node, unless something dropped it while it compared. A value equal to the one there ends the
\* wait, and that alone.
LoadLands(l) ==
    /\ l.stage = "compared" /\ writeLock' = 0
    /\ LET goes == (loads \ {l}) \cup IF l.in = l.t THEN {[l EXCEPT !.stage = "landed"]} ELSE {} IN
       IF UnderWay(l)
       THEN \E v \in IF l.fails THEN {out[l.n].val} ELSE {l.t} \cup Same(l.n) :
            /\ out' = Followed(l.n, [out EXCEPT ![l.n] = Given(@, l, "last", v)])
            /\ standing' = [standing EXCEPT ![l.n] = IF l.fails THEN StandsAfter(l, @)
                                                       ELSE IF @ = LoadStands(l) THEN [@ EXCEPT !.val = v] ELSE @]
            /\ Notes(l, Brings(l) \ IF v = out[l.n].val /\ ~l.fails THEN {<<l.n, "value">>} ELSE {}, goes)
       ELSE loads' = loads \ {l} /\ UNCHANGED <<out, standing, host>>
    /\ UNCHANGED <<dueV, parent, blockV, writer, windowV, seen, left>>

\* The code of a load emits to the load's own node: a value there, an item of the load, or another load, which the same
\* poll hands over.
LoadGives(l) ==
    /\ Polled(l) /\ l.emits > 0
    /\ LET gives == (loads \ {l}) \cup {[l EXCEPT !.stage = "gave", !.emits = @ - 1]} IN
       \/ /\ out' = Followed(l.n, [out EXCEPT ![l.n] = Given(@, [l EXCEPT !.fails = FALSE], "item", Number)])
          /\ Notes(l, Brings(l), gives)
       \/ LET k == ANewLoad(Number, l.n, l.in, l.input, 0, FALSE) IN
          /\ out' = Followed(l.n, [out EXCEPT ![l.n] = Awaiting(@, Beside(@.held, l.t, k.t))])
          /\ Notes(l, With(l.n) \X {"state"}, gives \cup {k})
    /\ UNCHANGED <<standing, dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* To the host-node's own value and to another output of its node, the code of a load emits as the body's run does, while
\* that is the last one: its load takes the place there that one of the run's would (of_an_emit, is_current).
OfTheLastRun(l) ==
    /\ out[l.n].held.by = "run"
    /\ ~host.cancelled
    /\ ~handed.on
    /\ ~stopped
    /\ ~IsGhost(0)
LoadGivesElsewhere(l, n) ==
    /\ Polled(l) /\ l.emits > 0 /\ OfTheLastRun(l)
    /\ n \in Elsewhere \ {l.n} /\ ~IsGhost(n)
    /\ LET gives == (loads \ {l}) \cup {[l EXCEPT !.stage = "gaveElsewhere", !.emits = @ - 1]} IN
       \/ /\ n \in Values
          /\ out' = Followed(n, [out EXCEPT ![n] = [Written(@, Number) EXCEPT !.input = l.input]])
          /\ standing' = [standing EXCEPT ![n] = [val |-> Number, phase |-> "ready"]]
          /\ Notes(l, Parts(With(n)), gives)
       \/ /\ n \in Awaited
          /\ \E k \in NewLoad(n, l.in, l.input, 0) :
             /\ out' = Followed(n, [out EXCEPT ![n] = Awaiting(@, Placed(@.held, k.t, "run"))])
             /\ standing' = [standing EXCEPT ![n] = LoadStands(k)]
             /\ Notes(l, With(n) \X {"state"}, gives \cup {k})
    /\ UNCHANGED <<dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* The poll that gave something ends the load too: it panics, or has nothing more to give, and what its code emitted last
\* stands; one that emitted elsewhere gives its value.
LoadEnds(l) ==
    /\ l.stage \in Giving /\ UnderWay(l) /\ writeLock = 0
    /\ LET gives == l.stage = "gaveElsewhere" /\ ~l.fails IN
       /\ out' = Followed(l.n, [out EXCEPT ![l.n] = IF gives THEN Given(@, l, "last", l.t)
                                                 ELSE Given(@, l, IF l.fails THEN "last" ELSE "nothing", @.val)])
       /\ standing' = [standing EXCEPT ![l.n] = IF gives THEN @ ELSE StandsAfter(l, @)]
    /\ Notes(l, Brings(l), (loads \ {l}) \cup IF l.in = l.t THEN {[l EXCEPT !.stage = "landed"]} ELSE {})
    /\ UNCHANGED <<dueV, parent, blockV, writeLock, writer, windowV, seen, left>>

\* A poll in the load's own task in which it gave something, or ended, delivers in a new window, once the loads it handed
\* over and the one that waited for it have taken their first step in it (deliver).
LoadDelivers(l) ==
    /\ l.in = l.t /\ l.stage \in {"landed", "stepped"} /\ LoopIsOver(l.t)
    /\ loads' = GoOn(l.t) \ {l} /\ out' = Stabilized(out) /\ Deliver(l.changed)
    /\ UNCHANGED <<standing, host, dueV, parent, blockV, writeLock, writer, seen, left>>

(* Writes, loads, refreshes and disposals from outside. *)
Comes == /\ writer = {} /\ refresh = "none" /\ left.writes > 0 /\ left' = [left EXCEPT !.writes = @ - 1]
         /\ writeLock = 0

\* A write to a source node's own value stops its block, and changes no output but one the host-node had failed
\* (replace_block).
Stops(n, parts) == /\ stopped' = (stopped \/ n = 0)
                   /\ host' = IF n = 0 THEN Superseded(host) ELSE host
                   /\ writer' = parts \cup Parts(With(n) \ {n})

Write(n) ==
    /\ ~Derived /\ Comes /\ ~IsGhost(n)
    /\ \E v \in {Number} \cup Same(n) :
       /\ standing' = [standing EXCEPT ![n] = [val |-> v, phase |-> "ready"]]
       /\ out' = Followed(n, [out EXCEPT ![n] = Written(@, v)])
       /\ Stops(n, Changed(n, v))
    /\ UNCHANGED <<loads, dueV, parent, refresh, writeLock, windowV, seen>>

\* `a.load(f)`: a write at the call, which takes the load's first step before it returns.
LoadFromOutside(n) ==
    /\ ~Derived /\ Comes /\ ~IsGhost(n) /\ Stops(n, Parts({n}))
    /\ \E l \in NewLoad(n, TheCall, parent.input, 0) :
       /\ standing' = [standing EXCEPT ![n] = LoadStands(l)]
       /\ out' = Followed(n, [out EXCEPT ![n] = Awaiting(@, Placed(@.held, l.t, "outside"))])
       /\ loads' = loads \cup {l}
    /\ UNCHANGED <<dueV, parent, refresh, writeLock, windowV, seen>>

\* A keyed refresh gives the node another block: the one before is stopped first, then the values the new one emitted
\* as it was made are written, then it has a run (refresh_by_block). What the host-node's own value awaits goes with the
\* block before (spec 8); what that one handed over to the outputs goes on.
RefreshStops ==
    /\ Keyed /\ Comes /\ ~IsGhost(0) /\ refresh' = "stopped" /\ stopped' = TRUE /\ host' = Superseded(host)
    /\ out' = [out EXCEPT ![0].held = NoLoads]
    /\ parent' = [parent EXCEPT !.input = @ + 1]
    /\ UNCHANGED <<standing, loads, dueV, writeLock, writer, windowV, seen>>
RefreshWrites ==
    /\ refresh = "stopped" /\ writeLock = 0 /\ refresh' = "written"
    /\ out' = Followed(0, [n \in Names |-> IF n \notin Values \/ IsGhost(n) THEN out[n]
                   ELSE [Written(out[n], Number) EXCEPT !.input = parent.input]])
    /\ standing' = [n \in Names |-> IF n \notin Values \/ IsGhost(n) THEN standing[n]
                                    ELSE [val |-> Number, phase |-> "ready"]]
    /\ writer' = Parts(Values)
    /\ UNCHANGED <<loads, host, dueV, parent, stopped, writeLock, windowV, seen, left>>
RefreshStarts ==
    /\ refresh = "written" /\ writer = {} /\ refresh' = "none" /\ stopped' = FALSE /\ rerun' = TRUE
    /\ UNCHANGED <<out, standing, loads, host, entries, handed, parent, writeLock, writer, windowV, seen,
                   left>>

\* A disposal ends its node alone, and is no change: it reruns nobody, and what changed before it still reaches every
\* reader. The host-node's stops the body and closes its windows (retire); what a poll under way has emitted is delivered as
\* that poll ends, with the first steps of what it handed over to an output, and the loads of a block that never ran take
\* theirs (start_without_a_run). The outputs that do not withstand the host-node's failures are failed for
\* good under `disposed: FAIL`, and no more under `MASK` or `PEND`: a change of theirs, told as one.
Dispose(n) ==
    /\ n \in Disposable /\ Comes /\ ~IsGhost(n)
    /\ LET told == IF n # 0 THEN out ELSE Inherited(out, GhostFails)
           after == [told EXCEPT ![n] = [In(@, "ghost") EXCEPT !.inherits = FALSE, !.held = NoLoads, !.shown = "ghost"]] IN
       out' = IF n = 0 THEN Stabilized(after) ELSE after
    /\ writer' = IF n = 0 THEN {m \in FailWithHost : ~IsGhost(m)} \X {"state"} ELSE {}
    /\ IF n = 0
       THEN /\ loads' = TakeTheirStep
            /\ host' = IF InFlight THEN [host EXCEPT !.cancelled = TRUE, !.first = FALSE, !.serves = {}]
                       ELSE IF loads' # loads THEN RunOfTheirs ELSE host
            /\ owed' = {} /\ UNCHANGED <<waiting, twice>>
            /\ entries' = {} /\ handed' = NothingHanded /\ rerun' = FALSE
       ELSE UNCHANGED <<loads, host, dueV, windowV>>
    /\ UNCHANGED <<standing, parent, blockV, writeLock, seen>>

\* The call delivers what it wrote, and a load it brought goes on if its value was not there.
WriteDelivers ==
    /\ writer # {} /\ LoopIsOver(TheCall)
    /\ writer' = {} /\ Deliver(writer) /\ loads' = GoOn(TheCall) /\ out' = Stabilized(out)
    /\ UNCHANGED <<standing, host, dueV, parent, blockV, writeLock, seen, left>>

(* A reader framed in a window is released once the node has released it, and runs if what it reads is no longer what *)
(* it last read. *)
Reading(r) == IF r[3] = "state" THEN out[r[2]].shown ELSE out[r[2]].val
ReaderReleased(x) ==
    /\ x \in waiting /\ x[1] \notin owed
    /\ waiting' = waiting \ {x}
    /\ seen' = [r \in Reads |-> IF r[1] = x[2] THEN Reading(r) ELSE seen[r]]
    /\ UNCHANGED <<out, standing, loads, host, dueV, parent, blockV, writeLock, writer, owed, twice, left>>

\* What lithia does without waiting for anything that is awaited.
WithoutAwaiting ==
    \/ Start \/ BodyFails \/ BodyReturns \/ PollEnds \/ RunEnds \/ WriteDelivers \/ RefreshWrites \/ RefreshStarts
    \/ \E n \in Names : EmitValue(n) \/ EmitLoad(n) \/ EmitToGhost(n)
    \/ \E l \in loads : StepEnds(l) \/ LoadLands(l) \/ LoadEnds(l) \/ LoadDelivers(l)
    \/ DeadGo \/ LetsGo
    \/ \E x \in waiting : ReaderReleased(x)
Engine ==
    \/ WithoutAwaiting \/ Resume
    \/ \E l \in loads : LoadResolves(l) \/ LoadGives(l) \/ \E n \in Names : LoadGivesElsewhere(l, n)
Outside ==
    \/ ParentChanges \/ ParentsFail \/ ParentsRecover \/ RefreshStops
    \/ ParentEnds \/ ParentEndsAgain \/ FailingParentEnds
    \/ \E n \in Names : Write(n) \/ LoadFromOutside(n) \/ Dispose(n)

Next == /\ Engine \/ Outside
        /\ brings' = {b \in brings : b[1] \in owed'} \cup {<<w, parent'.input>> : w \in IF parent'.failed THEN {} ELSE owed' \ owed}
DeadGoFirst == Dead # {} => loads' = loads \ Dead  \* an action constraint of every model
Spec == Init /\ [][Next]_vars

(* Safety. *)
HostFailed == IF IsGhost(0) THEN GhostFails ELSE State(out[0]) = "failed"
AtRestNow == ~ENABLED Engine

\* Nothing is left to do: every run and load has ended, every window is closed, and each node has by itself the state its
\* latest write leaves it with, and the value if that is Ready, whatever failure it inherits, and shows its state. The
\* host-node may owe a run that its parents' failure prevented.
AtRest == AtRestNow =>
    /\ ~InFlight /\ loads = {} /\ owed = {} /\ waiting = {}
    /\ \A n \in Names : ~IsGhost(n) => /\ out[n].phase = standing[n].phase \/ (n = 0 /\ parent.failed /\ OwesARun)
                                       /\ out[n].shown = State(out[n])
                                       /\ out[n].phase = "ready" => out[n].val = standing[n].val
                                       /\ out[n].held = NoLoads

\* Load `l` ends, and what its code handed over for `n` goes on.
EndsIn(l, n) == l.t \in Held(out[n]) \ Held(out'[n]) /\ Awaits(out'[n])

\* What lands is the latest write, or what goes on before it: an earlier run's load that the last run has yet to follow
\* with its own, or what a load's code emits before the load ends. What fails a node by itself is its latest write, its
\* body, or a load whose code handed over another.
LatestStands == [][\A n \in Names :
    /\ out'[n].val # out[n].val => \/ out'[n].val = standing'[n].val
                                   \/ out[n].held.by = "earlier" /\ out'[n].phase # "ready"
                                   \/ \E l \in loads' : l.t \in Held(out[n]) /\ l.emits < LoadEmits
    /\ out'[n].phase = "failed" /\ out[n].phase # "failed" => \/ standing'[n].phase = "failed" \/ (n = 0 /\ Awaits(out'[0]))
                                                          \/ \E l \in loads : l.fails /\ l.emits < LoadEmits /\ EndsIn(l, n)]_vars

\* Nothing a superseded run emits once it is superseded is written, nor what the code of its loads then emits to the
\* host-node's own value and the other outputs, and no output goes back to an older run's value, though the loads the run
\* handed over go on (spec 7, rule 5).
SupersededDiscarded == [][
    /\ InFlight /\ host.cancelled /\ host'.cancelled => host'.emits = host.emits
    /\ host.cancelled \/ handed.on \/ stopped \/ IsGhost(0) =>
        \A l \in loads : \A k \in loads' : k.t = l.t /\ k.stage = "gaveElsewhere" => l.stage = k.stage
    /\ \A n \in Names : out'[n].val # out[n].val => out'[n].input >= out[n].input]_vars

\* Nothing that the code of a load emits lands once the load has been dropped, on its own output or another.
DroppedGivesNothing == [][\A l \in loads : \A k \in loads' :
    k.t = l.t /\ k.emits # l.emits => UnderWay(l)]_vars

\* What a body emits in every run is of one run at rest, the last, but for an output that failed (spec 8), unless the
\* host-node has failed: an output that withstands that keeps what it had.
OfOneRun == AtRestNow /\ Derived /\ ~HostFailed /\ ~IsGhost(0) =>
    \A n \in Always : ~IsGhost(n) /\ out[n].phase = "ready" => out[n].input = parent.input

\* The last change before a parent's disposal reaches the node, though another parent's failure held it back: no run starts
\* without the item, and by the time that has gone, what the body emits in every run is of a run on it, unless the
\* failure is for good. It has gone once the node is at rest, but while such a failure may still end (spec 10.5).
RunsOnTheItem == [][~InFlight /\ InFlight' => parent.item # "gone"]_vars
LastChangeReaches == AtRestNow /\ parent.item = "gone" /\ ~parent.forGood =>
    \A n \in Always : ~IsGhost(n) => out[n].input = parent.input
ItemLetGo == AtRestNow /\ parent.item = "kept" => parent.failed /\ ~parent.forGood

\* A write, a load that lands or fails and a disposal change their own node alone, and no write to an output stops the
\* block; the exception is a write to the host-node's own value, or its disposal.
Touched(n) == LET told(x) == <<x.val, x.phase, x.held>> IN told(out[n]) # told(out'[n])
Disposed(n) == IsGhost(n)' /\ ~IsGhost(n)
ItsOwn == [][
    /\ writer = {} /\ writer' # {} /\ <<0, "state">> \notin writer' /\ refresh = "none" /\ ~Disposed(0) =>
        host' = host /\ \A n \in Names : Touched(n) => <<n, "state">> \in writer'
    /\ \A n \in Names \ {0} : Disposed(n) => host' = host /\ \A m \in Names \ {n} : ~Touched(m)
    /\ \A l \in loads : l.stage = "compared" /\ (\A k \in loads' : k.t = l.t => k.stage # "compared") =>
        \A n \in Names : Touched(n) => n = l.n]_vars

\* An output is an independent node: its body's emits, its own loads and what is done to it change it, and nothing that
\* becomes of its host-node does. What its `resilience` has it inherit leaves what it is by itself as it was (spec 9.2).
Independent == [][\A n \in Names \ {0} :
    LET told(x) == <<x.val, x.phase, x.held.under, x.held.waits.t>> IN
    told(out'[n]) # told(out[n]) =>
        \/ host'.emits # host.emits /\ n \in host'.emitted
        \/ \E l \in loads : /\ l.n = n \/ n \in Elsewhere
                            /\ l.stage \in {"running", "handed", "compared"} \cup Giving
                            /\ \A k \in loads' : k.t = l.t => k.stage # l.stage
        \/ <<n, "state">> \in writer' \ writer
        \/ Disposed(n)]_vars

\* A node inherits a failure exactly as long as what fails it lasts, and no write ends it: the host-node, until its parents
\* recover, or the run it then owes them begins where none is in flight, and an output that does not withstand its
\* host-node's failures, until that has failed no more, or for good by a disposal under `disposed: FAIL` (spec 9.2, 10.5).
InheritsWhileItFails ==
    /\ ~IsGhost(0) /\ parent.failed => out[0].inherits
    /\ out[0].inherits => parent.failed \/ (~InFlight /\ (entries # {} \/ handed.on \/ rerun))
    /\ \A n \in Names \ {0} : ~IsGhost(n) => out[n].inherits = (n \in FailWithHost /\ HostFailed)

\* A failure ends nothing: the parents' leaves the run in flight and each node as it is by itself, with what it awaits, and
\* neither a body's panic nor a load's drops what that body or the load's code handed over (spec 9.1, 9.2).
FailuresEndNothing == [][
    /\ parent'.failed /\ ~parent.failed =>
        /\ host'.stage = host.stage /\ host'.cancelled = host.cancelled
        /\ \A n \in Names : out'[n].phase = out[n].phase /\ out'[n].held = out[n].held
    /\ host.stage \in InAPoll /\ host'.stage # host.stage /\ ~IsGhost(0)' =>
        \A n \in Names : out'[n].held # out[n].held => n = 0 /\ LatestBy(out[0]) = "earlier"
    /\ \A l \in loads : /\ l.fails /\ UnderWay(l) /\ l.stage \in {"compared"} \cup Giving
                        /\ \A k \in loads' : k.t = l.t => k.stage # l.stage
         => Held(out[l.n]) \ {l.t} \subseteq Held(out'[l.n])]_vars

\* The parents recover without a change: the node reruns if a change of theirs has yet to be run on, or if it or an output
\* that fails with it failed by itself and no run is under way, and else shows at once what it does by itself (spec 9.2).
RecoversPrecisely == [][parent.failed /\ ~parent'.failed /\ parent'.input = parent.input =>
    IF \/ host.input # parent.input
       \/ ~InFlight /\ \E n \in Names : n \in {0} \cup FailWithHost /\ out[n].phase = "failed"
    THEN entries' # entries \/ rerun'
    ELSE entries' = entries /\ rerun' = rerun /\ State(out'[0]) = out[0].phase]_vars

\* A write to a source node's own value stops its block and what that value awaits of it, as a refresh does.
BlockStops == stopped => /\ InFlight => host.cancelled
                         /\ refresh = "none" => ~OfTheBody(out[0]) /\ (out[0].phase = "pending" => Awaits(out[0]))
                         /\ refresh # "none" => ~Awaits(out[0])

\* What was on its way to a disposed output is dropped, and a disposal ends one node: no output goes with its host-node.
DisposedStays == [][\A n \in Names : IsGhost(n) => out'[n].phase = "ghost"]_vars
DisposedAlone == [][Cardinality({n \in Names : Disposed(n)}) <= 1]_vars
\* It is no change either: no reader is due for it, but for what the host-node's failure makes of an output (spec 10.5).
DisposalRerunsNobody == [][\A n \in Names : Disposed(n) =>
    /\ writer' \subseteq (IF n = 0 THEN FailWithHost ELSE {}) \X {"state"}
    /\ waiting' = waiting]_vars

\* Each load a node awaits has a task, or the poll that handed it over has yet to take its first step or to deliver, or it
\* waits for a protected one: nothing is awaited for ever, whatever became of the run that emitted it.
EachHasATask == \A n \in Names :
    LET h == out[n].held IN
    /\ h.waits.t # 0 => h.under # <<>> /\ \E l \in loads : l.t = h.waits.t /\ l.n = n
    /\ \A t \in Held(out[n]) : \E l \in loads :
         /\ l.t = t /\ l.n = n /\ l.stage # "waiting"
         /\ l.stage = "unstarted" => ~IsGhost(0) /\ (entries # {} \/ handed.on \/ rerun)
         /\ l.stage # "unstarted" /\ l.in # l.t =>
              CASE l.in = TheRun -> host.stage \in InAPoll
                [] l.in = TheCall -> writer # {}
                [] OTHER -> \E k \in loads : k.t = l.in /\ k.stage \in {"landed", "stepped"} \cup Giving

\* A Pending host-node has something under way: its load, or a run. An output is Pending while it awaits a load or has
\* yet to have a value, and never for what its host-node does.
PendingHasCause == \A n \in Names : out[n].phase = "pending" =>
    \/ \E l \in loads : l.n = n /\ IsCurrent(l)
    \/ n # 0 /\ ~out[n].given
    \/ n = 0 /\ parent.failed /\ OwesARun
    \/ n = 0 /\ \/ host.stage \in {"polling", "returned", "suspended"} \/ (InFlight /\ host.cancelled)
                \/ entries # {} \/ handed.on \/ rerun \/ refresh # "none"
PendingUntilFirst == \A n \in Names \ {0} : ~out[n].given => out[n].phase # "ready"

\* The host-node awaits its body, whatever its outputs show meanwhile, unless the code of a load emitted its value.
HostAwaitsItsBody ==
    host.stage \in {"polling", "returned", "suspended"} /\ ~host.cancelled /\ 0 \notin host.emitted =>
        out[0].phase = "pending" \/ (0 \in Elsewhere /\ out[0].input = host.input)

\* Nothing shows a node that awaits a load as Pending before the load's first step has ended, as its value may be there
\* at once (spec 7.6).
FirstStepShows == [][\A n \in Names :
    out'[n].shown = "pending" /\ out[n].shown # "pending" /\ Awaits(out'[n]) => ~FirstStepIsDue(out'[n], loads')]_vars

(* Windows. *)
\* `flush` returns while loads and suspended bodies are awaited: they hold no window open.
FlushReturns == (~ENABLED WithoutAwaiting) => owed = {} /\ waiting = {}

\* A poll delivers once every load it handed over has taken its first step, so what is there at once reaches a reader with
\* what the poll emitted beside it (spec 7.3 item 2).
FirstStepsWait == [][\A l \in loads :
    /\ UnderWay(l) /\ l.stage = "handed" =>
        CASE l.in = TheRun -> host'.stage \in InAPoll
          [] l.in = TheCall -> writer' # {}
          [] OTHER -> \E k \in loads' : k.t = l.in /\ k.stage # "running"
    \* None has a task of its own before that, one that waited for another neither.
    /\ l.stage \in {"handed", "waiting"} => \A k \in loads' : k.t = l.t => k.stage # "running"]_vars

\* What a poll changed, the first steps in it as well, reaches each reader once: in the windows the run serves, which it has
\* yet to release, if that poll is its first, and in one new window if it is a later one or one in a load's own task.
InItsOwnWindows == [][LET framed(c) == {x \in waiting' \ waiting : x[2] = c} IN
    /\ host.changed # {} /\ host'.changed = {} => \A c \in Reach(host.changed) :
           Cardinality(framed(c)) = IF host.first THEN 0 ELSE 1
    /\ \A l \in loads : l.changed # {} /\ (\A k \in loads' : k.t = l.t => k.changed = {}) =>
           \A c \in Reach(l.changed) : Cardinality(framed(c)) = 1]_vars

\* When a window settles, each node the body feeds in every run shows what a run that read the window's change left it, or
\* it or its host-node tells its readers that it is Pending or has failed: `flush` returns with nothing older than the
\* write that neither tells (spec 7.2). A Pending that readers have seen tells of a load of a later change, but not of one
\* of this change that has yet to take its first step (spec 7.6). A body that has given the host-node its value, but the
\* outputs not all of theirs, leaves neither to tell.
Tells(x, ls, b) ==
    LET waitsForAFirstStep == FirstStepIsDue(x, ls) /\ \E l \in ls : l.t \in Held(x) /\ l.input <= b[2] IN
    \/ State(x) # "ready" /\ (~Passes(x) \/ (x.shown = "pending" /\ ~waitsForAFirstStep))
    \/ x.shown = "failed"
SettlesWithTheChange == [][\A b \in brings : Derived /\ b[1] \notin owed' =>
    \A n \in Always : out'[n].input >= b[2] \/ Tells(out'[n], loads', b) \/ Tells(out'[0], loads', b)
                          \/ (host'.stage \in {"polling", "returned", "suspended"} /\ 0 \in host'.emitted)]_vars

\* A write, emit or landing of the value there propagates to nobody: none of it is delivered to a reader of the value,
\* and to one of the state only if it ended a wait or a failure. What fails or recovers with the host-node is no such
\* write.
EqualPropagatesNothing == [][
    LET lands == writeLock # 0 /\ writeLock' = 0
        told == (writer' \ writer) \cup (host'.changed \ host.changed)
                \cup (UNION {UNION {k.changed \ l.changed : k \in {j \in loads' : lands /\ j.t = l.t}} : l \in loads})
        delivers(parts) == \A x \in waiting' \ waiting : x[1] \in owed' \/ x[2] \in Reach(parts)
    IN /\ \A n \in Names \ FailWithHost : State(out'[n]) = "ready" /\ out'[n].val = out[n].val =>
              /\ <<n, "value">> \notin told
              /\ <<n, "state">> \in told => out[n].phase # "ready"
       /\ writer # {} /\ writer' = {} => delivers(writer)
       /\ host.stage \in InAPoll /\ host'.stage \notin InAPoll => delivers(host.changed \cup (Names \X {"state"}))]_vars

\* No release is lost: with every window closed, each reader has read what stands, but for what is yet to be delivered. Of
\* a disposed node that is its last value; that it is disposed is no change, and told to nobody.
Undelivered == writer \cup host.changed \cup (UNION {l.changed : l \in loads})
               \cup (IF refresh = "none" THEN {} ELSE Parts(Names))
ReadersCurrent == owed = {} /\ waiting = {} =>
    \A r \in Reads : <<r[2], r[3]>> \notin Undelivered /\ ~(IsGhost(r[2]) /\ r[3] = "state") =>
        /\ seen[r] = Reading(r)
        /\ r[3] = "state" => Passes(out[r[2]]) \/ out[r[2]].shown = State(out[r[2]])

ReleasedOnce == ~twice

\* No behaviour changes the state for ever, so each ends at rest.
Acyclic == <>[][UNCHANGED vars]_vars
===========================================================================
