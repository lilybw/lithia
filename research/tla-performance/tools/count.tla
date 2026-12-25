\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
\* Definitions probe.py appends to Scheduling.tla: counting registers and the movers' invariants.
FrameLocalX(p) == pc[p] \in FramePC /\ fr[p] = {} /\ sd[p] = {}
DrainLocalX(p) == pc[p] \in DrainPC /\ rl[p] = {} /\ rs[p] = {}
CloseLocalX(p) == pc[p] \in ClosePC /\ \A e \in PropagationWindow : Pending(p, e) = 0
BumpX(i, c) == IF c THEN TLCSet(i, TLCGet(i) + 1) ELSE TRUE
Count ==
    /\ BumpX(1, TRUE)
    /\ BumpX(2, \E p \in Procs : CloseLocalX(p))
    /\ BumpX(3, \E p \in Procs : FrameLocalX(p))
    /\ BumpX(4, \E p \in Procs : pc[p] = "t_start")
    /\ BumpX(5, \E p \in Procs : pc[p] = "t_aftermark")
    /\ BumpX(6, \E p \in Procs : DrainLocalX(p))
    /\ BumpX(7, \E p \in Procs : pc[p] = "t_rec" /\ loc[p].ws = {} /\ loc[p].cs = {})
    /\ BumpX(8, \E p \in Procs : FrameLocalX(p) \/ DrainLocalX(p) \/ (pc[p] = "t_rec" /\ loc[p].ws = {} /\ loc[p].cs = {}))
Init0 == Init /\ TLCSet(1, 0) /\ TLCSet(2, 0) /\ TLCSet(3, 0) /\ TLCSet(4, 0) /\ TLCSet(5, 0) /\ TLCSet(6, 0) /\ TLCSet(7, 0) /\ TLCSet(8, 0)
Post == PrintT(<<"all", TLCGet(1), "close", TLCGet(2), "frameend", TLCGet(3), "t_start", TLCGet(4),
                 "aftermark", TLCGet(5), "drainend", TLCGet(6), "t_rec empty", TLCGet(7), "frame|drain|rec", TLCGet(8)>>)
HooksHeld == \A p \in Procs : \A h \in hk[p] : cl[p][h.e] + cd[p][h.e] > 0
SpawnOnce == \A p \in Procs : \A n \in sp[p] : ~spawned[n] /\ \A q \in Procs \ {p} : n \notin sp[q]

QuietStays == [][Quiet => Quiet']_vars
