\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE Counts ----
EXTENDS Scheduling, TLC
\* Registers 1..6 count distinct states (one worker) in which some process sits in a local step.
CloseLocal(p) == pc[p] \in ClosePC /\ \A e \in Epoch : Pending(p, e) = 0
               /\ (pc[p] \in {"w_close", "h_close", "d_close"} => cd[p] = Zero)
FrameLocal(p) == pc[p] \in FramePC /\ fr[p] = {} /\ sd[p] = {}
DrainLocal(p) == pc[p] \in DrainPC /\ rl[p] = {} /\ rs[p] = {}
Bump(i, c) == IF c THEN TLCSet(i, TLCGet(i) + 1) ELSE TRUE
Count ==
    /\ Bump(1, TRUE)
    /\ Bump(2, \E p \in Procs : CloseLocal(p))
    /\ Bump(3, \E p \in Procs : FrameLocal(p))
    /\ Bump(4, \E p \in Procs : pc[p] = "t_start")
    /\ Bump(5, \E p \in Procs : pc[p] = "t_aftermark")
    /\ Bump(6, \E p \in Procs : DrainLocal(p))
    /\ Bump(8, \E p \in Procs : pc[p] = "t_rec" /\ loc[p].ws = {} /\ loc[p].cs = {})
    /\ Bump(7, \E p \in Procs : CloseLocal(p) \/ FrameLocal(p) \/ pc[p] \in {"t_start", "t_aftermark"} \/ (pc[p] = "t_rec" /\ loc[p].ws = {} /\ loc[p].cs = {}))
Init0 == Init /\ TLCSet(1, 0) /\ TLCSet(2, 0) /\ TLCSet(3, 0) /\ TLCSet(4, 0) /\ TLCSet(5, 0) /\ TLCSet(6, 0) /\ TLCSet(7, 0) /\ TLCSet(8, 0)
Post == PrintT(<<"all", TLCGet(1), "close", TLCGet(2), "frameend", TLCGet(3), "t_start", TLCGet(4),
                 "aftermark", TLCGet(5), "drainend", TLCGet(6), "any local", TLCGet(7), "t_rec empty", TLCGet(8)>>)
\* The state without variables only the properties read.
BView == <<clock, version, ranAt, ent, run, inh, queued, nodeX, spawned, suppIn, epPar, own, sub, wlog, hooks,
           scope, nextE, workV, pc, [p \in Procs |-> [loc[p] EXCEPT !.tk = {}]], hookFree, uw, ghost, retired,
           made, unseeded, undecided, killed, spent, down, shut, dwait, pver>>
====
