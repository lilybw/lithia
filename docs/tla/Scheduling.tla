\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---------------------------- MODULE Scheduling ----------------------------
(***************************************************************************)
(* lithia's scheduling protocol (design spec 6.3, 7.2-7.4, 8, 9, 10.4,     *)
(* 11.3, 11.4) at the grain of the engine's lock sections: framing,        *)
(* releases, deciding and settling entries, runs with supersession,        *)
(* handover and protection, feeds' emits, writer sets with cuts and cut    *)
(* reruns, the propagation window tree's accounting, batches: WHOLE, creator order,    *)
(* panics and resilience, reflows, disposal with its ghosts and survivors' *)
(* reruns, node creation and first runs, keyed reclaims, async source      *)
(* blocks, deferred functions and runtime shutdown.                        *)
(*                                                                         *)
(* Processes are outside writers (one batch each, or a deferred function), *)
(* outside creations, run tasks (Slots per node), cut reruns, disposals    *)
(* and a shutdown. Each step below is one lock section or one atomic       *)
(* operation of crates/lithia/src/engine/protocol/, run/, graph/, expand/  *)
(* and engine/lifetime/dispose.rs; a process's pending frames, seeds,      *)
(* releases and resumes are sets, so they are handled in every order, a    *)
(* superset of the engine's.                                               *)
(*                                                                         *)
(* Left out: lifetimes (Lifetimes.tla) and the rerun rate, a diagnostic    *)
(* that changes no step. A created node stays held by its creator, a node  *)
(* is created once, and a keyed one is reclaimed by every run of its       *)
(* creator. Values are abstract: a body changes its value or not, and      *)
(* writes or reflows any of its targets, chosen freely while the clock     *)
(* allows.                                                                 *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets, TLC

CONSTANTS
    N,          \* nodes are 1..N, numbered in NodeId (topological) order
    Parents,    \* [1..N -> SUBSET 1..N]: every parent has a smaller id than its child
    Sources,    \* nodes without a body, written from outside or by bodies
    Async,      \* derived nodes whose runs may suspend and poll again
    Changing,   \* derived nodes whose runs may change their value; the others always compute an equal one
    Panics,     \* derived nodes whose runs may panic
    FailAny,    \* derived nodes under resilience: NONE: they fail while any parent is failed
    FailAll,    \* derived nodes under resilience: PARTIAL: they fail while every parent is failed
    Whole,      \* derived nodes under batches: WHOLE
    WholeBound, \* propagation windows a whole node lets become ready while it waits, before it runs anyway
    CreatedBy,  \* {<<creator, node>>}: nodes a run of their creator made, which it keeps
    Disposed,   \* nodes disposed of from outside, one disposal each
    GhostFails, \* nodes under disposed: FAIL: as ghosts, they count as failed parents
    Targets,    \* [1..N -> SUBSET 1..N]: the sources a body may write and the derived nodes it may reflow
    Batches,    \* <<B1, B2, ...>>: one outside writer per batch: it writes its sources, reflows its derived nodes
    Creations,  \* derived nodes created during the behaviour: by their creator's first poll, or from outside
    Blocks,     \* created async nodes without parents: async source blocks, which a write stops for good
    Keyed,      \* created nodes with a key: each run of their creator reclaims them, maybe with new captures
    DeferredBy, \* {<<i, j>>}: writer i's batch defers a function, run as writer j once i's propagation window settles
    Shutdown,   \* TRUE: the runtime may shut down, dropping run tasks between polls
    MaxClock,   \* bodies change values only while the clock stays within this
    MaxPropagationWindows,  \* propagation window ids available; running out is flagged
    MaxPolls,   \* polls per run, at most
    Slots,      \* run tasks per node alive at once
    MaxHooks,   \* cut reruns available; running out is flagged
    CutOff,     \* TRUE: a batch of writes alone leaves a solo region unframed (protocol/deliver.rs)
    OneEnd,     \* TRUE: a first poll that ended with nothing to deliver ends its run in one lock section
    Landing,    \* TRUE: a commit puts its value in the cell a step before it takes its stamp (graph/node.rs)
    SubNodes,   \* {<<node, x>>}: the sub-nodes of nodes with sub-nodes, own value among them (spec 7.6); {} without
    Reads,      \* {<<child, parent, x>>}: the sub-nodes a child reads of a parent, where it reads only some
    Stabilizes, \* nodes whose stabilized state and error move their state and error stamps; {} without
    Apart,      \* TRUE: a stabilization moves either stamp or both (spec 3.4); FALSE: both together
    Feeds,      \* blocks with outputs (spec 3.7): a write to one stops nothing, one to its own value the block; {} without
    Emitters,   \* async nodes, no feeds, whose suspending polls emit, a value changed or not (spec 3.6, 3.7 rule 2); {} without
    TwoEmits,   \* emitters whose polls may emit twice, a step apart (spec 3.7 rule 2); {} without
    Unemitted,  \* {<<node, x>>}: outputs not emitted when their node is made (spec 3.7 rule 5); {} without
    Items,      \* TRUE: a run notes the items of its parents it may have read part of (spec 3.7 rule 2)
    ParentFilter, \* TRUE: a write frames and releases only the readers of the sub-nodes it changed (spec 7.6)
    FlickerSuppression, \* TRUE: each node's stabilized state (stabilized) is recorded as graph/flicker.rs does
    ReadsStabilized,    \* TRUE: resilience reads parents' stabilized state, not their live one (parent_failures)
    WaitingSettles      \* TRUE: input that waits for a run which has released settles its window, and reruns the node in
                        \* one of its own once the run has emitted or ended

Node == 1..N
Derived == Node \ Sources
PropagationWindow == 1..MaxPropagationWindows
\* Constant operators over nodes are lookups in constant functions, which TLC computes once.
CreatorF == [n \in Node |-> IF \E x \in CreatedBy : x[2] = n THEN (CHOOSE x \in CreatedBy : x[2] = n)[1] ELSE 0]
Creator(n) == CreatorF[n]
MadeByF == [c \in 0..N |-> {k \in Creations : Creator(k) = c}]
MadeBy(c) == MadeByF[c]
KeyedOfF == [c \in Node |-> {k \in Keyed : Creator(k) = c}]
KeyedOf(c) == KeyedOfF[c]
DeferJ == {x[2] : x \in DeferredBy}
Defers(i) == {x[2] : x \in {y \in DeferredBy : y[1] = i}}
Procs == {<<"W", i>> : i \in 1..Len(Batches)}
            \cup {<<"T", n, k>> : n \in Derived, k \in 1..Slots}
            \cup {<<"H", j>> : j \in 1..MaxHooks}
            \cup {<<"D", n>> : n \in Disposed}
            \cup {<<"C", n>> : n \in MadeBy(0)}
            \cup (IF Shutdown THEN {<<"S", 1>>} ELSE {})
\* No body writes or reflows a node but its own: a node's reflow of itself cuts nothing (spec 7.4, Case W).
NoBodyWrites == \A n \in Node : Targets[n] \subseteq {n}
Resilient == FailAny \cup FailAll = {}

\* A write to a block clears its failure, which FlickerSuppression leaves out (README): no block fails there.
ASSUME ReadsStabilized => FlickerSuppression
ASSUME FlickerSuppression => Blocks \cap Panics = {}
ASSUME /\ Creations \subseteq Derived /\ Blocks \subseteq Creations \cap Async /\ Keyed \subseteq {x[2] : x \in CreatedBy}
       /\ \A b \in Blocks : Parents[b] = {} /\ Creator(b) = 0
       /\ \A c \in Creations : Parents[c] \cap MadeBy(Creator(c)) = {}
       /\ \A x \in DeferredBy : x[1] # x[2] /\ x[2] \notin {y[1] : y \in DeferredBy}
       /\ Feeds \subseteq Blocks /\ \A n \in Node : Targets[n] \cap Feeds = {} /\ Emitters \subseteq Async \ Feeds
       /\ TwoEmits \subseteq Emitters /\ (TwoEmits # {} => Slots = 1) /\ \A n \in Node : Targets[n] \cap TwoEmits = {}
       /\ Unemitted \subseteq SubNodes /\ (Items => Slots = 1)
       /\ Stabilizes \subseteq {x[1] : x \in SubNodes}

Max(a, b) == IF a >= b THEN a ELSE b
Min(a, b) == IF a <= b THEN a ELSE b
Least(S) == CHOOSE x \in S : \A y \in S : x <= y
EmptyF == [x \in {} |-> 0]
Put(f, k, v) == [x \in DOMAIN f \cup {k} |-> IF x = k THEN v ELSE f[x]]
Zero == [e \in PropagationWindow |-> 0]
\* S as a sequence, each element once, in TLC's order of S (CHOOSE y \in S : TRUE is its least): the
\* sequence TLC's CHOOSE f \in [1..Cardinality(S) -> S] : <<f injective>> gives, without trying k^k functions.
RECURSIVE SetToSeq(_)
SetToSeq(S) == IF S = {} THEN <<>> ELSE LET x == CHOOSE y \in S : TRUE IN <<x>> \o SetToSeq(S \ {x})
\* The sum of f over the elements of the sequence s, in linear time: f summed over S when s lists each
\* element of S once, as NodeSeq and ProcSeq do (constants, computed once).
SumSeq(s, f) == LET R[i \in 0..Len(s)] == IF i = 0 THEN 0 ELSE R[i - 1] + f[s[i]] IN R[Len(s)]
NodeSeq == [i \in 1..N |-> i]
ProcSeq == SetToSeq(Procs)

\* A run in flight: the propagation windows it serves (sv), superseded (restart), protected (replaced),
\* its cancel flag (cx), the nodes a cut rerun leaves alone (sup), and whether its own first poll is still to release
\* (fp; RunControl::first_release_done). With WaitingSettles, the input that settled while
\* it waited for the run (late, one record at most: the newest window it settled, its writers, its newest change, and
\* whether a forced rerun, a reflow or a cut rerun alone brought it; RunSlot::waiting_input).
NoRun == [on |-> FALSE, sv |-> EmptyF, restart |-> FALSE, replaced |-> FALSE, cx |-> FALSE, sup |-> {},
          fp |-> FALSE, late |-> {}]
\* An entry: releases each parent still owes it (w), writer set, newest change, carry, forced, due for
\* a reflow, cut, runnable. A parent framed again in a propagation window before its earlier release arrived owes two.
NoWait == [x \in Node |-> 0]
Ready(w) == \A x \in Node : w[x] = 0
\* fm: the children were counted for its release (framing, a seed or a link opened it); always
\* TRUE without CutOff. hd: held by the seed that framed its children until that seed's process
\* evaluates the node (RunReason::FRAMING); no step decides it before. co: forced by a cut rerun alone
\* (RunReason::CUT_RERUN), which a parent's failure cancels; FALSE where no resilience gives way.
NewEntry(w, wr, fo) ==
    [w |-> w, wr |-> wr, nw |-> 0, ca |-> 0, fo |-> fo, rf |-> FALSE, cut |-> FALSE, rn |-> FALSE, fm |-> TRUE, hd |-> FALSE, co |-> FALSE]
\* OpenEntry::reasons_outlasting_a_failure: a forced rerun of its own, or a reflow.
Outlasts(en) == (en.fo /\ ~en.co) \/ en.rf
\* Decidable: waiting on no parent, not runnable yet, and held by no seed (Entry::is_undecided).
Undecided(en) == Ready(en.w) /\ ~en.rn /\ ~en.hd
InitLoc(p) == [n |-> IF p[1] \in {"T", "D", "C"} THEN p[2] ELSE 0, todo |-> IF p[1] = "W" THEN Batches[p[2]] ELSE {},
               ws |-> {}, own |-> 0, out |-> "end", polls |-> 0, first |-> TRUE, live |-> FALSE, em |-> FALSE,
               snap |-> {}, rel |-> {}, cx |-> FALSE, done |-> FALSE, fl |-> FALSE, ow |-> FALSE,
               e |-> 0, par |-> 0, wr |-> {}, dl |-> {}, rr |-> {}, cs |-> {}, blk |-> FALSE, tk |-> {},
               lw |-> 0, lp |-> FALSE, part |-> {}, hd |-> {}, e1 |-> 0, tko |-> FALSE]

VARIABLES
    clock, version, ranAt, relAt, readAt,
    ent, run, inh, queued, wdef, failed, byPar, prevented, gated, spawned, suppIn,
    epOn, epPar, own, sub, settled, wlog, hooks, scope, nextE,
    undelivered,
    pc, fr, plan, rl, sp, hk, cl, cd, sd, ev, rs, loc,
    hookFree, anomaly, glitch, uw,
    ghost, retired, reflowAt, dueAt, broken,
    made, unseeded, linkAt, started, undecided, refreshDue, killed, spent, down, shut, dwait,
    sver, schg,
    stabilized,
    passing

\* Sub-nodes (spec 7.6): each one's change stamp (sver), and the sub-nodes each change changed (schg,
\* <<node, stamp, sub-nodes>>, a history for the checks). Both stay empty without SubNodes.
stampV == <<sver, schg>>
timeV == <<clock, version, ranAt, relAt, readAt, stampV>>
shownX == <<wdef, failed, byPar, prevented, gated, stabilized>>
nodeX == <<shownX, passing>>
nodeV == <<ent, run, inh, queued, nodeX>>
epV == <<epOn, epPar, own, sub, settled, wlog, hooks, scope, nextE>>
workV == <<fr, plan, rl, sp, hk, cl, cd, sd, ev, rs>>
miscV == <<spawned, suppIn, undelivered, hookFree, anomaly, glitch, uw>>
lifeV == <<ghost, retired, reflowAt, dueAt, broken>>
madeV == <<made, unseeded, linkAt, started, undecided, refreshDue>>
srcV == <<killed, spent, down, shut, dwait>>
newV == <<madeV, srcV>>
vars == <<timeV, nodeV, epV, workV, miscV, lifeV, newV, pc, loc>>

\* Children are the nodes linked so far that list n as a parent.
Children(n) == {c \in made : n \in Parents[c]}

\* Sub-nodes (graph/sub_nodes.rs). A child reading only some sub-nodes of a parent with sub-nodes keeps
\* its stamps and takes, from each release of that parent, the newest change of those, capped at the
\* release's carry, or none when the release does not bring that change and its last run has seen it
\* (sub_nodes.rs change_for); a release carrying no change carries none. A release brings its newest change, and
\* one of a node in TwoEmits every change after `si`, a poll's first emit among them: Decide then joins the run
\* that saw it while that run has not released. An item elsewhere has one stamp, so nothing else is told apart.
\* A node that stabilizes has a state and an error stamp besides its sub-nodes (access/sub_nodes.rs), and
\* every child of it reads only some of them: those it names, or else its sub-nodes. A node without
\* sub-nodes of its own, which has its state and error stamps too (spec 7.6), is one with one sub-node,
\* its value. With Apart, a stabilization moves either stamp or both, as its state, its error or both changed:
\* an error is held apart from the state, kept while a rerun is pending and cleared by its success (3.4).
StateStamp == 62
ErrorStamp == 63
StabilizedStamps == {StateStamp, ErrorStamp}
StabilizedSets == IF Apart THEN {{StateStamp}, {ErrorStamp}, StabilizedStamps} ELSE {StabilizedStamps}
AllStamps == SubNodes \cup {<<n, x>> : n \in Stabilizes, x \in StabilizedStamps}
SubNodesOfF == [n \in Node |-> {x[2] : x \in {y \in SubNodes : y[1] = n}}]
SubNodesOf(n) == SubNodesOfF[n]
ReadsOfF == [c, q \in Node |-> {x[3] : x \in {y \in Reads : y[1] = c /\ y[2] = q}}]
ReadsOf(c, q) == ReadsOfF[c, q]
EffReads(c, q) == IF ReadsOf(c, q) = {} THEN SubNodesOf(q) ELSE ReadsOf(c, q)
Filtered(c, q) == q \in Stabilizes \/ (ReadsOf(c, q) # {} /\ ReadsOf(c, q) # SubNodesOf(q))
SubNodeReaders == {x[1] : x \in Reads} \cup {c \in Node : Parents[c] \cap Stabilizes # {}}
RECURSIVE MaxOf(_)
MaxOf(S) == IF S = {} THEN 0 ELSE LET x == CHOOSE y \in S : TRUE IN Max(x, MaxOf(S \ {x}))
Newest(q, ps) == MaxOf({sver[<<q, x>>] : x \in ps})
\* ran_at as the engine reads it: none, 0 here, once a parent's failure has prevented a run that was owed.
RanAt(n) == IF prevented[n] THEN 0 ELSE ranAt[n]
Seen(c, q, ca, si) ==
    IF Filtered(c, q) /\ ca > 0
    THEN LET nw == Newest(q, EffReads(c, q))
             brings == nw >= ca \/ (q \in TwoEmits /\ nw > si)
         IN IF ~brings /\ nw <= RanAt(c) THEN 0 ELSE Min(nw, ca)
    ELSE ca
\* The version of q that c sees: that of the sub-nodes it reads.
SeenVer(c, q) == IF Filtered(c, q) THEN Newest(q, EffReads(c, q)) ELSE version[q]
\* The sub-nodes a change of n with stamp t may change: any but none, for a node with sub-nodes.
SubNodeChangesF == [n \in Node |-> IF SubNodesOf(n) = {} THEN {{}} ELSE (SUBSET SubNodesOf(n)) \ {{}}]
SubNodeChanges(n) == SubNodeChangesF[n]
\* sver and schg after changes `cs`, <<node, stamp, sub-nodes>> triples, each sub-node taking its newest
\* (a node reflowing itself and publishing changes its sub-nodes twice).
PverAfter(cs) == [x \in AllStamps |-> IF \E y \in cs : y[1] = x[1] /\ x[2] \in y[3]
                                  THEN MaxOf({y[2] : y \in {z \in cs : z[1] = x[1] /\ x[2] \in z[3]}}) ELSE sver[x]]
PchgAfter(cs) == schg \cup {y \in cs : y[3] # {}}
\* A change of q at stamp t that c sees: one to a sub-node it reads, or any for a child reading all.
SeesChange(c, q, t) == ~Filtered(c, q) \/ \E y \in schg : y[1] = q /\ y[2] = t /\ y[3] \cap EffReads(c, q) # {}
\* With ParentFilter, a source's subscribers name the sub-node each reads (graph/scheduling Subscribers), and the
\* write with stamp t frames and releases only the children reading a sub-node it changed:
\* framing and its release go through the same list, first or again (deliver.rs written_readers,
\* link.rs reframe). A delivery that stabilized a state or error first (AnyNode::stabilize in deliver_framed,
\* before any framing) carries the stabilized stamp and reaches every child; `cs` holds the changes, schg or,
\* in the step that stabilizes, schg with the stabilized one.
Stabilized(q, t, cs) == \E T \in StabilizedSets : <<q, t, T>> \in cs
ReachIn(c, q, t, cs) == ~ParentFilter \/ q \notin Sources \/ Stabilized(q, t, cs) \/ SeesChange(c, q, t)
Reach(c, q, t) == ReachIn(c, q, t, schg)
KidsIn(q, t, cs) == {c \in Children(q) : ReachIn(c, q, t, cs)}
Kids(q, t) == KidsIn(q, t, schg)
\* With ParentFilter, the written sources that stabilize, which a delivery of `ws` may stabilize first;
\* stabilized at stamp t, TS's writes carry t (Raised) and StabilizeAt moves the stamps TT names of each.
StabilizedOf(ws) == IF ParentFilter THEN Stabilizes \cap Sources \cap {x[1] : x \in ws} ELSE {}
Raised(ws, TS, t) == {IF x[1] \in TS THEN <<x[1], Max(x[2], t)>> ELSE x : x \in ws}
StabilizedAt(TT, t) == {<<x, t, TT[x]>> : x \in DOMAIN TT}
StabilizeAt(TT, t) ==
    /\ DOMAIN TT # {} => clock < MaxClock
    /\ clock' = IF DOMAIN TT = {} THEN clock ELSE t
    /\ sver' = [y \in AllStamps |-> IF y[1] \in DOMAIN TT /\ y[2] \in TT[y[1]] THEN t ELSE sver[y]]
    /\ schg' = schg \cup StabilizedAt(TT, t)
\* A run of a node reading sub-nodes starts for a change of one it reads since its last run started, or
\* for a reason other than a parent's change: its first run, a reflow, a disposal's or a cut's rerun,
\* a reclaim with new captures, a run a parent's failure prevented, or a failure of its own under one of its parents'.
Justified(n) == \/ \E q \in Parents[n] : SeenVer(n, q) > ranAt[n]
                \/ prevented[n] \/ (byPar[n] /\ failed[n])
                \/ n \in Creations /\ n \notin started
                \/ reflowAt[n] > ranAt[n] \/ dueAt[n] > ranAt[n] \/ n \in refreshDue \/ ~NoBodyWrites
\* Outputs (spec 3.7) are sub-nodes. An output is emitted once an item or a write has changed it, unless
\* its node was made with it emitted; an emit equal to its value changes nothing (rule 3) and is not told
\* apart from none.
Emitted(n, x) == <<n, x>> \notin Unemitted \/ \E y \in schg : y[1] = n /\ x \in y[3]
\* A node shows Failed for a failure of its own (`failed`), which its next run clears, and for one it has through its
\* parents (`byPar`), as long as they fail it (spec 9.2).
ShowsFailed(n) == failed[n] \/ byPar[n]
\* An output's state (3.7 rule 5, 5.3): its node's, by the phase bits' order, and pending while not
\* emitted. A node's own pending phase is left out: no step reads it.
OutState(n, x) == IF n \in ghost THEN "ghost" ELSE IF ShowsFailed(n) THEN "failed"
                   ELSE IF ~Emitted(n, x) THEN "pending" ELSE "ready"
\* Items of n's parents published since n's run started (with Items), each changing two or more sub-nodes
\* n reads: a body reads its parents while it runs, one sub-node at a time, so it may have read part of one.
PartRead(n) == IF Items THEN {<<y[1], y[2]>> : y \in {z \in schg : z[1] \in Parents[n] /\ z[2] > ranAt[n]
                                                    /\ Cardinality(z[3] \cap EffReads(n, z[1])) >= 2}}
               ELSE {}
RECURSIVE Desc(_)
Desc(n) == Children(n) \cup UNION {Desc(c) : c \in Children(n)}
RECURSIVE Anc(_)
Anc(n) == Parents[n] \cup UNION {Anc(q) : q \in Parents[n]}
\* Chain (graph/chain.rs): the parentless node n's chain of single parents begins at, or 0 for a
\* join or a whole node and everything below one.
RECURSIVE RootOf(_)
RootOf(n) == IF Parents[n] = {} THEN n
             ELSE IF Cardinality(Parents[n]) = 1 /\ n \notin Whole THEN RootOf(CHOOSE q \in Parents[n] : TRUE)
             ELSE 0
RootF == [n \in Node |-> RootOf(n)]
Root(n) == RootF[n]
\* Sched.solo of a root: no node linked below it has two parents or batches: WHOLE, so its region is
\* the nodes whose chain begins at it, reachable only through it.
Solo(s) == \A c \in Desc(s) : Root(c) = s

-----------------------------------------------------------------------------
(* Node and work records, so Decide and Settle can be composed in one step. *)

NS(n) == [ent |-> ent[n], run |-> run[n], inh |-> inh[n], q |-> queued[n], wd |-> wdef[n],
          fd |-> failed[n], bp |-> byPar[n], pv |-> prevented[n], gt |-> gated[n], sk |-> stabilized[n],
          ps |-> n \in passing, su |-> suppIn[n]]
WK(p) == [rl |-> rl[p], sp |-> sp[p], hk |-> hk[p], cl |-> cl[p], rs |-> rs[p]]
SetNS(n, s) ==
    /\ ent' = [ent EXCEPT ![n] = s.ent] /\ run' = [run EXCEPT ![n] = s.run]
    /\ inh' = [inh EXCEPT ![n] = s.inh] /\ queued' = [queued EXCEPT ![n] = s.q]
    /\ wdef' = [wdef EXCEPT ![n] = s.wd] /\ failed' = [failed EXCEPT ![n] = s.fd]
    /\ byPar' = [byPar EXCEPT ![n] = s.bp] /\ gated' = [gated EXCEPT ![n] = s.gt]
    /\ prevented' = [prevented EXCEPT ![n] = s.pv]
    /\ stabilized' = [stabilized EXCEPT ![n] = s.sk] /\ suppIn' = [suppIn EXCEPT ![n] = s.su]
    /\ passing' = IF s.ps THEN passing \cup {n} ELSE passing \ {n}
SetWK(p, w) ==
    /\ rl' = [rl EXCEPT ![p] = w.rl] /\ sp' = [sp EXCEPT ![p] = w.sp]
    /\ hk' = [hk EXCEPT ![p] = w.hk] /\ cl' = [cl EXCEPT ![p] = w.cl] /\ rs' = [rs EXCEPT ![p] = w.rs]

\* A release to each child linked so far; cn: the children were counted for it, always TRUE without CutOff; si:
\* it brings the changes after si, up to ca (Release::since), 0 for any node outside TwoEmits.
RelSince(n, e, ca, wr, cn, si) ==
    {[f |-> n, t |-> c, e |-> e, ca |-> ca, wr |-> wr, cn |-> cn, si |-> si] : c \in Children(n)}
RelToC(n, e, ca, wr, cn) == RelSince(n, e, ca, wr, cn, 0)
\* brought_since (protocol/propagate.rs): what a release of p's poll, whose last emit was at own2, brings the
\* changes after: those before its first emit, or 0, any, where it hands on the changes `carried` names the newest of.
Since(p, carried, own2) ==
    IF loc[p].n \notin TwoEmits \/ carried > 0 \/ own2 = 0 THEN 0 ELSE (IF loc[p].e1 > 0 THEN loc[p].e1 ELSE own2) - 1
RelTo(n, e, ca, wr) == RelToC(n, e, ca, wr, TRUE)
\* The release of a write, first or again: to the children its framing counted (Reach).
RelToWIn(n, e, ca, wr, cn, cs) ==
    {[f |-> n, t |-> c, e |-> e, ca |-> ca, wr |-> wr, cn |-> cn, si |-> 0] : c \in KidsIn(n, ca, cs)}
RelToW(n, e, ca, wr, cn) == RelToWIn(n, e, ca, wr, cn, schg)
RunOwes(s, e) == s.run.on /\ e \in DOMAIN s.run.sv /\ ~s.run.sv[e].rel
InhOwes(s, e) == e \in DOMAIN s.inh /\ ~s.inh[e].rel
\* Whether the run or handover owing e counted its children; FALSE if none owes it.
OwedFm(s, e) == IF RunOwes(s, e) THEN s.run.sv[e].fm ELSE IF InhOwes(s, e) THEN s.inh[e].fm ELSE FALSE

\* whole_propagation_windows_wait (protocol/propagate.rs): a whole node waits while a propagation window that reached it is not ready.
WholeWait(n, s) == n \in Whole /\ s.wd < WholeBound /\ \E x \in DOMAIN s.ent : ~Ready(s.ent[x].w)
\* Entry::reflow_only: due only for a reflow, with no change newer than the last run's start.
ReflowOnly(en, n) == en.rf /\ ~en.fo /\ en.nw <= RanAt(n)
\* queue_whole: a whole node owes a run once nothing it waits for is left: a handover or a runnable entry.
WholeDue(n, s) == /\ n \in Whole /\ ~s.run.on /\ ~s.q /\ ~WholeWait(n, s)
                  /\ (s.inh # EmptyF \/ \E x \in DOMAIN s.ent : s.ent[x].rn)

\* With FlickerSuppression, the stabilized state a node's readers and children see (graph/flicker.rs
\* stabilized_kind): a ghost's is what its disposed option names, failed under FAIL, else not; any other
\* node's is failed or not. A Pending that shows counts as not failed, as no step reads it, and an error is its
\* failure's (README, flicker suppression).
KindOf(n, fd) == IF n \in ghost THEN IF n \in GhostFails THEN "ghost" ELSE "ready"
                 ELSE IF fd THEN "failed" ELSE "ready"
StateOf(n) == KindOf(n, ShowsFailed(n))
\* AnyNode::stabilize, at a release site or a run's poll or end: the kind n's phase decides, read now, is
\* stabilized; fd is whether n is failed then, sk what was stabilized before. ps: a run's Pending passes, from its
\* start until a poll leaves it suspended, an item, its end or a failure, its successor's where it was superseded:
\* the node then stabilizes nothing (spec 7.6).
StabilizeSk(n, fd, ps, sk) == IF FlickerSuppression /\ (~ps \/ fd \/ n \in ghost) THEN KindOf(n, fd) ELSE sk
Shows(s) == s.fd \/ s.bp
StabilizedNow(n, fd, ps) == [stabilized EXCEPT ![n] = StabilizeSk(n, fd, ps, @)]

\* settle (protocol/propagate.rs): close the entry, wake the nodes it gated, queue a whole node's run
\* once nothing it waits for is left; release the children unless a run still owes them, stabilizing
\* its state first. A join queues a whole node's run the same way.
Settle(n, e, s, w) ==
    LET en == s.ent[e]
        Merge(r) == [r EXCEPT !.ca = Max(@, en.ca), !.wr = @ \cup en.wr, !.fm = @ \/ en.fm]
        s0 == [s EXCEPT !.ent = [x \in DOMAIN s.ent \ {e} |-> s.ent[x]], !.gt = {},
                        !.wd = IF DOMAIN s.ent = {e} THEN 0 ELSE @]
        due == WholeDue(n, s0)
        s1 == IF due THEN [s0 EXCEPT !.q = TRUE] ELSE s0
        s2 == IF RunOwes(s, e) THEN [s1 EXCEPT !.run.sv[e] = Merge(@)]
              ELSE IF InhOwes(s, e) THEN [s1 EXCEPT !.inh[e] = Merge(@)]
              ELSE s1
        w0 == [w EXCEPT !.rs = @ \cup s.gt, !.sp = IF due THEN @ \cup {n} ELSE @]
        w1 == IF RunOwes(s, e) \/ InhOwes(s, e) THEN w0
              ELSE [w0 EXCEPT !.rl = @ \cup RelToC(n, e, en.ca, en.wr, en.fm)]
        s3 == IF RunOwes(s, e) \/ InhOwes(s, e) THEN s2 ELSE [s2 EXCEPT !.sk = StabilizeSk(n, Shows(s), s.ps, @)]
    IN <<s3, [w1 EXCEPT !.cl[e] = @ + 1]>>

\* entry_carry (protocol/propagate.rs): what a run taking or joined by an entry releases it with: its
\* carry, raised to the node's version if that was published after the entry's change, by a run that
\* may have read it, since a body reads its parents after its run's start.
EntCa(n, en) == IF en.nw > 0 /\ version[n] > en.nw THEN Max(en.ca, version[n]) ELSE en.ca

\* join_run (protocol/propagate.rs): the entry's propagation window joins the run in flight, or the handover a
\* superseded one left, whose successor releases it with its first item or when it ends; the entry's
\* token goes with it.
Join(n, e, s, w) ==
    LET en == s.ent[e]
        s1 == [s EXCEPT !.ent = [x \in DOMAIN s.ent \ {e} |-> s.ent[x]], !.gt = {},
                        !.wd = IF DOMAIN s.ent = {e} THEN 0 ELSE @]
        sv == IF s.run.on THEN s.run.sv ELSE s.inh
        rec == IF e \in DOMAIN sv
               THEN [sv[e] EXCEPT !.tok = @ + 1, !.rel = FALSE, !.wr = @ \cup en.wr, !.ca = Max(@, EntCa(n, en)), !.fm = @ \/ en.fm]
               ELSE [tok |-> 1, rel |-> FALSE, wr |-> en.wr, ca |-> EntCa(n, en), fm |-> en.fm]
        s2 == IF s.run.on THEN [s1 EXCEPT !.run.sv = Put(@, e, rec)] ELSE [s1 EXCEPT !.inh = Put(@, e, rec)]
        due == WholeDue(n, s2)
    IN <<IF due THEN [s2 EXCEPT !.q = TRUE] ELSE s2, [w EXCEPT !.rs = @ \cup s.gt, !.sp = IF due THEN @ \cup {n} ELSE @]>>

\* A run in flight that has not released yet, or a superseded one's handover that has not: its first
\* poll, or its successor's, is still to be marked. One that took over only windows its predecessor had released has not
\* released before its own first poll has (RunSlot::has_released).
Unreleased(s) ==
    IF s.run.on THEN s.run.fp \/ \E f \in DOMAIN s.run.sv : ~s.run.sv[f].rel ELSE \E f \in DOMAIN s.inh : ~s.inh[f].rel

\* parent_failures (protocol/propagate.rs): a ghost parent counts as failed under disposed: FAIL; with
\* ReadsStabilized, as the engine does, a parent counts as its stabilized state says (VisibleState::state).
FailedLive(q) == IF q \in ghost THEN q \in GhostFails ELSE ShowsFailed(q)
FailedSeen(q) == IF ReadsStabilized THEN stabilized[q] # "ready" ELSE FailedLive(q)
\* A child sees its parent's failure through whatever sub-nodes it reads, emitted or not (3.7 rule 5).
FailedFor(c, q) == FailedSeen(q)
\* n's resilience gives way to the failures of its parents in F.
GivesWayTo(n, F) == F # {} /\ (n \in FailAny \/ (n \in FailAll /\ F = Parents[n]))
GivesWay(n) == GivesWayTo(n, {q \in Parents[n] : FailedFor(n, q)})
\* With WaitingSettles, whether a runnable entry of n waits for the run r, suspended or polled again since it released:
\* a protected run, or any for a reflow. It then holds no window open (RunSlot::keeps_waiting, has_released).
Waits(n, en, r) == /\ WaitingSettles /\ r.on /\ ~r.restart /\ ~r.cx /\ (r.replaced \/ ReflowOnly(en, n))
                   /\ ~r.fp /\ \A f \in DOMAIN r.sv : r.sv[f].rel
\* keep_waiting_input (graph/scheduling/run_slot.rs): the inputs that wait fold into one, as they come in one scope.
FoldLate(late, x) ==
    IF late = {} THEN {x}
    ELSE {[e |-> Max(y.e, x.e), wr |-> y.wr \cup x.wr, nw |-> Max(y.nw, x.nw), fo |-> y.fo \/ x.fo, rf |-> y.rf \/ x.rf,
           co |-> (y.co \/ x.co) /\ (y.fo => y.co) /\ (x.fo => x.co)] : y \in late}
\* settle_waiting_input (protocol/propagate.rs): such an entry settles, and the run keeps what it came for.
SettleWaiting(n, e, s, w) ==
    LET en == s.ent[e] IN
    Settle(n, e, [s EXCEPT !.ent[e].ca = EntCa(n, en),
                           !.run.late = FoldLate(@, [e |-> e, wr |-> en.wr, nw |-> en.nw, fo |-> en.fo, rf |-> en.rf,
                                                     co |-> en.co])], w)
\* settle_input_that_waited: the entries that waited out the poll which released settle with it, as those to come will.
RECURSIVE SettleWaited(_, _, _, _)
SettleWaited(n, es, s, w) ==
    IF es = <<>> THEN <<s, w>>
    ELSE LET r == IF s.ent[Head(es)].rn /\ Waits(n, s.ent[Head(es)], s.run) THEN SettleWaiting(n, Head(es), s, w) ELSE <<s, w>>
         IN SettleWaited(n, Tail(es), r[1], r[2])
\* decide (protocol/propagate.rs): a ready entry is cut, fails its node through its parents, settles
\* unchanged, starts a run or supersedes one. A failure through the parents ends no run: the one in flight goes on, and
\* releases the failure's window with its own if it has yet to release; a reflow waits for that run, failed or not, so that
\* the failure prevents none. A node its parents no longer fail is forced to
\* rerun if a parent changed since its last run started, that run failed, or the failure prevented one the stamps don't
\* ask for, a reflow or a forced rerun (`prevented`). It otherwise shows what it does by itself, as it does until that rerun
\* begins where a run is in flight. An unchanged entry that carries a change absorbed by a run started after it joins that run, or the handover it left; once the run has
\* released, the entry settles with the node's version, so its children test the change. A whole node defers its run
\* while another entry of it waits, up to the bound. A node whose creation is not delivered yet decides
\* nothing: its seed decides its entries.
Decide(n, e, s, w) ==
    LET en == s.ent[e] IN
    IF n \in ghost THEN Settle(n, e, s, w)
    ELSE IF n \in unseeded THEN <<s, w>>
    ELSE IF en.cut
    THEN Settle(n, e, s, [w EXCEPT !.hk = @ \cup {[n |-> n, e |-> e, wr |-> en.wr, ow |-> ~Resilient /\ Outlasts(en)]}])
    ELSE IF GivesWay(n) /\ ~(ReflowOnly(en, n) /\ s.run.on)
    THEN LET sf == [s EXCEPT !.bp = TRUE, !.pv = @ \/ Outlasts(en), !.su = {}]
         IN IF Unreleased(sf) THEN Join(n, e, sf, w) ELSE Settle(n, e, sf, w)
    ELSE LET force == ~GivesWay(n) /\ s.bp /\ (s.pv \/ (s.fd /\ ~s.run.on) \/ \E q \in Parents[n] : SeenVer(n, q) > ranAt[n])
             s0 == IF GivesWay(n) THEN [s EXCEPT !.bp = TRUE, !.su = {}]
                   ELSE IF s.bp /\ (~force \/ s.run.on) THEN [s EXCEPT !.bp = FALSE] ELSE s
             en0 == [en EXCEPT !.fo = @ \/ force, !.co = @ /\ ~force]
             sx == [s0 EXCEPT !.ent[e] = en0]
         IN IF ~(en0.fo \/ en0.rf \/ en0.nw > ranAt[n])
            THEN IF en0.nw > 0 /\ Unreleased(sx)
                 THEN Join(n, e, sx, w)
                 ELSE IF en0.nw > 0
                 THEN Settle(n, e, [sx EXCEPT !.ent[e].ca = Max(@, version[n])], w)
                 ELSE Settle(n, e, sx, w)
            ELSE LET s1 == [sx EXCEPT !.ent[e].rn = TRUE]
                     defer == WholeWait(n, s1) /\ ~s1.run.on
                     wd2 == IF defer THEN s1.wd + 1 ELSE s1.wd
                     wait == WholeWait(n, s1) /\ ~(defer /\ wd2 >= WholeBound)
                     s2 == [s1 EXCEPT !.wd = wd2]
                 IN IF ~s2.run.on
                    THEN IF wait \/ s2.q THEN <<s2, w>> ELSE <<[s2 EXCEPT !.q = TRUE], [w EXCEPT !.sp = @ \cup {n}]>>
                    ELSE IF Waits(n, en0, s2.run)
                    THEN SettleWaiting(n, e, s2, w)
                    ELSE IF ~ReflowOnly(en0, n) /\ ~s2.run.restart /\ ~s2.run.replaced
                    THEN <<[s2 EXCEPT !.run.restart = TRUE, !.run.cx = TRUE], w>>
                    ELSE <<s2, w>>

RECURSIVE DecideAll(_, _, _, _)
DecideAll(n, es, s, w) ==
    IF es = <<>> THEN <<s, w>>
    ELSE LET e == Head(es)
             r == IF e \in DOMAIN s.ent /\ Undecided(s.ent[e]) THEN Decide(n, e, s, w) ELSE <<s, w>>
         IN DecideAll(n, Tail(es), r[1], r[2])

\* evaluate's first step: n's record with the holds p's seeds took on its entries lifted.
Lifted(p, n) ==
    LET H == {y[2] : y \in {z \in loc[p].hd : z[1] = n}}
    IN [NS(n) EXCEPT !.ent = [x \in DOMAIN ent[n] |-> IF x \in H THEN [ent[n][x] EXCEPT !.hd = FALSE] ELSE ent[n][x]]]
Unheld(p, n) == [loc EXCEPT ![p].hd = {z \in @ : z[1] # n}]

RECURSIVE SettleAll(_, _, _, _)
SettleAll(n, es, s, w) ==
    IF es = <<>> THEN <<s, w>> ELSE LET r == Settle(n, Head(es), s, w) IN SettleAll(n, Tail(es), r[1], r[2])

\* close_served (protocol/lifecycle.rs): unreleased records release their children unchanged; tokens close.
\* It stabilizes the node's state first, whether or not a record is left (its callers' StabilizedNow and
\* StabilizeSk).
CloseServed(n, sv, w) ==
    [w EXCEPT !.rl = @ \cup UNION {RelToC(n, e, sv[e].ca, sv[e].wr, sv[e].fm) : e \in {x \in DOMAIN sv : ~sv[x].rel}},
              !.cl = [e \in PropagationWindow |-> @[e] + (IF e \in DOMAIN sv THEN sv[e].tok ELSE 0)]]

\* retire (protocol/lifecycle.rs): a ghost's entries settle, its handover and run close, the run is cancelled.
Retire(n, s, w) ==
    LET r1 == SettleAll(n, SetToSeq(DOMAIN s.ent), s, w)
        s1 == r1[1]
        w1 == CloseServed(n, s1.inh, r1[2])
        w2 == IF s1.run.on THEN CloseServed(n, s1.run.sv, w1) ELSE w1
    IN <<[s1 EXCEPT !.inh = EmptyF, !.q = FALSE, !.gt = {}, !.run = NoRun, !.ps = FALSE,
                    !.sk = StabilizeSk(n, Shows(s1), FALSE, @)],
         [w2 EXCEPT !.rs = @ \cup s1.gt]>>

\* SchedulingState::decides (graph/scheduling): the creator may still replace or keep what it created, or a keyed
\* node is still to be reclaimed by the run under way.
Decides(c) ==
    \/ \E e \in DOMAIN ent[c] : ~ent[c][e].rn
    \/ ~run[c].on /\ (queued[c] \/ inh[c] # EmptyF \/ \E e \in DOMAIN ent[c] : ent[c][e].rn)
    \/ run[c].on /\ run[c].restart
DecidesFor(c, k) == Decides(c) \/ k \in undecided

\* dispose (lifetime/dispose.rs): the descendants, in NodeId order, whose parents are all freed or ghosts.
RECURSIVE FreeWalk(_, _)
FreeWalk(cs, fs) ==
    IF cs = {} THEN fs
    ELSE LET x == Least(cs)
             free == x \notin ghost /\ \A q \in Parents[x] : q \in fs \/ q \in ghost
         IN FreeWalk(cs \ {x}, IF free THEN fs \cup {x} ELSE fs)

-----------------------------------------------------------------------------
(* The propagation window tree (graph/propagation_window.rs): own counts open *)
(* entries, sub adds child windows with open work, and the scope counts root  *)
(* windows with open work and deferred functions not yet delivered.           *)

RECURSIVE SubInc(_, _, _, _)
SubInc(s, sc, e, par) ==
    IF s[e] = 0
    THEN IF par[e] = 0 THEN <<[s EXCEPT ![e] = 1], sc + 1>> ELSE SubInc([s EXCEPT ![e] = 1], sc, par[e], par)
    ELSE <<[s EXCEPT ![e] = @ + 1], sc>>

RECURSIVE SubDec(_, _, _, _, _)
SubDec(s, sc, e, k, par) ==
    IF s[e] = k
    THEN IF par[e] = 0 THEN <<[s EXCEPT ![e] = 0], sc - 1>> ELSE SubDec([s EXCEPT ![e] = 0], sc, par[e], 1, par)
    ELSE <<[s EXCEPT ![e] = @ - k], sc>>

RECURSIVE SubIncAll(_, _, _, _)
SubIncAll(s, sc, es, par) ==
    IF es = <<>> THEN <<s, sc>> ELSE LET r == SubInc(s, sc, Head(es), par) IN SubIncAll(r[1], r[2], Tail(es), par)

RECURSIVE Line(_)
Line(e) == IF e = 0 THEN {} ELSE {e} \cup Line(epPar[e])
\* Propagation window.written_by: what n wrote in these windows and the windows they descend from.
WrittenBy(es, n) == {t \in Node : \E a \in UNION {Line(e) : e \in es} : <<n, t>> \in wlog[a]}

\* deliver_into (protocol/deliver.rs): the writes and reflows `ws` into the propagation windows of `tg` (<<window,
\* writers>> pairs), routed with `wr` added: frames from each written source, a seed on each reflowed
\* derived node but a run's own (SelfOf), then the sources' releases and the reflowed nodes'
\* evaluation. An async source block is written and reflowed like a source. Seeds of first runs and of
\* reclaimed nodes' reruns (`cs`, <<node, kind>> pairs) carry the writers with the writer removed, and
\* their nodes are evaluated.
Wrote(ws) == {x \in ws : x[1] \in Sources \cup Blocks}
Reflowed(ws) == {x \in ws : x[1] \in Derived \ Blocks}
DelivFrIn(ws, tg, cs) == UNION {{<<x[1], c, y[1]>> : c \in KidsIn(x[1], x[2], cs)} : x \in Wrote(ws), y \in tg}
DelivFr(ws, tg) == DelivFrIn(ws, tg, schg)
DelivSd(ws, tg, wr) ==
    {[n |-> x[1], e |-> y[1], ca |-> x[2], wr |-> y[2] \cup wr, k |-> "reflow"] : x \in Reflowed(ws), y \in tg}
DelivCr(cs, tg, wr) == {[n |-> x[1], e |-> y[1], ca |-> 0, wr |-> y[2] \ wr, k |-> x[2]] : x \in cs, y \in tg}
DelivPlan(ws, tg, wr) == {[f |-> x[1], e |-> y[1], ca |-> x[2], wr |-> y[2] \cup wr] : x \in Wrote(ws), y \in tg}
DelivEv(ws, tg) == {<<x[1], y[1]>> : x \in Reflowed(ws), y \in tg}
DelivCrEv(cs, tg) == {<<x[1], y[1]>> : x \in cs, y \in tg}
\* reruns_on_reflow (protocol/deliver.rs): a run's delivery of `ws`, its node n's own reflow among them
\* (n reflowed from its own body, spec 7.4 Case W), delivers that reflow as a source's write: n's
\* children are framed and released with its stamp, on the chain with n added; n is neither seeded nor
\* evaluated, so it does not rerun. Its other reflows are seeded as above.
SelfOf(ws, n) == {x \in Reflowed(ws) : x[1] = n}
Others(ws, n) == ws \ SelfOf(ws, n)
SelfFr(ws, tg, n) == {<<n, c, y[1]>> : c \in Children(n), x \in SelfOf(ws, n), y \in tg}
SelfPlan(ws, tg, n) == {[f |-> n, e |-> y[1], ca |-> x[2], wr |-> y[2] \cup {n}] : x \in SelfOf(ws, n), y \in tg}
\* The stamp of n's own reflow in `ws`, 0 if none.
SelfCa(ws, n) == IF SelfOf(ws, n) = {} THEN 0 ELSE (CHOOSE x \in SelfOf(ws, n) : TRUE)[2]

\* link (protocol/link.rs): a new node opens an entry, with one token, in each propagation window a parent still owes
\* a release in; it waits on each parent that owes it there, once.
OwesPropagationWindow(q, e) == \/ e \in DOMAIN ent[q] /\ ent[q][e].fm
                               \/ (RunOwes(NS(q), e) \/ InhOwes(NS(q), e)) /\ OwedFm(NS(q), e)
LinkEps(c) == {e \in PropagationWindow : \E q \in Parents[c] : OwesPropagationWindow(q, e)}
LinkEnt(c) ==
    [e \in LinkEps(c) |-> NewEntry([x \in Node |-> IF x \in Parents[c] /\ OwesPropagationWindow(x, e) THEN 1 ELSE 0], {}, FALSE)]
\* link (protocol/link.rs) under CutOff: the unframed waves at the chain roots of the new nodes' parents
\* are taken; those whose propagation window has not settled are framed again from their root, through its children
\* after the link, holding one token of the propagation window until the drain is done (reframe).
LinkWaves(NewN) == IF CutOff THEN {w \in uw : \E c \in NewN : \E q \in Parents[c] : Root(q) = w.s} ELSE {}
Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}
LinkAll(NewN, p) ==
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    \E L \in {UNION {{<<c, e>> : e \in LinkEps(c)} : c \in NewN}}, RL \in {Reframed(NewN)} :
    LET S == SetToSeq(L)
        T == SetToSeq(RL)
        Held(e) == Cardinality({w \in RL : w.e = e})
    IN \E si \in {SubIncAll(sub, scope, [i \in 1..Len(S) |-> S[i][2]] \o [i \in 1..Len(T) |-> T[i].e], epPar)} :
       /\ ent' = [x \in Node |-> IF x \in NewN THEN LinkEnt(x) ELSE ent[x]]
       /\ own' = [e \in PropagationWindow |-> own[e] + Cardinality({y \in L : y[2] = e}) + Held(e)]
       /\ sub' = si[1] /\ scope' = si[2]
       /\ uw' = uw \ LinkWaves(NewN)
       /\ fr' = [fr EXCEPT ![p] = @ \cup UNION {{<<w.s, c, w.e>> : c \in {x \in made \cup NewN : w.s \in Parents[x] /\ Reach(x, w.s, w.ca)}} : w \in RL}]
       /\ plan' = [plan EXCEPT ![p] = @ \cup {[f |-> w.s, e |-> w.e, ca |-> w.ca, wr |-> {}] : w \in RL}]
       /\ cd' = [cd EXCEPT ![p] = [e \in PropagationWindow |-> @[e] + Held(e)]]

-----------------------------------------------------------------------------
(* Generic steps: framing, seeding, releasing, resuming, the end of a      *)
(* drain, closing tokens.                                                  *)

FramePC == {"w_frame", "t_frame", "t_mframe", "t_fframe", "h_frame", "d_frame", "t_shframe", "t_lframe", "c_lframe"}
DrainPC == {"w_drain", "t_drain", "t_mdrain", "t_fdrain", "t_sdrain", "h_drain", "d_rdrain", "d_drain",
            "t_shdrain", "t_shdrain2", "t_ldrain", "c_ldrain"}
ClosePC == {"w_close", "t_close", "t_end", "h_close", "d_rclose", "d_close", "t_shclose", "t_lclose", "c_lclose"}

\* Tokens a close step may close: a writer, a cut rerun and a disposal's reruns close their drain's
\* tokens before their guard; deliver_into closes its drain's at once; a run task closes the rest at its
\* poll's end; a disposal closes what each retire closed.
PendingAt(pcv, clp, cdp, e) ==
    CASE pcv \in {"w_close", "h_close", "d_close"} -> IF clp # Zero THEN clp[e] ELSE cdp[e]
      [] pcv \in {"t_close", "d_rclose"} -> clp[e]
      [] OTHER -> clp[e] + cdp[e]
Pending(p, e) == PendingAt(pc[p], cl[p], cd[p], e)

\* The close's end (CloseEnd): nothing is left to close at pcv with counters clp, cdp. Where the process
\* goes then (lc: its loc), and the scope token a deferred function's task returns once its writes are
\* delivered. It reads and writes only the process's own state and the scope count, which no step reads,
\* so it is merged into each step that leaves nothing to close (README, Merged steps).
CloseDone(pcv, clp, cdp) ==
    /\ pcv \in ClosePC
    /\ \A e \in PropagationWindow : PendingAt(pcv, clp, cdp, e) = 0
    /\ pcv \in {"w_close", "h_close", "d_close"} => cdp = Zero
AfterClose(pcv, lc) ==
    CASE pcv = "t_close" -> "t_mark"
      [] pcv = "t_end" -> IF lc.live THEN "t_susp" ELSE "idle"
      [] pcv = "t_shclose" -> "idle"
      [] pcv = "t_lclose" -> IF lc.out = "panic" THEN "t_fail" ELSE "t_snap"
      [] pcv = "c_lclose" -> "c_deliver"
      [] pcv = "d_rclose" -> "d_retire"
      [] OTHER -> "done"
Closing(pcv, clp, cdp, lc) == IF CloseDone(pcv, clp, cdp) THEN AfterClose(pcv, lc) ELSE pcv
ScopeBack(p, pcv, clp, cdp) ==
    IF CloseDone(pcv, clp, cdp) /\ p[1] = "W" /\ p[2] \in DeferJ /\ pcv = "w_close" THEN 1 ELSE 0

\* The drain's end (DrainEnd): with nothing left to release or resume at a drain pc, cut reruns wait
\* for their propagation window and spawned tasks become runnable. After a step that leaves p at pcv with work w, the
\* scope count sc, own counts ow and loc lc, it sets hk, sp, hooks, spawned, anomaly, pc and the scope count.
\* What it publishes no other step reads before p could (README, Merged steps), so it is merged into
\* the drain's own steps; the action stays for the steps that start a drain.
DrainNext(pcv) ==
    CASE pcv = "w_drain" -> "w_close"
      [] pcv = "t_drain" -> "t_close"
      [] pcv = "t_mdrain" -> "t_aftermark"
      [] pcv = "t_fdrain" -> "t_end"
      [] pcv = "t_sdrain" -> "t_poll"
      [] pcv = "d_rdrain" -> "d_rclose"
      [] pcv = "d_drain" -> "d_close"
      [] pcv = "t_shdrain" -> "t_shab"
      [] pcv = "t_shdrain2" -> "t_shclose"
      [] pcv = "t_ldrain" -> "t_lclose"
      [] pcv = "c_ldrain" -> "c_lclose"
      [] OTHER -> "h_close"
EndDrain(p, pcv, w, sc, ow, lc) ==
    IF pcv \in DrainPC /\ w.rl = {} /\ w.rs = {}
    THEN \E nx \in {DrainNext(pcv)} :
         /\ hooks' = [e \in PropagationWindow |-> hooks[e] \cup {[n |-> h.n, wr |-> h.wr, ow |-> h.ow] : h \in {h2 \in w.hk : h2.e = e}}]
         /\ anomaly' = IF \E h \in w.hk : ow[h.e] = 0 THEN anomaly \cup {"cut rerun waits on a settled window"} ELSE anomaly
         /\ spawned' = [n \in Node |-> spawned[n] \/ n \in w.sp]
         /\ hk' = [hk EXCEPT ![p] = {}]
         /\ sp' = [sp EXCEPT ![p] = {}]
         /\ pc' = [pc EXCEPT ![p] = Closing(nx, w.cl, cd[p], lc)]
         /\ scope' = sc - ScopeBack(p, nx, w.cl, cd[p])
    ELSE /\ UNCHANGED <<hooks, anomaly, spawned>>
         /\ hk' = [hk EXCEPT ![p] = w.hk]
         /\ sp' = [sp EXCEPT ![p] = w.sp]
         /\ pc' = [pc EXCEPT ![p] = pcv]
         /\ scope' = sc
\* SetWK, then the drain's end if nothing is left.
SetWKD(p, w, sc, ow) ==
    /\ rl' = [rl EXCEPT ![p] = w.rl] /\ cl' = [cl EXCEPT ![p] = w.cl] /\ rs' = [rs EXCEPT ![p] = w.rs]
    /\ EndDrain(p, pc[p], w, sc, ow, loc[p])

\* frame (protocol/propagate.rs), one child under its lock; a ghost child or parent is skipped, since
\* a ghost's retire may have released the child already. Under CutOff, an entry an uncounted release
\* opened, or a run or handover owing e through an uncounted record, is upgraded: marked framed, and
\* its children framed too (Sched::open_entry).
Upgrade(c, e, s) ==
    /\ run' = IF RunOwes(s, e) THEN [run EXCEPT ![c].sv[e].fm = TRUE] ELSE run
    /\ inh' = IF InhOwes(s, e) /\ ~RunOwes(s, e) THEN [inh EXCEPT ![c][e].fm = TRUE] ELSE inh
FrameStep(p) ==
    /\ pc[p] \in FramePC
    /\ \E x \in fr[p] :
        \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
        LET a == x[1]  c == x[2]  e == x[3] IN
        \E s \in {NS(c)} :
        LET counted == (RunOwes(s, e) \/ InhOwes(s, e)) /\ OwedFm(s, e)
            kids == {<<c, g, e>> : g \in Children(c)}
        IN
        IF c \in ghost \/ a \in ghost
        THEN /\ fr' = [fr EXCEPT ![p] = @ \ {x}]
             /\ UNCHANGED <<ent, run, inh, own, sub, scope>>
        ELSE IF e \in DOMAIN ent[c] /\ ent[c][e].fm
        THEN /\ ent' = [ent EXCEPT ![c][e].w[a] = @ + 1, ![c][e].rn = FALSE]
             /\ fr' = [fr EXCEPT ![p] = @ \ {x}]
             /\ UNCHANGED <<run, inh, own, sub, scope>>
        ELSE IF e \in DOMAIN ent[c]
        THEN /\ ent' = [ent EXCEPT ![c][e].w[a] = @ + 1, ![c][e].rn = FALSE, ![c][e].fm = TRUE]
             /\ Upgrade(c, e, s)
             /\ fr' = [fr EXCEPT ![p] = (@ \ {x}) \cup (IF counted THEN {} ELSE kids)]
             /\ UNCHANGED <<own, sub, scope>>
        ELSE LET si == SubInc(sub, scope, e, epPar)
             IN /\ ent' = [ent EXCEPT ![c] = Put(@, e, NewEntry([NoWait EXCEPT ![a] = 1], {}, FALSE))]
                /\ Upgrade(c, e, s)
                /\ own' = [own EXCEPT ![e] = @ + 1]
                /\ sub' = si[1] /\ scope' = si[2]
                /\ fr' = [fr EXCEPT ![p] = (@ \ {x}) \cup (IF counted THEN {} ELSE kids)]
    /\ UNCHANGED <<timeV, queued, nodeX, epOn, epPar, settled, wlog, hooks, nextE>>
    /\ UNCHANGED <<plan, rl, sp, hk, cl, cd, sd, ev, rs, miscV, lifeV, newV, pc, loc>>

\* seed, seed_reflow (protocol/propagate.rs): a survivor's forced rerun, a derived node's reflow, a new
\* node's first run (which ends its wait for its seed) or a reclaimed node's rerun, cut if its writer is
\* on the chain; a new entry frames the node's children, and an uncounted one is upgraded as in
\* FrameStep. An entry whose children it frames is held (hold) until p evaluates the node: framing
\* comes after the node's lock, and a run another step decided would release them before they wait.
\* Under CutOff, an unframed wave of the node's chain root in e is framed again in this delivery
\* (reframe_for_seed).
SeedStep(p) ==
    /\ pc[p] \in FramePC
    /\ \E x \in sd[p] :
        \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
        LET n == x.n  e == x.e IN
        \E s \in {NS(n)}, RS \in {IF CutOff /\ n \notin ghost THEN {w \in uw : w.e = e /\ w.s = Root(n)} ELSE {}} :
        LET Mod(en) == [en EXCEPT !.fo = @ \/ x.k # "reflow", !.rf = @ \/ x.k = "reflow", !.ca = Max(@, x.ca),
                                  !.wr = @ \cup x.wr, !.cut = @ \/ n \in x.wr, !.fm = TRUE,
                                  !.co = @ /\ x.k = "reflow"]
            counted == (RunOwes(s, e) \/ InhOwes(s, e)) /\ OwedFm(s, e)
            kids == {<<n, c, e>> : c \in Children(n)}
            hold == ~counted /\ kids # {}
            Hold == IF hold THEN [loc EXCEPT ![p].hd = @ \cup {<<n, e>>}] ELSE loc
        IN /\ sd' = [sd EXCEPT ![p] = @ \ {x}]
           /\ uw' = uw \ RS
           /\ plan' = [plan EXCEPT ![p] = @ \cup {[f |-> w.s, e |-> e, ca |-> w.ca, wr |-> {}] : w \in RS}]
           /\ LET again == UNION {{<<w.s, c, e>> : c \in Kids(w.s, w.ca)} : w \in RS} IN
              IF n \in ghost
              THEN UNCHANGED <<ent, run, inh, own, sub, scope, fr, unseeded, loc>>
              ELSE /\ unseeded' = IF x.k = "first" THEN unseeded \ {n} ELSE unseeded
                   /\ IF e \in DOMAIN s.ent /\ s.ent[e].fm
                      THEN /\ ent' = [ent EXCEPT ![n][e] = Mod(@)]
                           /\ fr' = [fr EXCEPT ![p] = @ \cup again]
                           /\ UNCHANGED <<run, inh, own, sub, scope, loc>>
                      ELSE IF e \in DOMAIN s.ent
                      \* Decided again once its children are framed, so no run releases them before.
                      THEN /\ ent' = [ent EXCEPT ![n][e] = [Mod(@) EXCEPT !.rn = FALSE, !.hd = hold]]
                           /\ Upgrade(n, e, s)
                           /\ fr' = [fr EXCEPT ![p] = @ \cup again \cup (IF counted THEN {} ELSE kids)]
                           /\ loc' = Hold
                           /\ UNCHANGED <<own, sub, scope>>
                      ELSE LET si == SubInc(sub, scope, e, epPar)
                           IN /\ ent' = [ent EXCEPT ![n] = Put(@, e, [Mod(NewEntry(NoWait, {}, FALSE)) EXCEPT !.hd = hold])]
                              /\ loc' = Hold
                              /\ Upgrade(n, e, s)
                              /\ own' = [own EXCEPT ![e] = @ + 1]
                              /\ sub' = si[1] /\ scope' = si[2]
                              /\ fr' = [fr EXCEPT ![p] = @ \cup again \cup (IF counted THEN {} ELSE kids)]
    /\ UNCHANGED <<timeV, queued, nodeX, epOn, epPar, settled, wlog, hooks, nextE>>
    /\ UNCHANGED <<rl, sp, hk, cl, cd, ev, rs, spawned, suppIn, undelivered, hookFree, anomaly, glitch>>
    /\ UNCHANGED <<lifeV, made, linkAt, started, undecided, refreshDue, srcV, pc>>

\* The whole region is framed and seeded: the delivery's own releases and evaluations start.
FrameEnd(p) ==
    /\ pc[p] \in FramePC /\ fr[p] = {} /\ sd[p] = {}
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E rl2 \in {rl[p] \cup (UNION {RelToW(x.f, x.e, x.ca, x.wr, TRUE) : x \in plan[p]})
                         \cup {[f |-> 0, t |-> y[1], e |-> y[2], ca |-> 0, wr |-> {}, cn |-> TRUE, si |-> 0] : y \in ev[p]}},
          nx \in {CASE pc[p] = "w_frame" -> "w_drain"
                    [] pc[p] = "t_frame" -> "t_drain"
                    [] pc[p] = "d_frame" -> "d_drain"
                    [] pc[p] = "t_mframe" -> "t_mdrain"
                    [] pc[p] = "t_fframe" -> "t_fdrain"
                    [] pc[p] = "t_shframe" -> "t_shdrain2"
                    [] pc[p] = "t_lframe" -> "t_ldrain"
                    [] pc[p] = "c_lframe" -> "c_ldrain"
                    [] OTHER -> "h_eval"} :
       \E w \in {[WK(p) EXCEPT !.rl = rl2]} :
          /\ rl' = [rl EXCEPT ![p] = rl2]
          /\ EndDrain(p, nx, w, scope, own, loc[p])
    /\ plan' = [plan EXCEPT ![p] = {}]
    /\ ev' = [ev EXCEPT ![p] = {}]
    /\ UNCHANGED <<timeV, nodeV, epOn, epPar, own, sub, settled, wlog, nextE, fr, cl, cd, sd, rs>>
    /\ UNCHANGED <<suppIn, undelivered, hookFree, glitch, uw, lifeV, newV, loc>>

\* release_children (protocol/propagate.rs), one child under its lock; or evaluate, for a seeded node,
\* which first lifts the holds p's seeds took on its entries.
\* An uncounted release takes no wait: it merges into an entry the child has in e, or opens one if it
\* carries a change newer than the child's last run start, a change older than it while a run or
\* handover of the child still owes a propagation window or the child's version is newer than the change (its last
\* run absorbed it: Decide joins that run, or settles with the version), or the child's resilience sees
\* its parents' failures; else it is dropped. The change is the one the child sees, of the sub-nodes it reads.
Opens(c, m) == LET ca == Seen(c, m.f, m.ca, m.si) IN
    c \notin ghost /\ (ca > ranAt[c] \/ (ca > 0 /\ (Unreleased(NS(c)) \/ version[c] > ca)) \/ c \in FailAny \cup FailAll)
ReleaseStep(p) ==
    /\ pc[p] \in DrainPC
    /\ \E m \in rl[p] :
        \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
        LET c == m.t  e == m.e IN \E w0 \in {[WK(p) EXCEPT !.rl = @ \ {m}]} :
        IF m.f = 0
        THEN \E r \in {DecideAll(c, SetToSeq(DOMAIN ent[c]), Lifted(p, c), w0)} :
             /\ SetNS(c, r[1]) /\ SetWKD(p, r[2], scope, own) /\ UNCHANGED <<own, sub>>
             /\ loc' = Unheld(p, c)
        ELSE IF m.cn /\ e \in DOMAIN ent[c] /\ ent[c][e].w[m.f] > 0
        THEN LET en == ent[c][e]
                 wr2 == en.wr \cup m.wr
                 en2 == [en EXCEPT !.w[m.f] = @ - 1, !.wr = wr2, !.nw = Max(@, Seen(c, m.f, m.ca, m.si)), !.cut = @ \/ c \in wr2]
                 s2 == [NS(c) EXCEPT !.ent[e] = en2]
             IN \E r \in {IF Undecided(en2) THEN Decide(c, e, s2, w0) ELSE <<s2, w0>>} :
                SetNS(c, r[1]) /\ SetWKD(p, r[2], scope, own) /\ UNCHANGED <<own, sub, loc>>
        ELSE IF ~m.cn /\ (e \in DOMAIN ent[c] \/ Opens(c, m))
        THEN LET new == e \notin DOMAIN ent[c]
                 s0 == NS(c)
                 en == IF new THEN [NewEntry(NoWait, {}, FALSE) EXCEPT !.fm = OwedFm(s0, e)] ELSE ent[c][e]
                 wr2 == en.wr \cup m.wr
                 en2 == [en EXCEPT !.wr = wr2, !.nw = Max(@, Seen(c, m.f, m.ca, m.si)), !.cut = @ \/ c \in wr2]
                 s2 == [s0 EXCEPT !.ent = Put(@, e, en2)]
             IN \E r \in {IF Undecided(en2) THEN Decide(c, e, s2, w0) ELSE <<s2, w0>>},
                   si \in {SubInc(sub, scope, e, epPar)},
                   ow \in {IF new THEN [own EXCEPT ![e] = @ + 1] ELSE own} :
                /\ SetNS(c, r[1]) /\ SetWKD(p, r[2], IF new THEN si[2] ELSE scope, ow)
                /\ own' = ow
                /\ sub' = IF new THEN si[1] ELSE sub
                /\ UNCHANGED loc
        ELSE /\ SetWKD(p, w0, scope, own)
             /\ UNCHANGED <<nodeV, suppIn, own, sub, loc>>
    /\ UNCHANGED <<timeV, epOn, epPar, settled, wlog, nextE, fr, plan, cd, sd, ev, lifeV, newV>>
    /\ UNCHANGED <<undelivered, hookFree, glitch, uw>>

\* drain's resumes (protocol/after_unlock.rs queue_if_runnable): a gated node with work left is queued again.
ResumeStep(p) ==
    /\ pc[p] \in DrainPC /\ rl[p] = {}
    /\ \E n \in rs[p] :
        LET ready == inh[n] # EmptyF \/ \E e \in DOMAIN ent[n] : ent[n][e].rn /\ Ready(ent[n][e].w)
            go == ready /\ ~run[n].on /\ ~queued[n] /\ n \notin ghost
        IN /\ queued' = IF go THEN [queued EXCEPT ![n] = TRUE] ELSE queued
           /\ SetWKD(p, [WK(p) EXCEPT !.rs = @ \ {n}, !.sp = IF go THEN @ \cup {n} ELSE @], scope, own)
    /\ UNCHANGED <<timeV, ent, run, inh, nodeX, epOn, epPar, own, sub, settled, wlog, nextE>>
    /\ UNCHANGED <<fr, plan, cd, sd, ev, suppIn, undelivered, hookFree, glitch, uw, lifeV, newV, loc>>

\* The end of drain_deferred, for a drain a step started with nothing in it (EndDrain).
DrainEnd(p) ==
    /\ pc[p] \in DrainPC /\ rl[p] = {} /\ rs[p] = {}
    /\ EndDrain(p, pc[p], WK(p), scope, own, loc[p])
    /\ UNCHANGED <<timeV, nodeV, epOn, epPar, own, sub, settled, wlog, nextE>>
    /\ UNCHANGED <<fr, plan, rl, cl, cd, sd, ev, rs, suppIn, undelivered, hookFree, glitch, uw, lifeV, newV, loc>>

\* A function writer i's batch deferred, waiting for propagation window e to settle.
DeferProc(j) == <<"W", j>>
\* The changes a write of s at t carries down s's chains of single parents: t at s, and at a synchronous
\* node whose value was published after its parent's change, and so may have read it, that value's
\* version (0: none). A body reads its parents while it runs, after its run's start. Nodes that may run
\* with no change reaching them, created, keyed, reflowed or rerun as survivors, carry nothing: such a
\* run's new value is not the write's. With Landing, a value may be read from readAt on, before its stamp.
ReadFrom(r, t) == IF Landing /\ version[r] = t THEN IF readAt[r] < t THEN readAt[r] ELSE t ELSE t
Carried(s, t) ==
    LET C[q \in Node] ==
            IF q = s THEN t
            ELSE IF q \in Async \cup Creations \cup Keyed \/ reflowAt[q] # 0 \/ dueAt[q] # 0 THEN 0
            ELSE IF q \notin made \/ q \in ghost \cup shut \/ Cardinality(Parents[q]) # 1 THEN 0
            ELSE LET r == CHOOSE x \in Parents[q] : TRUE
                     cr == C[r]
                 IN IF cr > 0 /\ SeesChange(q, r, cr) /\ version[q] > ReadFrom(r, cr) THEN version[q] ELSE 0
    IN C
\* An outside write not yet delivered, landed and not yet stamped, or delivered in a root window after e:
\* its change may reach a node of e's chains later, a reflow even with an older stamp.
LaterWrite(e) == \/ undelivered # {}
                 \/ \E p \in Procs : loc[p].lw # 0
                 \/ \E x \in epOn : x > e /\ \E y \in wlog[x] : Len(y) = 3
\* Nodes whose rerun waits, in no window, for a run to emit or end, as an async result does (WaitingSettles).
OwedLater == {n \in Node : run[n].late # {} \/ (WaitingSettles /\ ~run[n].on /\ inh[n] # EmptyF)}
\* Every node in `cs` a change of the outside write y reached has released a run started after it: the
\* write's own children, and, until a later outside write is made (after one, a newer value may be
\* that write's alone), the children of each node on its chains that carries it, all the way down. A
\* child reading only some sub-nodes of a parent is reached only by a change of those (SeesChange).
ChangesSeen(e, y, cs) ==
    LET C == Carried(y[2], y[3]) IN
    \A c \in cs : linkAt[c] < y[3] =>
        /\ y[2] \in Parents[c] /\ SeesChange(c, y[2], y[3]) => relAt[c] >= y[3]
        /\ ~LaterWrite(e) => \A q \in Parents[c] : LET cq == C[q] IN cq > 0 /\ SeesChange(c, q, cq) => relAt[c] >= cq
\* The nodes downstream of the nodes an outside batch wrote in e have released runs that saw the
\* write's change: what a deferred function waits for.
DeferSeen(e) ==
    \A y \in wlog[e] : Len(y) = 3 => ChangesSeen(e, y, (Derived \cap made) \ (ghost \cup OwedLater))

\* close_tokens (graph/propagation_window.rs): the last open entry settles the window, which starts its cut reruns,
\* each in a new child window, and fires its deferred functions, before the propagation window's own count leaves the tree.
CloseStep(p) ==
    /\ pc[p] \in ClosePC
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E e \in PropagationWindow : \E k \in {Pending(p, e)} : k > 0 /\
        LET o == own[e] - k IN
        \E L \in {IF o = 0 THEN SetToSeq(hooks[e]) ELSE <<>>}, slots \in {SetToSeq(hookFree)} :
        LET ok == Len(L) <= Len(slots) /\ nextE + Len(L) - 1 <= MaxPropagationWindows IN
        \E cnt \in {IF ok THEN Len(L) ELSE 0} :
        LET New(x) == x >= nextE /\ x < nextE + cnt
            Hp(i) == <<"H", slots[i]>>
        IN \E HP \in {{Hp(i) : i \in 1..cnt}}, par2 \in {[x \in PropagationWindow |-> IF New(x) THEN e ELSE epPar[x]]} :
        LET sub2 == [x \in PropagationWindow |-> IF New(x) THEN 1 ELSE IF x = e THEN sub[e] + cnt ELSE sub[x]]
        IN \E sd2 \in {SubDec(sub2, scope, e, k, par2)} :
        LET Ix(q) == CHOOSE i \in 1..cnt : Hp(i) = q
            Fire(q) == o = 0 /\ \E j \in DeferJ : q = DeferProc(j) /\ dwait[j] = e /\ pc[q] = "f_wait"
            fires == \E q \in Procs : Fire(q)
            ClearCl(q) == pc[p] \in {"t_close", "t_end", "d_rclose", "t_shclose", "t_lclose", "c_lclose"}
                            \/ (pc[p] \in {"w_close", "h_close", "d_close"} /\ cl[p] # Zero)
            ClearCd(q) == pc[p] \in {"t_end", "t_shclose", "t_lclose", "c_lclose"} \/ (pc[p] \in {"w_close", "h_close", "d_close"} /\ cl[p] = Zero)
        IN \E cl2 \in {IF ClearCl(p) THEN [cl[p] EXCEPT ![e] = 0] ELSE cl[p]},
              cd2 \in {IF ClearCd(p) THEN [cd[p] EXCEPT ![e] = 0] ELSE cd[p]} :
           /\ own' = [x \in PropagationWindow |-> IF x = e THEN o ELSE IF New(x) THEN 1 ELSE own[x]]
           /\ sub' = sd2[1] /\ scope' = sd2[2] - ScopeBack(p, pc[p], cl2, cd2)
           /\ settled' = IF o = 0 THEN [settled EXCEPT ![e] = TRUE] ELSE settled
           /\ uw' = IF o = 0 THEN {w \in uw : w.e # e} ELSE uw
           /\ hooks' = IF o = 0 /\ ok THEN [hooks EXCEPT ![e] = {}] ELSE hooks
           /\ epOn' = epOn \cup {x \in PropagationWindow : New(x)}
           /\ epPar' = par2
           /\ nextE' = nextE + cnt
           /\ hookFree' = hookFree \ {slots[i] : i \in 1..cnt}
           /\ anomaly' = IF ok THEN anomaly ELSE anomaly \cup {"out of windows or cut-rerun slots"}
           /\ broken' = IF fires /\ NoBodyWrites /\ Resilient /\ ~DeferSeen(e) THEN broken \cup {"defer"} ELSE broken
           /\ cl' = [cl EXCEPT ![p] = cl2]
           /\ cd' = [q \in Procs |-> IF q \in HP THEN [Zero EXCEPT ![nextE + Ix(q) - 1] = 1]
                                     ELSE IF q = p THEN cd2 ELSE cd[q]]
           /\ pc' = [q \in Procs |-> IF q \in HP THEN "h_supp" ELSE IF Fire(q) THEN "w_apply"
                                     ELSE IF q = p THEN Closing(pc[p], cl2, cd2, loc[p]) ELSE pc[q]]
           /\ loc' = [q \in Procs |-> IF q \in HP
                                      THEN [loc[q] EXCEPT !.n = L[Ix(q)].n, !.wr = L[Ix(q)].wr, !.ow = L[Ix(q)].ow,
                                                          !.e = nextE + Ix(q) - 1, !.par = e]
                                      ELSE loc[q]]
    /\ UNCHANGED <<timeV, nodeV, wlog, fr, plan, rl, sp, hk, sd, ev, rs, spawned, suppIn, undelivered, glitch>>
    /\ UNCHANGED <<ghost, retired, reflowAt, dueAt, newV>>

-----------------------------------------------------------------------------
(* Outside writers: write the batch, then deliver it as a root window. A    *)
(* derived node in a batch is reflowed: its version takes a new stamp, and *)
(* it reruns in the propagation window (api.rs reflow). A write to an async source      *)
(* block stops it (handles.rs write, protocol/lifecycle.rs                 *)
(* kill_overtaken_run). A batch that defers functions takes a scope token  *)
(* for each, attached to its propagation window (api.rs defer, protocol/defer.rs).      *)

\* commit (graph/node.rs) takes a change's stamp before it releases the value cell's lock, so a reader
\* sees a new value only once its stamp is taken: a run that reads it publishes under a newer stamp.
ReadsStamped == TRUE
\* The clock after which a run may have read s's value: from where it lands, or where it is stamped.
Landed(s) == IF ReadsStamped THEN readAt ELSE [readAt EXCEPT ![s] = clock]
Stamped(s) == IF ReadsStamped THEN [readAt EXCEPT ![s] = clock] ELSE readAt

\* handles.rs write: the write's commit stamps the new value, or with Landing puts it in the cell first
\* and stamps it in W_Stamp; a derived node's reflow only takes a stamp (api.rs reflow). A write stops
\* a block, but a write to an output of a feed changes that output alone and stops nothing (3.7 rule 4);
\* the feed's own value is its sub-node OwnValue, where a model names it.
OwnValue == 0
Stops(s, ch) == s \in Blocks /\ (s \in Feeds => ch = {OwnValue})
WStamp(s, ch) ==
    /\ clock' = clock + 1
    /\ version' = [version EXCEPT ![s] = clock + 1]
    /\ undelivered' = undelivered \cup {<<s, clock + 1>>}
    /\ reflowAt' = IF s \in Derived \ Blocks THEN [reflowAt EXCEPT ![s] = clock + 1] ELSE reflowAt
    /\ killed' = IF Stops(s, ch) THEN killed \cup {s} ELSE killed
    \* A write that stops a block is a success, which ends its Pending (spec 3.4).
    /\ passing' = IF Stops(s, ch) THEN passing \ {s} ELSE passing
    /\ run' = IF Stops(s, ch) /\ run[s].on THEN [run EXCEPT ![s].cx = TRUE] ELSE run

W_Write(p) ==
    /\ pc[p] = "w_apply" /\ loc[p].lw = 0
    /\ \E s \in loc[p].todo : \E ch \in SubNodeChanges(s) :
        /\ s \in made
        /\ s \in Derived \ Blocks => ch = SubNodesOf(s)
        /\ s \in Feeds => Cardinality(ch) = 1
        /\ IF s \in ghost
           THEN /\ loc' = [loc EXCEPT ![p].todo = @ \ {s}]
                /\ UNCHANGED <<clock, version, readAt, undelivered, reflowAt, run, killed, passing, stampV>>
           ELSE IF Landing /\ s \in Sources \cup Blocks
           THEN /\ readAt' = Landed(s)
                /\ loc' = [loc EXCEPT ![p].todo = @ \ {s}, ![p].lw = s]
                /\ UNCHANGED <<clock, version, undelivered, reflowAt, run, killed, passing, stampV>>
           ELSE /\ WStamp(s, ch)
                /\ sver' = PverAfter({<<s, clock + 1, ch>>})
                /\ schg' = PchgAfter({<<s, clock + 1, ch>>})
                /\ loc' = [loc EXCEPT ![p].todo = @ \ {s}, ![p].ws = @ \cup {<<s, clock + 1>>}]
                /\ UNCHANGED readAt
    /\ UNCHANGED <<ranAt, relAt, ent, inh, queued, shownX, epV, workV, spawned, suppIn, hookFree, anomaly, glitch, uw>>
    /\ UNCHANGED <<ghost, retired, dueAt, broken, madeV, spent, down, shut, dwait, pc>>

\* With Landing, the landed write takes its stamp.
W_Stamp(p) ==
    /\ pc[p] = "w_apply" /\ loc[p].lw # 0
    /\ LET s == loc[p].lw IN
       /\ \E ch \in SubNodeChanges(s) :
            /\ WStamp(s, ch)
            /\ s \in Derived \ Blocks => ch = SubNodesOf(s)
            /\ s \in Feeds => Cardinality(ch) = 1
            /\ sver' = PverAfter({<<s, clock + 1, ch>>}) /\ schg' = PchgAfter({<<s, clock + 1, ch>>})
       /\ readAt' = Stamped(s)
       /\ loc' = [loc EXCEPT ![p].lw = 0, ![p].ws = @ \cup {<<s, clock + 1>>}]
    /\ UNCHANGED <<ranAt, relAt, ent, inh, queued, shownX, epV, workV, spawned, suppIn, hookFree, anomaly, glitch, uw>>
    /\ UNCHANGED <<ghost, retired, dueAt, broken, madeV, spent, down, shut, dwait, pc>>

W_Deliver(p) ==
    /\ pc[p] = "w_apply" /\ loc[p].todo = {} /\ loc[p].lw = 0
    /\ LET e == nextE  ws == loc[p].ws  tg == {<<e, {}>>}  ds == Defers(p[2]) IN
       IF ws = {} /\ ds = {}
       THEN /\ pc' = [pc EXCEPT ![p] = "done"]
            /\ scope' = IF p[2] \in DeferJ THEN scope - 1 ELSE scope
            /\ UNCHANGED <<timeV, nodeV, epOn, epPar, own, sub, settled, wlog, hooks, nextE, workV, miscV, lifeV>>
            /\ UNCHANGED <<newV, loc>>
       ELSE IF e > MaxPropagationWindows
       THEN /\ anomaly' = anomaly \cup {"out of windows or cut-rerun slots"}
            /\ UNCHANGED <<timeV, nodeV, epV, workV, spawned, suppIn, undelivered, hookFree, glitch, uw, lifeV>>
            /\ UNCHANGED <<newV, pc, loc>>
       ELSE /\ nextE' = e + 1
            /\ epOn' = epOn \cup {e}
            /\ own' = [own EXCEPT ![e] = 1]
            /\ sub' = [sub EXCEPT ![e] = 1]
            /\ scope' = scope + 1 + Cardinality(ds)
            /\ dwait' = [j \in DeferJ |-> IF j \in ds THEN e ELSE dwait[j]]
            /\ cd' = [cd EXCEPT ![p][e] = 1]
            /\ wlog' = [wlog EXCEPT ![e] = {<<0, x[1], x[2]>> : x \in ws}]
            \* A batch of writes alone leaves each solo written root unframed: its wave is recorded and
            \* its release, uncounted, addressed at once to the children it has now (written_children).
            \* A written node that stabilizes may raise that release's carry with a stabilized change
            \* (deliver.rs); a framed write's is raised through its plan (Stabilize), or, with ParentFilter,
            \* here, before its framing, as deliver_framed stabilizes.
            /\ LET U == IF CutOff /\ ws = Wrote(ws) THEN {x \in ws : Solo(x[1])} ELSE {}
                   F == ws \ U
               IN \E TS \in SUBSET ((Stabilizes \cap {x[1] : x \in U}) \cup StabilizedOf(Wrote(F))) : \E TT \in [TS -> StabilizedSets] :
                  LET t == clock + 1
                      Ca(x) == IF x[1] \in TS THEN Max(x[2], t) ELSE x[2]
                  IN \E cs \in {schg \cup StabilizedAt(TT, t)}, FT \in {Raised(F, TS, t)} :
                     /\ StabilizeAt(TT, t)
                     /\ fr' = [fr EXCEPT ![p] = DelivFrIn(FT, tg, cs)]
                     /\ plan' = [plan EXCEPT ![p] = DelivPlan(FT, tg, {})]
                     /\ rl' = [rl EXCEPT ![p] = @ \cup UNION {RelToWIn(x[1], e, Ca(x), {}, FALSE, cs) : x \in U}]
                     /\ uw' = uw \cup {[s |-> x[1], e |-> e, ca |-> Ca(x)] : x \in U}
            /\ sd' = [sd EXCEPT ![p] = DelivSd(ws, tg, {})]
            /\ ev' = [ev EXCEPT ![p] = DelivEv(ws, tg)]
            /\ undelivered' = undelivered \ ws
            /\ pc' = [pc EXCEPT ![p] = "w_frame"]
            /\ UNCHANGED <<version, ranAt, relAt, readAt, nodeV, epPar, settled, hooks, sp, hk, cl, rs>>
            /\ UNCHANGED <<spawned, suppIn, hookFree, anomaly, glitch, lifeV, madeV, killed, spent, down, shut, loc>>

-----------------------------------------------------------------------------
(* Outside creations (expand/create.rs new_node): the node is linked to    *)
(* its parents, then its creation is delivered as a root window, seeding    *)
(* its first run (context.rs record_creation).                             *)

C_Link(p) ==
    /\ pc[p] = "c_link"
    /\ LET n == loc[p].n IN
       /\ made' = made \cup {n}
       /\ unseeded' = unseeded \cup {n}
       /\ linkAt' = [linkAt EXCEPT ![n] = clock]
       /\ LinkAll({n}, p)
       \* Waves under way at its parents' roots are framed again before the creation is delivered.
       /\ pc' = [pc EXCEPT ![p] = IF Reframed({n}) # {} THEN "c_lframe" ELSE "c_deliver"]
    /\ UNCHANGED <<timeV, run, inh, queued, nodeX, epOn, epPar, settled, wlog, hooks, nextE, rl, sp, hk, cl, sd, ev, rs>>
    /\ UNCHANGED <<spawned, suppIn, undelivered, hookFree, anomaly, glitch, lifeV>>
    /\ UNCHANGED <<started, undecided, refreshDue, srcV, loc>>

C_Deliver(p) ==
    /\ pc[p] = "c_deliver"
    /\ LET e == nextE  n == loc[p].n IN
       IF e > MaxPropagationWindows
       THEN /\ anomaly' = anomaly \cup {"out of windows or cut-rerun slots"}
            /\ UNCHANGED <<epV, cd, sd, ev, pc>>
       ELSE /\ nextE' = e + 1
            /\ epOn' = epOn \cup {e}
            /\ own' = [own EXCEPT ![e] = 1]
            /\ sub' = [sub EXCEPT ![e] = 1]
            /\ scope' = scope + 1
            /\ cd' = [cd EXCEPT ![p][e] = 1]
            /\ sd' = [sd EXCEPT ![p] = DelivCr({<<n, "first">>}, {<<e, {}>>}, {})]
            /\ ev' = [ev EXCEPT ![p] = {<<n, e>>}]
            /\ pc' = [pc EXCEPT ![p] = "w_frame"]
            /\ UNCHANGED <<epPar, settled, wlog, hooks, anomaly>>
    /\ UNCHANGED <<timeV, nodeV, fr, plan, rl, sp, hk, cl, rs, spawned, suppIn, undelivered, hookFree, glitch, uw>>
    /\ UNCHANGED <<lifeV, newV, loc>>

-----------------------------------------------------------------------------
(* The runtime shuts down: from then on no run task is polled again, and   *)
(* one dropped gives its node up (run/future.rs RunFuture Drop,            *)
(* protocol/lifecycle.rs abandon). A poll under way finishes.              *)

S_Down(p) ==
    /\ pc[p] = "s_down"
    /\ down' = TRUE
    /\ pc' = [pc EXCEPT ![p] = "done"]
    /\ UNCHANGED <<timeV, nodeV, epV, workV, miscV, lifeV, madeV, killed, spent, shut, dwait, loc>>

-----------------------------------------------------------------------------
(* Run tasks (run/future.rs RunFuture; protocol/lifecycle.rs start_run,    *)
(* after_poll, protection_ends, finalize, abandon).                        *)

\* q still owes c a release in e: an entry, a run or handover holding e, or one under way.
OwesTo(q, c, e) ==
    \/ e \in DOMAIN ent[q] \/ RunOwes(NS(q), e) \/ InhOwes(NS(q), e)
    \/ \E p \in Procs : (\E m \in rl[p] : m.f = q /\ m.t = c /\ m.e = e) \/ (\E x \in plan[p] : x.f = q /\ x.e = e)
\* Without CutOff, a run of n taking e starts while a parent still owes n a release in e. Under it, a
\* re-framed wave releases again, with stamps already published, to nodes that may have started on
\* them, so glitches are judged by values instead: T_Poll flags a first item published by a run that
\* still owes a propagation window a run of one of its children took already (tk).
GlitchAt(n, e) == ~CutOff /\ \E q \in Parents[n] \ ghost : OwesTo(q, n, e)
Stale(n, es) == \E c \in Children(n) \ ghost : \E k \in 1..Slots : loc[<<"T", c, k>>].tk \cap es # {}

T_Pick(p) ==
    /\ pc[p] = "idle" /\ spawned[loc[p].n] /\ ~down
    /\ spawned' = [spawned EXCEPT ![loc[p].n] = FALSE]
    /\ pc' = [pc EXCEPT ![p] = "t_start"]
    /\ UNCHANGED <<timeV, nodeV, epV, workV, suppIn, undelivered, hookFree, anomaly, glitch, uw, lifeV, newV, loc>>

\* start_run: a node its creator may still replace or keep waits, registered with the creator; a whole
\* node waits while a propagation window that reached it is not ready. Otherwise it takes over the handover and its
\* ready entries: a ghost or a block a write stopped closes them, a node its parents fail fails and
\* closes them, any other starts; its creator's keyed nodes wait for the run to reclaim them. Either
\* way it wakes the nodes it gated.
T_Start(p) ==
    /\ pc[p] = "t_start"
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E n \in {loc[p].n} : \E s \in {NS(n)} :
       LET cr == Creator(n) IN
       \E st \in {IF s.run.on \/ cr = 0 \/ cr \in ghost THEN "free"
                   ELSE IF n \in ghost \/ ~DecidesFor(cr, n) THEN "kept" ELSE "gated"},
          take \in {{e \in DOMAIN s.ent : s.ent[e].rn /\ Ready(s.ent[e].w)}} :
       LET Rec(e) == IF e \in DOMAIN s.inh /\ e \in take
                     THEN [tok |-> s.inh[e].tok + 1, rel |-> FALSE, wr |-> s.inh[e].wr \cup s.ent[e].wr,
                           ca |-> Max(s.inh[e].ca, EntCa(n, s.ent[e])), fm |-> s.inh[e].fm \/ s.ent[e].fm]
                     ELSE IF e \in take
                     THEN [tok |-> 1, rel |-> FALSE, wr |-> s.ent[e].wr, ca |-> EntCa(n, s.ent[e]), fm |-> s.ent[e].fm]
                     ELSE s.inh[e]
       IN \E served \in {[e \in DOMAIN s.inh \cup take |-> Rec(e)]} :
       LET try == ~s.run.on /\ ~WholeWait(n, s) /\ st # "gated" /\ DOMAIN served # {}
           stop == n \in ghost \/ n \in killed
           fails == try /\ ~stop /\ GivesWay(n)
           go == try /\ ~stop /\ ~fails
           wake == gated[n] # {}
       IN /\ queued' = [queued EXCEPT ![n] = FALSE]
          /\ gated' = [x \in Node |-> IF x = n THEN {} ELSE IF x = cr /\ st = "gated" THEN gated[x] \cup {n} ELSE gated[x]]
          /\ rs' = [rs EXCEPT ![p] = @ \cup gated[n]]
          /\ IF go
             THEN /\ ent' = [ent EXCEPT ![n] = [e \in DOMAIN s.ent \ take |-> s.ent[e]]]
                  /\ inh' = [inh EXCEPT ![n] = EmptyF]
                  /\ run' = [run EXCEPT ![n] = [on |-> TRUE, sv |-> served, restart |-> FALSE,
                                                replaced |-> DOMAIN s.inh # {}, cx |-> FALSE, fp |-> TRUE, late |-> {},
                                                sup |-> WrittenBy(suppIn[n], n)]]
                  /\ suppIn' = [suppIn EXCEPT ![n] = {}]
                  /\ ranAt' = [ranAt EXCEPT ![n] = clock]
                  /\ failed' = [failed EXCEPT ![n] = FALSE]
                  /\ passing' = IF FlickerSuppression THEN passing \cup {n} ELSE passing
                  /\ byPar' = [byPar EXCEPT ![n] = FALSE]
                  /\ prevented' = [prevented EXCEPT ![n] = FALSE]
                  /\ wdef' = [wdef EXCEPT ![n] = 0]
                  /\ glitch' = (glitch \/ \E e \in take : GlitchAt(n, e))
                  /\ broken' = broken
                        \cup (IF n \in Whole /\ s.wd < WholeBound /\ \E e \in DOMAIN s.ent \ take : ~Ready(s.ent[e].w)
                              THEN {"whole"} ELSE {})
                        \cup (IF cr # 0 /\ cr \notin ghost /\ DecidesFor(cr, n) THEN {"creator"} ELSE {})
                        \cup (IF n \in unseeded THEN {"seed"} ELSE {})
                        \cup (IF n \in SubNodeReaders /\ ~Justified(n) THEN {"subnodes"} ELSE {})
                  /\ started' = IF n \in Creations THEN started \cup {n} ELSE started
                  /\ undecided' = undecided \cup {k \in KeyedOf(n) : k \in made}
                  /\ refreshDue' = refreshDue \ {n}
                  /\ spent' = IF n \in Blocks THEN spent \cup {n} ELSE spent
                  /\ loc' = [loc EXCEPT ![p].first = TRUE, ![p].polls = 0, ![p].live = TRUE,
                                        ![p].blk = n \in Blocks /\ n \notin spent, ![p].part = {},
                                        ![p].tk = IF CutOff THEN @ \cup DOMAIN served ELSE @,
                                        ![p].tko = n \in Emitters /\ DOMAIN s.inh # {}]
                  /\ pc' = [pc EXCEPT ![p] = IF wake THEN "t_sdrain" ELSE "t_poll"]
                  /\ UNCHANGED <<rl, cl, stabilized>>
             ELSE IF try
             THEN /\ ent' = [ent EXCEPT ![n] = [e \in DOMAIN s.ent \ take |-> s.ent[e]]]
                  /\ inh' = [inh EXCEPT ![n] = EmptyF]
                  /\ UNCHANGED <<failed, passing>>
                  /\ byPar' = IF fails THEN [byPar EXCEPT ![n] = TRUE] ELSE byPar
                  /\ prevented' = IF fails /\ (s.inh # EmptyF \/ \E e \in take : Outlasts(s.ent[e]))
                                    THEN [prevented EXCEPT ![n] = TRUE] ELSE prevented
                  /\ LET w == CloseServed(n, served, WK(p)) IN rl' = [rl EXCEPT ![p] = w.rl] /\ cl' = [cl EXCEPT ![p] = w.cl]
                  /\ stabilized' = StabilizedNow(n, fails \/ ShowsFailed(n), n \in passing)
                  /\ pc' = [pc EXCEPT ![p] = "t_fdrain"]
                  /\ suppIn' = IF fails THEN [suppIn EXCEPT ![n] = {}] ELSE suppIn
                  /\ UNCHANGED <<run, ranAt, wdef, glitch, uw, broken, started, undecided, refreshDue, spent, loc>>
             ELSE /\ pc' = [pc EXCEPT ![p] = IF wake THEN "t_fdrain" ELSE "idle"]
                  /\ UNCHANGED <<ent, inh, run, suppIn, ranAt, failed, byPar, prevented, wdef, glitch, uw, broken, rl, cl, loc, stabilized, passing>>
                  /\ UNCHANGED <<started, undecided, refreshDue, spent>>
    /\ UNCHANGED <<clock, version, relAt, readAt, stampV, epV, fr, plan, sp, hk, cd, sd, ev, spawned, undelivered, hookFree, anomaly, uw>>
    /\ UNCHANGED <<ghost, retired, reflowAt, dueAt, made, unseeded, linkAt, killed, down, shut, dwait>>

\* One poll of the body: it may write or reflow its targets and publish a changed value: the one it returns as it ends,
\* or for a feed the emit it made before it suspends, and for an emitter either, as a body emits its node's own value
\* and returns one more (spec 3.6, 3.7 rule 2). It is discarded if the run was superseded by then, or its block
\* stopped by a write (run/emit.rs, run/future.rs publish); a poll that publishes none is a filter's. An emit is a
\* write, committed when made: a poll emits once here, in its one step, and under TwoEmits may emit before it, in a
\* step of its own (T_Emit). A poll that emitted ends a replacement run's protection once it has released (T_Mark).
\* A body may panic instead of ending. A node without children never changes: nothing could observe it, so the model
\* saves those states; nor does a node outside Changing. A block's later run finds its body taken and ends at once.
\* A first poll creates the creator's nodes not made yet, linking each to its parents, and reclaims its
\* keyed nodes, whose captures may have changed: such a node is refreshed, rerunning unless a run of its
\* is owed already, and resumed (expand/create.rs refresh, expand/keyed.rs decided). A write to a block
\* stops it.
Outs(n, polls) ==
    (IF n \in Async /\ polls + 1 < MaxPolls THEN {"end", "susp"} ELSE {"end"})
    \cup (IF n \in Panics THEN {"panic"} ELSE {})
OwesRun(k) == ~run[k].on /\ \E e \in DOMAIN ent[k] : ent[k][e].rn /\ Ready(ent[k][e].w)
Resumes(k) == /\ inh[k] # EmptyF \/ \E e \in DOMAIN ent[k] : ent[k][e].rn /\ Ready(ent[k][e].w)
              /\ ~run[k].on /\ ~queued[k] /\ k \notin ghost
\* The first emit of a run's first poll, of a node in TwoEmits: it commits and is stamped, so a run of a child may
\* start on it, and one superseded already is refused. T_Poll then emits again or not, and the poll's release
\* carries the newer. A later poll emits once: its emits would go out alike, through child windows.
T_Emit(p) ==
    /\ pc[p] = "t_poll" /\ loc[p].n \in TwoEmits /\ loc[p].first /\ loc[p].e1 = 0
    /\ clock < MaxClock
    /\ \E n \in {loc[p].n}, t \in {clock + 1} : \E r \in {run[n]} :
       /\ r.on /\ ~r.cx /\ n \notin ghost
       /\ clock' = t
       /\ version' = [version EXCEPT ![n] = t]
       /\ \E ch \in SubNodeChanges(n) : sver' = PverAfter({<<n, t, ch>>}) /\ schg' = PchgAfter({<<n, t, ch>>})
       /\ glitch' = (glitch \/ (CutOff /\ Stale(n, {e \in DOMAIN r.sv : ~r.sv[e].rel})))
       /\ passing' = passing \ {n}
       /\ loc' = [loc EXCEPT ![p].e1 = t]
    /\ UNCHANGED <<ranAt, relAt, readAt, ent, run, inh, queued, shownX, epV, workV, spawned, suppIn, undelivered, hookFree, anomaly, uw>>
    /\ UNCHANGED <<lifeV, newV, pc>>
\* The emits a poll of n under TwoEmits released or handed over in a propagation window, logged there for EmitsReachReaders.
EmitLog(p, own2) ==
    IF loc[p].n \in TwoEmits THEN {<<0, loc[p].n, t, 0>> : t \in {loc[p].e1, own2} \ {0}} ELSE {}
T_Poll(p) ==
    /\ pc[p] = "t_poll"
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E n \in {loc[p].n} : \E r \in {run[n]} :
       LET here == loc[p].polls = 0 /\ r.on /\ n \notin ghost
           idle == n \in Blocks /\ ~loc[p].blk
       IN
       \E newN \in {IF here THEN {k \in MadeBy(n) : k \notin made} ELSE {}},
          re \in {IF here THEN {k \in KeyedOf(n) : k \in made} ELSE {}} :
       \E chg \in BOOLEAN, em \in (IF n \in Emitters THEN BOOLEAN ELSE {FALSE}),
          wr \in SUBSET ((Targets[n] \cap made) \ (r.sup \cup ghost)), out \in Outs(n, loc[p].polls),
          chd \in SUBSET re, pch \in SubNodeChanges(n) :
         LET pub == chg /\ r.on /\ ~r.cx /\ n \notin ghost
             \* With Landing, the item lands here and T_Stamp stamps it.
             lands == Landing /\ pub
             k == Cardinality(wr) + (IF pub THEN 1 ELSE 0)
             St(t) == clock + Cardinality({u \in wr : u <= t})
         IN \E mine \in {IF pub /\ ~lands THEN clock + k ELSE 0}, res \in {{x \in re : Resumes(x)}} :
            /\ chg => /\ out \in IF n \in Emitters THEN {"susp", "end"} ELSE IF n \in Feeds THEN {"susp"} ELSE {"end"}
                      /\ Children(n) # {} /\ n \in Changing
            \* An emitter's poll may emit values equal to its outputs', publishing nothing (spec 3.7 rule 3).
            /\ em => out = "susp"
            /\ chg /\ n \in Emitters /\ out = "susp" => em
            /\ idle => ~chg /\ wr = {} /\ out = "end"
            /\ k = 0 \/ clock + k <= MaxClock
            /\ clock' = clock + k - (IF lands THEN 1 ELSE 0)
            \* A node reflowing itself publishes after the reflow's stamp (Case W).
            /\ version' = [x \in Node |-> IF x = n /\ mine > 0 THEN mine ELSE IF x \in wr THEN St(x) ELSE version[x]]
            /\ readAt' = IF lands THEN Landed(n) ELSE readAt
            \* A landed item's sub-nodes are stamped with it, in T_Stamp.
            /\ LET cs == {<<t, St(t), SubNodesOf(t)>> : t \in wr} \cup (IF mine > 0 THEN {<<n, mine, pch>>} ELSE {})
               IN sver' = PverAfter(cs) /\ schg' = PchgAfter(cs)
            /\ mine = 0 => pch = CHOOSE x \in SubNodeChanges(n) : TRUE
            /\ undelivered' = undelivered \cup {<<t, St(t)>> : t \in wr}
                                \cup (IF mine > 0 /\ ~loc[p].first THEN {<<n, mine>>} ELSE {})
            \* Its own reflow does not rerun it (Case W): no reflowAt for n.
            /\ reflowAt' = [x \in Node |-> IF x \in wr /\ x \in Derived \ Blocks /\ x # n THEN St(x) ELSE reflowAt[x]]
            \* No body writes a feed (Targets).
            /\ killed' = killed \cup (wr \cap Blocks)
            /\ run' = [x \in Node |-> IF x \in wr /\ x \in Blocks /\ run[x].on THEN [run[x] EXCEPT !.cx = TRUE] ELSE run[x]]
            \* Items from a superseded run are discarded (3.6), and the emits in them (3.7 rule 2).
            /\ broken' = IF pub /\ (r.restart \/ n \in killed) THEN broken \cup {"superseded"} ELSE broken
            \* An item, an emit of an equal value too, ends the node's Pending (spec 3.4).
            /\ passing' = passing \ ((wr \cap Blocks) \cup (IF pub \/ (em /\ r.on /\ ~r.cx /\ n \notin ghost) THEN {n} ELSE {}))
            /\ made' = made \cup newN
            /\ unseeded' = unseeded \cup newN
            /\ linkAt' = [x \in Node |-> IF x \in newN THEN clock ELSE linkAt[x]]
            /\ LinkAll(newN, p)
            /\ glitch' = (glitch \/ (CutOff /\ pub /\ loc[p].first /\ Stale(n, {e \in DOMAIN r.sv : ~r.sv[e].rel})))
            /\ undecided' = undecided \ re
            /\ refreshDue' = refreshDue \cup chd
            /\ queued' = [x \in Node |-> queued[x] \/ x \in res]
            /\ spawned' = [x \in Node |-> spawned[x] \/ x \in res]
            /\ loc' = [loc EXCEPT ![p].ws = {<<t, St(t)>> : t \in wr}, ![p].own = IF mine > 0 THEN mine ELSE loc[p].e1,
                                  ![p].lp = lands, ![p].out = out, ![p].polls = @ + 1, ![p].em = em,
                                  ![p].part = @ \cup PartRead(n),
                                  ![p].cs = {<<x, "first">> : x \in newN} \cup {<<x, "refresh">> : x \in {y \in chd : ~OwesRun(y)}}]
            \* Waves under way at the new nodes' parents' roots are framed again, in the poll (reframe).
            /\ pc' = [pc EXCEPT ![p] = IF Reframed(newN) # {} THEN "t_lframe"
                                       ELSE IF out = "panic" THEN "t_fail" ELSE "t_snap"]
    /\ UNCHANGED <<ranAt, relAt, inh, shownX, epOn, epPar, settled, wlog, hooks, nextE>>
    /\ UNCHANGED <<rl, sp, hk, cl, sd, ev, rs>>
    /\ UNCHANGED <<suppIn, hookFree, anomaly, ghost, retired, dueAt, started, spent, down, shut, dwait>>

\* after_poll on a panic: only the current run fails its node. A run that fails after it released
\* its propagation windows has its children told, as with an item that changed nothing.
T_Fail(p) ==
    /\ pc[p] = "t_fail"
    /\ LET n == loc[p].n  cur == run[n].on /\ ~run[n].cx /\ n \notin ghost IN
       /\ failed' = IF cur THEN [failed EXCEPT ![n] = TRUE] ELSE failed
       /\ loc' = [loc EXCEPT ![p].fl = cur /\ ~loc[p].first]
    /\ pc' = [pc EXCEPT ![p] = "t_snap"]
    /\ passing' = IF failed' = failed THEN passing ELSE passing \ {loc[p].n}
    /\ UNCHANGED <<timeV, ent, run, inh, queued, wdef, byPar, prevented, gated, stabilized, epV, workV, miscV, lifeV, newV>>

\* With Landing, the item T_Poll landed takes its stamp (run/future.rs publish, graph/node.rs commit),
\* after any link frames of the poll, which do not read it.
T_Stamp(p) ==
    /\ pc[p] = "t_snap" /\ loc[p].lp
    /\ LET n == loc[p].n IN
       /\ clock' = clock + 1
       /\ version' = [version EXCEPT ![n] = clock + 1]
       /\ \E ch \in SubNodeChanges(n) : sver' = PverAfter({<<n, clock + 1, ch>>}) /\ schg' = PchgAfter({<<n, clock + 1, ch>>})
       /\ readAt' = Stamped(n)
       /\ undelivered' = IF loc[p].first THEN undelivered ELSE undelivered \cup {<<n, clock + 1>>}
       /\ loc' = [loc EXCEPT ![p].lp = FALSE, ![p].own = clock + 1]
    /\ UNCHANGED <<ranAt, relAt, nodeV, epV, workV, spawned, suppIn, hookFree, anomaly, glitch, uw, lifeV, newV, pc>>

\* With OneEnd, end_first_poll (protocol/lifecycle.rs) takes a first poll that ended with nothing to
\* deliver, by the run in flight, neither superseded nor cancelled, whose item need not reach propagation windows
\* released already; the engine always does, so T_Snap does not.
OneEndCase(p) ==
    LET n == loc[p].n  r == run[n] IN
    /\ OneEnd /\ loc[p].first /\ loc[p].out = "end" /\ loc[p].ws = {} /\ loc[p].cs = {}
    /\ r.on /\ ~r.restart /\ ~r.cx
    /\ ~(loc[p].own > 0 /\ \E e \in DOMAIN r.sv : r.sv[e].rel)

\* end_first_poll: in one section, what T_Snap, T_Rec (nothing to deliver), T_Mark (the first poll
\* releases or folds its records and closes its tokens) and T_Fin (no successor) do, in that order;
\* the drain then carries out the mark's releases with the end's spawns and resumes.
T_End(p) ==
    /\ pc[p] = "t_snap" /\ ~loc[p].lp /\ OneEndCase(p)
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E n \in {loc[p].n} : \E s \in {NS(n)} :
       LET sv == s.run.sv  it == loc[p].own
           Mk(e) == ~sv[e].rel
       IN \E sv2 \in {[e \in DOMAIN sv |-> [sv[e] EXCEPT !.rel = TRUE, !.ca = IF Mk(e) THEN Max(@, it) ELSE @, !.tok = 0]]} :
       LET toEnt == {e \in DOMAIN sv : Mk(e) /\ e \in DOMAIN s.ent}
           toRel == {e \in DOMAIN sv : Mk(e) /\ e \notin DOMAIN s.ent}
       IN \E ent2 \in {[e \in DOMAIN s.ent |->
                      IF e \in toEnt THEN [s.ent[e] EXCEPT !.ca = Max(@, sv2[e].ca), !.wr = @ \cup sv[e].wr, !.fm = @ \/ sv[e].fm]
                      ELSE s.ent[e]]} :
       LET follow == /\ ~WholeWait(n, [s EXCEPT !.ent = ent2]) /\ n \notin ghost
                     /\ \E e \in DOMAIN ent2 : ent2[e].rn /\ Ready(ent2[e].w)
       IN /\ ent' = [ent EXCEPT ![n] = ent2]
          /\ run' = [run EXCEPT ![n] = NoRun]
          /\ relAt' = [relAt EXCEPT ![n] = ranAt[n]]
          /\ gated' = [gated EXCEPT ![n] = {}]
          /\ queued' = [queued EXCEPT ![n] = s.q \/ follow]
          /\ stabilized' = StabilizedNow(n, Shows(s), FALSE)
          /\ passing' = passing \ {n}
          /\ loc' = [loc EXCEPT ![p].snap = {<<e, sv[e].wr>> : e \in DOMAIN sv},
                                ![p].rel = {<<e, sv[e].wr>> : e \in {x \in DOMAIN sv : sv[x].rel}},
                                ![p].cx = FALSE, ![p].done = FALSE, ![p].live = FALSE, ![p].e1 = 0]
          /\ wlog' = [e \in PropagationWindow |-> IF e \in DOMAIN sv THEN wlog[e] \cup EmitLog(p, it) ELSE wlog[e]]
          /\ \E w \in {[WK(p) EXCEPT !.rl = @ \cup (UNION {RelSince(n, e, sv2[e].ca, sv[e].wr, sv[e].fm, Since(p, sv[e].ca, it)) : e \in toRel}),
                                     !.cl = [e \in PropagationWindow |-> @[e] + (IF e \in DOMAIN sv THEN sv[e].tok ELSE 0)],
                                     !.rs = @ \cup s.gt,
                                     !.sp = IF follow /\ ~s.q THEN @ \cup {n} ELSE @]} :
                /\ rl' = [rl EXCEPT ![p] = w.rl] /\ cl' = [cl EXCEPT ![p] = w.cl] /\ rs' = [rs EXCEPT ![p] = w.rs]
                /\ EndDrain(p, "t_fdrain", w, scope, own, loc'[p])
    /\ UNCHANGED <<clock, version, ranAt, readAt, stampV, inh, wdef, failed, byPar, prevented, epOn, epPar, own, sub, settled, nextE>>
    /\ UNCHANGED <<fr, plan, cd, sd, ev, suppIn, undelivered, hookFree, glitch, uw, lifeV, newV>>

\* after_poll's snapshot of the run under its node's lock. A run disposal tore down has nothing to
\* deliver into: its writes go out as a batch of their own, which the model leaves to bodies without targets.
T_Snap(p) ==
    /\ pc[p] = "t_snap" /\ ~loc[p].lp /\ ~OneEndCase(p)
    /\ LET n == loc[p].n  r == run[n] IN
       IF r.on
       THEN /\ loc' = [loc EXCEPT ![p].snap = {<<e, r.sv[e].wr>> : e \in DOMAIN r.sv},
                                  ![p].rel = {<<e, r.sv[e].wr>> : e \in {x \in DOMAIN r.sv : r.sv[x].rel}},
                                  ![p].cx = r.restart \/ r.cx, ![p].done = FALSE]
            \* A first poll with nothing to deliver goes past deliver_into at once (T_Rec, merged).
            /\ pc' = [pc EXCEPT ![p] = IF ~loc[p].first THEN "t_child"
                                      ELSE IF loc[p].ws = {} /\ loc[p].cs = {} THEN "t_mark" ELSE "t_rec"]
            /\ run' = [run EXCEPT ![n].fp = FALSE]
            /\ UNCHANGED anomaly
       ELSE /\ UNCHANGED run
            /\ anomaly' = IF n \in ghost /\ loc[p].ws = {} /\ loc[p].cs = {} THEN anomaly
                          ELSE anomaly \cup {"poll without a run"}
            /\ loc' = [loc EXCEPT ![p].live = FALSE]
            /\ pc' = [pc EXCEPT ![p] = Closing("t_end", cl[p], cd[p], loc'[p])]
    \* Stabilized either way: under the node's lock, or for a run torn down meanwhile.
    \* A Pending the poll leaves a run suspended with shows, and passes no longer (show_pending), unless the run was
    \* superseded or stopped meanwhile: its successor decides (spec 7.3 item 4).
    /\ \E r \in {run[loc[p].n]} :
          passing' = IF r.on /\ ~r.restart /\ ~r.cx /\ loc[p].out = "susp" THEN passing \ {loc[p].n} ELSE passing
    /\ stabilized' = StabilizedNow(loc[p].n, ShowsFailed(loc[p].n), loc[p].n \in passing')
    /\ UNCHANGED <<timeV, ent, inh, queued, wdef, failed, byPar, prevented, gated, epV, workV, spawned, suppIn, undelivered>>
    /\ UNCHANGED <<hookFree, glitch, uw, lifeV, newV>>

\* deliver_into for the first poll: writes, reflows, creations and refreshes go to the served propagation windows,
\* the writes and reflows routed with the writer added. With nothing to deliver, T_Snap goes past it.
T_Rec(p) ==
    /\ pc[p] = "t_rec" /\ (loc[p].ws # {} \/ loc[p].cs # {})
    /\ LET n == loc[p].n  ws == loc[p].ws  cs == loc[p].cs  snap == loc[p].snap IN
       \* With ParentFilter, the delivery stabilizes first (W_Deliver).
       \E TS \in SUBSET (IF snap = {} THEN {} ELSE StabilizedOf(Wrote(ws))), t \in {clock + 1} :
       \E TT \in [TS -> StabilizedSets] :
       \E ch \in {schg \cup StabilizedAt(TT, t)}, wt \in {Raised(ws, TS, t)} :
            /\ StabilizeAt(TT, t)
            /\ wlog' = [e \in PropagationWindow |-> IF \E y \in snap : y[1] = e THEN wlog[e] \cup {<<n, x[1]>> : x \in ws} ELSE wlog[e]]
            /\ fr' = [fr EXCEPT ![p] = DelivFrIn(wt, snap, ch) \cup SelfFr(ws, snap, n)]
            /\ sd' = [sd EXCEPT ![p] = DelivSd(Others(ws, n), snap, {n}) \cup DelivCr(cs, snap, {n})]
            /\ plan' = [plan EXCEPT ![p] = DelivPlan(wt, snap, {n}) \cup SelfPlan(ws, snap, n)]
            /\ ev' = [ev EXCEPT ![p] = DelivEv(Others(ws, n), snap) \cup DelivCrEv(cs, snap)]
            /\ undelivered' = undelivered \ ws
            /\ pc' = [pc EXCEPT ![p] = "t_frame"]
    /\ UNCHANGED <<version, ranAt, relAt, readAt, nodeV, epOn, epPar, own, sub, settled, hooks, scope, nextE>>
    /\ UNCHANGED <<rl, sp, hk, cl, cd, rs, spawned, suppIn, hookFree, anomaly, glitch, uw, lifeV, newV, loc>>

\* deliver_children: one child window per propagation window in `es` (<<window, writers>> pairs), carrying the writes
\* and reflows `ws`, the creations and refreshes `cs` and, with a stamp or a failure (st), the node's own
\* item; then the frame step `go`, or `none` if there is nothing to deliver.
ChildDelTo(p, es, ws, cs, stamp, st, go, none, ch) ==
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    LET n == loc[p].n IN
    \E S \in {SetToSeq(es)} :
    LET cnt == Len(S)
        New(x) == x >= nextE /\ x < nextE + cnt
        Of(x) == S[x - nextE + 1]
        kids == [i \in 1..cnt |-> nextE + i - 1]
        \* n's own reflow is released with its item, if any, which is newer: one frame and one release.
        item == stamp > 0 \/ st \/ SelfOf(ws, n) # {}
        ica == Max(stamp, SelfCa(ws, n))
        sw == IF SelfOf(ws, n) # {} THEN {n} ELSE {}
        wo == Others(ws, n)
    IN \E tg \in {{<<kids[i], S[i][2]>> : i \in 1..cnt}}, si \in {SubIncAll(sub, scope, [i \in 1..cnt |-> S[i][1]], epPar)} :
       IF (ws = {} /\ cs = {} /\ ~item) \/ cnt = 0
       THEN /\ pc' = [pc EXCEPT ![p] = none]
            /\ UNCHANGED <<epV, fr, plan, cd, sd, ev, anomaly>>
       ELSE IF nextE + cnt - 1 > MaxPropagationWindows
       THEN /\ anomaly' = anomaly \cup {"out of windows or cut-rerun slots"}
            /\ pc' = [pc EXCEPT ![p] = none]
            /\ UNCHANGED <<epV, fr, plan, cd, sd, ev>>
       ELSE /\ nextE' = nextE + cnt
            /\ epOn' = epOn \cup {x \in PropagationWindow : New(x)}
            /\ epPar' = [x \in PropagationWindow |-> IF New(x) THEN Of(x)[1] ELSE epPar[x]]
            /\ own' = [x \in PropagationWindow |-> IF New(x) THEN 1 ELSE own[x]]
            /\ sub' = [x \in PropagationWindow |-> IF New(x) THEN 1 ELSE si[1][x]]
            /\ scope' = si[2]
            /\ cd' = [cd EXCEPT ![p] = [x \in PropagationWindow |-> IF New(x) THEN @[x] + 1 ELSE @[x]]]
            /\ wlog' = [x \in PropagationWindow |-> IF New(x) THEN {<<n, y[1]>> : y \in ws} \cup EmitLog(p, stamp) ELSE wlog[x]]
            /\ fr' = [fr EXCEPT ![p] = DelivFrIn(ws, tg, ch)
                         \cup (IF item THEN {<<n, c, kids[i]>> : c \in Children(n), i \in 1..cnt} ELSE {})]
            /\ sd' = [sd EXCEPT ![p] = DelivSd(wo, tg, {n}) \cup DelivCr(cs, tg, {n})]
            /\ plan' = [plan EXCEPT ![p] = DelivPlan(ws, tg, {n})
                         \cup (IF item THEN {[f |-> n, e |-> kids[i], ca |-> ica, wr |-> S[i][2] \cup sw] : i \in 1..cnt} ELSE {})]
            /\ ev' = [ev EXCEPT ![p] = DelivEv(wo, tg) \cup DelivCrEv(cs, tg)]
            /\ pc' = [pc EXCEPT ![p] = go]
            /\ UNCHANGED <<settled, hooks, anomaly>>
