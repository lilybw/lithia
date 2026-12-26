\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---------------------------- MODULE AsyncBlock ----------------------------
(***************************************************************************)
(* One keyed async source and all that moves its block (design spec 7.3    *)
(* items 4 and 5, 7.4, 8, 10.1): writes from outside, its creator's        *)
(* refreshes, the seeds that bring each, the writer check that refuses one *)
(* and the cut rerun that follows, a run's start, its polls and items, and *)
(* its end. Each step is one lock section of the engine: the lock of the   *)
(* block and its comparator (graph/async_block.rs), the node's scheduling  *)
(* lock or its write lock.                                                 *)
(*                                                                         *)
(* A run's id names a write or a block, from when it is brought, so the    *)
(* value is the id of the run whose item shows, and the last of either     *)
(* that came is the one that shows once nothing is left to do.             *)
(*                                                                         *)
(* Left out: the node's children and propagation windows (Scheduling.tla), *)
(* lifetimes, a block that panics or ends without an item, and disposal.   *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Refreshes,  \* how many blocks its creator brings after the first
    Writes,     \* how many writes come from outside
    Items       \* how many items a block emits at most before the one it returns

VARIABLES
    runs,       \* the node's run id: the block in place, or the write that took its place
    block,      \* [code |-> not started yet, alone |-> the refused runs it leaves alone what they wrote for]
    refresh,    \* its creator's refresh: "idle", or "stop" until it has stopped the block it replaced
    seeds,      \* what a refresh or a cut rerun has yet to deliver: "due" runs the block, "refused" is cut
    due,        \* an entry of the node is ready: a run is queued, or waits for the one in flight
    cuts,       \* run ids of the blocks refused, each until its propagation window settles
    slot,       \* the run in flight: its id, stage, whether it was cancelled, what it leaves alone, its items so far
    writer,     \* the write under way: "idle", "comparing", "storing" or "stop"
    written,    \* the run id a write took and has yet to store its value under, else 0
    writeLock,  \* who holds the node's write lock: "free", "writer" or "run"
    value,      \* the run whose item is the node's value, 0 for its `init`
    pending,    \* whether the node is `Pending`
    left        \* refreshes and writes left to come

vars == <<runs, block, refresh, seeds, due, cuts, slot, writer, written, writeLock, value, pending, left>>

NoRun == [id |-> 0, stage |-> "none", cancelled |-> FALSE, alone |-> {}, items |-> 0]
NoBlock == [code |-> FALSE, alone |-> {}]
Brought == [code |-> TRUE, alone |-> {}]

Init ==
    /\ runs = 1 /\ block = Brought
    /\ refresh = "idle" /\ seeds = {"due"} /\ due = FALSE /\ cuts = {}
    /\ slot = NoRun /\ writer = "idle" /\ written = 0 /\ writeLock = "free"
    /\ value = 0 /\ pending = TRUE
    /\ left = [refreshes |-> Refreshes, writes |-> Writes]

\* Puts `next` in the place of the block and moves the run id to it, in one step (BlockAndComparator::replace).
Replace(next) == runs' = runs + 1 /\ block' = next

IsCurrent == ~slot.cancelled /\ slot.id = runs

\* Cancels the run in flight if its block has been replaced (kill_overtaken_run).
StopOvertaken == slot' = [slot EXCEPT !.cancelled = @ \/ (slot.stage # "none" /\ slot.id # runs)]

(* A keyed refresh. Its creator's run delivers its seeds before the next refresh. *)
Refresh ==
    /\ refresh = "idle" /\ seeds = {} /\ left.refreshes > 0
    /\ left' = [left EXCEPT !.refreshes = @ - 1]
    /\ Replace(Brought) /\ refresh' = "stop"
    /\ UNCHANGED <<seeds, due, cuts, slot, writer, written, writeLock, value, pending>>

\* The refresh stops the old block, and its creator's run brings the new one in one propagation window or in two, one
\* of which may be the one the old block wrote in: the writer check refuses the new block there.
RefreshStops ==
    /\ refresh = "stop" /\ StopOvertaken /\ refresh' = "idle"
    /\ \E brings \in {{"due"}, {"refused"}, {"due", "refused"}} : seeds' = brings
    /\ UNCHANGED <<runs, block, due, cuts, writer, written, writeLock, value, pending, left>>

\* A ready entry runs a block that has yet to start; the run that took it absorbs any other (decide).
SeedRuns ==
    /\ "due" \in seeds /\ seeds' = seeds \ {"due"}
    /\ due' = (due \/ block.code)
    /\ UNCHANGED <<runs, block, refresh, cuts, slot, writer, written, writeLock, value, pending, left>>

SeedRefused ==
    /\ "refused" \in seeds /\ seeds' = seeds \ {"refused"}
    /\ cuts' = cuts \cup {runs}
    /\ UNCHANGED <<runs, block, refresh, due, slot, writer, written, writeLock, value, pending, left>>

\* The propagation window a block was refused in has settled: that block reruns if it is in place and has not started.
CutRerun(refused) ==
    /\ refused \in cuts /\ cuts' = cuts \ {refused}
    /\ IF block.code /\ runs = refused
       THEN block' = [block EXCEPT !.alone = @ \cup {refused}] /\ seeds' = seeds \cup {"due"}
       ELSE UNCHANGED <<block, seeds>>
    /\ UNCHANGED <<runs, refresh, due, slot, writer, written, writeLock, value, pending, left>>

(* The run. *)
\* Takes its block and enters `Pending` in one step, or finds none (AsyncBlock::start).
Start ==
    /\ due /\ slot.stage = "none" /\ due' = FALSE
    /\ IF block.code
       THEN /\ slot' = [id |-> runs, stage |-> "polling", cancelled |-> FALSE, alone |-> block.alone, items |-> 0]
            /\ block' = NoBlock /\ pending' = TRUE
       ELSE UNCHANGED <<slot, block, pending>>
    /\ UNCHANGED <<runs, refresh, seeds, cuts, writer, written, writeLock, value, left>>

\* An item asks whether its run is the node's, then compares, which runs the user's code, with the write lock held.
Compare ==
    /\ slot.stage = "polling" /\ writeLock = "free"
    /\ IF IsCurrent
       THEN writeLock' = "run" /\ slot' = [slot EXCEPT !.stage = "compared"]
       ELSE writeLock' = writeLock /\ slot' = [slot EXCEPT !.stage = "ending"]
    /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, writer, written, value, pending, left>>

\* It lands if its run still is, with the block held in place (while_run_is_current): an emit, or the returned value.
Land ==
    /\ slot.stage = "compared" /\ writeLock' = "free"
    /\ IF IsCurrent THEN value' = slot.id /\ pending' = FALSE ELSE UNCHANGED <<value, pending>>
    /\ \/ slot' = [slot EXCEPT !.stage = "ending"]
       \/ slot.items < Items /\ slot' = [slot EXCEPT !.stage = "polling", !.items = @ + 1]
    /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, writer, written, left>>

\* A cancelled run stops at its next poll boundary; one that returned ends, a success if its block is still in place.
End ==
    /\ slot.stage = "ending" \/ (slot.stage = "polling" /\ slot.cancelled)
    /\ slot' = NoRun /\ pending' = (pending /\ slot.id # runs)
    /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, writer, written, writeLock, value, left>>

(* A write from outside. *)
WriteCompares ==
    /\ writer = "idle" /\ left.writes > 0 /\ writeLock = "free"
    /\ left' = [left EXCEPT !.writes = @ - 1]
    /\ writer' = "comparing" /\ writeLock' = "writer"
    /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, slot, written, value, pending>>

\* Its value is equal, and nothing happens, or it replaces the block with none and succeeds, in one step under the
\* block's lock.
WriteReplaces ==
    /\ writer = "comparing"
    /\ \/ writer' = "idle" /\ writeLock' = "free" /\ UNCHANGED <<runs, block, written, pending>>
       \/ Replace(NoBlock) /\ pending' = FALSE /\ written' = runs + 1 /\ writer' = "storing" /\ writeLock' = writeLock
    /\ UNCHANGED <<refresh, seeds, due, cuts, slot, value, left>>

\* It then stores its value under the write lock alone, by when a refresh may have brought another block.
WriteStores ==
    /\ writer = "storing" /\ value' = written /\ written' = 0 /\ writer' = "stop" /\ writeLock' = "free"
    /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, slot, pending, left>>

WriteStops ==
    /\ writer = "stop" /\ StopOvertaken /\ writer' = "idle"
    /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, written, writeLock, value, pending, left>>

\* What lithia does by itself once a refresh or a write has come.
Engine ==
    \/ RefreshStops \/ SeedRuns \/ SeedRefused \/ \E refused \in cuts : CutRerun(refused)
    \/ Start \/ Compare \/ Land \/ End
    \/ WriteReplaces \/ WriteStores \/ WriteStops

Next == Engine \/ Refresh \/ WriteCompares

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ runs \in 1..(1 + Refreshes + Writes) /\ value \in 0..runs /\ written \in 0..runs
    /\ block.code \in BOOLEAN /\ block.alone \subseteq 1..runs /\ cuts \subseteq 1..runs
    /\ seeds \subseteq {"due", "refused"} /\ {due, pending} \subseteq BOOLEAN
    /\ slot.stage \in {"none", "polling", "compared", "ending"}

\* Nothing is left to do: the last block brought or write shows, whichever came last, and the node is `Ready`.
AtRest == (~ENABLED Engine) => value = runs /\ ~pending /\ ~block.code

\* What a block leaves alone is what it was itself refused for: no other block's writes are lost (spec 7.4).
LeavesItsOwn == block.alone \subseteq {runs} /\ slot.alone \subseteq {slot.id}

\* What lands is the block's in place, or what a write that took its place stores: a replaced block's items land no
\* more (spec 7.3 items 4 and 5).
LandsInPlace == [][value' # value => value' = runs' \/ value' = written]_vars

\* A replaced block's run ends without a success: the node stays as it was (spec 7.3 item 4, 8).
ReplacedEndsNoSuccess == [][slot.stage # "none" /\ slot' = NoRun /\ slot.id # runs => pending' = pending]_vars

\* The node is `Pending` from its block's start until its first item, whatever lands or ends meanwhile.
PendingUntilItsItem ==
    slot.stage \in {"polling", "compared"} /\ slot.id = runs /\ slot.items = 0 => pending
===========================================================================
