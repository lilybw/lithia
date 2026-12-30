\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---------------------------- MODULE Lifetimes ----------------------------
(***************************************************************************)
(* lithia's node lifetimes (design spec 10.1-10.5) at the grain of the     *)
(* engine's lock sections: outside handles and their anchor counts,        *)
(* internal handles and leases, support's self-reference, generations,     *)
(* keyed nodes and holdovers, writer edges, scoping, freeing, disposal and *)
(* ghosts, and support itself: counted per node (Counted), or, in the      *)
(* models that stay as a record, swept under the sweep lock.               *)
(*                                                                         *)
(* Each step is one atomic operation or one lock section of                *)
(* crates/lithia/src/engine/lifetime/, expand/capture.rs,                  *)
(* expand/create.rs, engine/graph/keyed.rs, engine/protocol/reclaim.rs or  *)
(* engine/graph/node.rs; the steps of the sweeps, and the lock sections    *)
(* they name, are those of the engine before counted support replaced it.  *)
(* A sweep reads anchor counts while other threads drop handles, so it may *)
(* see any anchor that fell during it. Freeing is a step of its own, taken *)
(* by any thread once nothing holds the node.                              *)
(*                                                                         *)
(* A child linked to a ghost before the ghost's teardown is handled by     *)
(* that teardown: disposed of if all its parents are ghosts, otherwise a   *)
(* survivor. A run is a reference its task holds, and whether it starts    *)
(* (Runs). Left out: values and the rest of scheduling (Scheduling.tla).   *)
(***************************************************************************)
EXTENDS Integers, FiniteSets

CONSTANTS
    N,          \* nodes are 1..N, numbered in NodeId order: parents have smaller ids than their children
    T,          \* threads are 1..T
    Parents,    \* [1..N -> SUBSET 1..N]
    Targets,    \* [1..N -> SUBSET 1..N]: what a node's body may write
    Creator,    \* [1..N -> 0..N]: the node whose run creates it; 0 for a top-level node
    Body,       \* nodes with a body: derived nodes and effects
    Born,       \* nodes alive at the start
    Hold0,      \* [1..T -> [1..N -> Nat]]: outside handles at the start, by thread
    Leased0,    \* [1..T -> [1..N -> Nat]]: handles under a block's lease at the start, by thread
    Scopable,   \* nodes a thread holding a handle may scope
    Keyed,      \* created nodes with a key: their creator's next run holds them over and may reclaim them
    Disposable, \* nodes a thread holding a handle may dispose of
    MaxHandles, \* outside handles per thread and node, at most
    Budget,     \* outside actions per behaviour
    FastRise,   \* a count rises from zero without the sweep lock; it takes the lock if a sweep runs
                \* or a node support let go of lives
    SkipSupported, \* a count that falls to zero raises no starting point while a parent anchors
    TrustStarts, \* a starting point's check counts what support holds, but itself, while no writer is registered
    Counted,    \* support counted per node, with loop marks and trial deletion, in place of sweeps
    InSteps,    \* with Counted: nodes brought down, let go of by a trial, released by it and unmarked in two steps or
                \* more, their scheduling lock held between
    Runs,       \* with Counted: nodes with a body whose runs are modelled, each a reference its task holds
    AtWork,     \* with Counted: nodes whose work is modelled, a source's too: what starts it and what it emits
    OneMore     \* with AtWork: a node at work as support falls keeps it for one more emission, or until a limit strikes

None == 0
Node == 1..N
Thread == 1..T
\* Constant operators over nodes are lookups in constant functions, which TLC computes once.
CapturesF == [n \in Node |-> IF n \in Body THEN Parents[n] \cup Targets[n] ELSE {}]
Captures(n) == CapturesF[n]
SupportableF == [n \in Node |-> Creator[n] = None /\ Parents[n] # {} /\ n \in Body]
Supportable(n) == SupportableF[n]
Least(S) == CHOOSE x \in S : \A y \in S : x <= y

RECURSIVE SumF(_, _)
SumF(S, f) == IF S = {} THEN 0 ELSE LET x == CHOOSE y \in S : TRUE IN f[x] + SumF(S \ {x}, f)
\* The handles of node n in h, over all threads.
Total(h, n) == SumF(Thread, [t \in Thread |-> h[t][n]])

\* With Counted: a thread's pending decrements and increments of one node's count.
Zero == [dn |-> 0, up |-> 0]
NoTodo == [n \in Node |-> Zero]
NoTrial == [ph |-> "none", roots |-> {}, fr |-> {}, W |-> {}, L |-> {}, K |-> {}, old |-> {}, owed |-> {},
            claims |-> {}, marks |-> FALSE,
            rd |-> [n \in Node |-> 0], inn |-> [n \in Node |-> 0]]

VARIABLES
    made,       \* nodes created so far
    live,       \* nodes not freed yet
    hold,       \* outside handles, by thread and node
    leased,     \* handles a block took over, internal until its lease ends
    ended,      \* the lease has ended
    anchors,    \* each node's atomic anchor count
    support,    \* nodes support holds through their self-reference
    letGo,      \* nodes support let go of while they live (the LET_GO_ALIVE count)
    heldBy,     \* the creator whose generation holds a node
    gen,        \* each creator's generation, keyed nodes and holdover
    hover,      \* each creator's holdover: keyed nodes of a released generation
    reg,        \* writers registered in their targets' writer lists
    scoped,
    bodies,     \* freed nodes whose bodies, and the captures in them, are not dropped yet
    creating,   \* the node a thread is creating, and the step it is at
    queue,      \* starting points raised on a thread
    taken,      \* starting points of the sweep under way on a thread
    keep,       \* references a thread's sweep holds until after the lock
    lock,       \* the thread holding the sweep lock for a sweep
    snap,       \* anchors when the sweep under way began
    ghost,      \* disposed nodes still alive
    disposing,  \* the ghosts a thread's disposal is still to tear down
    late,       \* nodes linked to the ghosts a thread's disposal is still to tear down
    budget,
    rising,     \* the node whose count a thread raised from zero without the lock, its rise not done yet
    dipped,     \* nodes whose count was zero at some point during the sweep under way; a node created
                \* during it starts with its count at one (expand/create.rs), so it is not among them
    \* With Counted:
    cnt,        \* each node's atomic support count: 1 for an anchor, plus 1 per edge from a supported node
    supd,        \* nodes whose state, under their own lock, is supported
    wa,         \* marked written above: set once, never cleared
    wb,         \* marked writes below: set once, never cleared
    todo,       \* the decrements and increments a thread has gathered and not made yet
    xing,       \* crossings a thread is to bring in line under the node's lock, as <<node, direction>>
    cand,       \* candidates for a trial at the end of a thread's operation
    tr,         \* the trial under way on a thread
    mark,       \* the thread whose trial has claimed a node, or None
    fl,         \* claimed nodes a thread's increments reached: their trial carries the increment out
    lend,       \* the thread whose lease end is still raising counts, or None
    onto,       \* threads whose rising handle was added onto another thread's rise not done yet
    rs,         \* the nodes whose counts a thread's rise, creation or lease's end raised
    inflt,      \* nodes marked with a cascade in flight: a crossing of theirs left a node below them behind
    locked,     \* the thread between two steps under a node's lock, Unmarking, or None
    \* With Runs:
    running,    \* the node whose run's task, on this thread, holds a strong reference to it, or None
    owing,      \* nodes that declined a run and owe it (RunSchedule::owes_a_run)
    due,        \* nodes whose owed run a settling took, delivered and not started yet; with OneMore, nodes whose run
                \* for the latest change has not started yet
    \* With AtWork:
    atwork,     \* nodes at work: a run due or under way, a load awaited, or a written value not delivered yet
    arriving,   \* deliveries under way, as <<emitter, child>>: the child has yet to be told, under its lock
    \* With OneMore:
    oneMore,    \* nodes nothing reaches that support keeps while they are at work, for one more emission
    emitted,    \* [Node -> 0..2]: a node's emissions since it was last given one more
    unheard,    \* nodes with a change their latest run, or a source's write, has not emitted yet
    overtaken,  \* nodes at work with an older run under way too, which a change overtook
    closed,     \* the ghosts that ended by an emission, a run's end or the limit, not by disposal
    struck,     \* history: the closed nodes the limit ended
    replaced,   \* nodes their creator's next run let go of
    blocking,   \* scoped nodes that support has let go of, and what it let go of, or what ended, below one
    stirred     \* nodes a trial has claimed that were at work then, or that work has arrived at since

cvars == <<cnt, supd, wa, wb, todo, xing, cand, tr, mark, fl, lend, onto, rs, inflt, locked>>
vars == <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg, scoped,
          bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late, budget,
          rising, dipped, cvars, running, owing, due, atwork, arriving,
          oneMore, emitted, unheard, overtaken, closed, struck, replaced, blocking, stirred>>
\* What the steps of runs alone change.
rvars == <<running, owing, due>>
\* What the steps of work alone change.
wvars == <<atwork, arriving, oneMore, emitted, unheard, overtaken, closed, struck, replaced, blocking, stirred>>
\* What OneMore adds to them.
lastvars == <<oneMore, emitted, unheard, overtaken, closed, struck, replaced, stirred>>
ovars == <<lastvars, blocking>>
\* What the sweeps alone change.
swept == <<letGo, queue, taken, keep, lock, snap, dipped>>

\* Threads whose candidates, trial, pending changes or crossings hold a strong reference to n.
CHeld(n) == Cardinality({t \in Thread : n \in cand[t] \cup tr[t].W \cup tr[t].roots \/ todo[t][n] # Zero
                                         \/ \E x \in xing[t] : x[1] = n})

-----------------------------------------------------------------------------
(* Strong references, and what lithia can see. *)

\* Ghosts torn down: they have left their parents and dropped their bodies.
Torn == ghost \ UNION {disposing[t] : t \in Thread}
PP(n) == IF n \in Torn THEN {} ELSE Parents[n]

\* Refs(n) with Torn passed in as Tn, which callers compute once (TLC evaluates Torn at every use).
RefsT(n, Tn) ==
      Total(hold, n) + Total(leased, n)
    + Cardinality({c \in live \ Tn : n \in Parents[c]})
    + Cardinality({w \in (live \ Tn) \cup bodies : n \in Captures(w)})
    + (IF n \in support THEN 1 ELSE 0)
    + Cardinality({c \in live : n \in gen[c]})
    + Cardinality({t \in Thread : n \in queue[t] \cup taken[t] \cup keep[t] \cup disposing[t]})
    + Cardinality({t \in Thread : creating[t].node # None /\ Creator[creating[t].node] = n})
    + Cardinality({t \in Thread : rising[t] = n})
    + (IF Counted THEN CHeld(n) ELSE 0)
    + Cardinality({t \in Thread : running[t] = n})
    + (IF AtWork = {} THEN 0 ELSE Cardinality({a \in arriving : n \in {a[1], a[2]}}))
Refs(n) == RefsT(n, Torn)

\* A node whose last strong reference has gone can no longer be upgraded, though its Drop has not run.
Vis == LET Tn == Torn IN {n \in live : RefsT(n, Tn) > 0}
\* n \in Vis, without building Vis.
Visible(n) == n \in live /\ Refs(n) > 0

\* Edges support flows along: parent to child, creator to generation, writer to target.
\* Over the visible nodes V, which callers compute once per step (TLC does not cache Vis).
SuccIn(n, V) == {c \in V : n \in PP(c)} \cup (gen[n] \cap V) \cup (Targets[n] \cap V)
\* With Counted, a writer's edges support from when its creation returns, as its handle does.
RegDone == IF Counted THEN reg \ {creating[t].node : t \in Thread} ELSE reg
PredIn(n, V) == (PP(n) \cap V) \cup {w \in RegDone \cap V : n \in Targets[w]} \cup ({heldBy[n]} \cap V)

\* Nodes that depend on one of the scoped nodes sc that A does not hold, directly or through nodes A does not hold.
BelowScoped(A, sc) ==
    LET U[n \in Node] == n \notin A /\ \E p \in PP(n) : (p \in sc /\ p \notin A) \/ U[p] \/ p \in blocking \cap closed
    IN {n \in Node : U[n]}
\* The nodes a scoped one blocks. A node on its last emission is one A holds: it passes the block on once it ends.
BlockedBy(A) == BelowScoped(A, scoped) \ A

RECURSIVE FixIn(_, _, _)
\* The least superset of S that holds every node of Elig with a predecessor in it.
FixIn(S, Elig, V) ==
    LET U == S \cup {n \in Elig : PredIn(n, V) \cap S # {}} IN IF U = S THEN S ELSE FixIn(U, Elig, V)

\* Support from the anchors A, and from nodes counted as supported without a search.
SupportedBy(A, trusted) ==
    LET V == Vis
        B == BlockedBy(A)
    IN FixIn((A \cup trusted) \cap V, {n \in V : n \notin closed /\ n \notin scoped /\ n \notin B}, V)

\* What the specification means: a node with an outside handle anchors, unless it is a ghost.
TrueAnchors == {n \in Vis \ ghost : Total(hold, n) > 0} \cup ((oneMore \cap atwork) \ replaced)
TrueSup == SupportedBy(TrueAnchors, {})

\* With OneMore a handle being cloned may count or not: on a parent that lives, it has a node below a scoped one wait less.
HeldForSure == IF OneMore THEN TrueSup \cap SupportedBy(TrueAnchors \cup {n \in Vis \ ghost : anchors[n] # 0}, {}) ELSE TrueSup

\* What the engine reads: the anchor counts of nodes that are not ghosts.
AnchorsIn(V) == {n \in V \ ghost : anchors[n] # 0}
Anchors == AnchorsIn(Vis)

RECURSIVE DownIn(_, _, _)
\* S and what lies downstream of it, not entering Stop.
DownIn(S, Stop, V) ==
    LET U == S \cup {c \in UNION {SuccIn(m, V) : m \in S} : c \notin Stop}
    IN IF U = S THEN S ELSE DownIn(U, Stop, V)

\* What a walk from n holds again under the anchors A: n and the nodes downstream of it that support
\* would hold and does not, stopping at nodes it holds, ghosts, scoped nodes and nodes a scoped node blocks.
Rehold(n, A) ==
    LET V == Vis
        Stop == scoped \cup support \cup BlockedBy(A) \cup ghost
    IN {m \in DownIn({c \in SuccIn(n, V) : c \notin Stop}, Stop, V) \cup ({n} \ Stop) : Supportable(m)}

NeedsSweep(n, l) == n \in support \/ Targets[n] # {} \/ (\E c \in l : n \in PP(c)) \/ gen[n] # {}

Idle(t) == queue[t] = {} /\ taken[t] = {} /\ keep[t] = {} /\ creating[t].node = None /\ disposing[t] = {}
           /\ rising[t] = None
           /\ xing[t] = {} /\ todo[t] = NoTodo /\ cand[t] = {} /\ tr[t].ph = "none" /\ lend # t

\* A rise of n's count from zero that another thread has counted but not finished.
RisingOf(n) == \E u \in Thread : rising[u] = n

\* lifetime/support.rs raise_fallen: a parent that is an anchor supports the node, so nothing downstream
\* lost support through it. Only while no node has ever been scoped: a scoped node, or one below a
\* scoped node without handles, may lose support whatever its parents do.
PlainlySupported(n) == scoped = {} /\ \E p \in PP(n) : p \notin ghost /\ anchors[p] # 0 /\ Visible(p)
Outside(t) == Idle(t) /\ budget > 0 /\ budget' = budget - 1

-----------------------------------------------------------------------------
(* Outside actions. *)

Clone(t, n) ==
    /\ Outside(t)
    /\ hold[t][n] > 0 /\ hold[t][n] < MaxHandles
    /\ hold' = [hold EXCEPT ![t][n] = @ + 1]
    /\ anchors' = [anchors EXCEPT ![n] = @ + 1]
    /\ UNCHANGED <<made, live, leased, ended, support, letGo, heldBy, gen, hover, reg, scoped, bodies,
                   creating, queue, taken, keep, lock, snap, ghost, disposing, late, rising, dipped>>

Send(t, u, n) ==
    /\ Outside(t)
    /\ t # u /\ hold[t][n] > 0 /\ hold[u][n] < MaxHandles
    /\ hold' = [hold EXCEPT ![t][n] = @ - 1, ![u][n] = @ + 1]
    /\ UNCHANGED <<made, live, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg, scoped,
                   bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late,
                   rising, dipped>>

\* The last anchoring handle's drop raises a starting point; the sweep runs once the step ends.
Drop(t, n) ==
    /\ Outside(t)
    /\ hold[t][n] > 0
    /\ hold' = [hold EXCEPT ![t][n] = @ - 1]
    /\ anchors' = [anchors EXCEPT ![n] = @ - 1]
    /\ queue' = [queue EXCEPT ![t] =
                    IF anchors[n] = 1 /\ NeedsSweep(n, live) /\ ~(SkipSupported /\ PlainlySupported(n))
                    THEN @ \cup {n} ELSE @]
    /\ dipped' = IF FastRise /\ lock # None /\ anchors[n] = 1 THEN dipped \cup {n} ELSE dipped
    /\ UNCHANGED <<made, live, leased, ended, support, letGo, heldBy, gen, hover, reg, scoped, bodies,
                   creating, taken, keep, lock, snap, ghost, disposing, late, rising>>

\* A count that rises from zero does so under the sweep lock, which then walks from the node if
\* support has let go of anything still alive; a ghost's count rises without a walk.
Rise(R) ==
    LET A == Anchors \cup R
    IN \E re \in {IF letGo # {} THEN UNION {Rehold(n, A) : n \in R} ELSE {}} :
       /\ support' = support \cup re
       /\ letGo' = letGo \ re

\* A body clones a handle it captured: an outside handle from then on.
BodyClone(t, w, n) ==
    /\ Outside(t)
    /\ n \in Captures(w) /\ hold[t][n] < MaxHandles /\ w \notin Torn /\ Visible(w)
    /\ anchors' = [anchors EXCEPT ![n] = @ + 1]
    /\ CASE anchors[n] # 0 /\ ~(FastRise /\ RisingOf(n)) ->
              hold' = [hold EXCEPT ![t][n] = @ + 1] /\ UNCHANGED <<support, letGo, rising>>
         \* Counted at once, without the lock; RiseEnd finishes the rise.
         [] FastRise /\ anchors[n] = 0 ->
              rising' = [rising EXCEPT ![t] = n] /\ UNCHANGED <<hold, support, letGo>>
         \* From zero with the lock, or onto a rise another thread has not finished: under the lock,
         \* walking as that rise would.
         [] OTHER ->
              /\ lock = None /\ Rise({n} \ ghost)
              /\ hold' = [hold EXCEPT ![t][n] = @ + 1]
              /\ UNCHANGED rising
    /\ UNCHANGED <<made, live, leased, ended, heldBy, gen, hover, reg, scoped, bodies, creating, queue,
                   taken, keep, lock, snap, ghost, disposing, late, dipped>>

\* Sweep engine, before counted support: lifetime/support.rs add_anchors, after a count rose from zero
\* without the lock: it reads SWEEPING, then LET_GO, both after its add. With neither set it is
\* done; otherwise it waits for the lock and walks under it. The handle is the caller's only once
\* the rise is done.
RiseEnd(t) ==
    /\ rising[t] # None
    /\ LET n == rising[t] IN
       /\ hold' = [hold EXCEPT ![t][n] = @ + 1]
       /\ rising' = [rising EXCEPT ![t] = None]
       /\ IF lock = None /\ letGo = {}
          THEN UNCHANGED <<support, letGo>>
          ELSE lock = None /\ Rise({n} \ ghost)
    /\ UNCHANGED <<made, live, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies, creating,
                   queue, taken, keep, lock, snap, ghost, disposing, late, budget, dipped>>

\* A leased handle dropped while the lease runs counts nowhere.
LeasedDrop(t, n) ==
    /\ Outside(t)
    /\ ~ended /\ leased[t][n] > 0
    /\ leased' = [leased EXCEPT ![t][n] = @ - 1]
    /\ UNCHANGED <<made, live, hold, ended, anchors, support, letGo, heldBy, gen, hover, reg, scoped,
                   bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late,
                   rising, dipped>>

\* The block ends: under the lease's lock, every leased handle still alive counts as an outside
\* handle before any of them can be dropped as one.
LeaseEnd(t) ==
    /\ Outside(t)
    /\ ~ended
    /\ LET add(n) == Total(leased, n)
           \* A lease's rises always take the lock, as do additions onto a rise not finished.
           rises == {n \in Node \ ghost : add(n) > 0 /\ (anchors[n] = 0 \/ (FastRise /\ RisingOf(n)))}
       IN /\ lock = None \/ \A n \in Node : add(n) > 0 => anchors[n] # 0 /\ ~(FastRise /\ RisingOf(n))
          /\ anchors' = [n \in Node |-> anchors[n] + add(n)]
          /\ Rise(rises)
    /\ hold' = [u \in Thread |-> [n \in Node |-> hold[u][n] + leased[u][n]]]
    /\ leased' = [u \in Thread |-> [n \in Node |-> 0]]
    /\ ended' = TRUE
    /\ UNCHANGED <<made, live, heldBy, gen, hover, reg, scoped, bodies, creating, queue, taken, keep, lock,
                   snap, ghost, disposing, late, rising, dipped>>

\* lifetime/support.rs scope: support and the creator let go of the node, wherever the creator holds
\* it, and it is a starting point.
Scope(t, n) ==
    /\ Outside(t)
    /\ n \in Scopable /\ n \notin scoped /\ hold[t][n] > 0
    /\ scoped' = scoped \cup {n}
    /\ support' = support \ {n}
    /\ heldBy' = [heldBy EXCEPT ![n] = None]
    /\ gen' = IF heldBy[n] # None THEN [gen EXCEPT ![heldBy[n]] = @ \ {n}] ELSE gen
    /\ hover' = IF heldBy[n] # None THEN [hover EXCEPT ![heldBy[n]] = @ \ {n}] ELSE hover
    /\ queue' = [queue EXCEPT ![t] =
                    IF Targets[n] # {} \/ (\E c \in live : n \in PP(c)) \/ gen[n] # {}
                    THEN @ \cup {n} ELSE @]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, letGo, reg, bodies, creating, taken,
                   keep, lock, snap, ghost, disposing, late, rising, dipped>>

\* A creator's next run releases its generation: each unkeyed member loses its creation edge and is a
\* starting point; keyed members join the holdover, still held (graph/scheduling take_generation).
CreatorRun(t, c) ==
    /\ Outside(t)
    /\ gen[c] \ hover[c] # {} /\ c \notin ghost /\ Visible(c)
    /\ LET rel == gen[c] \ Keyed IN
       /\ heldBy' = [n \in Node |-> IF n \in rel THEN None ELSE heldBy[n]]
       /\ gen' = [gen EXCEPT ![c] = @ \cap Keyed]
       /\ hover' = [hover EXCEPT ![c] = gen[c] \cap Keyed]
       /\ queue' = [queue EXCEPT ![t] = @ \cup {m \in rel : NeedsSweep(m, live)}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, reg, scoped, bodies,
                   creating, taken, keep, lock, snap, ghost, disposing, late, rising, dipped>>

\* expand/keyed.rs reclaim: the creator's run creates the key again and takes the node back.
Reclaim(t, c, n) ==
    /\ Outside(t)
    /\ n \in hover[c]
    /\ hover' = [hover EXCEPT ![c] = @ \ {n}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, reg, scoped,
                   bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late,
                   rising, dipped>>

\* protocol/lifecycle.rs finalize: the run ended without a successor, and what it did not reclaim
\* is released.
RunEnd(t, c) ==
    /\ Outside(t)
    /\ hover[c] # {}
    /\ LET rel == hover[c] IN
       /\ heldBy' = [n \in Node |-> IF n \in rel THEN None ELSE heldBy[n]]
       /\ gen' = [gen EXCEPT ![c] = @ \ rel]
       /\ hover' = [hover EXCEPT ![c] = {}]
       /\ queue' = [queue EXCEPT ![t] = @ \cup {m \in rel : NeedsSweep(m, live)}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, reg, scoped, bodies,
                   creating, taken, keep, lock, snap, ghost, disposing, late, rising, dipped>>

\* expand/create.rs: the node, linked to its parents, with its handle; its creator's run, or the creating
\* code, holds what its body captures and the creator while it is created. A node whose parents are
\* all torn-down ghosts is disposed of once it is made; one linked to a ghost not torn down yet is left
\* to that ghost's teardown.
CreateAlloc(t, n) ==
    /\ Outside(t)
    /\ n \notin made
    /\ \A x \in Captures(n) \cup Parents[n] : Visible(x)
    /\ Creator[n] = None \/ Visible(Creator[n])
    /\ made' = made \cup {n}
    /\ live' = live \cup {n}
    /\ anchors' = [anchors EXCEPT ![n] = 1]
    /\ hold' = [hold EXCEPT ![t][n] = 1]
    /\ creating' = [creating EXCEPT ![t] = [node |-> n, step |-> "hold",
                                            orphan |-> Parents[n] # {} /\ Parents[n] \subseteq Torn]]
    /\ late' = [u \in Thread |-> IF Parents[n] \cap disposing[u] # {} THEN late[u] \cup {n} ELSE late[u]]
    /\ UNCHANGED <<leased, ended, support, letGo, heldBy, gen, hover, reg, scoped, bodies, queue, taken,
                   keep, lock, snap, ghost, disposing, rising, dipped>>

NoCreation == [node |-> None, step |-> "none", orphan |-> FALSE]
AfterHold(c) == IF c.orphan THEN [c EXCEPT !.step = "orphan"] ELSE NoCreation
\* With Counted, a creation stays under way until its handle is the caller's.
AfterHoldC(c) == IF c.orphan THEN [c EXCEPT !.step = "orphan"] ELSE [c EXCEPT !.step = "done"]
CreationDone(t) == creating[t].step \in {"none", "done"}

\* The creator's generation, unless the creator was torn down, then support's self-reference, unless
\* disposal made the node a ghost meanwhile.
CreateHold(t) ==
    /\ creating[t].node # None /\ creating[t].step = "hold"
    /\ LET n == creating[t].node
           c == Creator[n]
           held == c # None /\ c \notin Torn
       IN /\ heldBy' = IF held THEN [heldBy EXCEPT ![n] = c] ELSE heldBy
          /\ gen' = IF held THEN [gen EXCEPT ![c] = @ \cup {n}] ELSE gen
          /\ support' = IF Supportable(n) /\ n \notin ghost THEN support \cup {n} ELSE support
          /\ creating' = [creating EXCEPT ![t] =
                            IF Targets[n] = {} THEN AfterHold(creating[t]) ELSE [@ EXCEPT !.step = "register"]]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, letGo, hover, reg, scoped, bodies, queue,
                   taken, keep, lock, snap, ghost, disposing, late, budget, rising, dipped>>

\* Under the sweep lock, the writer joins its targets' writer lists and, if it is supported, holds
\* again what support let go of downstream.
CreateRegister(t) ==
    /\ creating[t].node # None /\ creating[t].step = "register" /\ lock = None
    /\ LET n == creating[t].node
       IN \E re \in {IF letGo # {} /\ n \in SupportedBy(Anchors, {}) THEN Rehold(n, Anchors) ELSE {}} :
          /\ reg' = reg \cup {n}
          /\ support' = support \cup re
          /\ letGo' = letGo \ re
    /\ creating' = [creating EXCEPT ![t] = AfterHold(creating[t])]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, scoped, bodies, queue,
                   taken, keep, lock, snap, ghost, disposing, late, budget, rising, dipped>>

\* lifetime/dispose.rs: the node and the descendants, in NodeId order, whose parents are all freed or
\* ghosts become ghosts, which are never anchors from then on.
Kids(n) == {c \in live : n \in PP(c)}
RECURSIVE Desc(_)
Desc(n) == Kids(n) \cup UNION {Desc(c) : c \in Kids(n)}
RECURSIVE FreeWalk(_, _)
FreeWalk(cs, fs) ==
    IF cs = {} THEN fs
    ELSE LET x == Least(cs)
             free == x \notin ghost /\ \A q \in Parents[x] : q \in fs \/ q \in ghost
         IN FreeWalk(cs \ {x}, IF free THEN fs \cup {x} ELSE fs)

\* With OneMore the node stops alone, and its descendants go by their own support.
DisposeMark(t, r) ==
    /\ Outside(t)
    /\ r \in Disposable /\ hold[t][r] > 0 /\ r \notin ghost /\ Visible(r)
    /\ LET F == IF OneMore THEN {r} ELSE FreeWalk(Desc(r), {r}) IN
       /\ ghost' = ghost \cup F
       /\ disposing' = [disposing EXCEPT ![t] = F]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg,
                   scoped, bodies, creating, queue, taken, keep, lock, snap, late, rising, dipped>>

\* Tearing the ghosts down: each drops its support and its body, leaves its parents, and releases its
\* generation, keyed nodes and holdover; the members, the ghosts' targets and the surviving
\* descendants are starting points, swept once the operation ends.
TearDown(t, F, surv) ==
    LET members == UNION {gen[f] : f \in F}
        torn == Torn \cup F
        PP2(c) == IF c \in torn THEN {} ELSE Parents[c]
        Needs(x) == (x \in support \ F) \/ Targets[x] # {} \/ (\E c \in live : x \in PP2(c))
                    \/ (x \notin F /\ gen[x] # {})
        raised == {x \in members \cup ((UNION {Targets[f] : f \in F}) \cap Vis) \cup surv : Needs(x)}
    IN /\ support' = support \ F
       /\ heldBy' = [m \in Node |-> IF m \in members THEN None ELSE heldBy[m]]
       /\ gen' = [c \in Node |-> IF c \in F THEN {} ELSE gen[c]]
       /\ hover' = [c \in Node |-> IF c \in F THEN {} ELSE hover[c]]
       /\ bodies' = bodies \cup {f \in F : Captures(f) # {}}
       /\ queue' = [queue EXCEPT ![t] = @ \cup raised]

\* The children linked to the ghosts after the walk, before they closed, are handled as the walk would
\* have handled them: one whose parents are all ghosts is disposed of too, and the others survive.
DisposeTear(t) ==
    /\ disposing[t] # {}
    /\ LET F == disposing[t]
           O == {c \in late[t] \cap live : c \notin ghost /\ Parents[c] \subseteq ghost}
           G == UNION {FreeWalk(Desc(o), {o}) : o \in O}
       IN /\ ghost' = ghost \cup G
          /\ TearDown(t, F \cup G, (UNION {Desc(f) : f \in F \cup G}) \ (ghost \cup G))
    /\ disposing' = [disposing EXCEPT ![t] = {}]
    /\ late' = [late EXCEPT ![t] = {}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, letGo, reg, scoped, creating, taken, keep,
                   lock, snap, budget, rising, dipped>>

\* dispose_unchecked on a new node whose parents are all ghosts.
CreateOrphan(t) ==
    /\ creating[t].node # None /\ creating[t].step = "orphan"
    /\ LET n == creating[t].node IN
       /\ ghost' = ghost \cup {n}
       /\ TearDown(t, {n}, {})
    /\ creating' = [creating EXCEPT ![t] = NoCreation]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, letGo, reg, scoped, taken, keep, lock, snap,
                   disposing, late, budget, rising, dipped>>

-----------------------------------------------------------------------------
(* lithia's own steps. *)

\* graph/node.rs Drop on the thread that let go of the last reference: it leaves its parents, its body
\* is queued to drop unless disposal dropped it, its targets are starting points, and its generation,
\* keyed nodes and holdover are released.
Free(t, n) ==
    /\ n \in live /\ Refs(n) = 0
    /\ LET l == live \ {n}
           members == gen[n]
           raised == {x \in (Targets[n] \cap Vis) \cup members : NeedsSweep(x, l)}
       IN /\ live' = l
          /\ heldBy' = [m \in Node |-> IF m \in members THEN None ELSE heldBy[m]]
          /\ gen' = [gen EXCEPT ![n] = {}]
          /\ hover' = [hover EXCEPT ![n] = {}]
          /\ queue' = [queue EXCEPT ![t] = @ \cup raised]
    /\ letGo' = letGo \ {n}
    /\ reg' = reg \ {n}
    /\ bodies' = IF Captures(n) # {} /\ n \notin Torn THEN bodies \cup {n} ELSE bodies
    /\ UNCHANGED <<made, hold, leased, ended, anchors, support, scoped, creating, taken, keep,
                   lock, snap, ghost, disposing, late, budget, rising, dipped>>

\* The blocking pool drops a freed node's body, and the handles it captured.
BodyDrop(w) ==
    /\ w \in bodies
    /\ bodies' = bodies \ {w}
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg,
                   scoped, creating, queue, taken, keep, lock, snap, ghost, disposing, late, budget,
                   rising, dipped>>

SweepBegin(t) ==
    /\ queue[t] # {} /\ taken[t] = {} /\ keep[t] = {} /\ creating[t].node = None /\ disposing[t] = {}
    /\ lock = None
    /\ lock' = t
    /\ taken' = [taken EXCEPT ![t] = queue[t]]
    /\ queue' = [queue EXCEPT ![t] = {}]
    /\ snap' = Anchors
    /\ dipped' = IF FastRise THEN {n \in made : n \notin Anchors} ELSE {}
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg,
                   scoped, bodies, creating, keep, ghost, disposing, late, budget, rising>>

\* Sweep engine, before counted support: lifetime/support.rs sweep. It reads each count at some
\* point while it runs: any anchor that fell may still count, and with FastRise any count that was
\* zero during it may still read zero. A start's exact check may give up. With TrustStarts, while
\* no writer is registered, the check counts a node support holds as supported unless it is the
\* start itself (ANY_WRITER): without writer edges support flows only from older nodes to newer
\* ones, so nothing behind a start lies downstream of it.
SweepEnd(t) ==
    /\ lock = t
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E V \in {Vis} : \E An \in {AnchorsIn(V)} :
       \E fell \in SUBSET (snap \ An), gaveUp \in SUBSET taken[t],
            rose \in SUBSET (IF FastRise THEN An \cap dipped ELSE {}) :
         LET A == ((An \ rose) \cup fell) \cap V
             B == BlockedBy(A)
             Elig == {n \in V : n \notin scoped /\ n \notin B}
             exact == FixIn(A, Elig, V)
             still == IF TrustStarts /\ reg = {}
                      THEN {s \in taken[t] : s \in FixIn(A \cup ((support \cap V) \ {s}), Elig, V)}
                      ELSE exact
             lost == (taken[t] \ still) \cup (gaveUp \ A)
         IN \E R \in {DownIn(lost, A, V)} :
         LET sup == FixIn(A \cup ((support \cap V) \ R), Elig, V)
         IN \E L \in {{n \in R : n \in support /\ n \notin sup}} :
            /\ support' = support \ L
            /\ letGo' = letGo \cup L
            /\ keep' = [keep EXCEPT ![t] = taken[t] \cup R]
    /\ taken' = [taken EXCEPT ![t] = {}]
    /\ lock' = None
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies,
                   creating, queue, snap, ghost, disposing, late, budget, rising, dipped>>

\* After the lock, the sweep drops the references it held, which may free nodes.
KeepDrop(t) ==
    /\ keep[t] # {} /\ lock # t
    /\ keep' = [keep EXCEPT ![t] = {}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg,
                   scoped, bodies, creating, queue, taken, lock, snap, ghost, disposing, late, budget,
                   rising, dipped>>

-----------------------------------------------------------------------------
(* Counted support (Counted): design option B of research/ownership. Each node keeps a support    *)
(* count; a count that reaches zero lets its node go at once, under the node's own lock, and takes *)
(* one from each node its edges reach. Two marks, set once, say which nodes may lie on a support    *)
(* loop; a decrement that leaves such a node above zero makes it a candidate, and a trial deletion  *)
(* at the end of the thread's operation lets go of the loops it finds. No sweep lock.               *)

\* The nodes above and below n by parent and creation edges, n among them (constants).
RECURSIVE AncOf(_)
AncOf(n) == {n} \cup UNION {AncOf(p) : p \in Parents[n] \cup ({Creator[n]} \ {None})}
AncF == [n \in Node |-> AncOf(n)]
RECURSIVE DescOf(_)
DescOf(n) == {n} \cup UNION {DescOf(c) : c \in {m \in Node : n \in Parents[m] \/ Creator[m] = n}}
DescF == [n \in Node |-> DescOf(n)]

\* The support edges out of n that a count records: to its children, its generation and holdover, and
\* its targets once it is registered. A scoped node's in-edges do not count.
OutE(n) == ({c \in live : n \in PP(c)} \cup gen[n] \cup (IF n \in reg THEN Targets[n] \cap live ELSE {})) \ scoped
InE(n) == IF n \in scoped THEN {}
          ELSE (PP(n) \cup {w \in reg : n \in Targets[w]} \cup {heldBy[n]}) \cap live
\* Nodes with both marks: only these can lie on a support loop.
Looped == wa \cap wb
AnchorBit(n) == IF anchors[n] # 0 THEN 1 ELSE 0
\* With OneMore: a node nothing can change any more, though a handle holds it. Each parent was disposed of, or has ended, or
\* is such a node itself, at rest, its last value delivered. Not one being created, whose first run is to come, nor one its
\* creator holds under its key: that creator's next run may refresh it.
CannotChange(n) ==
    LET C[m \in Node] == /\ m \in Body /\ Parents[m] # {}
                         /\ m \in Keyed => heldBy[m] = None
                         /\ \A t \in Thread : creating[t].node # m
                         /\ \A p \in Parents[m] : p \in Torn \/ (C[p] /\ p \notin atwork /\ \A a \in arriving : a[1] # p)
    IN OneMore /\ ghost # {} /\ C[n]

\* The nodes a scoped one keeps from what reaches them otherwise, with the anchor counts an: a parent of theirs blocks. A node
\* starts to block as it is settled without support, scoped or blocked itself, and stops as it is settled again, never
\* before: a handle that comes back to it changes what reads it only once its rise has come there.
BlockedOf(an) == IF blocking = {} THEN {} ELSE {n \in Node : an[n] = 0 /\ PP(n) \cap blocking # {}}

\* A value of n is under way to its readers.
Delivering(n) == \E a \in arriving : a[1] = n
\* What a node's state should be, read under its lock. With OneMore, what delivers a scoped node's value holds the node until
\* its readers are told: a hold that support reads and a run's start does not (DeclinesRun).
Want(n) == /\ n \notin ghost
           /\ IF n \in scoped THEN anchors[n] # 0 \/ (OneMore /\ Delivering(n)) ELSE cnt[n] > 0 /\ n \notin BlockedOf(anchors)

\* A decrement that leaves a looped node above zero makes it a candidate, unless something outside
\* every loop still counts it: an anchor, or an in-edge from a supported node that is not looped.
IsCand(n, an, sp) == n \in Looped /\ an[n] = 0 /\ ~\E p \in InE(n) : p \in sp /\ p \notin Looped

\* The nodes whose creator or handles ask for no last emission: replaced ones, and scoped ones with a body. A scoped
\* source goes once what was written to it is delivered, and a node that reads a scoped one didn't opt out.
AskedToGo == replaced \cup (scoped \cap Body)
\* The scoped nodes with a body whose last handle is gone: their runs are cancelled.
Cancelled == {n \in scoped \cap Body : anchors[n] = 0}
\* With OneMore: a node at work that nothing reaches is kept, unless it was asked to go.
KeptAtWork(n) == OneMore /\ n \in atwork /\ n \notin ghost \cup AskedToGo
\* The nodes at work that a step leaves with nothing that can change them: each has one more emission, whatever holds it.
NewlyConstant == {c \in (atwork' \cap supd') \ (replaced' \cup Cancelled') : CannotChange(c)' /\ (c \notin atwork \/ ~CannotChange(c))}
\* Whether n, settled as support holds sp, blocks what reads it, and the crossings of those that this changes something for.
\* One that ended blocks for good.
Blocks(n, sp) == IF n \in closed THEN n \in blocking
                 ELSE /\ n \notin sp \cup ghost
                      /\ n \in scoped \/ (anchors[n] = 0 /\ PP(n) \cap blocking # {})
BlockBelow(n, sp) == IF Blocks(n, sp) # (n \in blocking)
                     THEN {<<m, 0>> : m \in {c \in live : n \in PP(c) /\ anchors[c] = 0}} ELSE {}
\* What a node's state should be, as Want has it or because it is at work.
Keep(n) == Want(n) \/ KeptAtWork(n)

\* A crossing <<n, d>> brings n in line with its count, read under the lock, whichever way d the atomic change went that
\* left it. With OneMore, one whose node a trial has claimed is the trial's (CSync).
SyncUp(n) == Keep(n) /\ n \notin supd
SyncDown(n) == ~Keep(n) /\ n \in supd

\* With OneMore: whether settling n lifts its one more emission, as its count is above zero and something can change it. In a
\* loop that count may be the loop's own, so the node is a candidate then, and a trial that finds the loop unfed gives it one
\* again.
Lifted(n) == n \in oneMore /\ Want(n) /\ ~CannotChange(n)
TriedAgain(n) == IF Lifted(n) /\ IsCand(n, anchors, supd) THEN {n} ELSE {}
\* With OneMore a trial settles what it has claimed, once it has marked all that it marks: a node lifted before that
\* would hide from a rise those that are marked after it.
\* Who holds a node's lock between two steps: a thread, or whoever lifts its mark.
Unmarking == -1
Unlocked(n) == locked[n] = None
HoldsNoLock(t) == \A n \in InSteps : locked[n] # t
LeftToTrial(x) == mark[x[1]] # None /\ (SyncUp(x[1]) \/ SyncDown(x[1]) \/ Lifted(x[1]))

\* The nodes of W an increment has left a flag on.
Flagged(W) == (UNION {fl[u] : u \in Thread}) \cap W

\* An increment brings the node in line itself when its count was zero, or when its state is behind
\* its count: a crossing up that another thread has counted and not made yet. With OneMore it lifts a node's one more
\* emission too: a trial gave that to a loop's nodes, whose counts are not zero.
Behind(n) == cnt[n] = 0 \/ n \notin supd \/ n \in oneMore

Push(td, S, up) ==
    [n \in Node |-> IF n \notin S THEN td[n]
                    ELSE IF up THEN [td[n] EXCEPT !.up = @ + 1] ELSE [td[n] EXCEPT !.dn = @ + 1]]
PushK(td, k) == [n \in Node |-> [td[n] EXCEPT !.dn = @ + k[n]]]
Delta(S, d) == [m \in Node |-> IF m \in S THEN d ELSE 0]

\* An atomic change of each count m by k[m] on thread t, and what it leaves: a crossing for a count that
\* falls to zero or an increment that finds its node behind, a candidate, or a flag on a claimed node.
\* sp: the supported nodes after the step; xr and xa: crossings the step takes off t's list and adds to it.
\* A scoped node's count is its anchor alone.
ApplyKX(t, k, sp, xr, xa) ==
    \E up \in {{m \in Node : k[m] > 0 /\ m \notin scoped}}, dn \in {{m \in Node : k[m] < 0 /\ m \notin scoped}} :
    /\ cnt' = [m \in Node |-> IF m \in up \cup dn THEN cnt[m] + k[m] ELSE cnt[m]]
    /\ fl' = [fl EXCEPT ![t] = @ \cup {m \in up : mark[m] # None}]
    /\ xing' = [xing EXCEPT ![t] = (@ \ xr) \cup xa \cup {<<m, 1>> : m \in {u \in up : mark[u] = None /\ Behind(u)}}
                                        \cup {<<m, -1>> : m \in {u \in dn : cnt[u] + k[u] = 0}}]
    /\ cand' = [cand EXCEPT ![t] = @ \cup {m \in dn : cnt[m] + k[m] > 0 /\ IsCand(m, anchors, sp)}]

ApplyK(t, k, sp, xr) == ApplyKX(t, k, sp, xr, {})

\* H1: a crossing makes the changes it gathers, d on each node of S, before it releases its node's lock,
\* so a cascade's work is never on a thread's list alone: what it has not crossed yet is lagging.
Gathered(t, S, d, sp, xr) == ApplyKX(t, Delta(S, d), sp, xr, {}) /\ UNCHANGED todo

\* A node whose state is behind its count: a crossing up counted and not made yet. With OneMore, a node that still has
\* its one more emission lags too, once a handle or a supported node without one reaches it, unless it can't change any more.
Lagging(m) == \/ m \notin supd /\ Want(m)
              \/ /\ m \in oneMore /\ ~CannotChange(m)
                 /\ \/ anchors[m] > 0
                    \/ /\ \E p \in InE(m) \cap supd : p \notin oneMore \/ (CannotChange(p) /\ Want(p))
                       /\ m \notin BlockedOf(anchors)
\* Marked with a cascade in flight, or claimed: a trial may have let go of what a claimed node reaches.
InFlight(m) == m \in inflt \/ mark[m] # None
RECURSIVE BelowF(_, _)
BelowF(S, acc) ==
    LET nx == (UNION {OutE(m) : m \in {u \in S \cap supd : InFlight(u)}}) \ acc IN
    IF nx = {} THEN acc ELSE BelowF(nx, acc \cup nx)
\* What a rise from the nodes S walks to finish the cascades below it: S, and below each supported node it
\* meets that is marked with a cascade in flight. Where nothing is marked it stops at S.
Below(S) == BelowF(S, S)
\* A crossing up of n whose increments leave a node of S behind marks n. With OneMore so does one that finds another
\* thread's cascade in flight below: a node behind there may be at work, and end before that cascade comes to it.
MarkIf(n, S) == IF \E u \in S \ scoped : u \notin supd \/ u \in oneMore \/ InFlight(u) THEN inflt \cup {n} ELSE inflt
\* A mark is lifted once nothing its edges reach lags or is marked.
Settled(m) == m \notin live \/ \A c \in OutE(m) : ~Lagging(c) /\ ~InFlight(c)
\* A node a trial has claimed is the trial's: the trial carries out what reaches it.
Helpable(m) == Lagging(m) /\ mark[m] = None /\ Visible(m)
\* With OneMore: one it has claimed that a rise is to bring in line. The rise leaves a flag, and waits for the trial.
Flaggable(m) == Lagging(m) /\ mark[m] # None /\ Visible(m)
\* A rise not done and not waiting onto another, or a lease's end, and whether it has finished below.
RiseOp(t) == (rising[t] # None /\ t \notin onto) \/ lend = t
Finished(t) == ~\E m \in Below(rs[t]) : Helpable(m) \/ Flaggable(m)

\* An atomic decrement of n's count on thread t, then a crossing to zero or a candidate; ex: crossings
\* the same step adds.
Dec(t, n, an, ex) ==
    /\ cnt' = [cnt EXCEPT ![n] = @ - 1]
    /\ xing' = [xing EXCEPT ![t] = @ \cup ex \cup (IF cnt[n] = 1 THEN {<<n, -1>>} ELSE {})]
    /\ cand' = [cand EXCEPT ![t] = IF cnt[n] > 1 /\ IsCand(n, an, supd) THEN @ \cup {n} ELSE @]

\* Where work is modelled, a body does something only while its node is at work, and nothing after its last emission.
\* With Runs too, a body whose run is due does nothing before the run starts, but for an older run still under way.
BodyRuns(n) == /\ n \in AtWork => n \in atwork /\ (n \in due => n \in overtaken) /\ ~(n \in oneMore /\ emitted[n] > 0)
               /\ OneMore => \A t \in Thread : creating[t].node # n
\* What a creator that is gone leaves behind is settled once, as nodes like any other: <<m, 0>> for each.
SettleLeft(S) == IF OneMore THEN {<<m, 0>> : m \in S} ELSE {}

\* The thread's operation is done but for its trials.
OpDone(t) == /\ xing[t] = {} /\ todo[t] = NoTodo /\ rising[t] = None
             /\ creating[t].node = None /\ disposing[t] = {}

\* A rise, or a creation, is done once the changes it gathered are made and every trial it left a flag
\* with has carried it out: only then is the handle the caller's.
RiseDone(t) == xing[t] = {} /\ todo[t] = NoTodo /\ fl[t] = {}
\* A rise of n's count from zero by a body's clone or a creation, or by a lease's end, not done.
CloneRiseUnder(n) == \E u \in Thread : rising[u] = n /\ u \notin onto
RiseUnder(n) == CloneRiseUnder(n) \/ (lend # None /\ Total(leased, n) > 0)

\* The last anchoring handle's drop takes one from the node's count.
CDrop(t, n) ==
    /\ Outside(t)
    /\ hold[t][n] > 0
    /\ hold' = [hold EXCEPT ![t][n] = @ - 1]
    /\ anchors' = [anchors EXCEPT ![n] = @ - 1]
    /\ IF anchors[n] = 1 THEN Dec(t, n, anchors', IF n \in BlockedOf(anchors') THEN {<<n, 0>>} ELSE {})
       ELSE UNCHANGED <<cnt, xing, cand>>
    /\ UNCHANGED <<made, live, leased, ended, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, disposing, late, rising, swept, supd, wa, wb, todo, tr, mark, fl, lend, onto, rs, inflt,
                   locked>>

\* A body clones a handle it captured. From zero the count rises and, after a fence, the rise reads
\* the node's mark: a claimed node is left to its trial with a flag; otherwise the rise brings the
\* node in line itself. The handle is the caller's once the rise is done (CRiseEnd).
CBodyClone(t, w, n) ==
    /\ Outside(t)
    /\ n \in Captures(w) /\ hold[t][n] < MaxHandles /\ w \notin Torn /\ Visible(w)
    /\ BodyRuns(w)
    /\ anchors' = [anchors EXCEPT ![n] = @ + 1]
    /\ CASE anchors[n] # 0 /\ ~RiseUnder(n) ->
              hold' = [hold EXCEPT ![t][n] = @ + 1] /\ UNCHANGED <<cnt, rising, xing, fl, onto, rs>>
         \* Onto a rise not done: the handle is the caller's once that rise is done.
         [] anchors[n] # 0 ->
              /\ rising' = [rising EXCEPT ![t] = n]
              /\ onto' = onto \cup {t}
              /\ UNCHANGED <<cnt, hold, xing, fl, rs>>
         [] OTHER ->
            /\ cnt' = [cnt EXCEPT ![n] = @ + 1]
            /\ rising' = [rising EXCEPT ![t] = n]
            /\ rs' = [rs EXCEPT ![t] = {n}]
            /\ IF mark[n] # None
               THEN fl' = [fl EXCEPT ![t] = @ \cup {n}] /\ UNCHANGED xing
               ELSE xing' = [xing EXCEPT ![t] = @ \cup {<<n, 1>>}] /\ UNCHANGED fl
            /\ UNCHANGED <<hold, onto>>
    /\ UNCHANGED <<made, live, leased, ended, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, disposing, late, swept, supd, wa, wb, todo, cand, tr, mark, lend, inflt, locked>>

CRiseEnd(t) ==
    /\ rising[t] # None /\ CreationDone(t) /\ RiseDone(t) /\ Finished(t)
    /\ t \in onto => ~RiseUnder(rising[t])
    /\ hold' = [hold EXCEPT ![t][rising[t]] = @ + 1]
    /\ rs' = [rs EXCEPT ![t] = {}]
    /\ creating' = [creating EXCEPT ![t] = NoCreation]
    /\ rising' = [rising EXCEPT ![t] = None]
    /\ onto' = onto \ {t}
    /\ UNCHANGED <<made, live, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   ghost, disposing, late, budget, swept, cnt, supd, wa, wb, todo, xing, cand, tr,
                   mark, fl, lend, inflt, locked>>

\* The block ends: its handles count as anchors, and counts that rise from zero read marks as a
\* body's clone does. They are outside handles once those rises are done (CLeaseDone).
CLeaseEnd(t) ==
    /\ Outside(t)
    /\ ~ended
    /\ \E add \in {[n \in Node |-> Total(leased, n)]} :
       \E rises \in {{n \in Node : add[n] > 0 /\ anchors[n] = 0}} :
       /\ anchors' = [n \in Node |-> anchors[n] + add[n]]
       /\ cnt' = [n \in Node |-> IF n \in rises THEN cnt[n] + 1 ELSE cnt[n]]
       /\ rs' = [rs EXCEPT ![t] = rises]
       /\ fl' = [fl EXCEPT ![t] = @ \cup {n \in rises : mark[n] # None}]
       /\ xing' = [xing EXCEPT ![t] = @ \cup {<<n, 1>> : n \in {m \in rises : mark[m] = None /\ Behind(m)}}]
    /\ ended' = TRUE
    /\ lend' = t
    /\ UNCHANGED <<made, live, hold, leased, support, heldBy, gen, hover, reg, scoped, bodies, creating, ghost,
                   disposing, late, rising, swept, supd, wa, wb, todo, cand, tr, mark, onto, inflt, locked>>

CLeaseDone(t) ==
    /\ lend = t /\ RiseDone(t) /\ Finished(t)
    /\ rs' = [rs EXCEPT ![t] = {}]
    /\ \A n \in Node : Total(leased, n) > 0 => ~CloneRiseUnder(n)
    /\ hold' = [u \in Thread |-> [n \in Node |-> hold[u][n] + leased[u][n]]]
    /\ leased' = [u \in Thread |-> [n \in Node |-> 0]]
    /\ lend' = None
    /\ UNCHANGED <<made, live, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing, cand, tr,
                   mark, fl, onto, inflt, locked>>

\* Scoping: the node's in-edges stop counting, so its count is its anchor alone; its creator lets go
\* of it. Scoping a node that has ended changes nothing.
CScope(t, n) ==
    /\ Unlocked(n)
    /\ Outside(t) /\ n \notin closed
    /\ n \in Scopable /\ n \notin scoped /\ hold[t][n] > 0
    /\ scoped' = scoped \cup {n}
    /\ support' = support \ {n}
    /\ heldBy' = [heldBy EXCEPT ![n] = None]
    /\ gen' = IF heldBy[n] # None THEN [gen EXCEPT ![heldBy[n]] = @ \ {n}] ELSE gen
    /\ hover' = IF heldBy[n] # None THEN [hover EXCEPT ![heldBy[n]] = @ \ {n}] ELSE hover
    /\ cnt' = [cnt EXCEPT ![n] = 1]
    /\ xing' = [xing EXCEPT ![t] = @ \cup {<<n, 0>>}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, reg, bodies, creating, ghost, disposing, late,
                   rising, swept, supd, wa, wb, todo, cand, tr, mark, fl, lend, onto, rs, inflt, locked>>

\* A creator's next run releases its generation: one from each unkeyed member if the creator is
\* supported, read under its lock.
CCreatorRun(t, c) ==
    /\ Outside(t)
    /\ gen[c] \ hover[c] # {} /\ c \notin ghost /\ Visible(c) /\ BodyRuns(c) /\ Unlocked(c)
    /\ \E rel \in {gen[c] \ Keyed} :
       /\ heldBy' = [n \in Node |-> IF n \in rel THEN None ELSE heldBy[n]]
       /\ gen' = [gen EXCEPT ![c] = @ \cap Keyed]
       /\ hover' = [hover EXCEPT ![c] = gen[c] \cap Keyed]
       /\ IF c \in supd THEN ApplyK(t, Delta(rel, -1), supd, {}) ELSE UNCHANGED <<cnt, fl, xing, cand>>
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, reg, scoped, bodies, creating, ghost,
                   disposing, late, rising, swept, supd, wa, wb, todo, tr, mark, lend, onto, rs, inflt, locked>>

\* The run ended without a successor: the holdover it did not reclaim is released.
CRunEnd(t, c) ==
    /\ Outside(t) /\ Unlocked(c)
    /\ hover[c] # {}
    /\ \E rel \in {hover[c]} :
       /\ heldBy' = [n \in Node |-> IF n \in rel THEN None ELSE heldBy[n]]
       /\ gen' = [gen EXCEPT ![c] = @ \ rel]
       /\ hover' = [hover EXCEPT ![c] = {}]
       /\ IF c \in supd THEN ApplyK(t, Delta(rel, -1), supd, {})
          ELSE xing' = [xing EXCEPT ![t] = @ \cup SettleLeft(rel)] /\ UNCHANGED <<cnt, fl, cand>>
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, reg, scoped, bodies, creating, ghost,
                   disposing, late, rising, swept, supd, wa, wb, todo, tr, mark, lend, onto, rs, inflt, locked>>

\* The node counts its handle and each supported parent, read under that parent's lock as it
\* subscribes, and inherits written above from its parents. The handle is the caller's once the
\* creation is done (CRiseEnd).
CCreateAlloc(t, n) ==
    /\ Outside(t) /\ \A p \in Parents[n] : Unlocked(p)
    /\ n \notin made
    /\ \A x \in Captures(n) \cup Parents[n] : Visible(x)
    /\ Creator[n] = None \/ (Visible(Creator[n]) /\ BodyRuns(Creator[n]))
    /\ made' = made \cup {n}
    /\ live' = live \cup {n}
    /\ anchors' = [anchors EXCEPT ![n] = 1]
    /\ rising' = [rising EXCEPT ![t] = n]
    /\ creating' = [creating EXCEPT ![t] = [node |-> n, step |-> "hold",
                                            orphan |-> Parents[n] # {} /\ Parents[n] \subseteq Torn \ closed]]
    /\ late' = [u \in Thread |-> IF Parents[n] \cap disposing[u] # {} THEN late[u] \cup {n} ELSE late[u]]
    /\ cnt' = [cnt EXCEPT ![n] = 1 + Cardinality(Parents[n] \cap supd)]
    /\ supd' = supd \cup {n}
    /\ wa' = IF Parents[n] \cap wa # {} THEN wa \cup {n} ELSE wa
    /\ UNCHANGED <<hold, leased, ended, support, heldBy, gen, hover, reg, scoped, bodies, ghost, disposing,
                   swept, wb, todo, xing, cand, tr, mark, fl, lend, onto, rs, inflt, locked>>

\* The creator's generation, counted if the creator is supported, and its mark; then support's
\* self-reference, unless disposal made the node a ghost meanwhile.
CCreateHold(t) ==
    /\ creating[t].node # None /\ creating[t].step = "hold"
    /\ Creator[creating[t].node] \notin {n \in Node : ~Unlocked(n)}
    /\ \E n \in {creating[t].node} :
       \E c \in {Creator[n]} :
       \E held \in {c # None /\ c \notin Torn} :
          /\ heldBy' = IF held THEN [heldBy EXCEPT ![n] = c] ELSE heldBy
          /\ gen' = IF held THEN [gen EXCEPT ![c] = @ \cup {n}] ELSE gen
          /\ cnt' = IF held /\ c \in supd THEN [cnt EXCEPT ![n] = @ + 1] ELSE cnt
          /\ wa' = IF held /\ c \in wa THEN wa \cup {n} ELSE wa
          /\ support' = IF n \notin ghost /\ (Supportable(n) \/ (OneMore /\ ~held /\ c # None)) THEN support \cup {n} ELSE support
          /\ creating' = [creating EXCEPT ![t] =
                            IF Targets[n] = {} THEN AfterHoldC(creating[t]) ELSE [@ EXCEPT !.step = "register"]]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, hover, reg, scoped, bodies, ghost, disposing,
                   late, budget, rising, swept, supd, wb, todo, xing, cand, tr, mark, fl, lend, onto, rs, inflt,
                   locked>>

\* The writer joins each target's writer list under the target's lock, adding one to its count; the
\* marks spread, written above down from the targets and writes below up from the writer. An
\* increment reads the target's mark as a rise does.
CCreateRegister(t) ==
    /\ creating[t].node # None /\ creating[t].step = "register"
    /\ \E n \in {creating[t].node} :
       \E X \in {IF n \in supd THEN (Targets[n] \cap live) \ scoped ELSE {}} :
       /\ reg' = reg \cup {n}
       /\ wb' = wb \cup AncF[n]
       /\ wa' = wa \cup ((UNION {DescF[x] : x \in Targets[n]}) \cap made)
       /\ cnt' = [m \in Node |-> IF m \in X THEN cnt[m] + 1 ELSE cnt[m]]
       /\ rs' = [rs EXCEPT ![t] = @ \cup X]
       /\ fl' = [fl EXCEPT ![t] = @ \cup {m \in X : mark[m] # None}]
       /\ xing' = [xing EXCEPT ![t] = @ \cup {<<m, 1>> : m \in {x \in X : mark[x] = None /\ Behind(x)}}]
    /\ creating' = [creating EXCEPT ![t] = AfterHoldC(creating[t])]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, scoped, bodies,
                   ghost, disposing, late, budget, rising, swept, supd, todo, cand, tr, mark, lend, onto, inflt,
                   locked>>

\* Teardown under Counted: as TearDown, and a supported ghost lets go of what its edges reach.
CTearDown(t, F, blocked) ==
    LET members == UNION {gen[f] : f \in F}
    IN /\ \A f \in F : Unlocked(f)
       /\ support' = support \ F
       /\ heldBy' = [m \in Node |-> IF m \in members THEN None ELSE heldBy[m]]
       /\ gen' = [c \in Node |-> IF c \in F THEN {} ELSE gen[c]]
       /\ hover' = [c \in Node |-> IF c \in F THEN {} ELSE hover[c]]
       /\ bodies' = bodies \cup {f \in F : Captures(f) # {}}
       /\ supd' = supd \ F
       /\ \E k \in {[m \in Node |-> -Cardinality({f \in F \cap supd : m \in OutE(f)})]} :
             ApplyKX(t, k, supd \ F, {}, SettleLeft(members \ F) \cup blocked)

\* With OneMore each child has the node's last value before it loses the edge that reaches it from there.
CDisposeTear(t) ==
    /\ disposing[t] # {}
    /\ OneMore => ~\E a \in arriving : a[1] \in disposing[t]
    /\ LET F == disposing[t]
           O == IF OneMore THEN {} ELSE {c \in late[t] \cap live : Parents[c] \subseteq ghost /\ c \notin ghost}
           G == UNION {FreeWalk(Desc(o), {o}) : o \in O}
       IN /\ ghost' = ghost \cup G
          /\ CTearDown(t, F \cup G, {})
    /\ disposing' = [disposing EXCEPT ![t] = {}]
    /\ late' = [late EXCEPT ![t] = {}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, reg, scoped, creating, budget, rising, swept,
                   wa, wb, todo, tr, mark, lend, onto, rs, inflt, locked>>

CCreateOrphan(t) ==
    /\ creating[t].node # None /\ creating[t].step = "orphan"
    /\ LET n == creating[t].node IN
       /\ ghost' = ghost \cup {n}
       /\ CTearDown(t, {n}, {})
    /\ creating' = [creating EXCEPT ![t] = NoCreation]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, reg, scoped, disposing, late, budget, rising,
                   swept, wa, wb, todo, tr, mark, lend, onto, rs, inflt, locked>>

\* graph/node.rs Drop: a supported node freed takes one from each node its edges reach.
CFree(t, n) ==
    /\ n \in live /\ Refs(n) = 0 /\ Unlocked(n)
    /\ \E out \in {OutE(n)} :
       /\ live' = live \ {n}
       /\ heldBy' = [m \in Node |-> IF m \in gen[n] THEN None ELSE heldBy[m]]
       /\ gen' = [gen EXCEPT ![n] = {}]
       /\ hover' = [hover EXCEPT ![n] = {}]
       /\ supd' = supd \ {n}
       /\ IF n \in supd THEN ApplyKX(t, Delta(out, -1), supd \ {n}, {}, SettleLeft(gen[n]))
          ELSE xing' = [xing EXCEPT ![t] = @ \cup SettleLeft(gen[n])] /\ UNCHANGED <<cnt, fl, cand>>
    /\ reg' = reg \ {n}
    /\ bodies' = IF Captures(n) # {} /\ n \notin Torn THEN bodies \cup {n} ELSE bodies
    /\ UNCHANGED <<made, hold, leased, ended, anchors, support, scoped, creating, ghost, disposing, late,
                   budget, rising, swept, wa, wb, todo, tr, mark, lend, onto, rs, inflt, locked>>

\* One gathered decrement or increment, an atomic change of the count. An increment reads the mark
\* after a fence, as a rise does. A scoped node's count is its anchor alone.
CDec(t, n) ==
    /\ todo[t][n].dn > 0
    /\ todo' = [todo EXCEPT ![t][n].dn = @ - 1]
    /\ IF n \in scoped THEN UNCHANGED <<cnt, xing, cand>> ELSE Dec(t, n, anchors, {})
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped,
                   bodies, creating, ghost, disposing, late, budget, rising, swept, supd, wa, wb, tr, mark, fl, lend,
                   onto, rs, inflt, locked>>

CInc(t, n) ==
    /\ todo[t][n].up > 0
    /\ todo' = [todo EXCEPT ![t][n].up = @ - 1]
    /\ IF n \in scoped THEN UNCHANGED <<cnt, xing, fl>>
       ELSE /\ cnt' = [cnt EXCEPT ![n] = @ + 1]
            /\ IF mark[n] # None
               THEN fl' = [fl EXCEPT ![t] = @ \cup {n}] /\ UNCHANGED xing
               ELSE /\ xing' = [xing EXCEPT ![t] = IF Behind(n) THEN @ \cup {<<n, 1>>} ELSE @]
                    /\ UNCHANGED fl
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped,
                   bodies, creating, ghost, disposing, late, budget, rising, swept, supd, wa, wb, cand, tr,
                   mark, lend, onto, rs, inflt, locked>>

\* A node whose creator is gone, not replaced by its next run, is a node like any other.
LeftBehind(n) == OneMore /\ Creator[n] # None /\ heldBy[n] = None /\ n \notin replaced
                 /\ ~\E t \in Thread : creating[t].node = n /\ creating[t].step = "hold"
\* What support's self-reference holds once supported, and what it holds while that is at work.
Holdable(n) == (Supportable(n) \/ LeftBehind(n)) /\ n \notin scoped
HeldAtWork(n) == Holdable(n) \/ (~Want(n) /\ KeptAtWork(n))

\* Nothing that outlasts a run's task reaches n, with support holding sp: no anchor, no creator, no hold of support's,
\* no child and no captured or leased handle.
LetGoOf(n, sp) ==
    /\ anchors[n] = 0 /\ heldBy[n] = None /\ n \notin sp /\ Total(leased, n) = 0
    /\ \A c \in live \ Torn : n \notin Parents[c]
    /\ \A w \in (live \ Torn) \cup bodies : n \notin Captures(w)

\* engine/lifetime/support/counts.rs take_owed_run, as settling n leaves support holding sp, under n's lock: something
\* that reaches n again takes the run it owes, which is due from then on.
TakeOwedRun(n, sp) ==
    IF n \in owing /\ ~LetGoOf(n, sp) THEN owing' = owing \ {n} /\ due' = due \cup {n} ELSE UNCHANGED <<owing, due>>

\* A crossing under the node's lock: its state and support's self-reference follow its count, and
\* what its edges reach changes by one before the lock is released (H1). A crossing up that leaves a node
\* below it behind marks its node with a cascade in flight. With OneMore, bringing a node that a trial has claimed in line is
\* left to that trial, which counted the node's edges and settles it once its claims are gone.
CSync(t, x) ==
    /\ x \in xing[t] /\ Unlocked(x[1]) /\ HoldsNoLock(t)
    /\ x[1] \in InSteps => LeftToTrial(x) \/ ~SyncDown(x[1])
    /\ tr' = IF LeftToTrial(x) THEN [tr EXCEPT ![mark[x[1]]].owed = @ \cup {x}] ELSE tr
    /\ \E n \in {x[1]} :
       CASE LeftToTrial(x) ->
              /\ xing' = [xing EXCEPT ![t] = @ \ {x}]
              /\ UNCHANGED <<supd, support, cnt, fl, cand, todo, inflt, locked>>
         [] SyncUp(n) ->
              /\ supd' = supd \cup {n}
              /\ support' = IF HeldAtWork(n) THEN support \cup {n} ELSE support
              /\ Gathered(t, OutE(n), 1, supd \cup {n}, {x})
              /\ inflt' = MarkIf(n, OutE(n))
         [] SyncDown(n) ->
              /\ supd' = supd \ {n}
              /\ support' = support \ {n}
              /\ ApplyKX(t, Delta(OutE(n), -1), supd \ {n}, {x}, BlockBelow(n, supd \ {n})) /\ UNCHANGED todo
              /\ UNCHANGED inflt
         [] OneMore /\ n \in supd /\ Keep(n) ->
              \* One with a count has no last emission any more (WorkSettled); what is below it is a rise's own walk to find.
              /\ xing' = [xing EXCEPT ![t] = @ \ {x}]
              /\ cand' = [cand EXCEPT ![t] = @ \cup TriedAgain(n)]
              /\ inflt' = IF n \in oneMore /\ Want(n) THEN MarkIf(n, OutE(n)) ELSE inflt
              \* What support held for a last emission it holds no more once the node is replaced, though a rise came first.
              /\ support' = IF HeldAtWork(n) THEN support \cup {n}
                            ELSE IF n \in replaced THEN support \ {n} ELSE support
              /\ UNCHANGED <<supd, cnt, fl, todo>>
         [] OTHER ->
              /\ xing' = [xing EXCEPT ![t] = (@ \ {x}) \cup BlockBelow(n, supd)]
              /\ UNCHANGED <<supd, support, cnt, fl, cand, todo, inflt, locked>>
    /\ TakeOwedRun(x[1], support')
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, wa, wb, mark, lend, onto, rs, locked>>

\* The fall in steps: the node shows itself let go of, reads its count again, and shows itself supported as before where
\* that has risen meanwhile, before anything below it has lost a count. An increment is either read or sees the node down.
\* One shown supported again is looked at once more: a trial that met it in between took its loop for held from outside.
CFalls(t, x) ==
    /\ x \in xing[t] /\ Unlocked(x[1]) /\ HoldsNoLock(t)
    /\ x[1] \in InSteps /\ SyncDown(x[1]) /\ ~LeftToTrial(x)
    /\ supd' = supd \ {x[1]}
    /\ locked' = [locked EXCEPT ![x[1]] = t]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cnt, wa, wb, todo, xing, cand, tr, mark, fl,
                   lend, onto, rs, inflt, owing, due>>
CFallEnds(t, x) ==
    /\ x \in xing[t] /\ locked[x[1]] = t /\ mark[x[1]] = None
    /\ \E n \in {x[1]} :
       /\ IF Keep(n)
          THEN /\ supd' = supd \cup {n}
               /\ xing' = [xing EXCEPT ![t] = @ \ {x}]
               /\ cand' = [cand EXCEPT ![t] = @ \cup {m \in {n} : IsCand(m, anchors, supd')}]
               /\ UNCHANGED <<support, cnt, fl>>
          ELSE /\ support' = support \ {n}
               /\ ApplyKX(t, Delta(OutE(n), -1), supd, {x}, BlockBelow(n, supd))
               /\ UNCHANGED supd
       /\ locked' = [locked EXCEPT ![n] = None]
       /\ TakeOwedRun(n, support')
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, wa, wb, todo, tr, mark, lend, onto, rs, inflt>>

\* The crossing up of a lagging node m, made by thread t. One that is supported and has one more emission only loses that
\* (WorkSettled): what it reaches counts it already.
RaiseLagging(t, m) ==
    /\ Unlocked(m) /\ HoldsNoLock(t)
    /\ supd' = supd \cup {m}
    /\ support' = IF Holdable(m) THEN support \cup {m} ELSE support
    /\ IF m \in supd
       THEN /\ cand' = [cand EXCEPT ![t] = @ \cup TriedAgain(m)]
            /\ UNCHANGED <<xing, cnt, fl, todo>>
       ELSE Gathered(t, OutE(m), 1, supd \cup {m}, {})
    /\ inflt' = MarkIf(m, OutE(m))
    /\ TakeOwedRun(m, support')
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, wa, wb, tr, mark, lend, onto, rs, locked>>

\* The rise side: before its handle is the caller's, a rise, creation or lease's end walks down from the
\* nodes it raised through supported nodes and crosses each lagging node it meets, a cascade another
\* thread's crossing took over and has not finished.
RiseHelp(t, m) ==
    /\ RiseOp(t) /\ CreationDone(t) /\ RiseDone(t)
    /\ m \in Below(rs[t]) /\ Helpable(m)
    /\ RaiseLagging(t, m)
RiseFlags(t, m) ==
    /\ RiseOp(t) /\ CreationDone(t) /\ RiseDone(t)
    /\ m \in Below(rs[t]) /\ Flaggable(m)
    /\ fl' = [fl EXCEPT ![t] = @ \cup {m}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing, cand, tr,
                   mark, lend, onto, rs, inflt, locked>>

\* In steps: what the node reaches is read, then the mark goes, under the node's lock.
CReadsBelow(m) ==
    /\ m \in inflt \cap InSteps /\ Unlocked(m) /\ Settled(m)
    /\ locked' = [locked EXCEPT ![m] = Unmarking]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg, scoped,
                   bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late, budget, rising,
                   dipped, cnt, supd, wa, wb, todo, xing, cand, tr, mark, fl, lend, onto, rs, inflt>>
CUnmarks(m) ==
    /\ locked[m] = Unmarking
    /\ inflt' = inflt \ {m}
    /\ locked' = [locked EXCEPT ![m] = None]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg, scoped,
                   bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late, budget, rising,
                   dipped, cnt, supd, wa, wb, todo, xing, cand, tr, mark, fl, lend, onto, rs>>
\* Any thread may lift a mark once nothing below it lags or is marked: the crossing that set it, at the
\* end of its cascade, or a thread that lifted a mark on a node it reaches.
CLift(m) ==
    /\ m \in inflt \ InSteps /\ Settled(m)
    /\ inflt' = inflt \ {m}
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg, scoped,
                   bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late, budget, rising,
                   dipped, cnt, supd, wa, wb, todo, xing, cand, tr, mark, fl, lend, onto, rs, locked>>

\* Trials. A trial starts once the thread's operation is done, from the candidates that still need
\* one; it is younger than every trial then under way.
TrialStart(t) ==
    /\ cand[t] # {} /\ tr[t].ph = "none" /\ OpDone(t)
    /\ \E R \in {{n \in cand[t] : n \in supd /\ IsCand(n, anchors, supd)}} :
       tr' = IF R = {} THEN tr
             ELSE [tr EXCEPT ![t] = [NoTrial EXCEPT !.ph = "walk", !.roots = R, !.fr = R,
                                                    !.old = {u \in Thread : tr[u].ph # "none"}]]
    /\ cand' = [cand EXCEPT ![t] = {}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped,
                   bodies, creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo,
                   xing, mark, fl, lend, onto, rs, inflt, locked>>

\* The walk claims a supported looped node by compare-and-swap on its mark, reads its count, and
\* subtracts one from each looped node its edges reach. Meeting an older trial's mark, it yields:
\* its marks go, its flags are carried out and its candidates go to the older trial. Meeting a
\* younger trial's mark, it waits for that trial to yield or end.
TrialClaim(t, n) ==
    /\ tr[t].ph = "walk" /\ n \in tr[t].fr
    /\ CASE n \in tr[t].W \/ n \notin supd \/ ~Visible(n) ->
              /\ tr' = [tr EXCEPT ![t].fr = @ \ {n}]
              /\ UNCHANGED <<cand, xing, mark, fl>>
         [] mark[n] = None /\ Unlocked(n) ->
              \E nx \in {OutE(n) \cap Looped} :
              /\ mark' = [mark EXCEPT ![n] = t]
              /\ tr' = [tr EXCEPT ![t].W = @ \cup {n},
                                  ![t].fr = (@ \ {n}) \cup (nx \ (tr[t].W \cup {n})),
                                  ![t].rd = [@ EXCEPT ![n] = cnt[n]],
                                  ![t].inn = [m \in Node |-> IF m \in nx THEN @[m] + 1 ELSE @[m]]]
              /\ UNCHANGED <<cand, xing, fl>>
         [] mark[n] \in tr[t].old ->
              /\ mark' = [m \in Node |-> IF mark[m] = t THEN None ELSE mark[m]]
              /\ cand' = [cand EXCEPT ![mark[n]] = @ \cup tr[t].roots]
              /\ xing' = [xing EXCEPT ![t] = @ \cup tr[t].owed \cup {<<m, 0>> : m \in Flagged(tr[t].W)}]
              /\ fl' = [u \in Thread |-> fl[u] \ tr[t].W]
              /\ tr' = [u \in Thread |-> IF u = t THEN NoTrial ELSE [tr[u] EXCEPT !.old = @ \ {t}]]
         [] OTHER -> FALSE
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped,
                   bodies, creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, lend,
                   onto, rs, inflt, locked>>

RECURSIVE ReachW(_, _)
\* S and what it reaches by edges inside W.
ReachW(S, W) == LET U == S \cup {m \in W : \E s \in S : m \in OutE(s)} IN IF U = S THEN S ELSE ReachW(U, W)

\* After a fence the trial reads the counts again (the delta test): a node counted from outside the
\* walk at its first read, or whose count changed since, is kept with what it reaches. With OneMore the trial
\* walks again if a node it claimed has let go of an edge the walk counted: a node that ended, or a creator that ran again.
TrialDecide(t) ==
    /\ tr[t].ph = "walk" /\ tr[t].fr = {}
    /\ \E W \in {tr[t].W} :
       \E K0 \in {{n \in W : tr[t].rd[n] - tr[t].inn[n] > 0}} :
       \E D \in {{n \in W : cnt[n] # tr[t].rd[n]}} :
       \E again \in {OneMore /\ \E n \in W : Cardinality({u \in W \cap supd : n \in OutE(u)}) < tr[t].inn[n]} :
       \E L \in {IF again THEN {} ELSE W \ ReachW(K0 \cup D, W)} :
       \* With OneMore, what work reaches inside is given one more emission; only the rest is let go of.
       \E K \in {IF OneMore THEN ReachW(L \cap stirred, L) ELSE {}} :
          /\ tr' = [tr EXCEPT ![t].ph = "go", ![t].L = L \ K, ![t].K = K]
          /\ cand' = IF again THEN [cand EXCEPT ![t] = @ \cup tr[t].roots] ELSE cand
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped,
                   bodies, creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo,
                   xing, mark, fl, lend, onto, rs, inflt, locked>>

\* Letting go of a node the trial found counted only inside the walk, under the node's lock. Once an
\* increment has left a flag on a walked node, the trial lets go of nothing more.
TrialLetGo(t, n) ==
    /\ tr[t].ph = "go" /\ n \in tr[t].L /\ Unlocked(n) /\ HoldsNoLock(t)
    /\ n \in InSteps => Flagged(tr[t].W) # {}
    /\ IF Flagged(tr[t].W) = {}
       THEN /\ \E out \in {IF n \in supd THEN OutE(n) ELSE {}} :
               /\ supd' = supd \ {n}
               /\ support' = support \ {n}
               /\ ApplyK(t, Delta(out, -1), supd \ {n}, {})
            /\ tr' = [tr EXCEPT ![t].L = @ \ {n}]
       ELSE /\ tr' = [tr EXCEPT ![t].L = {}]
            /\ UNCHANGED <<supd, support, cnt, fl, xing, cand>>
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, wa, wb, todo, mark, lend, onto, rs, inflt,
                   locked>>

\* The same in steps, as a fall's: the node shows itself let go of, and the trial reads its flag again before anything
\* below has lost a count. A rise that met the node while it showed itself supported has left the flag by then. The read before
\* it only saves the work, and is left out.
TrialFalls(t, n) ==
    /\ tr[t].ph = "go" /\ n \in tr[t].L \cap InSteps /\ Unlocked(n) /\ HoldsNoLock(t)
    /\ supd' = supd \ {n}
    /\ locked' = IF n \in supd THEN [locked EXCEPT ![n] = t] ELSE locked
    /\ tr' = IF n \in supd THEN tr ELSE [tr EXCEPT ![t].L = @ \ {n}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cnt, wa, wb, todo, xing, cand, mark, fl,
                   lend, onto, rs, inflt>>
TrialFallEnds(t, n) ==
    /\ tr[t].ph = "go" /\ n \in tr[t].L /\ locked[n] = t
    /\ IF Flagged(tr[t].W) = {}
       THEN /\ support' = support \ {n}
            /\ ApplyK(t, Delta(OutE(n), -1), supd, {})
            /\ tr' = [tr EXCEPT ![t].L = @ \ {n}]
            /\ UNCHANGED supd
       ELSE /\ supd' = supd \cup {n}
            /\ tr' = [tr EXCEPT ![t].L = {}]
            /\ UNCHANGED <<support, cnt, fl, xing, cand>>
    /\ locked' = [locked EXCEPT ![n] = None]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, wa, wb, todo, mark, lend, onto, rs, inflt>>

\* With OneMore, a node counted only inside the walk that work reaches there, one at rest too, is given one more emission,
\* under its lock. The first of them to end opens the loop. Once a flag is up the trial gives nothing more: the thread that
\* left it need not be the rise that relies on it, which finds nothing behind here and returns. Work the trial saw at n that
\* has left n before n had its one more emission ends nothing, and may have left the loop: the roots are candidates again.
TrialKeeps(t, n) ==
    /\ tr[t].ph = "go" /\ n \in tr[t].K /\ Unlocked(n) /\ HoldsNoLock(t)
    /\ n \in InSteps => Flagged(tr[t].W) # {} \/ n \notin supd \ oneMore
    /\ IF Flagged(tr[t].W) = {}
       THEN /\ oneMore' = IF n \in supd THEN oneMore \cup {n} ELSE oneMore
            /\ emitted' = IF n \in oneMore THEN emitted ELSE [emitted EXCEPT ![n] = 0]
            /\ cand' = IF n \in stirred \ atwork THEN [cand EXCEPT ![t] = @ \cup tr[t].roots] ELSE cand
            /\ tr' = [tr EXCEPT ![t].K = @ \ {n}]
       ELSE /\ tr' = [tr EXCEPT ![t].K = {}]
            /\ UNCHANGED <<oneMore, emitted, cand>>
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing, mark, fl, lend,
                   onto, rs, inflt, locked>>
    /\ UNCHANGED <<atwork, arriving, unheard, overtaken, closed, struck, replaced, blocking, stirred, rvars>>

\* The same in steps, as a let-go's: the node shows that it has one more emission, and the trial reads its flag again before
\* it goes on, and takes that back where one is up. A rise that met the node before it showed has left the flag by then.
TrialGives(t, n) ==
    /\ tr[t].ph = "go" /\ n \in tr[t].K \cap InSteps /\ Unlocked(n) /\ HoldsNoLock(t)
    /\ n \in supd \ oneMore
    /\ oneMore' = oneMore \cup {n}
    /\ emitted' = [emitted EXCEPT ![n] = 0]
    /\ locked' = [locked EXCEPT ![n] = t]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing, cand, tr, mark, fl, lend,
                   onto, rs, inflt>>
    /\ UNCHANGED <<atwork, arriving, unheard, overtaken, closed, struck, replaced, blocking, stirred, rvars>>
TrialGaveOrNot(t, n) ==
    /\ tr[t].ph = "go" /\ n \in tr[t].K /\ locked[n] = t
    /\ IF Flagged(tr[t].W) = {}
       THEN /\ cand' = IF n \in stirred \ atwork THEN [cand EXCEPT ![t] = @ \cup tr[t].roots] ELSE cand
            /\ tr' = [tr EXCEPT ![t].K = @ \ {n}]
            /\ UNCHANGED <<oneMore, emitted>>
       ELSE /\ oneMore' = oneMore \ {n}
            /\ emitted' = [emitted EXCEPT ![n] = 0]
            /\ tr' = [tr EXCEPT ![t].K = {}]
            /\ UNCHANGED cand
    /\ locked' = [locked EXCEPT ![n] = None]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing, mark, fl, lend,
                   onto, rs, inflt>>
    /\ UNCHANGED <<atwork, arriving, unheard, overtaken, closed, struck, replaced, blocking, stirred, rvars>>

\* Whether a flagged trial has brought no node behind: it let go of none, and gave none that can change one more emission.
NoneBehind(W) == W \subseteq supd \ {n \in oneMore : ~CannotChange(n)}

\* Once its decrements are made, the trial clears its marks. If an increment left a flag, it carries
\* the increments out: it brings every node it walked in line with its count, holding them until that
\* is done, and only then lets the flags go, so the rises that left them are done after it. Its candidates
\* are then candidates again: a let-go cut short may leave the loop holding itself up.
TrialEnd(t) ==
    /\ tr[t].ph = "go" /\ tr[t].L = {} /\ tr[t].K = {} /\ todo[t] = NoTodo /\ tr[t].W \cap InSteps = {}
    /\ mark' = [m \in Node |-> IF mark[m] = t THEN None ELSE mark[m]]
    /\ IF Flagged(tr[t].W) = {}
       THEN tr' = [u \in Thread |-> IF u = t THEN NoTrial ELSE [tr[u] EXCEPT !.old = @ \ {t}]]
            /\ xing' = [xing EXCEPT ![t] = @ \cup tr[t].owed]
       ELSE /\ tr' = [u \in Thread |-> IF u = t THEN [tr[t] EXCEPT !.ph = "carry"]
                                       ELSE [tr[u] EXCEPT !.old = @ \ {t}]]
            /\ xing' = [xing EXCEPT ![t] = @ \cup tr[t].owed \cup {<<m, 0>> : m \in tr[t].W}]
    /\ inflt' = IF Flagged(tr[t].W) = {} \/ NoneBehind(tr[t].W) THEN inflt ELSE inflt \cup (tr[t].W \cap supd)
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped,
                   bodies, creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo,
                   cand, fl, lend, onto, rs, locked>>

\* The same in steps: the claims go one by one, each under its node's lock, with the mark a node still supported is left.
\* With OneMore a trial no flag came to settles only what it owes: settling the others would lift the last emission it gave.
TrialReleases(t) ==
    /\ tr[t].ph = "go" /\ tr[t].L = {} /\ tr[t].K = {} /\ todo[t] = NoTodo /\ tr[t].W \cap InSteps # {}
    /\ tr' = [tr EXCEPT ![t].ph = "release", ![t].claims = tr[t].W,
                        ![t].marks = Flagged(tr[t].W) # {} /\ ~NoneBehind(tr[t].W)]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing, cand, mark, fl,
                   lend, onto, rs, inflt, locked>>
TrialUnclaims(t, m) ==
    /\ tr[t].ph = "release" /\ m \in tr[t].claims /\ Unlocked(m)
    /\ mark' = [mark EXCEPT ![m] = None]
    /\ inflt' = IF tr[t].marks /\ m \in supd THEN inflt \cup {m} ELSE inflt
    /\ tr' = [tr EXCEPT ![t].claims = @ \ {m}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing, cand, fl,
                   lend, onto, rs, locked>>
TrialReleased(t) ==
    /\ tr[t].ph = "release" /\ tr[t].claims = {}
    /\ xing' = [xing EXCEPT ![t] = @ \cup tr[t].owed
                                     \cup {<<m, 0>> : m \in {n \in tr[t].W : OneMore => Flagged(tr[t].W) # {}}}]
    /\ tr' = [u \in Thread |-> IF u = t THEN [tr[t] EXCEPT !.ph = "carry", !.marks = FALSE]
                              ELSE [tr[u] EXCEPT !.old = @ \ {t}]]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, cand, mark, fl,
                   lend, onto, rs, inflt, locked>>

TrialCarried(t) ==
    /\ tr[t].ph = "carry" /\ todo[t] = NoTodo /\ {x \in xing[t] : x[1] \in tr[t].W} = {}
    /\ fl' = [u \in Thread |-> fl[u] \ tr[t].W]
    /\ tr' = [tr EXCEPT ![t] = NoTrial]
    /\ cand' = [cand EXCEPT ![t] = IF Flagged(tr[t].W) = {} THEN @ ELSE @ \cup tr[t].roots]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped,
                   bodies, creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo,
                   xing, mark, lend, onto, rs, inflt, locked>>

-----------------------------------------------------------------------------
(* Runs. A run's task holds a strong reference to its node while it starts, polls or ends the run, and *)
(* nothing else: what a body does meanwhile is any thread's outside actions.                           *)

\* engine/protocol/lifecycle.rs start_run, under the node's lock: a task takes a reference to a node with a run queued.
\* The run starts, and serves one the node owed, unless the node is a ghost or was let go of, which only a task keeps
\* alive then: such a node owes the run.
StartRun(t, n) ==
    /\ ~OneMore /\ n \in Runs /\ running[t] = None /\ Visible(n)
    /\ running' = [running EXCEPT ![t] = n]
    /\ owing' = IF n \in ghost THEN owing ELSE IF LetGoOf(n, support) THEN owing \cup {n} ELSE owing \ {n}
    /\ due' = due \ {n}
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, rising, swept, cvars>>

\* A run a write queued, and the owed run a settling took.
WrittenRunStart(t, n) == Outside(t) /\ StartRun(t, n)
OwedRunStart(t, n) == n \in due /\ StartRun(t, n) /\ UNCHANGED budget

\* The task drops its reference, once its run has ended or suspended, or was declined.
RunTaskEnd(t) ==
    /\ running[t] # None /\ (OneMore => running[t] \notin due)
    /\ running' = [running EXCEPT ![t] = None]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cvars, owing, due>>

\* With OneMore no node owes a run. A task takes a reference to a node with a run due, off its lock; then, under it, the
\* run starts, unless the node is a ghost, is scoped with no handle left, or was replaced and nothing but the task keeps it:
\* its work is cancelled. The edge from a node disposed of, there until the last value of that is delivered, doesn't count.
\* That nothing reaches a node is not enough: what a creator that ended leaves behind is held by nothing until it is settled.
RunTaken(t, n) ==
    /\ OneMore /\ n \in due /\ running[t] = None /\ Visible(n)
    /\ running' = [running EXCEPT ![t] = n]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cvars, owing, due, wvars>>
DeclinesRun(n) == n \in ghost \cup Cancelled \/ (n \in replaced /\ LetGoOf(n, support))
RunStarts(t) ==
    /\ OneMore /\ running[t] \in due /\ Unlocked(running[t])
    /\ \E n \in {running[t]} :
       /\ due' = due \ {n}
       /\ IF DeclinesRun(n)
          THEN atwork' = atwork \ {n} /\ unheard' = unheard \ {n} /\ overtaken' = overtaken \ {n}
          ELSE atwork' = atwork \cup {n} /\ unheard' = unheard \cup {n} /\ UNCHANGED overtaken
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                   creating, ghost, disposing, late, budget, rising, swept, cvars, running, owing,
                   arriving, emitted, closed, struck, replaced, blocking, stirred>>
    /\ oneMore' = oneMore \cup NewlyConstant

-----------------------------------------------------------------------------
(* Work. A node is at work from the lock section that makes it so, before any task takes it up: a write or a  *)
(* reflow through a handle, a body's write to a target, a creation, and what a parent emits, delivered to    *)
(* each child under that child's own lock. Bodies emit, write and end when they please, so none of it is one *)
(* of lithia's own steps but a delivery under way.                                                          *)

\* Budget bounds bodies' steps as it does every outside action. A model of bodies that go on for ever overrides this by
\* FALSE: Budget then bounds the rest.
WorkIsBounded == TRUE
StepOfWork(t) == (IF WorkIsBounded THEN Outside(t) ELSE Idle(t) /\ UNCHANGED budget) /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg,
                                          scoped, bodies, creating, ghost, disposing, late, rising, swept, cvars>>

\* What the lifetimes' variables keep in a step of work.
LifetimesStay == UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,
                             creating, ghost, disposing, late, budget, rising, swept, cvars>>

\* A change that n takes, under its lock: a run of it, or a source's value, is due. One that finds a run under way
\* overtakes that run.
TakesChange(n) ==
    /\ Unlocked(n)
    /\ atwork' = atwork \cup {n}
    /\ due' = IF OneMore /\ n \in Runs THEN due \cup {n} ELSE due
    /\ UNCHANGED <<running, owing>>
    /\ IF OneMore THEN /\ unheard' = unheard \cup {n}
                       /\ overtaken' = IF n \in (atwork \cap Body) \ due THEN overtaken \cup {n} ELSE overtaken
                       \* Read under n's lock, which a trial's claim takes too: the trial learns of the work.
                       /\ stirred' = IF mark[n] # None THEN stirred \cup {n} ELSE stirred
                       /\ UNCHANGED <<emitted, closed, struck, replaced, blocking>>
                       /\ oneMore' = oneMore \cup NewlyConstant
       ELSE UNCHANGED ovars

\* A write, a load or a reflow through an outside handle; one recorded in a batch is work until it is delivered.
WorkFromHandle(t, n) ==
    /\ StepOfWork(t)
    /\ n \in AtWork \ (atwork \cup ghost) /\ hold[t][n] > 0 /\ ~CannotChange(n)
    /\ UNCHANGED arriving
    /\ TakesChange(n)

\* A body at work writes one of its targets, or hands it a load.
WorkFromBody(t, w, n) ==
    /\ StepOfWork(t)
    /\ w \in atwork /\ BodyRuns(w) /\ Visible(w) /\ n \in Targets[w]
    /\ n \in AtWork \ (atwork \cup ghost)
    /\ UNCHANGED arriving
    /\ TakesChange(n)

\* The deliveries of a new value of n: its readers that are not being freed are read once, and each is told under its own
\* lock (WorkArrives).
DeliveriesOf(n) == {<<n, c>> : c \in {m \in AtWork : n \in PP(m) /\ Visible(m)}}
Delivers(n) == arriving' = arriving \cup DeliveriesOf(n)

\* A new value of n, by its latest run or a source's write. With OneMore a source delivers a write once (SourceDelivers),
\* and a node on its last emission has only that one.
Emit(t, n) ==
    /\ StepOfWork(t)
    /\ n \in atwork \ due /\ Visible(n) /\ ~Delivering(n) /\ Unlocked(n)
    /\ OneMore => n \in Body
    /\ n \in oneMore => emitted[n] = 0
    /\ Delivers(n)
    /\ emitted' = IF n \in oneMore THEN [emitted EXCEPT ![n] = @ + 1] ELSE emitted
    /\ unheard' = unheard \ {n}
    /\ UNCHANGED <<atwork, oneMore, overtaken, closed, struck, replaced, blocking, stirred, rvars>>

\* A value of a run that a change overtook: it is delivered, and is not the last one of a node with one more.
EmitOvertaken(t, n) ==
    /\ StepOfWork(t)
    /\ n \in overtaken /\ Visible(n) /\ ~Delivering(n) /\ Unlocked(n)
    /\ n \in oneMore => emitted[n] = 0
    /\ Delivers(n)
    /\ overtaken' = overtaken \ {n}
    /\ UNCHANGED <<atwork, oneMore, emitted, unheard, closed, struck, replaced, blocking, stirred, rvars>>

\* With OneMore: a source's written value is delivered, once.
SourceDelivers(n) ==
    /\ OneMore /\ n \in atwork \ Body /\ n \in unheard /\ ~Delivering(n) /\ Unlocked(n)
    /\ Delivers(n)
    /\ unheard' = unheard \ {n}
    /\ LifetimesStay
    /\ UNCHANGED <<atwork, oneMore, emitted, overtaken, closed, struck, replaced, blocking, stirred, rvars>>

\* What declines a change: a disposed or ended node, one asked to go that nothing reaches, and one that was let go of
\* below a scoped node though a parent of it lives.
Declines(c) == c \in ghost \/ (OneMore /\ (c \in Cancelled \/ (c \in replaced \cup blocking /\ ~Want(c))))
\* protocol/propagate.rs release_children: the child's entry becomes ready under its lock. Whichever thread tells the last
\* reader of a scoped node gives back the hold it had on that node.
WorkArrives(a) ==
    /\ a \in arriving /\ Unlocked(a[2])
    /\ arriving' = arriving \ {a}
    /\ IF OneMore /\ a[1] \in scoped \ ghost /\ anchors[a[1]] = 0 /\ ~Delivering(a[1])'
       THEN /\ \E t \in Thread : xing' = [xing EXCEPT ![t] = @ \cup {<<a[1], -1>>}]
            /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                           ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, cand, tr, mark, fl, lend,
                           onto, rs, inflt, locked>>
       ELSE LifetimesStay
    /\ IF Declines(a[2]) THEN UNCHANGED <<atwork, ovars, rvars>>
       ELSE TakesChange(a[2])

\* The run, its last load or the batch is done, its last value delivered.
WorkEnds(n) ==
    /\ n \in atwork /\ ~\E a \in arriving : a[1] = n
    /\ Unlocked(n)
    /\ atwork' = atwork \ {n}
    /\ n \notin oneMore \cup due /\ (OneMore /\ n \notin Body => n \notin unheard)
    /\ unheard' = unheard \ {n}
    /\ overtaken' = overtaken \ {n}
    /\ LifetimesStay
    /\ UNCHANGED <<arriving, emitted, closed, struck, replaced, blocking, stirred, rvars>>
    /\ oneMore' = oneMore \cup NewlyConstant

\* A node on its last chance ends: its body is dropped, and it lets go of what it reaches, as a ghost does. What it made
\* is left behind; what it held over for its run is replaced. A node at work that can't change without it is on its last run.
EndForGood(t, n) ==
    /\ Unlocked(n)
    /\ ghost' = ghost \cup {n}
    /\ closed' = closed \cup {n}
    /\ atwork' = atwork \ {n}
    /\ unheard' = unheard \ {n}
    /\ overtaken' = overtaken \ {n}
    /\ replaced' = replaced \cup hover[n]
    /\ blocking' = IF Blocks(n, supd \ {n}) THEN blocking \cup {n} ELSE blocking
    /\ CTearDown(t, {n}, BlockBelow(n, supd \ {n}))
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, reg, scoped, creating, disposing, late, budget, rising,
                   swept, wa, wb, todo, tr, mark, lend, onto, rs, inflt, rvars, arriving, emitted, stirred, locked>>
    /\ oneMore' = (oneMore \ {n}) \cup NewlyConstant

\* The last emission is delivered: the node ends, under its lock. A rise that reached it would have lifted oneMore
\* before its handle was anyone's; the count cannot say, as a loop's nodes count each other.
EndsByEmission(t, n) ==
    /\ n \in oneMore /\ emitted[n] > 0 /\ ~Delivering(n) /\ Idle(t)
    /\ EndForGood(t, n) /\ UNCHANGED struck
\* Its run ends without a value, or a source's last write is delivered.
EndsWithItsWork(t, n) ==
    /\ n \in oneMore \cap atwork /\ n \notin due /\ emitted[n] = 0 /\ ~Delivering(n) /\ Idle(t)
    /\ n \notin Body => n \notin unheard
    /\ EndForGood(t, n) /\ UNCHANGED struck
\* Ten seconds: the limit may strike at any moment before the last emission. A write under way is not a run. The ten
\* seconds of a run that is due begin as it starts.
LimitStrikes(t, n) ==
    /\ n \in oneMore \cap atwork \cap Body /\ emitted[n] = 0 /\ ~Delivering(n) /\ Idle(t)
    /\ n \notin due
    /\ EndForGood(t, n)
    /\ struck' = struck \cup {n}

\* A node with a body has its first run due once its creation is done, registered with its targets and their rises done.
FirstRuns == {n \in AtWork \cap Body : \E t \in Thread : creating[t].node = n /\ creating'[t].node = None}
\* The sources a step disposes of whose written value is not delivered yet.
WrittenAndDisposed == ((ghost' \ ghost) \cap unheard) \ Body
\* What a step of the lifetimes does to work: it makes a first run due, and cancels a freed or disposed node's work. With
\* OneMore a value written to a source before it was disposed of is delivered all the same.
WorkGoesOn ==
    IF AtWork = {} THEN UNCHANGED <<atwork, arriving, lastvars>>
    ELSE /\ atwork' = ((atwork \cup FirstRuns) \cap live') \ ghost'
         /\ arriving' = IF OneMore THEN arriving \cup UNION {DeliveriesOf(n) : n \in WrittenAndDisposed} ELSE arriving
         /\ IF ~OneMore THEN UNCHANGED lastvars
            ELSE /\ UNCHANGED <<emitted, closed, struck>>
                 /\ unheard' = (unheard \cup FirstRuns) \cap atwork'
                 /\ overtaken' = overtaken \cap atwork'
                 \* A creator that lives replaces what it lets go of; one that is gone, what it held over and nothing else.
                 /\ replaced' = replaced \cup {n \in Node \ scoped' : heldBy[n] # None /\ heldBy'[n] = None
                                                 /\ (heldBy[n] \in live' \ ghost' \/ n \in hover[heldBy[n]])}
                 /\ stirred' = {n \in stirred \cup atwork : mark'[n] # None /\ (n \in stirred \/ mark[n] = None)}
                 \* One that a trial shows let go of for a moment may be shown supported again.
                 /\ oneMore' = ({n \in oneMore : n \in supd' \/ locked'[n] # None} \ (ghost' \cup Cancelled')) \cup NewlyConstant
WorkFollows == blocking' = blocking \cap live' /\ WorkGoesOn
\* What such a step does to runs. A run stays due as its node ends or is let go of: a task finds that as it takes it up.
RunsFollow == IF OneMore THEN due' = (due \cup (FirstRuns \cap Runs)) \cap live' /\ UNCHANGED <<running, owing>>
              ELSE UNCHANGED rvars
\* What settling n, read under its lock, does to work: it keeps a node at work that nothing reaches, for one more emission,
\* lifts that from any other node that can still change, and cancels the work of a node it lets go of.
WorkSettled(n) ==
    /\ blocking' = IF LeftToTrial(<<n, 0>>) THEN blocking ELSE IF Blocks(n, supd') THEN blocking \cup {n} ELSE blocking \ {n}
    /\ IF ~OneMore THEN WorkGoesOn
       ELSE \E kept \in {(n \in supd') /\ ~Want(n)} :
         \* A run of a replaced node that a reader or a capture holds goes on.
         /\ atwork' = IF n \in supd' \ Cancelled' \/ (n \in replaced /\ ~LetGoOf(n, support')) THEN atwork ELSE atwork \ {n}
         /\ unheard' = unheard \cap atwork'
         /\ overtaken' = overtaken \cap atwork'
         /\ UNCHANGED <<arriving, closed, struck, replaced, stirred>>
         /\ oneMore' = NewlyConstant \cup
                (IF kept \/ (n \in oneMore \cap supd' /\ (CannotChange(n) \/ mark[n] # None)) THEN oneMore \cup {n}
                 ELSE oneMore \ {n})
         /\ emitted' = IF n \in oneMore \cap oneMore' THEN emitted ELSE [emitted EXCEPT ![n] = 0]

-----------------------------------------------------------------------------

Init ==
    /\ made = Born
    /\ live = Born
    /\ hold = Hold0
    /\ leased = Leased0
    /\ ended = FALSE
    /\ anchors = [n \in Node |-> Total(Hold0, n)]
    /\ support = {n \in Born : Supportable(n)}
    /\ letGo = {}
    /\ heldBy = [n \in Node |-> IF n \in Born THEN Creator[n] ELSE None]
    /\ gen = [c \in Node |-> {n \in Born : Creator[n] = c}]
    /\ hover = [c \in Node |-> {}]
    /\ reg = {n \in Born : Targets[n] # {}}
    /\ scoped = {}
    /\ bodies = {}
    /\ creating = [t \in Thread |-> NoCreation]
    /\ queue = [t \in Thread |-> {}]
    /\ taken = [t \in Thread |-> {}]
    /\ keep = [t \in Thread |-> {}]
    /\ lock = None
    /\ snap = {}
    /\ ghost = {}
    /\ disposing = [t \in Thread |-> {}]
    /\ late = [t \in Thread |-> {}]
    /\ budget = Budget
    /\ rising = [t \in Thread |-> None]
    /\ dipped = {}
    /\ todo = [t \in Thread |-> NoTodo]
    /\ xing = [t \in Thread |-> {}]
    /\ cand = [t \in Thread |-> {}]
    /\ tr = [t \in Thread |-> NoTrial]
    /\ mark = [n \in Node |-> None]
    /\ fl = [t \in Thread |-> {}]
    /\ lend = None
    /\ onto = {}
    /\ rs = [t \in Thread |-> {}]
    /\ inflt = {}
    /\ locked = [n \in Node |-> None]
    /\ running = [t \in Thread |-> None]
    /\ owing = {}
    /\ due = {}
    /\ atwork = {}
    /\ arriving = {}
    /\ oneMore = {}
    /\ emitted = [n \in Node |-> 0]
    /\ unheard = {}
    /\ overtaken = {}
    /\ closed = {}
    /\ struck = {}
    /\ replaced = {}
    /\ blocking = {}
    /\ stirred = {}
    \* With Counted, support and counts as the anchors and edges of Born give them, and the marks of its
    \* registered writers (the conjuncts above are assigned first).
    /\ supd = IF Counted THEN TrueSup ELSE {}
    /\ cnt = [n \in Node |-> IF Counted /\ n \in Born
                             THEN AnchorBit(n) + Cardinality({p \in supd \cap live : n \in OutE(p)}) ELSE 0]
    /\ wa = IF Counted THEN (UNION {DescF[x] : x \in UNION {Targets[w] : w \in reg}}) \cap Born ELSE {}
    /\ wb = IF Counted THEN UNION {AncF[w] : w \in reg} ELSE {}

SweptInternal ==
    \/ \E t \in Thread :
          \/ CreateHold(t) \/ CreateRegister(t) \/ CreateOrphan(t) \/ DisposeTear(t)
          \/ SweepBegin(t) \/ SweepEnd(t) \/ KeepDrop(t) \/ RiseEnd(t)
    \/ \E t \in Thread, n \in Node : Free(t, n)
    \/ \E w \in Node : BodyDrop(w)

SweptNext ==
    \/ SweptInternal
    \/ \E t \in Thread, n \in Node :
          \/ Clone(t, n) \/ Drop(t, n) \/ LeasedDrop(t, n) \/ Scope(t, n) \/ CreatorRun(t, n)
          \/ RunEnd(t, n) \/ CreateAlloc(t, n) \/ DisposeMark(t, n)
          \/ \E w \in Node : BodyClone(t, w, n) \/ Reclaim(t, w, n)
          \/ \E u \in Thread : Send(t, u, n)
    \/ \E t \in Thread : LeaseEnd(t)

\* The steps that settle a node, which also take the run it owes.
SettlingBy(t) == \/ \E x \in xing[t] : \/ (CSync(t, x) \/ CFallEnds(t, x)) /\ WorkSettled(x[1])
                                       \/ CFalls(t, x) /\ UNCHANGED wvars
                 \/ \E n \in Node : RiseHelp(t, n) /\ WorkSettled(n)
Settling == \E t \in Thread : SettlingBy(t)

CountedInternalBy(t) ==
    \/ CCreateHold(t) \/ CCreateRegister(t) \/ CCreateOrphan(t) \/ CDisposeTear(t) \/ CRiseEnd(t)
    \/ CLeaseDone(t)
    \/ TrialStart(t) \/ TrialDecide(t) \/ TrialEnd(t) \/ TrialCarried(t)
    \/ TrialReleases(t) \/ TrialReleased(t)
    \/ \E n \in Node : CFree(t, n) \/ CDec(t, n) \/ CInc(t, n) \/ TrialClaim(t, n) \/ TrialLetGo(t, n)
                     \/ RiseFlags(t, n) \/ TrialFalls(t, n) \/ TrialFallEnds(t, n) \/ TrialUnclaims(t, n)
CountedInternal ==
    \/ \E t \in Thread : CountedInternalBy(t)
    \/ \E w \in Node : BodyDrop(w) /\ UNCHANGED cvars
    \/ \E m \in Node : CLift(m) \/ CReadsBelow(m) \/ CUnmarks(m)

CountedNext ==
    \/ CountedInternal
    \/ \E t \in Thread, n \in Node :
          \/ CDrop(t, n) \/ CScope(t, n) \/ CCreatorRun(t, n) \/ CRunEnd(t, n) \/ CCreateAlloc(t, n)
          \/ \E w \in Node : CBodyClone(t, w, n)
          \/ /\ \/ Clone(t, n) \/ LeasedDrop(t, n) \/ DisposeMark(t, n)
                \/ \E w \in Node : Reclaim(t, w, n)
                \/ \E u \in Thread : Send(t, u, n)
             /\ UNCHANGED cvars
    \/ \E t \in Thread : CLeaseEnd(t)

\* What is lithia's to do with work, once OneMore: a run's end without a value is the body's to do.
LastChances ==
    \/ \E t \in Thread, n \in Node : TrialKeeps(t, n) \/ TrialGives(t, n) \/ TrialGaveOrNot(t, n)
    \/ \E n \in atwork : SourceDelivers(n) \/ (OneMore /\ n \notin Body /\ WorkEnds(n))
    \/ \E t \in Thread, n \in oneMore :
          EndsByEmission(t, n) \/ LimitStrikes(t, n) \/ (n \notin Body /\ EndsWithItsWork(t, n))

Internal ==
    \/ (IF Counted THEN CountedInternal ELSE SweptInternal /\ UNCHANGED cvars) /\ RunsFollow /\ WorkFollows
    \/ Counted /\ Settling /\ UNCHANGED running
    \/ (\E t \in Thread : RunTaskEnd(t) \/ \E n \in Runs : OwedRunStart(t, n)) /\ UNCHANGED wvars
    \/ \E t \in Thread : RunStarts(t) \/ \E n \in due : RunTaken(t, n)
    \/ \E a \in arriving : WorkArrives(a)
    \/ LastChances
Next ==
    \/ (IF Counted THEN CountedNext ELSE SweptNext /\ UNCHANGED cvars) /\ RunsFollow /\ WorkFollows
    \/ Counted /\ Settling /\ UNCHANGED running
    \/ (\E t \in Thread : RunTaskEnd(t) \/ \E n \in Runs : WrittenRunStart(t, n) \/ OwedRunStart(t, n))
       /\ UNCHANGED wvars
    \/ \E t \in Thread : RunStarts(t) \/ \E n \in due : RunTaken(t, n)
    \/ \E t \in Thread, n \in AtWork :
          \/ WorkFromHandle(t, n) \/ Emit(t, n) \/ EmitOvertaken(t, n) \/ EndsWithItsWork(t, n)
          \/ \E w \in Body : WorkFromBody(t, w, n)
    \/ \E n \in atwork : WorkEnds(n)
    \/ \E a \in arriving : WorkArrives(a)
    \/ LastChances

Spec == Init /\ [][Next]_vars /\ WF_vars(Internal)
\* The same steps without fairness: the models check Terminates through Progress and Acyclic under it.
Unfair == Init /\ [][Next]_vars

\* With OneMore and WorkIsBounded FALSE: bodies go on as they please, or hang, and none of it is fair. What lithia does is,
\* step by step, so that a body's work can't pass for progress: each thread's operation goes on, what is under way
\* arrives, and the limit strikes a node that stays on its last emission.
ThreadGoesOn(t) == \/ CountedInternalBy(t) /\ RunsFollow /\ WorkFollows
                   \/ SettlingBy(t) /\ UNCHANGED running
                   \/ \E n \in Node : TrialKeeps(t, n) \/ TrialGives(t, n) \/ TrialGaveOrNot(t, n)
SourceGoesOn(n) == \/ SourceDelivers(n) \/ (n \notin Body /\ WorkEnds(n))
                   \/ \E t \in Thread : n \notin Body /\ EndsWithItsWork(t, n)
WhateverBodiesDo ==
    /\ Unfair
    /\ \A t \in Thread : WF_vars(ThreadGoesOn(t))
    /\ \A c \in Node : \A p \in Parents[c] : WF_vars(WorkArrives(<<p, c>>))
    /\ \A n \in Node : /\ WF_vars(SourceGoesOn(n))
                       /\ WF_vars(\E t \in Thread : EndsByEmission(t, n))
                       /\ WF_vars(\E t \in Thread : LimitStrikes(t, n))

-----------------------------------------------------------------------------
(* Properties. *)

Quiescent ==
    /\ \A t \in Thread : Idle(t) /\ running[t] = None
    /\ due \cap live = {} /\ arriving = {}
    \* What is left of work is a body's to do, or the limit's.
    /\ OneMore => (atwork \subseteq Body /\ \A n \in oneMore : emitted[n] = 0)
    /\ lock = None /\ bodies = {} /\ \A n \in InSteps : Unlocked(n)
    /\ LET Tn == Torn IN \A n \in live : RefsT(n, Tn) > 0

\* Every anchor count is the number of outside handles.
CountsExact == \A n \in Node : anchors[n] = Total(hold, n) + Cardinality({t \in Thread : rising[t] = n})
                                              + (IF ended THEN Total(leased, n) ELSE 0)

\* A node's parents, captures and generation live while it does, until disposal tears it down.
RefsHeld == /\ \A n \in live \ Torn : Parents[n] \cup gen[n] \subseteq live
            /\ \A w \in (live \ Torn) \cup bodies : Captures(w) \subseteq live

\* Support never lets go of a node an anchor still reaches, unless it is scoped or disposed of.
LetGoSound == [][LET TS == HeldForSure IN \A n \in support \ support' : n \in scoped' \/ n \in ghost' \/ n \notin TS]_vars

\* Once lithia has nothing left to do, support holds exactly the supportable nodes an anchor reaches.
NoLeak == Quiescent => support \subseteq TrueSup
SupportHolds ==
    Quiescent => LET TS == TrueSup IN \A n \in Vis \ ghost : (Holdable(n) /\ n \in TS) => n \in support

\* A node is in its creator's generation exactly when it names that creator, and a holdover holds
\* only keyed members of it.
GenerationsExact ==
    /\ \A c, m \in Node : m \in gen[c] <=> heldBy[m] = c
    /\ \A c \in Node : hover[c] \subseteq gen[c] \cap Keyed

\* Once lithia has nothing left to do, a node whose parents are all ghosts is a ghost itself.
OrphansDisposed == Quiescent => \A n \in live : Parents[n] # {} /\ Parents[n] \subseteq ghost => n \in ghost

\* A torn-down ghost holds nothing and support never holds it.
GhostsReleased == \A g \in Torn : g \notin support /\ gen[g] = {} /\ hover[g] = {}

Terminates == <>[]Quiescent

\* With Counted: once lithia has nothing left to do, every count is its anchor plus its in-edges from
\* supported nodes, and every node's state follows its count.
CountsMatch ==
    Quiescent => \A n \in live \ ghost :
        /\ cnt[n] = AnchorBit(n) + Cardinality({p \in supd \cap live : n \in OutE(p)})
        /\ (n \in supd <=> Want(n) \/ n \in oneMore)
\* With Counted: once lithia has nothing left to do, some mark left can be lifted, so none is stuck and
\* a behaviour, which ends where no step of lithia's is enabled, ends with none.
MarksLift == Quiescent => inflt = {} \/ \E m \in inflt : Settled(m)
\* The nodes with a handle in someone's hands: not one that a rise not done is to give.
InHand == {n \in Vis \ ghost : Total(hold, n) > 0}
\* With Counted: a supported node that counts one whose state is behind its count shows it, by its mark or by a trial's
\* claim: a rise walks on below it only then. Not so one still being created, whose thread's own rise is to come, nor one
\* on its last emission: a rise that reaches that one finds it behind, and marks it as it settles it. What a scoped node
\* blocks but for a rise not done is that rise's to settle: one that reaches it past that scoped node may return before.
BehindIsShown ==
    Counted => \E blocked \in {IF scoped = {} THEN {} ELSE BlockedBy(InHand)} :
        \A n \in (supd \cap live) \ {m \in oneMore : ~CannotChange(m)} :
            (\E c \in OutE(n) \ (scoped \cup blocked) : Lagging(c)) => InFlight(n) \/ \E t \in Thread : creating[t].node = n
\* What a handle in someone's hands reaches.
FedFromOutside == SupportedBy(InHand, {})
\* With Counted: what a handle in someone's hands reaches is supported, and on no last chance unless nothing can change it.
HeldIsSupported ==
    Counted => \A n \in FedFromOutside :
        /\ n \in supd \/ locked[n] # None
        /\ n \in oneMore => CannotChange(n) \/ locked[n] # None
\* With Counted: once lithia has nothing left to do, the supported nodes are those an anchor reaches.
SupportExact == Quiescent => LET TS == TrueSup IN \A n \in live \ ghost : n \in supd <=> n \in TS

\* A node support's self-reference would hold loses its last strong reference only when no anchor
\* reaches it: a node let go of that an anchor reaches again lives until it is held again.
LastRefSound ==
    [][LET TS == HeldForSure
       IN \A n \in Vis \ Vis' : ~(Supportable(n) /\ n \notin ghost' /\ n \notin scoped' /\ n \in TS)]_vars

\* With Runs: a node that support or its creator let go of, and that no anchor, capture or child reaches, starts no run.
LetGoStartsNoRun ==
    [][\A t \in Thread : LET n == running'[t] IN
          n # running[t] /\ n # None /\ n \notin ghost /\ LetGoOf(n, support) => n \in owing']_vars

\* With Runs: a run is declined only where no anchor reaches the node.
DeclineSound == [][owing' # owing => LET TS == TrueSup IN owing' \ owing \subseteq Node \ TS]_vars

\* With Runs: once lithia has nothing left to do, no node that something reaches owes a run.
OwedRunComes == Quiescent => \A n \in (owing \cap live) \ ghost : LetGoOf(n, support)

\* With OneMore: a node declines a change that reaches it, or, with Runs, a due run that a task takes up, only if it was
\* asked to go, itself scoped or replaced by its creator's next run, or was let go of below a scoped one; or as a ghost.
\* It does so only with no handle on it, nor on what reaches it where that would keep it; and a
\* due run of a replaced node, only with no reader of it and no capture either.
Declined == {n \in ((due \ due') \cup {a[2] : a \in arriving \ arriving'}) \cap live' : n \notin atwork'}
DeclineOnlyWhereAsked ==
    [][Declined # {} => LET TS == TrueSup IN
         \A n \in Declined \ ghost : /\ Total(hold, n) = 0 /\ n \in replaced \cup ((scoped \cup blocking) \ TS)
                                     /\ n \in (due \ due') \cap replaced => LetGoOf(n, support)]_vars
\* No run starts once its work was cancelled: at a scoped node without a handle, at a replaced one that no handle, reader
\* or capture holds, or at a node let go of with its run due.
CancelledStartsNoRun ==
    [][\A n \in (due \ due') \cap atwork' :
         /\ n \in atwork \/ Want(n) \/ n \in replaced
         /\ n \in scoped => anchors[n] # 0
         /\ n \in replaced => ~LetGoOf(n, support)]_vars

\* A due run is there for a change that nothing has served yet, and its node is at work until it starts, unless its work
\* was cancelled as it was asked to go.
DueIsAtWork == \A n \in due \ ghost : n \in atwork \cap unheard \/ n \in AskedToGo
\* A node ends with its last run not started only if a change came after its last emission.
LastRunStarts == [][\A n \in (closed' \ closed) \cap due : emitted[n] > 0]_vars

\* With AtWork: work starts only at a node support reaches, by its count, unless it is scoped, below a scoped node, or let
\* go of by its creator; or unless it comes from a node that was let go of while it was at work. So a node at work never
\* has to gain support by it: keeping one at work as support falls is enough.
ReachedByCount(n) == \/ n \notin scoped /\ cnt'[n] > 0 /\ n \notin BlockedOf(anchors')
                     \/ n \in scoped' \cup BlockedOf(anchors')
                     \/ Creator[n] # None /\ heldBy'[n] = None
WorkNeedsPotential ==
    [][\A n \in atwork' \ atwork :
         ReachedByCount(n) \/ \E p \in atwork \ supd : p \in Parents[n] \/ n \in Targets[p]]_vars
\* The same with nothing let go of at work excused.
WorkOnlyWhereReached == [][\A n \in atwork' \ atwork : ReachedByCount(n)]_vars
\* A node let go of below a scoped one that a rise reaches again: a parent that lives may give it a change before that
\* rise has come to it.
OnItsWayUp(n) == n \in blocking /\ Want(n)
\* The same by the node's state in place of its count, which a crossing not made yet leaves behind.
WorkOnlyWhereSupported ==
    [][\A n \in atwork' \ atwork : n \in supd' \/ n \in AskedToGo' \/ OnItsWayUp(n)
                                      \/ (Creator[n] # None /\ heldBy'[n] = None)]_vars

\* With OneMore. A node with one more emission has no more than one.
AtMostOneMoreEmission == \A n \in Node : emitted[n] <= 1
\* A scoped node's run is cancelled as its last handle goes: it has no last emission.
ScopedRunIsCancelled == oneMore \cap Cancelled = {}
\* It ends once, by the emission, its work's end or the limit, never by the limit after the emission; nothing of it
\* comes after.
OneEnds ==
    /\ closed \subseteq ghost /\ struck \subseteq closed /\ \A n \in struck : emitted[n] = 0
    /\ closed \cap (atwork \cup oneMore) = {} /\ \A a \in arriving : a[1] \notin closed
\* No change is lost: a node that ends on an emission has emitted the last change it took, and has none on its way; and a
\* change on its way is taken, unless the limit ended the node or it was asked to go or disposed of. What was written to a
\* source is delivered, whether it ends then or is disposed of first.
\* In a loop what a node emitted or wrote last may come round to it as the next change: that one it does not take. Nor does
\* a node below a scoped one, which goes with it, wait for what a parent p that has nothing to do with that one gives it.
GoesWithAScoped[n \in Node] == \E p \in Parents[n] : p \in scoped \/ GoesWithAScoped[p]
GoesBefore(n, p) == \E q \in Parents[n] \ {p} : q \in scoped \/ GoesWithAScoped[q]
LastChangeSeen ==
    [][/\ \A n \in closed' \ closed :
             emitted[n] > 0 /\ n \notin Looped =>
                 /\ n \notin unheard \/ \E p \in Parents[n] : GoesBefore(n, p)
                 /\ \A a \in arriving : a[2] = n => GoesBefore(n, a[1])
       /\ \A a \in arriving \ arriving' :
             \/ a[2] \in unheard' \cup struck \cup AskedToGo \cup (ghost \ (closed \ Looped))
             \/ a[2] \in blocking \cup closed /\ GoesBefore(a[2], a[1])
       /\ \A n \in (unheard \ unheard') \ Body : DeliveriesOf(n) \subseteq arriving']_vars
\* A node blocks what reads it only once its last value has reached that.
NothingComesOnceBlocked == \A a \in arriving : a[1] \notin blocking
\* No node is on its last chance while something outside feeds it: a handle on it, or on what reaches it.
NotDueWhileFed == Quiescent => {n \in oneMore : ~CannotChange(n)} \cap FedFromOutside = {}
\* A node at work that nothing can change any more is on its last chance, whatever holds it.
DueOnceNothingChangesIt == Quiescent => \A n \in atwork \ (ghost \cup replaced \cup Cancelled) : CannotChange(n) => n \in oneMore
\* A node at work is supported, or about to be, and lives; unless it was asked to go.
WorkIsHeld == \A n \in atwork : n \in live /\ (n \in supd \/ cnt[n] > 0 \/ n \in AskedToGo)
\* Work is not cut short by support: a node stops being at work supported and alive, as its run ends, unless it ended for
\* good, was disposed of or was asked to go.
WorkIsNotCutShort ==
    [][/\ \A n \in atwork \ (atwork' \cup ghost' \cup AskedToGo \cup AskedToGo') :
             n \in live' /\ ((n \in supd /\ n \in supd') \/ OnItsWayUp(n))
       \* A replaced one that a reader or a capture holds stops as its work ends, in a step that moves nothing else.
       /\ \A n \in (atwork \cap replaced') \ (atwork' \cup ghost' \cup Cancelled') :
             ~LetGoOf(n, support') => supd' = supd /\ xing' = xing]_vars
\* Nothing ends that a handle in someone's hands reaches as it ends and that can still change, as a keyed node its creator
\* holds can.
EndsUnreached == [][\A n \in closed' \ closed : n \notin FedFromOutside \/ (CannotChange(n) /\ (n \in Keyed => heldBy[n] = None))]_vars
\* What was asked to go and nothing keeps is not at work.
CancelledRunStops ==
    Quiescent => \A n \in (atwork \cap AskedToGo) \ ghost : Want(n) \/ (n \in replaced /\ ~LetGoOf(n, support))
\* Disposing of a node reruns nothing.
DisposalRerunsNobody == [][ghost' # ghost \/ disposing' # disposing => atwork' \subseteq atwork]_vars
\* What a creator that is gone lets go of is replaced exactly if it held it over for the run it was in, and that run had
\* not taken it over; the rest is left behind. A creator that lives replaces all it lets go of.
HeldOverIsReplaced ==
    [][\A c \in Node : \A n \in gen[c] :
         heldBy'[n] = None /\ n \notin scoped' => (n \in replaced' <=> n \in hover[c] \/ c \in live' \ ghost')]_vars
\* A node its creator replaced is not held by support, whatever else it reads.
ReplacedIsLetGo == Quiescent => \A n \in (replaced \cap live) \ ghost : n \notin support
\* What a creator that is gone made is supported as a top-level node with its edges is, and held by support then.
LeftBehindIsOrdinary ==
    Quiescent => \A n \in live \ ghost :
        (Creator[n] # None /\ heldBy[n] = None /\ n \notin replaced \cup scoped) =>
            /\ n \in supd <=> anchors[n] # 0 \/ n \in oneMore \/ PP(n) \cap supd # {} \/ \E w \in reg \cap supd : n \in Targets[w]
            /\ n \in supd => n \in support
\* Whatever bodies do, what has no potential to change is let go of: once nothing is left but bodies' runs, support holds
\* what a handle reaches and nothing else. Progress says a node on its last chance never stays there.
GoneInTheEnd == Quiescent /\ oneMore = {} => supd \subseteq FedFromOutside

\* The same where bodies go on for ever (WhateverBodiesDo): at last support holds what a handle reaches and nothing else.
UnreachedIsCulled == <>[](supd \subseteq FedFromOutside)

\* Terminates without fairness. Every state is quiescent or lithia has a step left, and no behaviour
\* changes the state forever (no cycle): a fair behaviour then ends, and ends quiescent.
Progress == (Quiescent /\ oneMore = {}) \/ ENABLED <<Internal>>_vars
Acyclic == <>[][UNCHANGED vars]_vars
=============================================================================