ChildDel(p, es, ws, cs, stamp, st, ch) == ChildDelTo(p, es, ws, cs, stamp, st, "t_frame", "t_mark", ch)

\* A later poll's batch and item, delivered even if the run was superseded after it published.
T_Child(p) ==
    /\ pc[p] = "t_child"
    /\ undelivered' = undelivered \ (loc[p].ws \cup {<<loc[p].n, loc[p].own>>})
    \* With ParentFilter, the delivery stabilizes first (W_Deliver).
    /\ \E TS \in SUBSET (IF loc[p].snap = {} THEN {} ELSE StabilizedOf(Wrote(loc[p].ws))), t \in {clock + 1} :
       \E TT \in [TS -> StabilizedSets] :
       \E ch \in {schg \cup StabilizedAt(TT, t)} :
       /\ StabilizeAt(TT, t)
       /\ ChildDel(p, loc[p].snap, Raised(loc[p].ws, TS, t), loc[p].cs, loc[p].own, loc[p].fl, ch)
    /\ UNCHANGED <<version, ranAt, relAt, readAt, nodeV, rl, sp, hk, cl, rs, spawned, suppIn, hookFree, glitch, uw, lifeV, newV, loc>>

\* rerun_in_child_window (protocol/propagate.rs), with WaitingSettles: under its node's lock, the step that lets the input
\* L of n go (a sequence) opens an entry for each in a new child window of the one it settled, on the chain it came by and
\* with the change it brought, which a run started meanwhile absorbs, held until p has framed n's children and evaluates it.
LateEntries(n, L) ==
    [x \in nextE..(nextE + Len(L) - 1) |->
        LET l == L[x - nextE + 1] IN
        [NewEntry(NoWait, l.wr, l.fo) EXCEPT !.nw = l.nw, !.rf = l.rf, !.co = l.co, !.cut = n \in l.wr, !.hd = Children(n) # {}]]
WithLate(en, late) == [x \in DOMAIN en \cup DOMAIN late |-> IF x \in DOMAIN late THEN late[x] ELSE en[x]]
OpenLate(p, n, L) ==
    LET New(x) == x >= nextE /\ x < nextE + Len(L)
        es == nextE..(nextE + Len(L) - 1)
    IN \E si \in {SubIncAll(sub, scope, [i \in 1..Len(L) |-> L[i].e], epPar)} :
       /\ nextE' = nextE + Len(L)
       /\ epOn' = epOn \cup es
       /\ epPar' = [x \in PropagationWindow |-> IF New(x) THEN L[x - nextE + 1].e ELSE epPar[x]]
       \* The entry's token, and the guard, which p closes once its poll's work is done.
       /\ own' = [x \in PropagationWindow |-> IF New(x) THEN 2 ELSE own[x]]
       /\ sub' = [x \in PropagationWindow |-> IF New(x) THEN 2 ELSE si[1][x]]
       /\ scope' = si[2]
       /\ cd' = [cd EXCEPT ![p] = [x \in PropagationWindow |-> IF New(x) THEN @[x] + 1 ELSE @[x]]]
       /\ fr' = [fr EXCEPT ![p] = @ \cup {<<n, c, x>> : c \in Children(n), x \in es}]
       /\ ev' = [ev EXCEPT ![p] = @ \cup {<<n, x>> : x \in es}]
OutOfWindows(L) == nextE + Len(L) - 1 > MaxPropagationWindows

\* after_poll once the batch is delivered: a first item reaches the propagation windows released already through
\* child windows; a superseded run hands its item's stamp to the run replacing it; otherwise, under the node's
\* lock, the first poll releases the children (or hands the release to an entry that took it over), every poll
\* closes the run's tokens, and a suspending poll that emitted, changed values or not, then ends a replacement
\* run's protection, so input that waited for it supersedes it (protection_ends, spec 7.3 item 4, Case BS): with
\* WaitingSettles, input that settled meanwhile once p evaluates the entries it opens here. A suspending poll then settles
\* the entries that still wait for the run.
T_Mark(p) ==
    /\ pc[p] = "t_mark"
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E n \in {loc[p].n} : \E s \in {NS(n)} :
       LET sv == s.run.sv  it == loc[p].own  first == loc[p].first IN
       IF first /\ it > 0 /\ loc[p].rel # {} /\ ~loc[p].done
       THEN /\ ChildDel(p, loc[p].rel, {}, {}, it, FALSE, schg)
            /\ loc' = [loc EXCEPT ![p].done = TRUE]
            /\ UNCHANGED <<timeV, nodeV, rl, sp, hk, cl, rs, spawned, suppIn, undelivered, hookFree, glitch, uw, lifeV, newV>>
       ELSE IF loc[p].cx
       THEN /\ run' = [run EXCEPT ![n].sv = [e \in DOMAIN sv |->
                     IF first /\ it > 0 /\ ~sv[e].rel THEN [sv[e] EXCEPT !.ca = Max(@, it)] ELSE sv[e]]]
            /\ wlog' = [e \in PropagationWindow |-> IF first /\ e \in DOMAIN sv /\ ~sv[e].rel THEN wlog[e] \cup EmitLog(p, it) ELSE wlog[e]]
            /\ loc' = [loc EXCEPT ![p].e1 = 0]
            /\ pc' = [pc EXCEPT ![p] = "t_fin"]
            /\ UNCHANGED <<timeV, ent, inh, queued, nodeX, epOn, epPar, own, sub, settled, hooks, scope, nextE, workV, miscV, lifeV, newV>>
       ELSE LET Mk(e) == first /\ ~sv[e].rel
                emits == loc[p].out = "susp" /\ (it > 0 \/ loc[p].em)
                waiting == \E e \in DOMAIN s.ent : s.ent[e].rn /\ Ready(s.ent[e].w) /\ ~ReflowOnly(s.ent[e], n)
                ends == emits /\ s.run.on /\ s.run.replaced
            IN
            \E sv2 \in {[e \in DOMAIN sv |-> [sv[e] EXCEPT !.rel = @ \/ Mk(e), !.ca = IF Mk(e) THEN Max(@, it) ELSE @,
                                                          !.tok = 0]]} :
            LET toEnt == {e \in DOMAIN sv : Mk(e) /\ e \in DOMAIN s.ent}
                toRel == {e \in DOMAIN sv : Mk(e) /\ e \notin DOMAIN s.ent}
                s2 == [s EXCEPT !.ent = [e \in DOMAIN s.ent |->
                              IF e \in toEnt
                              THEN [s.ent[e] EXCEPT !.ca = Max(@, sv2[e].ca), !.wr = @ \cup sv[e].wr, !.fm = @ \/ sv[e].fm]
                              ELSE s.ent[e]],
                                \* What its parents have failed it with meanwhile left its window among the run's.
                                !.sk = IF first THEN StabilizeSk(n, Shows(s), s.ps, @) ELSE @,
                                !.run = [@ EXCEPT !.sv = sv2, !.replaced = @ /\ ~ends, !.restart = @ \/ (ends /\ waiting),
                                                  !.cx = @ \/ (ends /\ waiting),
                                                  !.late = IF ends THEN {x \in @ : ReflowOnly(x, n)} ELSE @]]
                w2 == [WK(p) EXCEPT !.rl = @ \cup (UNION {RelSince(n, e, sv2[e].ca, sv[e].wr, sv[e].fm, Since(p, sv[e].ca, it)) : e \in toRel}),
                                    !.cl = [e \in PropagationWindow |-> @[e] + (IF e \in DOMAIN sv THEN sv[e].tok ELSE 0)]]
            IN
            \E L \in {IF ends THEN SetToSeq({x \in s.run.late : ~ReflowOnly(x, n)}) ELSE <<>>},
               r \in {IF WaitingSettles /\ loc[p].out = "susp" THEN SettleWaited(n, SetToSeq(DOMAIN s2.ent), s2, w2) ELSE <<s2, w2>>} :
               /\ wlog' = [e \in PropagationWindow |-> IF e \in DOMAIN sv /\ Mk(e) THEN wlog[e] \cup EmitLog(p, it) ELSE wlog[e]]
               /\ rl' = [rl EXCEPT ![p] = r[2].rl] /\ cl' = [cl EXCEPT ![p] = r[2].cl] /\ rs' = [rs EXCEPT ![p] = r[2].rs]
               /\ IF L = <<>> \/ OutOfWindows(L)
                  THEN /\ SetNS(n, r[1])
                       /\ loc' = [loc EXCEPT ![p].e1 = 0]
                       /\ UNCHANGED <<epOn, epPar, own, sub, nextE, fr, cd, ev>>
                       /\ IF L = <<>> THEN EndDrain(p, "t_mdrain", r[2], scope, own, loc[p])
                          ELSE /\ anomaly' = anomaly \cup {"out of windows or cut-rerun slots"}
                               /\ UNCHANGED <<hooks, spawned, hk, sp, pc, scope>>
                  ELSE /\ SetNS(n, [r[1] EXCEPT !.ent = WithLate(@, LateEntries(n, L))])
                       /\ loc' = [loc EXCEPT ![p].e1 = 0, ![p].hd = @ \cup {<<n, x>> : x \in {y \in DOMAIN LateEntries(n, L) : Children(n) # {}}}]
                       /\ OpenLate(p, n, L)
                       /\ sp' = [sp EXCEPT ![p] = r[2].sp] /\ hk' = [hk EXCEPT ![p] = r[2].hk]
                       /\ pc' = [pc EXCEPT ![p] = "t_mframe"]
                       /\ UNCHANGED <<hooks, spawned, anomaly>>
               /\ relAt' = IF first /\ s.run.on THEN [relAt EXCEPT ![n] = ranAt[n]] ELSE relAt
               /\ UNCHANGED <<clock, version, ranAt, readAt, stampV, settled>>
               /\ UNCHANGED <<plan, sd, undelivered, hookFree, glitch, uw, lifeV, newV>>

