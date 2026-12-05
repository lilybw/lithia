\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---------------------------- MODULE Lifetimes ----------------------------
(***************************************************************************)
(* lithia's node lifetimes (design spec 10.1-10.5) at the grain of the     *)
(* engine's lock sections: outside handles and their anchor counts,        *)
(* internal handles and leases, support's self-reference, generations,     *)
(* keyed nodes and holdovers, writer edges, scoping, freeing, disposal and *)
(* ghosts, and sweeps under the sweep lock.                                *)
(*                                                                         *)
(* Each step is one atomic operation or one lock section of                *)
(* crates/lithia/src/lifetime/, handles.rs, expand/capture.rs,             *)
(* expand/create.rs, expand/keyed.rs or graph/node.rs. A sweep reads       *)
(* anchor counts while other threads drop handles, so it may see any       *)
(* anchor that fell during it. Freeing is a step of its own, taken by any  *)
(* thread once nothing holds the node.                                     *)
(*                                                                         *)
(* A child linked to a ghost before the ghost's teardown is handled by     *)
(* that teardown: disposed of if all its parents are ghosts, otherwise a   *)
(* survivor. Left out: values and scheduling (Scheduling.tla).             *)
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
    TrustStarts \* a starting point's check counts what support holds, but itself, while no writer is registered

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
    dipped      \* nodes whose count was zero at some point during the sweep under way; a node created
                \* during it starts with its count at one (expand/create.rs), so it is not among them

vars == <<made, live, hold, leased, ended, anchors, support, letGo, heldBy, gen, hover, reg, scoped,
          bodies, creating, queue, taken, keep, lock, snap, ghost, disposing, late, budget,
          rising, dipped>>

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
Refs(n) == RefsT(n, Torn)

\* A node whose last strong reference has gone can no longer be upgraded, though its Drop has not run.
Vis == LET Tn == Torn IN {n \in live : RefsT(n, Tn) > 0}
\* n \in Vis, without building Vis.
Visible(n) == n \in live /\ Refs(n) > 0

\* Edges support flows along: parent to child, creator to generation, writer to target.
\* Over the visible nodes V, which callers compute once per step (TLC does not cache Vis).
SuccIn(n, V) == {c \in V : n \in PP(c)} \cup (gen[n] \cap V) \cup (Targets[n] \cap V)
PredIn(n, V) == (PP(n) \cap V) \cup {w \in reg \cap V : n \in Targets[w]} \cup ({heldBy[n]} \cap V)

\* Nodes that depend on a scoped node with no anchor, directly or through nodes without one.
BlockedBy(A) ==
    LET B[n \in Node] == n \notin A /\ \E p \in PP(n) : (p \in scoped /\ p \notin A) \/ B[p]
    IN {n \in Node : B[n]}

RECURSIVE FixIn(_, _, _)
\* The least superset of S that holds every node of Elig with a predecessor in it.
FixIn(S, Elig, V) ==
    LET U == S \cup {n \in Elig : PredIn(n, V) \cap S # {}} IN IF U = S THEN S ELSE FixIn(U, Elig, V)

\* Support from the anchors A, and from nodes counted as supported without a search.
SupportedBy(A, trusted) ==
    LET V == Vis
        B == BlockedBy(A)
    IN FixIn((A \cup trusted) \cap V, {n \in V : n \notin scoped /\ n \notin B}, V)

\* What the specification means: a node with an outside handle anchors, unless it is a ghost.
TrueAnchors == {n \in Vis \ ghost : Total(hold, n) > 0}
TrueSup == SupportedBy(TrueAnchors, {})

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

\* lifetime/support.rs add_anchors, after a count rose from zero without the lock: it reads SWEEPING,
\* then LET_GO, both after its add. With neither set it is done; otherwise it waits for the lock and
\* walks under it. The handle is the caller's only once the rise is done.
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
\* starting point; keyed members join the holdover, still held (graph/sched.rs take_generation).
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

DisposeMark(t, r) ==
    /\ Outside(t)
    /\ r \in Disposable /\ hold[t][r] > 0 /\ r \notin ghost /\ Visible(r)
    /\ LET F == FreeWalk(Desc(r), {r}) IN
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

\* lifetime/support.rs sweep. It reads each count at some point while it runs: any anchor that fell
\* may still count, and with FastRise any count that was zero during it may still read zero. A
\* start's exact check may give up. With TrustStarts, while no writer is registered, the check counts
\* a node support holds as supported unless it is the start itself (ANY_WRITER): without writer edges
\* support flows only from older nodes to newer ones, so nothing behind a start lies downstream of it.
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

Internal ==
    \/ \E t \in Thread :
          \/ CreateHold(t) \/ CreateRegister(t) \/ CreateOrphan(t) \/ DisposeTear(t)
          \/ SweepBegin(t) \/ SweepEnd(t) \/ KeepDrop(t) \/ RiseEnd(t)
    \/ \E t \in Thread, n \in Node : Free(t, n)
    \/ \E w \in Node : BodyDrop(w)

Next ==
    \/ Internal
    \/ \E t \in Thread, n \in Node :
          \/ Clone(t, n) \/ Drop(t, n) \/ LeasedDrop(t, n) \/ Scope(t, n) \/ CreatorRun(t, n)
          \/ RunEnd(t, n) \/ CreateAlloc(t, n) \/ DisposeMark(t, n)
          \/ \E w \in Node : BodyClone(t, w, n) \/ Reclaim(t, w, n)
          \/ \E u \in Thread : Send(t, u, n)
    \/ \E t \in Thread : LeaseEnd(t)

Spec == Init /\ [][Next]_vars /\ WF_vars(Internal)
\* The same steps without fairness: the models check Terminates through Progress and Acyclic under it.
Unfair == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Properties. *)

Quiescent ==
    /\ \A t \in Thread : Idle(t)
    /\ lock = None /\ bodies = {}
    /\ LET Tn == Torn IN \A n \in live : RefsT(n, Tn) > 0

\* Every anchor count is the number of outside handles.
CountsExact == \A n \in Node : anchors[n] = Total(hold, n) + Cardinality({t \in Thread : rising[t] = n})

\* A node's parents, captures and generation live while it does, until disposal tears it down.
RefsHeld == /\ \A n \in live \ Torn : Parents[n] \cup gen[n] \subseteq live
            /\ \A w \in (live \ Torn) \cup bodies : Captures(w) \subseteq live

\* Support never lets go of a node an anchor still reaches, unless it is scoped or disposed of.
LetGoSound == [][LET TS == TrueSup IN \A n \in support \ support' : n \in scoped' \/ n \in ghost' \/ n \notin TS]_vars

\* Once lithia has nothing left to do, support holds exactly the supportable nodes an anchor reaches.
NoLeak == Quiescent => support \subseteq TrueSup
SupportHolds ==
    Quiescent => LET TS == TrueSup IN \A n \in Vis \ ghost : (Supportable(n) /\ n \notin scoped /\ n \in TS) => n \in support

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

\* Terminates without fairness. Every state is quiescent or lithia has a step left, and no behaviour
\* changes the state forever (no cycle): a fair behaviour then ends, and ends quiescent.
Progress == Quiescent \/ ENABLED <<Internal>>_vars
Acyclic == <>[][UNCHANGED vars]_vars
=============================================================================
