\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE Ample ----
EXTENDS Scheduling
\* A process whose next step reads and writes only its own state (or commutes with every other
\* process's step, as DrainEnd does) takes it before anyone else moves: an ample set of one step.
LocalReady(p) ==
    \/ pc[p] \in ClosePC /\ \A e \in Epoch : Pending(p, e) = 0
       /\ (pc[p] \in {"w_close", "h_close", "d_close"} => cd[p] = Zero)
    \/ pc[p] \in DrainPC /\ rl[p] = {} /\ rs[p] = {}
    \/ pc[p] = "t_rec" /\ loc[p].ws = {} /\ loc[p].cs = {}
    \/ ~Shutdown /\ p[1] = "T" /\ pc[p] = "idle" /\ spawned[loc[p].n] /\ ~down
    \/ Tells = {} /\ pc[p] \in FramePC /\ fr[p] = {} /\ sd[p] = {}
LocalStep(p) ==
    CASE pc[p] \in ClosePC -> CloseEnd(p)
      [] pc[p] \in DrainPC -> DrainEnd(p)
      [] pc[p] = "t_rec" -> T_Rec(p)
      [] pc[p] = "idle" -> T_Pick(p)
      [] OTHER -> FrameEnd(p)
NextR == IF \E p \in Procs : LocalReady(p) THEN LocalStep(CHOOSE p \in Procs : LocalReady(p)) ELSE Next
Progress == Quiet \/ \E p \in Procs : ENABLED ProcNext(p)
====