\* poll_run after after_poll: an ended or failed run finalizes; a suspended one finalizes if superseded
\* or torn down.
T_AfterMark(p) ==
    /\ pc[p] = "t_aftermark"
    /\ LET r == run[loc[p].n] IN
       pc' = [pc EXCEPT ![p] = IF loc[p].out \in {"end", "panic"} \/ r.cx \/ ~r.on THEN "t_fin" ELSE Closing("t_end", cl[p], cd[p], loc[p])]
    /\ UNCHANGED <<timeV, nodeV, epV, workV, miscV, lifeV, newV, loc>>

\* finalize: a superseded run hands its propagation windows over; otherwise it releases what it still owes, closes
\* its tokens, and starts a follow-up run for entries that waited for it. It wakes the nodes it gated.
\* A run disposal tore down finds nothing to finalize. At a shutdown nothing is handed over or followed up. `late` are
\* the entries it opens for input that settled while it waited (LateDue).
Fin(n, p, sh, late) ==
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    \E s \in {NS(n)} : LET r == s.run IN
    IF ~r.on
    THEN UNCHANGED <<nodeV, rl, cl, sp, rs>>
    ELSE /\ run' = [run EXCEPT ![n] = NoRun]
         /\ gated' = [gated EXCEPT ![n] = {}]
         /\ rs' = [rs EXCEPT ![p] = @ \cup s.gt]
         /\ IF r.restart /\ ~sh
            \* Input that settled while it waited goes with the windows: released, its writers kept, and on each window
            \* the run serves, as some may have come in it before a newer one took its place.
            THEN /\ inh' = [inh EXCEPT ![n] = [e \in DOMAIN r.sv \cup {x.e : x \in r.late} |->
                               LET wr == UNION {x.wr : x \in r.late} IN
                               IF e \in DOMAIN r.sv THEN [r.sv[e] EXCEPT !.wr = @ \cup wr]
                               ELSE [tok |-> 0, rel |-> TRUE, wr |-> wr, ca |-> 0, fm |-> TRUE]]]
                 /\ queued' = [queued EXCEPT ![n] = TRUE]
                 /\ sp' = [sp EXCEPT ![p] = IF s.q THEN @ ELSE @ \cup {n}]
                 /\ UNCHANGED <<ent, rl, cl, stabilized, passing>>
            ELSE LET unrel == {e \in DOMAIN r.sv : ~r.sv[e].rel} IN
                 \E ent2 \in {[e \in DOMAIN s.ent |->
                                IF e \in unrel
                                THEN [s.ent[e] EXCEPT !.ca = Max(@, r.sv[e].ca), !.wr = @ \cup r.sv[e].wr, !.fm = @ \/ r.sv[e].fm]
                                ELSE s.ent[e]]} :
                 LET follow == /\ ~sh /\ ~WholeWait(n, [s EXCEPT !.ent = ent2]) /\ n \notin ghost
                               /\ \E e \in DOMAIN ent2 : ent2[e].rn /\ Ready(ent2[e].w)
                 IN /\ ent' = [ent EXCEPT ![n] = WithLate(ent2, late)]
                    /\ rl' = [rl EXCEPT ![p] = @ \cup (UNION {RelToC(n, e, r.sv[e].ca, r.sv[e].wr, r.sv[e].fm) : e \in unrel \ DOMAIN s.ent})]
                    /\ cl' = [cl EXCEPT ![p] = [e \in PropagationWindow |-> @[e] + (IF e \in DOMAIN r.sv THEN r.sv[e].tok ELSE 0)]]
                    /\ queued' = [queued EXCEPT ![n] = s.q \/ follow]
                    /\ sp' = [sp EXCEPT ![p] = IF follow /\ ~s.q THEN @ \cup {n} ELSE @]
                    \* end_unsuperseded stabilizes; at a shutdown, the failure abandon records (T_Abandon).
                    /\ stabilized' = StabilizedNow(n, Shows(s) \/ sh, FALSE)
                    /\ passing' = passing \ {n}
                    /\ UNCHANGED inh
         /\ UNCHANGED <<wdef, failed, byPar, prevented>>
