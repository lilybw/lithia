\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---------------------------- MODULE Lifetimes ----------------------------
(***************************************************************************)
(* lithia's node lifetimes (design spec 10.1-10.5) at the grain of the     *)
(* engine's lock sections: outside handles and their anchor counts,        *)
(* internal handles and leases, support's self-reference, generations,     *)
(* keyed nodes and holdovers, writer edges, scoping, freeing, disposal and *)
(* ghosts, and support itself, counted per node.                          *)
(*                                                                         *)
(* Each step is one atomic operation or one lock section of                *)
(* crates/lithia/src/engine/lifetime/, expand/capture.rs,                  *)
(* expand/create.rs, engine/graph/keyed.rs, engine/protocol/reclaim.rs or  *)
(* engine/graph/node.rs. Freeing is a step of its own, taken by any thread *)
(* once nothing holds the node.                                            *)
(*                                                                         *)
(* Left out: values and the rest of scheduling (Scheduling.tla).           *)
(***************************************************************************)
EXTENDS Integers, FiniteSets, TLC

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
    InSteps,    \* nodes let go of or marked in two steps, their scheduling lock held between
    Runs,       \* nodes with a body whose runs are modelled, each a reference its task holds
    AtWork      \* nodes whose work is modelled, a source's too: what starts it and what it emits

None == 0
\* Nodes a state reader outside keeps in memory, and may take a handle on. A model overrides it.
StateRead == {}
Node == 1..N
Thread == 1..T
\* Constant operators over nodes are lookups in constant functions, which TLC computes once.
CapturesF == [n \in Node |-> IF n \in Body THEN Parents[n] \cup Targets[n] ELSE {}]
Captures(n) == CapturesF[n]
SupportableF == [n \in Node |-> Creator[n] = None /\ Parents[n] # {} /\ n \in Body]
Supportable(n) == SupportableF[n]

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
    heldBy,     \* the creator whose generation holds a node
    gen,        \* each creator's generation, keyed nodes and holdover
    hover,      \* each creator's holdover: keyed nodes of a released generation
    reg,        \* writers registered in their targets' writer lists
    scoped,
    bodies,     \* ended nodes whose bodies, and the captures in them, are not dropped yet
    creating,   \* the node a thread is creating, and the step it is at
    ghost,      \* nodes that ended or were disposed of: nothing brings one back
    budget,
    taking,     \* the node a thread takes a handle on, or creates, until the handle is the caller's
    cnt,        \* each node's atomic support count: 1 for an anchor, plus 1 per edge from a supported node
    xing,       \* crossings a thread is to bring in line under the node's lock, as <<node, direction>>
    lend,       \* the thread whose lease's end has yet to look at the nodes it took handles on, or None
    locked,     \* the thread between the two steps under a node's lock that let it go or mark it, or None
    \* With Runs:
    running,    \* the node whose run's task, on this thread, holds a strong reference to it, or None
    due,        \* nodes whose run for the latest change has not started yet
    \* With AtWork:
    atwork,     \* nodes at work: a run due or under way, a load awaited, or a written value not delivered yet
    arriving,   \* deliveries under way, as <<emitter, child>>: the child has yet to be told, under its lock
    oneMore,    \* nodes nothing reaches that support keeps while they are at work, to end with their next emission
    over,       \* nodes whose last emission is out, or whose work or time ended without one: nothing lifts that
    unheard,    \* nodes with a change their latest run, or a source's write, has not emitted yet
    overtaken,  \* nodes at work with an older run under way too, which a change overtook
    replaced,   \* nodes their creator's next run let go of
    blocking    \* scoped nodes that ended, and what ended below one

nvars == <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
           ghost, taking>>
cvars == <<cnt, xing, lend, locked>>
\* What the steps of runs alone change.
rvars == <<running, due>>
\* What the steps of work alone change.
wvars == <<atwork, arriving, oneMore, over, unheard, overtaken, replaced, blocking>>
vars == <<nvars, budget, cvars, rvars, wvars>>

-----------------------------------------------------------------------------
(* Strong references, and what lithia can see. *)

\* A node that ended or was disposed of has left its parents and given up its body.
PP(n) == IF n \in ghost THEN {} ELSE Parents[n]

Refs(n) ==
      Total(hold, n) + Total(leased, n)
    + Cardinality({c \in live \ ghost : n \in Parents[c]})
    + Cardinality({w \in (live \ ghost) \cup bodies : n \in Captures(w)})
    + (IF n \in support THEN 1 ELSE 0)
    + Cardinality({c \in live : n \in gen[c]})
    + Cardinality({t \in Thread : creating[t].node # None /\ Creator[creating[t].node] = n})
    + Cardinality({t \in Thread : taking[t] = n})
    + Cardinality({t \in Thread : \E x \in xing[t] : x[1] = n})
    + Cardinality({t \in Thread : running[t] = n})
    + (IF n \in StateRead THEN 1 ELSE 0)
    + Cardinality({a \in arriving : n \in {a[1], a[2]}})

\* A node whose last strong reference has gone can no longer be upgraded, though its Drop has not run.
Vis == {n \in live : Refs(n) > 0}
\* n \in Vis, without building Vis.
Visible(n) == n \in live /\ Refs(n) > 0

\* A writer's edges support from when its creation returns, as its handle does.
RegDone == reg \ {creating[t].node : t \in Thread}
\* The nodes support holds: every one that has not ended, but for one shown let go of or marked, and not settled yet.
supd == {n \in live \ ghost : locked[n] = None}
PredIn(n, V) == (PP(n) \cap V) \cup {w \in RegDone \cap V : n \in Targets[w]} \cup ({heldBy[n]} \cap V)

\* Nodes that depend on one of the scoped nodes sc that A does not hold, directly or through nodes A does not hold.
BelowScoped(A, sc) ==
    LET U[n \in Node] == n \notin A /\ \E p \in PP(n) : (p \in sc /\ p \notin A) \/ U[p] \/ p \in blocking
    IN {n \in Node : U[n]}
\* The nodes a scoped one blocks. A node on its last emission is one A holds: it passes the block on once it ends.
BlockedBy(A) == BelowScoped(A, scoped) \ A

RECURSIVE FixIn(_, _, _)
\* The least superset of S that holds every node of Elig with a predecessor in it.
FixIn(S, Elig, V) ==
    LET U == S \cup {n \in Elig : PredIn(n, V) \cap S # {}} IN IF U = S THEN S ELSE FixIn(U, Elig, V)

\* Support from the anchors A, and from the nodes of also.
SupportedBy(A, also) ==
    LET V == Vis
        B == BlockedBy(A)
    IN FixIn((A \cup also) \cap V, {n \in V : n \notin ghost \cup scoped \cup B}, V)

\* A node its creator replaced counts an edge into itself until its work ends, unless it is below a scoped node let go
\* of.
SupportsItself(n) == n \in atwork \cap replaced /\ PP(n) \cap blocking = {}
\* Nodes that ended or were disposed of with a body not dropped yet: a run it is in the middle of goes on, and what it
\* may write counts it until then.
GoingOn == ghost \cap reg
\* What a run supports whatever reaches its node: a replaced node itself, and what a run that goes on may write.
SupportedByARun == {n \in Vis \ (ghost \cup scoped) : SupportsItself(n) \/ \E w \in GoingOn : n \in Targets[w]}

\* What the specification means: a node with an outside handle anchors, unless it is a ghost.
TrueAnchors == {n \in Vis \ ghost : Total(hold, n) > 0} \cup over \cup oneMore \cup SupportedByARun
TrueSup == SupportedBy(TrueAnchors, {})

Idle(t) == /\ creating[t].node = None /\ taking[t] = None /\ xing[t] = {} /\ lend # t

Outside(t) == Idle(t) /\ budget > 0 /\ budget' = budget - 1

-----------------------------------------------------------------------------
(* Outside actions. *)

Clone(t, n) ==
    /\ Outside(t)
    /\ hold[t][n] > 0 /\ hold[t][n] < MaxHandles
    /\ hold' = [hold EXCEPT ![t][n] = @ + 1]
    /\ anchors' = [anchors EXCEPT ![n] = @ + 1]
    /\ UNCHANGED <<made, live, leased, ended, support, heldBy, gen, hover, reg, scoped, bodies, creating, ghost,
                   taking>>

Send(t, u, n) ==
    /\ Outside(t)
    /\ t # u /\ hold[t][n] > 0 /\ hold[u][n] < MaxHandles
    /\ hold' = [hold EXCEPT ![t][n] = @ - 1, ![u][n] = @ + 1]
    /\ UNCHANGED <<made, live, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, taking>>

\* A leased handle dropped while the lease runs counts nowhere.
LeasedDrop(t, n) ==
    /\ Outside(t)
    /\ ~ended /\ leased[t][n] > 0
    /\ leased' = [leased EXCEPT ![t][n] = @ - 1]
    /\ UNCHANGED <<made, live, hold, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating, ghost,
                   taking>>

\* Where work is modelled, a body does something only while its node is at work.
\* With Runs too, a body whose run is due does nothing before the run starts, but for an older run still under way.
BodyRuns(n) == /\ n \in AtWork => n \in atwork /\ (n \in due => n \in overtaken)
               /\ \A t \in Thread : creating[t].node # n
\* protocol/reclaim.rs reclaim: the creator's run creates the key again and takes the node back, unless that is over:
\* the run lets go of it then, and makes it anew.
Reclaim(t, c, n) ==
    /\ Outside(t)
    /\ n \in hover[c] \ over /\ BodyRuns(c)
    /\ hover' = [hover EXCEPT ![c] = @ \ {n}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, reg, scoped, bodies, creating, ghost,
                   taking>>

NoCreation == [node |-> None, step |-> "none"]
\* A creation stays under way until its handle is the caller's.
AfterHold(c) == [c EXCEPT !.step = "done"]
CreationDone(t) == creating[t].step \in {"none", "done"}

-----------------------------------------------------------------------------
(* Support, counted per node (design option B of research/ownership). A count that reaches zero lets its node go at     *)
(* once, under the node's own lock, and takes one from each node its edges reach. Nodes that hold each other count each *)
(* other: they stay as long as one of them has an edge into itself through the others, and nothing looks for them.      *)

\* The support edges out of n that a count records: to its children, its generation and holdover, and
\* its targets once it is registered. A scoped node's in-edges do not count, nor those of one that has ended.
Written(n) == IF n \in reg THEN (Targets[n] \cap live) \ (scoped \cup ghost) ELSE {}
OutE(n) == (({c \in live : n \in PP(c)} \cup gen[n]) \ (scoped \cup ghost)) \cup Written(n)
AnchorBit(n) == IF anchors[n] # 0 THEN 1 ELSE 0
\* The nodes a scoped one that ended keeps from what reaches them otherwise, with the anchor counts an.
BlockedOf(an) == IF blocking = {} THEN {} ELSE {n \in Node : an[n] = 0 /\ PP(n) \cap blocking # {}}

\* A value of n is under way to its readers.
Delivering(n) == \E a \in arriving : a[1] = n
\* Whether anything reaches a node, read under its lock. What delivers a scoped node's value holds the node until
\* its readers are told: a hold that support reads and a run's start does not (DeclinesRun).
Want(n) == /\ n \notin ghost
           /\ IF n \in scoped THEN anchors[n] # 0 \/ Delivering(n)
              ELSE (cnt[n] > 0 \/ SupportsItself(n)) /\ n \notin BlockedOf(anchors)

\* The nodes whose handles ask for no last emission: scoped ones with a body. A scoped source goes once what was written
\* to it is delivered, and a node that reads a scoped one didn't opt out.
AskedToGo == scoped \cap Body
\* The scoped nodes with a body whose last handle is gone: their runs are cancelled.
Cancelled == {n \in AskedToGo : anchors[n] = 0}
\* A node at work that nothing reaches is kept for one more emission, unless it was asked to go, and until it ends.
KeptAtWork(n) == n \in over \/ (n \in atwork /\ n \notin ghost \cup AskedToGo)
Keep(n) == Want(n) \/ KeptAtWork(n)
\* Whether n, as it ends, blocks what reads it, and the crossings of what that changes something for.
Blocks(n) == n \in scoped \/ PP(n) \cap blocking # {}
BlockBelow(n) == IF Blocks(n) THEN {<<m, 0>> : m \in {c \in live : n \in PP(c) /\ anchors[c] = 0}} ELSE {}

\* Who holds a node's lock between two steps: a thread.
Unlocked(n) == locked[n] = None
HoldsNoLock(t) == \A n \in InSteps : locked[n] # t

\* The node's flags, in one read: support holds it, and not only until its next emission.
InLine(n) == n \in supd \ oneMore

Delta(S, d) == [m \in Node |-> IF m \in S THEN d ELSE 0]

\* An atomic change of the counts of S by -1 on thread t, and what it leaves: a crossing for each that falls to zero.
\* xr and xa: crossings the step takes off t's list and adds to it. A crossing brings its node in line with its count,
\* read under the node's lock, and makes the changes it gathers before it releases that.
TakeBack(t, S, xr, xa) ==
    /\ cnt' = [m \in Node |-> IF m \in S THEN cnt[m] - 1 ELSE cnt[m]]
    /\ xing' = [xing EXCEPT ![t] = (@ \ xr) \cup xa \cup {<<m, -1>> : m \in {u \in S : cnt[u] = 1}}]

\* An atomic decrement of n's count on thread t; ex: crossings the same step adds.
Dec(t, n, ex) ==
    /\ cnt' = [cnt EXCEPT ![n] = @ - 1]
    /\ xing' = [xing EXCEPT ![t] = @ \cup ex \cup (IF cnt[n] = 1 THEN {<<n, -1>>} ELSE {})]

\* What a creator that is gone leaves behind is settled once, as nodes like any other: <<m, 0>> for each.
SettleLeft(S) == {<<m, 0>> : m \in S}

\* The last anchoring handle's drop takes one from the node's count.
Drop(t, n) ==
    /\ Outside(t)
    /\ hold[t][n] > 0
    /\ hold' = [hold EXCEPT ![t][n] = @ - 1]
    /\ anchors' = [anchors EXCEPT ![n] = @ - 1]
    /\ IF anchors[n] = 1 THEN Dec(t, n, IF n \in BlockedOf(anchors') THEN {<<n, 0>>} ELSE {})
       ELSE UNCHANGED <<cnt, xing>>
    /\ UNCHANGED <<made, live, leased, ended, support, heldBy, gen, hover, reg, scoped, bodies, creating, ghost, taking,
                   lend, locked>>

\* New handles are counted first, as many as add says for each node, then the thread looks at each node's flags.
CountHandles(add) ==
    /\ anchors' = [n \in Node |-> anchors[n] + add[n]]
    /\ cnt' = [n \in Node |-> IF add[n] > 0 /\ anchors[n] = 0 THEN cnt[n] + 1 ELSE cnt[n]]
\* A body clones a handle it captured, or a state reader takes one.
BodyClone(t, w, n) ==
    /\ Outside(t)
    /\ hold[t][n] < MaxHandles
    /\ \/ n \in Captures(w) /\ (w \in GoingOn \/ (w \notin ghost /\ Visible(w) /\ BodyRuns(w)))
       \/ w = n /\ n \in StateRead
    /\ CountHandles(Delta({n}, 1))
    /\ taking' = [taking EXCEPT ![t] = n]
    /\ UNCHANGED <<made, live, hold, leased, ended, support, heldBy, gen, hover, reg, scoped, bodies, creating, ghost,
                   xing, lend, locked>>

\* A node that isn't in line is settled first, under its lock: the handle then keeps it, or finds that it has ended.
Taken(t) == IF lend = t THEN {n \in Node : Total(leased, n) > 0} ELSE {taking[t]} \ {None}
NotInLine(t) == {n \in Taken(t) \ ghost : ~InLine(n)}
FindsNotInLine(t) ==
    /\ xing[t] = {} /\ NotInLine(t) # {}
    /\ xing' = [xing EXCEPT ![t] = {<<n, 1>> : n \in NotInLine(t)}]
    /\ UNCHANGED <<nvars, budget, cnt, lend, locked>>
MayReturn(t) == CreationDone(t) /\ xing[t] = {} /\ NotInLine(t) = {}

HandleIsTaken(t) ==
    /\ taking[t] # None /\ MayReturn(t)
    /\ hold' = [hold EXCEPT ![t][taking[t]] = @ + 1]
    /\ creating' = [creating EXCEPT ![t] = NoCreation]
    /\ taking' = [taking EXCEPT ![t] = None]
    /\ UNCHANGED <<made, live, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, ghost, budget,
                   cnt, xing, lend, locked>>

\* The block ends: its handles count as anchors, and are outside handles once the thread has looked at their nodes, as a
\* body's clone does (LeaseDone).
LeaseEnd(t) ==
    /\ Outside(t)
    /\ ~ended
    /\ CountHandles([n \in Node |-> Total(leased, n)])
    /\ ended' = TRUE
    /\ lend' = t
    /\ UNCHANGED <<made, live, hold, leased, support, heldBy, gen, hover, reg, scoped, bodies, creating, ghost, taking,
                   xing, locked>>

LeaseDone(t) ==
    /\ lend = t /\ MayReturn(t)
    /\ hold' = [u \in Thread |-> [n \in Node |-> hold[u][n] + leased[u][n]]]
    /\ leased' = [u \in Thread |-> [n \in Node |-> 0]]
    /\ lend' = None
    /\ UNCHANGED <<made, live, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating, ghost,
                   budget, taking, cnt, xing, locked>>

\* Scoping: the node's in-edges stop counting, so its count is its anchor alone; its creator lets go
\* of it. Scoping a node that has ended changes nothing.
Scope(t, n) ==
    /\ Unlocked(n)
    /\ Outside(t) /\ n \notin ghost
    /\ n \in Scopable /\ n \notin scoped /\ hold[t][n] > 0
    /\ scoped' = scoped \cup {n}
    /\ support' = support \ {n}
    /\ heldBy' = [heldBy EXCEPT ![n] = None]
    /\ gen' = IF heldBy[n] # None THEN [gen EXCEPT ![heldBy[n]] = @ \ {n}] ELSE gen
    /\ hover' = IF heldBy[n] # None THEN [hover EXCEPT ![heldBy[n]] = @ \ {n}] ELSE hover
    /\ cnt' = [cnt EXCEPT ![n] = 1]
    /\ xing' = [xing EXCEPT ![t] = @ \cup {<<n, 0>>}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, reg, bodies, creating, ghost, taking, lend, locked>>

\* A creator's next run releases its generation: one from each unkeyed member, under its lock. The engine takes it from
\* the count after that lock, by a mark on the member that the creator's crossings set: the count is one too high
\* meanwhile, and the member settles as it is taken.
CreatorRun(t, c) ==
    /\ Outside(t)
    /\ gen[c] \ hover[c] # {} /\ c \notin ghost /\ Visible(c) /\ BodyRuns(c) /\ Unlocked(c)
    /\ \E rel \in {gen[c] \ Keyed} :
       /\ heldBy' = [n \in Node |-> IF n \in rel THEN None ELSE heldBy[n]]
       /\ gen' = [gen EXCEPT ![c] = @ \cap Keyed]
       /\ hover' = [hover EXCEPT ![c] = gen[c] \cap Keyed]
       /\ TakeBack(t, rel, {}, {})
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, reg, scoped, bodies, creating, ghost, taking,
                   lend, locked>>

\* The run ended without a successor: the holdover it did not reclaim is released.
RunEnd(t, c) ==
    /\ Outside(t) /\ Unlocked(c)
    /\ hover[c] # {}
    /\ \E rel \in {hover[c]} :
       /\ heldBy' = [n \in Node |-> IF n \in rel THEN None ELSE heldBy[n]]
       /\ gen' = [gen EXCEPT ![c] = @ \ rel]
       /\ hover' = [hover EXCEPT ![c] = {}]
       /\ TakeBack(t, rel, {}, {})
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, reg, scoped, bodies, creating, ghost, taking,
                   lend, locked>>

\* The node counts its handle and each parent that has not ended, read under that parent's lock as it
\* subscribes, and inherits written above from its parents. The handle is the caller's once the
\* creation is done (HandleIsTaken): until then no other creation reads the node.
CreateAlloc(t, n) ==
    /\ Outside(t) /\ \A p \in Parents[n] : Unlocked(p)
    /\ n \notin made
    /\ \A x \in Captures(n) \cup Parents[n] : Visible(x) /\ \A u \in Thread : creating[u].node # x
    /\ Creator[n] = None \/ (Visible(Creator[n]) /\ BodyRuns(Creator[n]))
    /\ made' = made \cup {n}
    /\ live' = live \cup {n}
    /\ anchors' = [anchors EXCEPT ![n] = 1]
    /\ taking' = [taking EXCEPT ![t] = n]
    /\ creating' = [creating EXCEPT ![t] = [node |-> n, step |-> "hold"]]
    /\ cnt' = [cnt EXCEPT ![n] = 1 + Cardinality(Parents[n] \cap supd)]
    /\ UNCHANGED <<hold, leased, ended, support, heldBy, gen, hover, reg, scoped, bodies, ghost, xing, lend, locked>>

\* The creator's generation, unless the creator has ended; then support's
\* self-reference, unless disposal made the node a ghost meanwhile.
CreateHold(t) ==
    /\ creating[t].node # None /\ creating[t].step = "hold"
    /\ Creator[creating[t].node] \notin {n \in Node : ~Unlocked(n)}
    /\ \E n \in {creating[t].node} :
       \E c \in {Creator[n]} :
       \E held \in {c # None /\ c \notin ghost} :
          /\ heldBy' = IF held THEN [heldBy EXCEPT ![n] = c] ELSE heldBy
          /\ gen' = IF held THEN [gen EXCEPT ![c] = @ \cup {n}] ELSE gen
          /\ cnt' = IF held THEN [cnt EXCEPT ![n] = @ + 1] ELSE cnt
          /\ support' = IF Supportable(n) \/ (~held /\ c # None) THEN support \cup {n} ELSE support
          /\ creating' = [creating EXCEPT ![t] =
                            IF Targets[n] = {} THEN AfterHold(creating[t]) ELSE [@ EXCEPT !.step = "register"]]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, hover, reg, scoped, bodies, ghost, budget, taking, xing,
                   lend, locked>>

\* The writer joins each target's writer list under the target's lock, adding one to its count.
CreateRegister(t) ==
    /\ creating[t].node # None /\ creating[t].step = "register"
    /\ \E n \in {creating[t].node} :
       \E X \in {(Targets[n] \cap live) \ (scoped \cup ghost)} :
       /\ reg' = reg \cup {n}
       /\ cnt' = [m \in Node |-> IF m \in X THEN cnt[m] + 1 ELSE cnt[m]]
       /\ xing' = [xing EXCEPT ![t] = @ \cup {<<m, 1>> : m \in {x \in X : ~InLine(x)}}]
    /\ creating' = [creating EXCEPT ![t] = AfterHold(creating[t])]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, scoped, bodies, ghost, budget,
                   taking, lend, locked>>

\* A node that ends gives up its support and its body, leaves its parents and its creator, and lets go of its
\* generation, keyed nodes and holdover, and of what reads it. What its body may write it lets go of as that is dropped
\* (BodyDrop).
TearDown(t, n, xr, xa) ==
    /\ ghost' = ghost \cup {n}
    /\ support' = support \ {n}
    /\ heldBy' = [m \in Node |-> IF m \in gen[n] \cup {n} THEN None ELSE heldBy[m]]
    /\ gen' = [c \in Node |-> IF c = n THEN {} ELSE gen[c] \ {n}]
    /\ hover' = [c \in Node |-> IF c = n THEN {} ELSE hover[c] \ {n}]
    /\ bodies' = IF Captures(n) # {} THEN bodies \cup {n} ELSE bodies
    /\ TakeBack(t, OutE(n) \ Written(n), xr, SettleLeft(gen[n]) \cup xa)
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, reg, scoped, creating, taking, lend>>

\* lifetime/dispose.rs: the node stops alone, and each edge out of it is taken back once. The engine takes its lock
\* three times, to close it, to settle it and to close its scheduling, and one step stands for them: once closed it
\* refuses children, and what still joins its generation is taken back by one of the later two. A child keeps its edge
\* until the node's last value has come to it: here the node is disposed of once it has.
Dispose(t, n) ==
    /\ Outside(t) /\ Unlocked(n)
    /\ n \in Disposable \ ghost /\ hold[t][n] > 0 /\ Visible(n)
    /\ ~Delivering(n) /\ (n \in unheard => n \in Body)
    /\ TearDown(t, n, {}, {})
    /\ UNCHANGED locked

\* The blocking pool drops the body of a node that has ended, once the run it is in the middle of is over, and the
\* handles it captured.
BodyDrop(t, w) ==
    /\ w \in bodies
    /\ bodies' = bodies \ {w}
    /\ reg' = reg \ {w}
    /\ TakeBack(t, Written(w), {}, {})
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, scoped, creating, ghost,
                   budget, taking, lend, locked>>

\* graph/node.rs Drop: a node that nothing refers to is freed, once it has ended (Ends).
Free(n) ==
    /\ n \in live \cap ghost /\ Refs(n) = 0
    /\ live' = live \ {n}
    /\ UNCHANGED <<made, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies, creating,
                   ghost, taking, budget, cvars>>

\* A node whose creator is gone, not replaced by its next run, is a node like any other.
LeftBehind(n) == Creator[n] # None /\ heldBy[n] = None /\ n \notin replaced
                 /\ ~\E t \in Thread : creating[t].node = n /\ creating[t].step = "hold"
\* What support's self-reference holds. It stands for the task that delivers a last emission, too (Stays).
Holdable(n) == (Supportable(n) \/ LeftBehind(n)) /\ n \notin scoped

\* Nothing that outlasts a run's task reaches n, with support holding sp: no anchor, no creator, no hold of support's,
\* no child and no captured or leased handle.
LetGoOf(n, sp) ==
    /\ anchors[n] = 0 /\ heldBy[n] = None /\ n \notin sp /\ Total(leased, n) = 0
    /\ \A c \in live \ ghost : n \notin Parents[c]
    /\ \A w \in (live \ ghost) \cup bodies : n \notin Captures(w)

\* In steps: a node that nothing reaches shows itself let go of, or marked, and its count is read again: a handle
\* counted meanwhile is either read or sees the node so.
Shows(t, x) ==
    /\ x \in xing[t] /\ Unlocked(x[1]) /\ HoldsNoLock(t)
    /\ x[1] \in InSteps \ ghost /\ ~Want(x[1])
    /\ locked' = [locked EXCEPT ![x[1]] = t]
    /\ UNCHANGED <<nvars, budget, cnt, xing, lend, rvars, wvars>>
\* The thread that settles x[1] has its lock.
HasLock(t, x) == /\ x \in xing[t]
                 /\ \/ locked[x[1]] = t
                    \/ Unlocked(x[1]) /\ HoldsNoLock(t) /\ (x[1] \in InSteps \ ghost => Want(x[1]))
\* A crossing of a node that something reaches, or that is at work: support's self-reference follows, and so does what
\* it is to do with its work. One that has ended stays so.
Stays(t, x) ==
    /\ HasLock(t, x) /\ (x[1] \in ghost \/ Keep(x[1]))
    /\ \E n \in {x[1]} :
       /\ oneMore' = IF n \notin over \cup ghost /\ ~Want(n) THEN oneMore \cup {n} ELSE oneMore \ {n}
       /\ support' = IF n \notin ghost /\ (Holdable(n) \/ n \in over \/ n \in oneMore' \ replaced)
                     THEN support \cup {n} ELSE support \ {n}
       /\ atwork' = atwork \ (Cancelled \cap {n})
       /\ unheard' = unheard \cap atwork'
       /\ overtaken' = overtaken \cap atwork'
       /\ locked' = [locked EXCEPT ![n] = None]
    /\ xing' = [xing EXCEPT ![t] = @ \ {x}]
    /\ UNCHANGED <<made, live, hold, leased, ended, anchors, heldBy, gen, hover, reg, scoped, bodies, creating, ghost,
                   taking, budget, cnt, lend, rvars, arriving, over, replaced, blocking>>

-----------------------------------------------------------------------------
(* Runs. A run's task holds a strong reference to its node while it starts, polls or ends the run, and *)
(* nothing else: what a body does meanwhile is any thread's outside actions.                           *)

\* A replaced node whose work is over is settled: its edge into itself is gone.
SettledAtRest(n) == /\ LET left == IF n \in replaced THEN {<<n, -1>>} ELSE {}
                       IN \E t \in Thread : xing' = [xing EXCEPT ![t] = @ \cup left]
                    /\ UNCHANGED <<nvars, budget, cnt, lend, locked>>

\* The task drops its reference, once its run has ended or suspended, or was declined.
RunTaskEnd(t) ==
    /\ running[t] # None /\ running[t] \notin due
    /\ running' = [running EXCEPT ![t] = None]
    /\ UNCHANGED <<nvars, budget, cvars, due>>

\* engine/protocol/lifecycle.rs start_run. A task takes a reference to a node with a run due, off its lock; then, under
\* it, the run starts, unless the node is a ghost, is scoped with no handle left, or was replaced and nothing but the
\* task keeps it: its work is cancelled. The edge from a node disposed of, there until the last value of that is
\* delivered, doesn't count. That nothing reaches a node is not enough: what a creator that ended leaves behind is held
\* by nothing until it is settled.
RunTaken(t, n) ==
    /\ n \in due /\ running[t] = None /\ Visible(n)
    /\ running' = [running EXCEPT ![t] = n]
    /\ UNCHANGED <<nvars, budget, cvars, due, wvars>>
DeclinesRun(n) == n \in ghost \cup Cancelled \/ (n \in replaced /\ LetGoOf(n, support))
RunStarts(t) ==
    /\ running[t] \in due /\ Unlocked(running[t])
    /\ \E n \in {running[t]} :
       /\ due' = due \ {n}
       /\ IF DeclinesRun(n)
          THEN atwork' = atwork \ {n} /\ unheard' = unheard \ {n} /\ overtaken' = overtaken \ {n} /\ SettledAtRest(n)
          ELSE UNCHANGED <<atwork, unheard, overtaken, nvars, budget, cvars>>
    /\ UNCHANGED <<oneMore, running, arriving, over, replaced, blocking>>

-----------------------------------------------------------------------------
(* Work. A node is at work from the lock section that makes it so, before any task takes it up: a write or a  *)
(* reflow through a handle, a body's write to a target, a creation, and what a parent emits, delivered to    *)
(* each child under that child's own lock. Bodies emit, write and end when they please, so none of it is one *)
(* of lithia's own steps but a delivery under way.                                                          *)

\* Budget bounds bodies' steps as it does every outside action. A model of bodies that go on for ever overrides this by
\* FALSE: Budget then bounds the rest.
WorkIsBounded == TRUE
StepOfWork(t) == /\ IF WorkIsBounded THEN Outside(t) ELSE Idle(t) /\ UNCHANGED budget
                 /\ UNCHANGED <<nvars, cvars>>

\* What the lifetimes' variables keep in a step of work.
LifetimesStay == UNCHANGED <<nvars, budget, cvars>>

\* A change that n takes, under its lock: a run of it, or a source's value, is due. One that finds a run under way
\* overtakes that run.
TakesChange(n) ==
    /\ Unlocked(n)
    /\ atwork' = atwork \cup {n}
    /\ due' = IF n \in Runs THEN due \cup {n} ELSE due
    /\ UNCHANGED running
    /\ unheard' = unheard \cup {n}
    /\ overtaken' = IF n \in (atwork \cap Body) \ due THEN overtaken \cup {n} ELSE overtaken
    /\ UNCHANGED <<oneMore, over, replaced, blocking>>

\* A write, a load or a reflow through an outside handle; one recorded in a batch is work until it is delivered.
WorkFromHandle(t, n) ==
    /\ StepOfWork(t)
    /\ n \in AtWork \ (atwork \cup ghost) /\ hold[t][n] > 0
    /\ UNCHANGED arriving
    /\ TakesChange(n)

\* A body at work writes one of its targets, or hands it a load.
WorkFromBody(t, w, n) ==
    /\ StepOfWork(t)
    /\ w \in GoingOn \/ (w \in atwork /\ BodyRuns(w) /\ Visible(w))
    /\ n \in Targets[w]
    /\ n \in AtWork \ (atwork \cup ghost)
    /\ UNCHANGED arriving
    /\ TakesChange(n)

\* The deliveries of a new value of n: its readers that are not being freed are read once, and each is told under its
\* own lock (WorkArrives).
DeliveriesOf(n) == {<<n, c>> : c \in {m \in AtWork : n \in PP(m) /\ Visible(m)}}
Delivers(n) == arriving' = arriving \cup DeliveriesOf(n)

\* A new value of n, by its latest run, or by one that a change overtook (older). A source delivers a write once
\* (SourceDelivers). With no other emission of n to come, that of a node that is to end with it is its last: from here
\* on the node is over, whatever reaches it. The latest run may go on, though that is its last.
Emit(t, n, older) ==
    /\ StepOfWork(t)
    /\ n \in (IF older THEN overtaken ELSE (atwork \cap Body) \ due) \ over
    /\ Visible(n) /\ ~Delivering(n) /\ Unlocked(n)
    /\ Delivers(n)
    /\ over' = over \cup ((oneMore \cap {n}) \ (IF older THEN unheard ELSE overtaken))
    /\ oneMore' = oneMore \ over'
    /\ unheard' = IF older THEN unheard ELSE unheard \ {n}
    /\ overtaken' = IF older THEN overtaken \ {n} ELSE overtaken
    /\ UNCHANGED <<atwork, replaced, blocking, rvars>>

\* A source's written value is delivered, once.
SourceDelivers(n) ==
    /\ n \in atwork \ Body /\ n \in unheard /\ ~Delivering(n) /\ Unlocked(n)
    /\ Delivers(n)
    /\ unheard' = unheard \ {n}
    /\ LifetimesStay
    /\ UNCHANGED <<atwork, oneMore, over, overtaken, replaced, blocking, rvars>>

\* What declines a change: a disposed or ended node, one that is over, and one that nothing reaches
\* that was asked to go or replaced.
Declines(c) == c \in ghost \cup over \/ c \in Cancelled \/ (c \in replaced /\ ~Want(c))
\* protocol/propagate.rs release_children: the child's entry becomes ready under its lock. Whichever thread tells the
\* last reader of a scoped node gives back the hold it had on that node.
WorkArrives(a) ==
    /\ a \in arriving /\ Unlocked(a[2])
    /\ arriving' = arriving \ {a}
    /\ IF a[1] \in scoped \ ghost /\ anchors[a[1]] = 0 /\ ~Delivering(a[1])'
       THEN /\ \E t \in Thread : xing' = [xing EXCEPT ![t] = @ \cup {<<a[1], -1>>}]
            /\ UNCHANGED <<nvars, budget, cnt, lend, locked>>
       ELSE LifetimesStay
    /\ IF Declines(a[2]) THEN UNCHANGED <<atwork, oneMore, over, unheard, overtaken, replaced, blocking, rvars>>
       ELSE TakesChange(a[2])

\* The run, its last load or the batch is done, its last value delivered.
WorkEnds(n) ==
    /\ n \in atwork /\ ~\E a \in arriving : a[1] = n
    /\ Unlocked(n)
    /\ atwork' = atwork \ {n}
    /\ n \notin oneMore \cup over \cup due /\ (n \notin Body => n \notin unheard)
    /\ unheard' = unheard \ {n}
    /\ overtaken' = overtaken \ {n}
    /\ SettledAtRest(n)
    /\ UNCHANGED <<oneMore, arriving, over, replaced, blocking, rvars>>

\* A node that is to end with its next emission is over without one too: once its work is over, or its ten seconds are,
\* which may be at any moment, a delivery of an earlier value under way or not. A write under way is not a run. The time
\* of a run that is due begins as it starts.
IsOverWithoutOne(n) ==
    /\ n \in oneMore \ due /\ Unlocked(n)
    /\ n \notin Body => n \notin unheard
    /\ over' = over \cup {n}
    /\ oneMore' = oneMore \ {n}
    /\ LifetimesStay
    /\ UNCHANGED <<atwork, arriving, unheard, overtaken, replaced, blocking, rvars>>

\* A node with a body has its first run due once its creation is done, registered with its targets and their rises done.
FirstRuns == {n \in AtWork \cap Body : \E t \in Thread : creating[t].node = n /\ creating'[t].node = None}
\* What a step of the lifetimes does to work: it makes a first run due, and cancels an ended node's work. What ended and
\* blocks is given. A creator that lives replaces what it lets go of; one that is gone, what it held over and nothing
\* else.
WorkFollows(blocks) ==
    /\ blocking' = (blocking \cup blocks) \cap live'
    /\ atwork' = ((atwork \cup FirstRuns) \cap live') \ ghost'
    /\ UNCHANGED arriving
    /\ unheard' = (unheard \cup FirstRuns) \cap atwork'
    /\ overtaken' = overtaken \cap atwork'
    /\ replaced' = replaced \cup {n \in Node \ (scoped' \cup ghost') : heldBy[n] # None /\ heldBy'[n] = None
                                    /\ (heldBy[n] \in live' \ ghost' \/ n \in hover[heldBy[n]])}
    /\ oneMore' = (oneMore \cap live') \ (ghost' \cup Cancelled')
    /\ over' = over \ ghost'
\* What such a step does to runs. A run stays due as its node ends or is let go of: a task finds that as it takes it up.
RunsFollow == due' = (due \cup (FirstRuns \cap Runs)) \cap live' /\ UNCHANGED running
\* A node ends, for good: as nothing reaches it, as its last emission is delivered, or as nothing refers to it any more.
\* What it made is left behind; what it held over for its run is replaced. A handle on it holds a constant.
Ends(t, n, xr) ==
    /\ TearDown(t, n, xr, BlockBelow(n))
    /\ locked' = [locked EXCEPT ![n] = None]
    /\ UNCHANGED budget
    /\ RunsFollow /\ WorkFollows(IF Blocks(n) THEN {n} ELSE {})
IsLetGoOf(t, x) == HasLock(t, x) /\ x[1] \notin ghost /\ ~Keep(x[1]) /\ Ends(t, x[1], {x})
IsOver(t, n) == n \in over /\ ~Delivering(n) /\ Idle(t) /\ Unlocked(n) /\ Ends(t, n, {})
IsUnreferenced(t, n) == n \in live \ ghost /\ Refs(n) = 0 /\ Ends(t, n, {})

-----------------------------------------------------------------------------

Init ==
    /\ made = Born
    /\ live = Born
    /\ hold = Hold0
    /\ leased = Leased0
    /\ ended = FALSE
    /\ anchors = [n \in Node |-> Total(Hold0, n)]
    /\ support = {n \in Born : Supportable(n)}
    /\ heldBy = [n \in Node |-> IF n \in Born THEN Creator[n] ELSE None]
    /\ gen = [c \in Node |-> {n \in Born : Creator[n] = c}]
    /\ hover = [c \in Node |-> {}]
    /\ reg = {n \in Born : Targets[n] # {}}
    /\ scoped = {}
    /\ bodies = {}
    /\ creating = [t \in Thread |-> NoCreation]
    /\ ghost = {}
    /\ budget = Budget
    /\ taking = [t \in Thread |-> None]
    /\ xing = [t \in Thread |-> {}]
    /\ lend = None
    /\ locked = [n \in Node |-> None]
    /\ running = [t \in Thread |-> None]
    /\ due = {}
    /\ atwork = {}
    /\ arriving = {}
    /\ oneMore = {}
    /\ over = {}
    /\ unheard = {}
    /\ overtaken = {}
    /\ replaced = {}
    /\ blocking = {}
    \* Counts as the anchors and edges of Born give them, each of these reached (assigned after the conjuncts above).
    /\ Assert(supd = TrueSup, "a node that nothing reaches at the start has ended")
    /\ cnt = [n \in Node |-> IF n \in Born THEN AnchorBit(n) + Cardinality({p \in supd : n \in OutE(p)}) ELSE 0]

SettlingBy(t) == \E x \in xing[t] : Shows(t, x) \/ Stays(t, x) \/ IsLetGoOf(t, x)

LifetimeStepBy(t) ==
    \/ CreateHold(t) \/ CreateRegister(t) \/ HandleIsTaken(t) \/ LeaseDone(t) \/ FindsNotInLine(t)
    \/ \E n \in bodies : BodyDrop(t, n)
\* What a step of the lifetimes that ends no node does to runs and work.
Follow == RunsFollow /\ WorkFollows({})

\* What is lithia's to do. A run's end without a value is the body's.
Internal ==
    \/ ((\E t \in Thread : LifetimeStepBy(t)) \/ \E n \in Node : Free(n)) /\ Follow
    \/ \E t \in Thread : \/ SettlingBy(t) \/ RunStarts(t) \/ \E n \in due : RunTaken(t, n)
                         \/ RunTaskEnd(t) /\ UNCHANGED wvars
                         \/ \E n \in Node : IsOver(t, n) \/ IsUnreferenced(t, n)
    \/ \E a \in arriving : WorkArrives(a)
    \/ \E n \in atwork : SourceDelivers(n) \/ (n \notin Body /\ WorkEnds(n))
    \/ \E n \in oneMore : IsOverWithoutOne(n)
Next ==
    \/ Internal
    \/ /\ \/ \E t \in Thread, n \in Node :
                \/ Drop(t, n) \/ Scope(t, n) \/ CreatorRun(t, n) \/ RunEnd(t, n) \/ CreateAlloc(t, n) \/ Dispose(t, n)
                \/ \E w \in Node : BodyClone(t, w, n)
                \/ /\ \/ Clone(t, n) \/ LeasedDrop(t, n)
                      \/ \E w \in Node : Reclaim(t, w, n)
                      \/ \E u \in Thread : Send(t, u, n)
                   /\ UNCHANGED cvars
          \/ \E t \in Thread : LeaseEnd(t)
       /\ Follow
    \/ \E t \in Thread, n \in AtWork :
          \/ WorkFromHandle(t, n) \/ \E older \in BOOLEAN : Emit(t, n, older)
          \/ \E w \in Body : WorkFromBody(t, w, n)
    \/ \E n \in atwork \cap Body : WorkEnds(n)

\* No fairness: the models check through Progress and Acyclic that lithia comes to rest.
Unfair == Init /\ [][Next]_vars

\* With WorkIsBounded FALSE: bodies go on as they please, or hang, and none of it is fair. What lithia does is,
\* step by step, so that a body's work can't pass for progress: each thread's operation goes on, what is under way
\* arrives, and the limit strikes a node that stays on its last emission.
ThreadGoesOn(t) == \/ LifetimeStepBy(t) /\ Follow
                   \/ SettlingBy(t)
SourceGoesOn(n) == SourceDelivers(n) \/ (n \notin Body /\ WorkEnds(n))
WhateverBodiesDo ==
    /\ Unfair
    /\ \A t \in Thread : WF_vars(ThreadGoesOn(t))
    /\ \A c \in Node : \A p \in Parents[c] : WF_vars(WorkArrives(<<p, c>>))
    /\ \A n \in Node : /\ WF_vars(SourceGoesOn(n))
                       /\ WF_vars(IsOverWithoutOne(n))
                       /\ WF_vars(\E t \in Thread : IsOver(t, n) \/ IsUnreferenced(t, n))

-----------------------------------------------------------------------------
(* Properties. *)

Quiescent ==
    /\ \A t \in Thread : Idle(t) /\ running[t] = None
    /\ due \cap live = {} /\ arriving = {}
    \* What is left of work is a body's to do, or the limit's.
    /\ atwork \subseteq Body /\ over = {}
    /\ bodies = {} /\ \A n \in InSteps : Unlocked(n)
    /\ \A n \in live : Refs(n) > 0

\* Every anchor count is the number of outside handles.
CountsExact == \A n \in Node : anchors[n] = Total(hold, n) + Cardinality({t \in Thread : taking[t] = n})
                                              + (IF ended THEN Total(leased, n) ELSE 0)

\* A node's parents, captures and generation live while it does, or until it is disposed of.
RefsHeld == /\ \A n \in live \ ghost : Parents[n] \cup gen[n] \subseteq live
            /\ \A w \in (live \ ghost) \cup bodies : Captures(w) \subseteq live

\* Nodes that hold each other stay after the last handle, and hold what is below them: until one of them is disposed of,
\* their source is scoped, or the node whose body made them runs again and nothing made outside it reads them.
\* HeldByACycle: the supported nodes on such a cycle or below one, which the properties that let go of what no handle
\* reaches leave out, but for those that a scoped node blocks.
RECURSIVE ReachIn(_, _)
ReachIn(S, V) == LET nx == (UNION {OutE(n) : n \in S}) \cap V IN IF nx \subseteq S THEN S ELSE ReachIn(S \cup nx, V)
HeldByACycle == IF reg = {} THEN {}
                ELSE LET V == supd \ BlockedBy(TrueAnchors)
                     IN ReachIn({n \in V : n \in ReachIn(OutE(n) \cap V, V)}, V)

\* Once lithia has nothing left to do, support holds what it is to hold of the nodes an anchor reaches.
SupportHolds == Quiescent => \A n \in TrueSup : Holdable(n) => n \in support

\* A node is in its creator's generation exactly when it names that creator, and a holdover holds
\* only keyed members of it.
GenerationsExact ==
    /\ \A c, m \in Node : m \in gen[c] <=> heldBy[m] = c
    /\ \A c \in Node : hover[c] \subseteq gen[c] \cap Keyed

\* A ghost holds nothing, and support does not hold it: with CountsMatch, each of its edges is given back once.
GhostsReleased == \A g \in ghost : g \notin support /\ gen[g] = {} /\ hover[g] = {}

\* While no thread is between two steps under a node's lock, every count is its anchor plus its in-edges from supported
\* nodes.
CountsMatch ==
    (\A m \in Node : Unlocked(m)) =>
        \A n \in live \ (ghost \cup {creating[t].node : t \in Thread}) :
            cnt[n] = AnchorBit(n) + Cardinality({p \in supd : n \in OutE(p)})
                     + Cardinality({w \in GoingOn : n \in Targets[w] \ scoped})
\* Once lithia has nothing left to do, a node that has not ended is one that something reaches, or that is at work.
StateFollows == Quiescent => \A n \in live \ ghost : Want(n) \/ n \in oneMore
\* What a handle in someone's hands reaches, or a body that may still run: what it writes, be it at work or going on after
\* its node has ended, and its own node where that was replaced, which does as one with a handle would.
InHand == {n \in Vis \ ghost : Total(hold, n) > 0}
MayRun(w) == w \in GoingOn \/ (w \in atwork \cap Body /\ BodyRuns(w))
WrittenByARun == UNION {Written(w) : w \in {u \in live : MayRun(u)}}
RunsOn == {w \in replaced \ ghost : MayRun(w)}
FedFromOutside == SupportedBy(InHand, (WrittenByARun \cup RunsOn) \ BlockedBy(InHand))
\* That isn't to end with its next emission, nor let go of.
HeldIsSupported == FedFromOutside \subseteq supd \ oneMore
\* Once lithia has nothing left to do, the nodes that haven't ended are those an anchor reaches, and what a cycle holds.
SupportExact == Quiescent => supd \subseteq TrueSup \cup HeldByACycle

\* A node declines a change that reaches it, or, with Runs, a due run that a task takes up, only if it was
\* asked to go, itself scoped or replaced by its creator's next run, or was let go of below a scoped one; as a ghost; or
\* as one that is over.
\* It does so only with no handle on it, nor on what reaches it where that would keep it; and a
\* due run of a replaced node, only with no reader of it and no capture either.
Declined == {n \in ((due \ due') \cup {a[2] : a \in arriving \ arriving'}) \cap live' : n \notin atwork'}
DeclineOnlyWhereAsked ==
    [][Declined # {} => LET TS == TrueSup IN
         \A n \in Declined \ (ghost \cup over) :
             /\ Total(hold, n) = 0 /\ n \in replaced \cup ((scoped \cup blocking) \ TS)
             /\ n \in (due \ due') \cap replaced => LetGoOf(n, support)]_vars
\* No run starts once its work was cancelled: at a scoped node without a handle, at a replaced one that no handle,
\* reader or capture holds, or at a node let go of with its run due.
CancelledStartsNoRun ==
    [][\A n \in (due \ due') \cap atwork' :
         /\ n \in atwork \/ Want(n) \/ n \in replaced
         /\ n \in scoped => anchors[n] # 0
         /\ n \in replaced => ~LetGoOf(n, support)]_vars

\* A due run is there for a change that nothing has served yet, and its node is at work until it starts, unless its work
\* was cancelled as it was asked to go.
DueIsAtWork == \A n \in due \ ghost : n \in atwork \cap unheard \/ n \in AskedToGo
\* A node is over only once its last run has started.
LastRunStarts == over \cap due = {}

\* With AtWork: work starts only at a node support reaches, by its count, unless it is scoped, below a scoped node, or
\* let go of by its creator; or unless it comes from a node that was let go of while it was at work. So a node at work
\* never has to gain support by it: keeping one at work as support falls is enough.
ReachedByCount(n) == \/ n \notin scoped /\ cnt'[n] > 0 /\ n \notin BlockedOf(anchors')
                     \/ n \in scoped' \cup BlockedOf(anchors')
                     \/ Creator[n] # None /\ heldBy'[n] = None
WorkNeedsPotential ==
    [][\A n \in atwork' \ atwork :
         ReachedByCount(n) \/ \E p \in atwork \ supd : p \in Parents[n] \/ n \in Targets[p]]_vars
\* A scoped node's run is cancelled as its last handle goes: it has no last emission.
ScopedRunIsCancelled == oneMore \cap Cancelled = {}
\* A node ends once, and nothing of it comes after.
OneEnds == ghost \cap (atwork \cup oneMore \cup over \cup {a[1] : a \in arriving}) = {}
\* No change is lost: a node is over only once none is on its way to it; and a change on its way is taken, unless the
\* node is over by then or it was asked to go or disposed of. What was written to a source is delivered, whether it ends
\* then or is disposed of first. Not so a node below a scoped one, which goes with it, wait for what a parent p that has
\* nothing to do with that one gives it.
GoesWithAScoped[n \in Node] == \E p \in Parents[n] : p \in scoped \/ GoesWithAScoped[p]
GoesBefore(n, p) == \E q \in Parents[n] \ {p} : q \in scoped \/ GoesWithAScoped[q]
LastChangeSeen ==
    [][/\ \A n \in over' \ over : \A a \in arriving : a[2] = n => GoesBefore(n, a[1])
       /\ \A a \in arriving \ arriving' : \/ a[2] \in unheard' \cup over \cup AskedToGo \cup ghost
                                          \/ a[2] \in blocking /\ GoesBefore(a[2], a[1])
       /\ \A n \in (unheard \ unheard') \ Body : DeliveriesOf(n) \subseteq arriving']_vars
\* A node blocks what reads it only once its last value has reached that.
NothingComesOnceBlocked == \A a \in arriving : a[1] \notin blocking
Disposal == budget' # budget
\* A node ends at work only as its last emission is out, as it was asked to go or disposed of, or as one that was
\* replaced and nothing keeps.
WorkIsNotCutShort ==
    [][\A n \in atwork \cap ghost' : \/ n \in over \cup AskedToGo \/ Disposal
                                     \/ n \in replaced /\ (~Visible(n) \/ ~Want(n))]_vars
\* No node is over, or ends without that, that a handle in someone's hands reaches or a body may still write, unless it
\* is disposed of.
EndsUnreached ==
    [][((over' \ over) \cup (IF Disposal THEN {} ELSE ghost' \ (ghost \cup over))) \cap FedFromOutside = {}]_vars
\* What was asked to go and nothing keeps is not at work.
CancelledRunStops == Quiescent => \A n \in (atwork \cap AskedToGo) \ ghost : Want(n)
\* Disposing of a node reruns nothing.
DisposalRerunsNobody == [][ghost' # ghost => atwork' \subseteq atwork]_vars
\* What a creator that is gone lets go of is replaced exactly if it held it over for the run it was in, and that run had
\* not taken it over; the rest is left behind. A creator that lives replaces all it lets go of.
HeldOverIsReplaced ==
    [][\A c \in Node : \A n \in gen[c] : heldBy'[n] = None /\ n \notin scoped' \cup ghost' =>
         (n \in replaced' <=> n \in hover[c] \/ c \in live' \ ghost')]_vars
\* A creator's run takes back by its key no node that is over.
KeyFindsNoneThatIsOver == [][\A c \in Node : \A n \in hover[c] \ hover'[c] : heldBy'[n] = c => n \notin over]_vars
\* A node its creator replaced is not held by support, whatever else it reads.
ReplacedIsLetGo == Quiescent => \A n \in (replaced \cap live) \ ghost : n \notin support
\* Whatever bodies do, a node that no handle reaches is let go of in the end, if it is on no cycle and below none: once
\* nothing is left but bodies' runs, support holds nothing else, but for what the run of a replaced node or of one that
\* is over supports. Progress says a node that is to end with its next emission ends.
OnlyHeldOrOnACycle == supd \subseteq SupportedBy(InHand \cup SupportedByARun, {}) \cup HeldByACycle
GoneInTheEnd == Quiescent /\ oneMore = {} => OnlyHeldOrOnACycle

\* The same where bodies go on for ever (WhateverBodiesDo).
UnreachedIsCulled == <>[]OnlyHeldOrOnACycle

\* That lithia comes to rest, without fairness: every state is quiescent or lithia has a step left, and no behaviour
\* changes the state forever (no cycle): a fair behaviour then ends, and ends quiescent.
Progress == (Quiescent /\ oneMore = {}) \/ ENABLED <<Internal>>_vars
Acyclic == <>[][UNCHANGED vars]_vars
=============================================================================