\* With WaitingSettles, the input that waited for n's run and is due as that ends with no successor.
LateDue(n) == IF run[n].on /\ ~run[n].restart /\ n \notin ghost THEN SetToSeq(run[n].late) ELSE <<>>
T_Fin(p) ==
    /\ pc[p] = "t_fin"
    /\ \E n \in {loc[p].n} : \E L \in {LateDue(n)} :
       IF L = <<>> \/ OutOfWindows(L)
       THEN /\ Fin(n, p, FALSE, EmptyF)
            /\ loc' = [loc EXCEPT ![p].live = FALSE]
            /\ pc' = [pc EXCEPT ![p] = "t_fdrain"]
            /\ anomaly' = IF L = <<>> THEN anomaly ELSE anomaly \cup {"out of windows or cut-rerun slots"}
            /\ UNCHANGED <<epV, fr, cd, ev>>
       ELSE /\ Fin(n, p, FALSE, LateEntries(n, L))
            /\ loc' = [loc EXCEPT ![p].live = FALSE,
                                  ![p].hd = @ \cup {<<n, x>> : x \in {y \in DOMAIN LateEntries(n, L) : Children(n) # {}}}]
            /\ OpenLate(p, n, L)
            /\ pc' = [pc EXCEPT ![p] = "t_fframe"]
            /\ UNCHANGED <<settled, wlog, hooks, anomaly>>
    /\ UNCHANGED <<timeV, plan, hk, sd, spawned, suppIn, undelivered, hookFree, glitch, uw, lifeV, newV>>

\* A suspended run is polled again: superseded or torn down, it finalizes instead.
T_Resume(p) ==
    /\ pc[p] = "t_susp" /\ ~down
    /\ LET r == run[loc[p].n] IN pc' = [pc EXCEPT ![p] = IF r.cx \/ ~r.on THEN "t_fin" ELSE "t_poll"]
    /\ loc' = [loc EXCEPT ![p].first = FALSE]
    /\ UNCHANGED <<timeV, nodeV, epV, workV, miscV, lifeV, newV>>

\* The runtime shut down: a suspended run's task is dropped, and its run finalizes without a successor,
\* noting the propagation windows it served.
T_Shut(p) ==
    /\ pc[p] = "t_susp" /\ down
    /\ Fin(loc[p].n, p, TRUE, EmptyF)
    /\ loc' = [loc EXCEPT ![p].live = FALSE,
                          ![p].snap = LET r == run[loc[p].n] IN
                                      IF r.on THEN {<<e, r.sv[e].wr>> : e \in DOMAIN r.sv} ELSE {}]
    /\ pc' = [pc EXCEPT ![p] = "t_shdrain"]
    /\ UNCHANGED <<timeV, epV, fr, plan, hk, cd, sd, ev, miscV, lifeV, newV>>

\* The runtime shut down: a task queued for a run is dropped unpolled.
T_Drop(p) ==
    /\ pc[p] = "idle" /\ spawned[loc[p].n] /\ down
    /\ spawned' = [spawned EXCEPT ![loc[p].n] = FALSE]
    /\ loc' = [loc EXCEPT ![p].snap = {}]
    /\ pc' = [pc EXCEPT ![p] = "t_shab"]
    /\ UNCHANGED <<timeV, nodeV, epV, workV, suppIn, undelivered, hookFree, anomaly, glitch, uw, lifeV, newV>>

\* abandon once its run has finalized: no run in flight, the node settles its runnable entries, closes
\* its handover, and fails with "runtime shut down"; the children of the propagation windows its run served are told
\* through child windows, as after a late panic.
T_Abandon(p) ==
    /\ pc[p] = "t_shab"
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ \E n \in {loc[p].n} : \E s \in {NS(n)} :
       IF s.run.on
       THEN /\ pc' = [pc EXCEPT ![p] = "t_shdrain2"]
            /\ UNCHANGED <<nodeV, suppIn, rl, sp, hk, cl, rs, shut, epV, fr, plan, cd, sd, ev, anomaly>>
       ELSE \E r1 \in {SettleAll(n, SetToSeq({e \in DOMAIN s.ent : s.ent[e].rn}), [s EXCEPT !.q = FALSE], WK(p))} :
            LET s1 == r1[1] IN
            \E w1 \in {CloseServed(n, s1.inh, r1[2])} :
               /\ SetNS(n, [s1 EXCEPT !.inh = EmptyF, !.fd = @ \/ n \notin ghost, !.ps = FALSE,
                                         !.sk = StabilizeSk(n, s1.fd \/ n \notin ghost, FALSE, @)])
               /\ SetWK(p, w1)
               /\ shut' = IF n \in ghost THEN shut ELSE shut \cup {n}
               /\ ChildDelTo(p, IF n \in ghost THEN {} ELSE loc[p].snap, {}, {}, 0, TRUE, "t_shframe", "t_shdrain2", schg)
    /\ UNCHANGED <<timeV, spawned, undelivered, hookFree, glitch, uw, lifeV, madeV, killed, spent, down, dwait, loc>>

-----------------------------------------------------------------------------
(* Cut reruns (protocol/propagate.rs rerun_cut), when their propagation window settles. *)

H_Supp(p) ==
    /\ pc[p] = "h_supp"
    /\ suppIn' = IF loc[p].n \in ghost THEN suppIn ELSE [suppIn EXCEPT ![loc[p].n] = @ \cup {loc[p].par}]
    /\ pc' = [pc EXCEPT ![p] = "h_seed"]
    /\ UNCHANGED <<timeV, nodeV, epV, workV, spawned, undelivered, hookFree, anomaly, glitch, uw, lifeV, newV, loc>>

\* seed as a forced rerun on the chain without the writer itself; a ghost is not rerun.
H_Seed(p) ==
    /\ pc[p] = "h_seed"
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ LET n == loc[p].n  e == loc[p].e  wr == loc[p].wr \ {n} IN
       \E s \in {NS(n)} :
       IF n \in ghost
       THEN UNCHANGED <<ent, own, sub, scope, fr, loc>>
       ELSE IF e \in DOMAIN s.ent
       THEN /\ ent' = [ent EXCEPT ![n][e].fo = TRUE, ![n][e].wr = @ \cup wr,
                                  ![n][e].co = ~Resilient /\ ~loc[p].ow /\ (s.ent[e].co \/ ~s.ent[e].fo)]
            /\ UNCHANGED <<own, sub, scope, fr, loc>>
       ELSE LET owes == RunOwes(s, e) \/ InhOwes(s, e)
                hold == ~owes /\ Children(n) # {}
            IN
            \E si \in {SubInc(sub, scope, e, epPar)} :
               /\ ent' = [ent EXCEPT ![n] = Put(@, e, [NewEntry(NoWait, wr, TRUE) EXCEPT !.hd = hold,
                                                      !.co = ~Resilient /\ ~loc[p].ow])]
               /\ own' = [own EXCEPT ![e] = @ + 1]
               /\ sub' = si[1] /\ scope' = si[2]
               /\ fr' = [fr EXCEPT ![p] = IF owes THEN {} ELSE {<<n, c, e>> : c \in Children(n)}]
               /\ loc' = IF hold THEN [loc EXCEPT ![p].hd = {<<n, e>>}] ELSE loc
    /\ pc' = [pc EXCEPT ![p] = "h_frame"]
    /\ UNCHANGED <<timeV, run, inh, queued, nodeX, epOn, epPar, settled, wlog, hooks, nextE>>
    /\ UNCHANGED <<plan, rl, sp, hk, cl, cd, sd, ev, rs, miscV, lifeV, newV>>

\* evaluate: lift the seed's hold, then decide every ready entry not yet runnable.
H_Eval(p) ==
    /\ pc[p] = "h_eval"
    \* Values bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
    /\ LET n == loc[p].n IN
       \E r \in {DecideAll(n, SetToSeq(DOMAIN ent[n]), Lifted(p, n), WK(p))} :
          SetNS(n, r[1]) /\ SetWK(p, r[2]) /\ loc' = Unheld(p, n)
    /\ pc' = [pc EXCEPT ![p] = "h_drain"]
    /\ UNCHANGED <<timeV, epV, fr, plan, cd, sd, ev, spawned, undelivered, hookFree, anomaly, glitch, uw, lifeV, newV>>

-----------------------------------------------------------------------------
(* Disposal (lifetime/dispose.rs): the node and every descendant with no   *)
(* live parent outside the freed branch become ghosts, each under its      *)
(* write lock, in NodeId order; each is then retired; the survivors with a *)
(* freed parent rerun, unattributed, in a root window of their own.         *)

D_Start(p) ==
    /\ pc[p] = "d_start"
    /\ LET r == loc[p].n
           fs == FreeWalk(Desc(r), {r})
           sv == {c \in Desc(r) \ fs : c \notin ghost /\ Parents[c] \cap fs # {}}
       IN IF r \in ghost
          THEN /\ pc' = [pc EXCEPT ![p] = "done"]
               /\ UNCHANGED loc
          ELSE /\ loc' = [loc EXCEPT ![p].todo = fs, ![p].dl = fs, ![p].rr = sv]
               /\ pc' = [pc EXCEPT ![p] = "d_mark"]
    /\ UNCHANGED <<timeV, nodeV, epV, workV, miscV, lifeV, newV>>

D_Mark(p) ==
    /\ pc[p] = "d_mark"
    /\ IF loc[p].todo = {}
       THEN /\ pc' = [pc EXCEPT ![p] = "d_retire"]
            /\ UNCHANGED <<ghost, loc>>
       ELSE LET x == Least(loc[p].todo) IN
            /\ ghost' = ghost \cup {x}
            /\ loc' = [loc EXCEPT ![p].todo = @ \ {x}]
            /\ UNCHANGED pc
    /\ UNCHANGED <<timeV, nodeV, epV, workV, miscV, retired, reflowAt, dueAt, broken, newV>>

D_Retire(p) ==
    /\ pc[p] = "d_retire"
    /\ IF loc[p].dl = {}
       THEN /\ pc' = [pc EXCEPT ![p] = "d_rerun"]
            /\ UNCHANGED <<nodeV, suppIn, rl, sp, hk, cl, rs, retired, loc>>
       \* Bound by \E over a singleton, not LET: TLC evaluates an action's LET at every use.
       ELSE LET x == Least(loc[p].dl) IN
            \E r \in {Retire(x, NS(x), WK(p))} :
               /\ SetNS(x, r[1]) /\ SetWK(p, r[2])
               /\ retired' = retired \cup {x}
               /\ loc' = [loc EXCEPT ![p].dl = @ \ {x}]
               /\ pc' = [pc EXCEPT ![p] = "d_rdrain"]
    /\ UNCHANGED <<timeV, epV, fr, plan, cd, sd, ev, spawned, undelivered, hookFree, anomaly, glitch, uw>>
    /\ UNCHANGED <<ghost, reflowAt, dueAt, broken, newV>>

\* record_reruns, delivered at once outside any run: each survivor is seeded as a forced rerun.
D_Rerun(p) ==
    /\ pc[p] = "d_rerun"
    /\ LET rr == {c \in loc[p].rr : c \notin ghost}  e == nextE IN
       IF rr = {}
       THEN /\ pc' = [pc EXCEPT ![p] = "done"]
            /\ UNCHANGED <<clock, dueAt, epOn, own, sub, scope, nextE, cd, sd, ev, anomaly>>
       ELSE IF e > MaxPropagationWindows
       THEN /\ anomaly' = anomaly \cup {"out of windows or cut-rerun slots"}
            /\ UNCHANGED <<clock, dueAt, epOn, own, sub, scope, nextE, cd, sd, ev, pc>>
       ELSE /\ clock' = clock + 1
            /\ dueAt' = [c \in Node |-> IF c \in rr THEN clock + 1 ELSE dueAt[c]]
            /\ nextE' = e + 1
            /\ epOn' = epOn \cup {e}
            /\ own' = [own EXCEPT ![e] = 1]
            /\ sub' = [sub EXCEPT ![e] = 1]
            /\ scope' = scope + 1
            /\ cd' = [cd EXCEPT ![p][e] = 1]
            /\ sd' = [sd EXCEPT ![p] = {[n |-> c, e |-> e, ca |-> 0, wr |-> {}, k |-> "rerun"] : c \in rr}]
            /\ ev' = [ev EXCEPT ![p] = {<<c, e>> : c \in rr}]
            /\ pc' = [pc EXCEPT ![p] = "d_frame"]
            /\ UNCHANGED anomaly
    /\ UNCHANGED <<version, ranAt, relAt, readAt, stampV, nodeV, epPar, settled, wlog, hooks, fr, plan, rl, sp, hk, cl, rs>>
    /\ UNCHANGED <<spawned, suppIn, undelivered, hookFree, glitch, uw, ghost, retired, reflowAt, broken, newV, loc>>

-----------------------------------------------------------------------------

ProcNext(p) ==
    \/ FrameStep(p) \/ SeedStep(p) \/ FrameEnd(p) \/ ReleaseStep(p) \/ ResumeStep(p) \/ DrainEnd(p)
    \/ CloseStep(p)
    \/ W_Write(p) \/ W_Stamp(p) \/ W_Deliver(p) \/ C_Link(p) \/ C_Deliver(p) \/ S_Down(p)
    \/ T_Pick(p) \/ T_Start(p) \/ T_Emit(p) \/ T_Poll(p) \/ T_Stamp(p) \/ T_Fail(p) \/ T_Snap(p) \/ T_End(p) \/ T_Rec(p) \/ T_Child(p) \/ T_Mark(p)
    \/ T_AfterMark(p) \/ T_Fin(p) \/ T_Resume(p) \/ T_Shut(p) \/ T_Drop(p) \/ T_Abandon(p)
    \/ H_Supp(p) \/ H_Seed(p) \/ H_Eval(p)
    \/ D_Start(p) \/ D_Mark(p) \/ D_Retire(p) \/ D_Rerun(p)

Init ==
    /\ clock = 0 /\ version = [n \in Node |-> 0] /\ ranAt = [n \in Node |-> 0] /\ relAt = [n \in Node |-> 0]
    /\ readAt = [n \in Node |-> 0]
    /\ ent = [n \in Node |-> EmptyF] /\ run = [n \in Node |-> NoRun] /\ inh = [n \in Node |-> EmptyF]
    /\ queued = [n \in Node |-> FALSE] /\ wdef = [n \in Node |-> 0] /\ failed = [n \in Node |-> FALSE]
    /\ byPar = [n \in Node |-> FALSE] /\ prevented = [n \in Node |-> FALSE] /\ gated = [n \in Node |-> {}]
    /\ spawned = [n \in Node |-> FALSE] /\ suppIn = [n \in Node |-> {}]
    /\ epOn = {} /\ epPar = [e \in PropagationWindow |-> 0] /\ own = Zero /\ sub = Zero
    /\ settled = [e \in PropagationWindow |-> FALSE] /\ wlog = [e \in PropagationWindow |-> {}] /\ hooks = [e \in PropagationWindow |-> {}]
    /\ scope = 0 /\ nextE = 1 /\ undelivered = {}
    /\ pc = [p \in Procs |-> CASE p[1] = "W" -> IF p[2] \in DeferJ THEN "f_wait" ELSE "w_apply"
                               [] p[1] = "T" -> "idle"
                               [] p[1] = "D" -> "d_start" [] p[1] = "C" -> "c_link"
                               [] p[1] = "S" -> "s_down" [] OTHER -> "free"]
    /\ fr = [p \in Procs |-> {}] /\ plan = [p \in Procs |-> {}] /\ rl = [p \in Procs |-> {}]
    /\ sp = [p \in Procs |-> {}] /\ hk = [p \in Procs |-> {}]
    /\ cl = [p \in Procs |-> Zero] /\ cd = [p \in Procs |-> Zero]
    /\ sd = [p \in Procs |-> {}] /\ ev = [p \in Procs |-> {}] /\ rs = [p \in Procs |-> {}]
    /\ loc = [p \in Procs |-> InitLoc(p)]
    /\ hookFree = 1..MaxHooks /\ anomaly = {} /\ glitch = FALSE /\ uw = {}
    /\ ghost = {} /\ retired = {} /\ reflowAt = [n \in Node |-> 0] /\ dueAt = [n \in Node |-> 0] /\ broken = {}
    /\ made = Node \ Creations /\ unseeded = {} /\ linkAt = [n \in Node |-> 0] /\ started = {}
    /\ undecided = {} /\ refreshDue = {} /\ killed = {} /\ spent = {} /\ down = FALSE /\ shut = {}
    /\ dwait = [j \in DeferJ |-> 0]
    /\ sver = [x \in AllStamps |-> 0] /\ schg = {}
    /\ stabilized = [n \in Node |-> "ready"] /\ passing = {}

\* SubNodeStamps::stabilize (graph/flicker.rs) at a release site of a node that stabilizes: when its
\* stabilized state or error changes, the stamps of what changed take a new stamp, which raises the
\* carry of the release under way. Any open obligation of the node may be that release, and a change may
\* be stabilized at any of them, a superset of the engine's (AnyNode::stabilize); the clock bounds them. Without
\* Apart both stamps change together; with it, either or both. Which a child reads is filtered as
\* sub-nodes are (MCSubNodes).
Stabilize(n) ==
    /\ clock < MaxClock
    /\ \E T \in StabilizedSets :
       LET t == clock + 1
           Raise(r) == [r EXCEPT !.ca = Max(@, t)]
       IN /\ clock' = t
           /\ sver' = [x \in AllStamps |-> IF x[1] = n /\ x[2] \in T THEN t ELSE sver[x]]
           /\ schg' = schg \cup {<<n, t, T>>}
           /\ \/ /\ run[n].on
                 /\ \E e \in DOMAIN run[n].sv : ~run[n].sv[e].rel /\ run' = [run EXCEPT ![n].sv[e] = Raise(@)]
                 /\ UNCHANGED <<ent, inh, plan>>
              \/ /\ \E e \in DOMAIN inh[n] : ~inh[n][e].rel /\ inh' = [inh EXCEPT ![n][e] = Raise(@)]
                 /\ UNCHANGED <<ent, run, plan>>
              \/ /\ \E e \in DOMAIN ent[n] : ent' = [ent EXCEPT ![n][e] = Raise(@)]
                 /\ UNCHANGED <<run, inh, plan>>
              \* With ParentFilter a source's write stabilizes at its delivery, before framing (W_Deliver).
              \/ /\ ~(ParentFilter /\ n \in Sources)
                 /\ \E p \in Procs : \E x \in plan[p] : x.f = n /\ plan' = [plan EXCEPT ![p] = (@ \ {x}) \cup {Raise(x)}]
                 /\ UNCHANGED <<ent, run, inh>>
    /\ UNCHANGED <<version, ranAt, relAt, readAt, queued, nodeX, epV, fr, rl, sp, hk, cl, cd, sd, ev, rs>>
    /\ UNCHANGED <<miscV, lifeV, newV, pc, loc>>

Next == (\E p \in Procs : ProcNext(p)) \/ (\E n \in Stabilizes : Stabilize(n))
Spec == Init /\ [][Next]_vars /\ \A p \in Procs : WF_vars(ProcNext(p))
\* The same steps without fairness: the models check Terminates through Progress and Acyclic under it.
Unfair == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Properties.                                                              *)

NoAnomaly == anomaly = {}

\* Every open token is held by exactly one entry, run, handover or pending close.
Tokens(e) ==
    Cardinality({n \in Node : e \in DOMAIN ent[n]})
    + SumSeq(NodeSeq, [n \in Node |-> IF run[n].on /\ e \in DOMAIN run[n].sv THEN run[n].sv[e].tok ELSE 0])
    + SumSeq(NodeSeq, [n \in Node |-> IF e \in DOMAIN inh[n] THEN inh[n][e].tok ELSE 0])
    + SumSeq(ProcSeq, [p \in Procs |-> cl[p][e] + cd[p][e]])
TokensConserved == \A e \in PropagationWindow : own[e] = Tokens(e)

\* sub is own plus the child windows with open work; the scope counts root windows with open work and
\* deferred functions whose writes are not delivered yet.
PendingDefers == {j \in DeferJ : dwait[j] # 0 /\ pc[DeferProc(j)] # "done"}
TreeCounts ==
    /\ \A e \in epOn : sub[e] = own[e] + Cardinality({c \in epOn : epPar[c] = e /\ sub[c] > 0})
    /\ scope = Cardinality({e \in epOn : epPar[e] = 0 /\ sub[e] > 0}) + Cardinality(PendingDefers)

\* A child waits only on a parent that still owes it a release, and never for more releases than
\* are under way or owed: an obligation still open releases once, each gathered release once.
NoStuckWait == \A c \in Node : \A e \in DOMAIN ent[c] : \A q \in Node : ent[c][e].w[q] > 0 => OwesTo(q, c, e)
Owed(q, c, e) ==
    SumSeq(ProcSeq, [p \in Procs |-> Cardinality({m \in rl[p] : m.f = q /\ m.t = c /\ m.e = e /\ m.cn})
                                  + (IF \E x \in plan[p] : x.f = q /\ x.e = e THEN 1 ELSE 0)])
    + (IF OwesPropagationWindow(q, e) THEN 1 ELSE 0)
\* Owed is never negative, so only a parent waited on needs it.
WaitsCounted == \A c \in Node : \A e \in DOMAIN ent[c] : \A q \in Node : ent[c][e].w[q] > 0 => ent[c][e].w[q] <= Owed(q, c, e)

\* An unreleased obligation holds a token, so its propagation window cannot settle before the release. A task is
\* queued until it starts, unless disposal or a shutdown gave its node up meanwhile.
ObligationsHeld ==
    \A n \in Node :
        /\ \A e \in DOMAIN run[n].sv : ~run[n].sv[e].rel => run[n].sv[e].tok >= 1
        /\ \A e \in DOMAIN inh[n] : ~inh[n][e].rel => inh[n][e].tok >= 1
        /\ run[n].on => inh[n] = EmptyF
        /\ spawned[n] => queued[n] \/ n \in ghost \/ down

\* Nodes whose runs the checks below expect: linked, seeded, not disposed of, not given up at a shutdown.
Live == (made \ (unseeded \cup ghost \cup shut))

\* When the scope's count is zero (flush returns), every node's last run started after its parents'
\* last changes, except changes not yet delivered, ghosts and nodes their parents fail.
ScopeConsistent ==
    scope = 0 => \A c \in (Derived \cap Live) \ OwedLater : ~byPar[c] => \A q \in Parents[c] :
        SeenVer(c, q) <= ranAt[c] \/ <<q, SeenVer(c, q)>> \in undelivered

\* flush in a writer's scope returns once its root window has no open work in its subtree; by then
\* every node downstream of a node it wrote or reflowed, linked before the write, that the change
\* reached has released a run started after it (ChangesSeen). Cut writers rerun later by design, so
\* this holds without writes from bodies; a node its parents fail does not run.
AbsorbedReleased == NoBodyWrites /\ Resilient =>
    \A e \in epOn : epPar[e] = 0 /\ sub[e] = 0 =>
        \A y \in wlog[e] : Len(y) = 3 => ChangesSeen(e, y, (Derived \cap made) \ (ghost \cup shut \cup OwedLater))

\* Without writes from bodies, no glitch: by obligations without CutOff, by values under it (GlitchAt,
\* Stale); a ghost's value no longer changes, and disposal reruns its survivors.
NoGlitch == NoBodyWrites => ~glitch

\* A whole node's run, started below the bound, leaves no entry of it waiting behind.
WholeTogether == "whole" \notin broken

\* A created node's run never starts while its creator may still replace or keep it.
CreatorFirst == "creator" \notin broken

\* A run failed, or a disposal made ghosts, and has not yet opened the propagation windows that tell the children;
\* with FlickerSuppression, also a run a shutdown dropped, stabilized failed as it ended (Fin) until abandon
\* opens them.
FailUndelivered ==
    \E p \in Procs :
        \/ p[1] = "T" /\ loc[p].out = "panic" /\ pc[p] \in {"t_fail", "t_snap", "t_child", "t_lframe", "t_ldrain", "t_lclose"}
        \/ p[1] = "D" /\ pc[p] \in {"d_mark", "d_retire", "d_rdrain", "d_rclose", "d_rerun"}
        \/ FlickerSuppression /\ p[1] = "T" /\ pc[p] \in {"t_shdrain", "t_shab"}

\* When the scope's count is zero, a node is failed through its parents exactly when its resilience
\* gives way to their failures, except while a failure is not yet delivered.
ResilienceConsistent ==
    scope = 0 /\ ~FailUndelivered => \A c \in Derived \cap (made \ (unseeded \cup ghost)) : byPar[c] <=> GivesWay(c)

\* When the scope's count is zero, every reflowed node has run since its last reflow.
ReflowRan == scope = 0 => \A n \in (Derived \cap Live) \ OwedLater : ~byPar[n] =>
    reflowAt[n] <= ranAt[n] \/ <<n, reflowAt[n]>> \in undelivered

\* A cut needs a write cycle (spec 7.4): every cut decided or queued names, on its chain, a writer whose
\* body writes or reflows a node other than itself, at or above the cut node; a reflow of a node from its
\* own body cuts nothing (Case W).
CutsNeedCycles == \A h \in (UNION {hk[p] : p \in Procs}) \cup (UNION {hooks[e] : e \in PropagationWindow}) :
    \E m \in h.wr : \E t \in Targets[m] \ {m} : h.n \in {t} \cup Desc(t)

\* A suspended run that emitted in its last poll, changed values or not, is protected no more, unless it is being
\* superseded already (spec 7.3 item 4, Case BS).
EmitEndsProtection == \A p \in Procs :
    p[1] = "T" /\ pc[p] = "t_susp" /\ loc[p].live /\ loc[p].out = "susp" /\ (loc[p].own > 0 \/ loc[p].em) =>
        LET r == run[loc[p].n] IN r.on /\ ~r.cx /\ ~r.restart => ~r.replaced

\* A run that took over another's propagation windows and emitted in its first poll has released every window it serves by that
\* poll's end, however much input waits, so input that never pauses starves no reader (spec 7.3 item 4, Case BS).
EmittedPollReleases == \A p \in Procs :
    p[1] = "T" /\ pc[p] \in {"t_susp", "t_fin"} /\ loc[p].live /\ loc[p].tko /\ (loc[p].own > 0 \/ loc[p].em) =>
        LET r == run[loc[p].n] IN r.on => \A e \in DOMAIN r.sv : r.sv[e].rel

\* Once a propagation window a poll under TwoEmits released its emits in has no open work in its subtree, every reader of a
\* sub-node one of them changed has released a run started after that emit (spec 7.2, 7.6).
EmitsReachReaders == \A e \in epOn : sub[e] = 0 => \A y \in wlog[e] : Len(y) = 4 =>
    \A c \in Children(y[2]) \ ghost : SeesChange(c, y[2], y[3]) => relAt[c] >= y[3]

\* A retired ghost never has an entry, a handover, a run or a queued run again.
GhostsRetired == \A n \in retired : ent[n] = EmptyF /\ inh[n] = EmptyF /\ ~run[n].on /\ ~queued[n]

\* When the scope's count is zero, every survivor of a disposal has run since.
SurvivorsRerun == scope = 0 => \A c \in Derived \cap Live : ~byPar[c] => dueAt[c] <= ranAt[c]

\* When the scope's count is zero, a node a run of which a parent's failure prevented, the stamps not asking for it
\* again, has run since, or is still failed through its parents.
PreventedRunsRerun == scope = 0 => \A c \in Derived \cap Live : ~byPar[c] => ~prevented[c]
\* A step that fails a node through its parents ends no run: the one in flight is superseded and cancelled by it no
\* more than before, and may still publish, release and suspend (spec 9.2).
FailuresEndNoRun == [][\A n \in Node \ ghost' : byPar'[n] /\ ~byPar[n] /\ run[n].on =>
                       run'[n].on /\ run'[n].restart = run[n].restart /\ run'[n].cx = run[n].cx]_vars
\* A node its parents fail no longer reruns only for what its last run lacks: a change it reads since that run started, a
\* run they prevented, or a failure of its own.
RecoversPrecisely == [][\A n \in Derived : byPar[n] /\ ~byPar'[n] /\ ranAt'[n] # ranAt[n] => Justified(n)]_vars
\* While a run is in flight it shows what it does by itself from then on, though it is to run again.
RecoversWhileItRuns == [][\A n \in Derived \ ghost : byPar[n] /\ ~GivesWay(n) /\ run[n].on /\ ~run[n].restart /\ run'[n].restart =>
                          ~byPar'[n]]_vars
\* It supersedes that run only for a change it has yet to read: a reflow alone waits for the run (spec 7.2). A run its
\* parents prevented is owed as well, so not for the models with cuts.
RecoveriesLetReflowsWait == [][\A n \in Derived \ ghost : byPar[n] /\ ~byPar'[n] /\ run[n].on /\ ~run[n].restart
                               /\ run'[n].restart => \E q \in Parents[n] : SeenVer(n, q) > ranAt[n]]_vars
\* And it isn't left with that failure: a panic of its own beneath theirs is run again as they recover.
OwnFailureRetried == [][\A n \in Derived \ ghost' : byPar[n] /\ ~byPar'[n] /\ failed[n] /\ ~run[n].on => ~failed'[n]]_vars

\* A created node never starts a run before its creation is delivered.
SeededFirst == "seed" \notin broken

\* A node reading only some sub-nodes of a parent never runs unless one it reads changed since its last
\* run started, or for a reason that is not a parent's change (Justified).
SubNodesPrecise == "subnodes" \notin broken
\* With ParentFilter, a write's release reaches only the children reading a sub-node it changed, or any child
\* for a delivery that stabilized a state or error (spec 7.6).
WritesReachReaders == ParentFilter => \A p \in Procs : \A m \in rl[p] :
    m.f \in Sources /\ m.ca > 0 => SeesChange(m.t, m.f, m.ca) \/ Stabilized(m.f, m.ca, schg)

\* When the scope's count is zero, every created node whose creation is delivered has run, unless its
\* parents fail it or it is a block a write stopped before it started.
FirstRuns == scope = 0 => \A n \in (Creations \cap Live) \ killed : ~byPar[n] => n \in started

\* When the scope's count is zero, every keyed node reclaimed with changed captures has run since.
RefreshRan == scope = 0 => \A n \in refreshDue \cap Live : byPar[n]

\* A block stopped by a write never publishes an item again: its run never starts after the write,
\* and a run under way is cancelled before it can publish.
BlocksStop == \A n \in killed : run[n].on => run[n].cx

\* Outputs (spec 3.7). A write to an output of a feed never stops its body and one to its own value always does
\* (rule 4): the block is stopped, and its run cancelled, by a write to its own value or its disposal alone.
OwnValueWritten(n) == \E i \in 1..Len(Batches) : \E x \in loc[<<"W", i>>].ws : x[1] = n /\ <<n, x[2], {OwnValue}>> \in schg
FeedsRun == \A n \in Feeds \ ghost : /\ n \in killed <=> OwnValueWritten(n)
                                     /\ run[n].on => (run[n].cx <=> OwnValueWritten(n))

\* An item from a superseded run, or of a block a write stopped, is never published (3.6), nor the emits in it (rule 2).
SupersededDiscarded == "superseded" \notin broken

\* A run's item changes its sub-nodes in one step (rule 2), so a run reads part of an item only if the item
\* was published while it ran; when the scope's count is zero, no node's last run did, unless the item
\* is still to be delivered (with Items, one slot per node).
ReadsWhole == scope = 0 => \A p \in Procs : p[1] = "T" /\ loc[p].n \in Live /\ ~run[loc[p].n].on /\ ~byPar[loc[p].n] =>
    \A x \in loc[p].part : x \in undelivered

\* A failed node fails every output, emitted or not, and a node disposed of under disposed: FAIL
\* every output with it (rule 5): once delivered, a reader under resilience: NONE of any of its sub-nodes
\* is failed through it.
OutputsFail == scope = 0 /\ ~FailUndelivered =>
    \A c \in FailAny \cap (made \ (unseeded \cup ghost)) : \A q \in Parents[c] :
        (\E x \in EffReads(c, q) : OutState(q, x) = "failed" \/ (OutState(q, x) = "ghost" /\ q \in GhostFails)) => byPar[c]

\* A deferred function runs once its propagation window has settled, after every child of a node its batch wrote has
\* released a run started after the write; the scope does not settle while one has not delivered.
DeferAfterChanges == "defer" \notin broken
DefersRan == scope = 0 => PendingDefers = {} /\ \A j \in DeferJ : dwait[j] # 0 => pc[DeferProc(j)] = "done"

\* With WaitingSettles, a run a node starts after another reflowed it carries that writer in the window of the reflow and
\* in every one that descends from it, however the reflow waited for the run before it: its writes are routed against the
\* whole chain (rule 6, spec 7.4). Read where one node reflows it, whose last reflow is delivered and seeded, and until
\* the node writes there itself: a reflow that comes back to it is then cut, and its cut rerun has a window of its own.
WritersKept ==
    WaitingSettles => \A m \in Derived \ ghost :
        /\ run[m].on /\ reflowAt[m] <= ranAt[m] /\ <<m, reflowAt[m]>> \notin undelivered
        /\ \A p \in Procs : \A x \in sd[p] : x.n # m
        => \A e \in DOMAIN run[m].sv : \A n \in Node \ {m} :
               (\E a \in Line(e) : <<n, m>> \in wlog[a]) /\ (\A a \in Line(e) : \A y \in wlog[a] : y[1] # m) =>
               \/ n \in run[m].sv[e].wr
               \/ e \in DOMAIN ent[m] /\ n \in ent[m][e].wr
               \/ \E x \in run[m].late : x.e = e /\ n \in x.wr

\* With WaitingSettles, `flush` never waits for an async result: once every task is idle or suspended, no window is open.
FlushNeverAwaits ==
    LET stands(p) == \/ pc[p] \in {"idle", "done", "free", "w_apply"}
                     \/ pc[p] = "t_susp" /\ run[loc[p].n].on /\ ~run[loc[p].n].cx
                     \/ pc[p] = "f_wait" /\ dwait[p[2]] = 0
    IN WaitingSettles /\ (\A p \in Procs : stands(p)) /\ (\A n \in Node : ~spawned[n]) => scope = Cardinality(PendingDefers)

\* `flush` waits for a poll that awaits nothing: while a run's first poll has yet to release, a window is open.
FlushWaitsForFirstPolls == scope = 0 => \A n \in Derived \ ghost : ~run[n].fp

Quiet ==
    /\ \A p \in Procs : pc[p] \in {"idle", "done", "free"}
    /\ \A n \in Node : ~run[n].on /\ ~queued[n] /\ ent[n] = EmptyF /\ inh[n] = EmptyF
Terminates == <>Quiet

\* With FlickerSuppression, once no work is left, every node's stabilized state, which its readers and
\* children see, is the state it holds: each change of it is followed by a stabilization before the node's
\* work ends (spec 3.4, 7.6).
\* No run's Pending is left passing then, which would hide it, but beneath a failure through the parents, which reruns
\* the node as they recover: every superseded run has a successor that decides.
StabilizedAtRest == FlickerSuppression /\ Quiet => passing \subseteq {n \in Node : byPar[n] /\ prevented[n]} /\ \A n \in Node : stabilized[n] = StateOf(n)
\* No step changes what a node stabilized while a run's Pending passes, nor as it stops passing but for a failure or
\* a run that nothing superseded, judged before the step: a superseded run's own steps show nothing (spec 7.3 item 4, 7.6).
PassingShowsNothing == [][\A n \in Node \ ghost' : stabilized'[n] # stabilized[n] =>
                          /\ n \in passing' => stabilized'[n] = "failed" /\ byPar'[n]
                          /\ n \in passing => \/ stabilized'[n] = "failed"
                                              \/ run[n].on /\ ~run[n].restart /\ ~run[n].cx]_vars
\* With FlickerSuppression, a node fails through its parents only on failures they stabilized, as their
\* readers see them (spec 9.2): every step that fails a node through its parents finds them stabilized failing.
CausesStabilized == [][\A c \in Derived : FlickerSuppression /\ byPar'[c] /\ ~byPar[c] =>
                    GivesWayTo(c, {q \in Parents[c] : stabilized[q] # "ready"})]_vars

\* Terminates without fairness. Every state is quiet or has a step a fair process must take, and no
\* behaviour changes the state forever (no cycle): a fair behaviour then ends, and ends quiet.
Progress == Quiet \/ \E p \in Procs : ENABLED <<ProcNext(p)>>_vars
Acyclic == <>[][UNCHANGED vars]_vars
=============================================================================
