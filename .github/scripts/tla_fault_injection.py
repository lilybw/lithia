#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Runs the fault-injection (FI) tests of the TLA+ specs: each undoes one rule of the fault tables of
docs/tla/README.md in a copy of docs/tla, and checks that TLC finds a violation on the row's model. The
working tree is never changed.

  tla_fault_injection.py [--check] [--list] [--minutes M] [--models MODEL... | --tier TIER --jobs N] [ID ...]

`--check` names each FI test whose text a spec no longer holds once, and exits 1 if there is one;
`--list` checks that every fault can be injected and prints it; `--models` checks each FI test against those
models instead of its own (an argument naming an FI test is an ID wherever it stands); `--tier` runs each
FI test on the models of counts.tsv's tiers until one catches it, its own model's rows first, N FI tests
at a time, and reports how many the tier catches; `--minutes` stops TLC after M. Exits 1 if an FI test
that should be caught is missed by its own model. The jar is TLA_TOOLS, else target/tla2tools.jar,
fetched if missing; TLC runs with one worker.

An FI test of a spec in `DISABLED` is left out of `--check` and the runs, unless its id is given, and
`--list` prints it without injecting its fault. A spec there that has no FI test is an error.

A1-A7 are the AsyncBlock table and E1-E103 the table of OutputLoads, LoadProgress, LoadCycle and FirstPolls (no E76, E77
or E85: the rules they undid are gone).

IDs follow the tables: S1-S22 the 2026-12-01 table of Scheduling (which supersedes the two before
it; no S9: the yield it undid is gone), S23-S31 the OneEnd and CutOff table, S32-S36 the absorbed-change table, S37-S45 the sub-node
tables, L1-L9 the three tables of Lifetimes, S46-S59 and L10-L20 the tables of rules for the models
none of those names (no S56: it duplicated S42), S60-S63 the outputs table, S64-S70 the ParentFilter
table, S71 the self-reflow table, S72 the seed-hold table, S73 the stamped-apart table, S74-S81 the
flicker-suppression table, L21-L22 the TrustStarts table, L23-L31 the counted-support table (no L24 or
L25: the fall's help they undid is gone), L32-L35 the cascade mark's, L36-L38 the run tasks', S82-S86 the
emitters table, S91-S92 the prevented-runs table (no S90: a parent's
failure stops no run any more), S93-S100 the waiting-input table and S101-S105 the table of a parent's failure as a state.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import Future, ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from tlc import HEAP, NAME, jar, read_counts, shallow  # noqa: E402  (tlc.py beside this script)

ROOT: Path = Path(__file__).resolve().parents[2]
TLA: Path = ROOT / "docs/tla"
VIOLATED: re.Pattern[str] = re.compile(
    r"^Error: (?:Invariant (\w+) is violated|Action property (\w+) is violated|Temporal property (\w+) was violated)", re.M
)
TEMPORAL: str = "temporal properties"
SPEC_ERROR: re.Pattern[str] = re.compile(r"\*\*\* Parse Error|Semantic errors:|\*\*\* Errors:|Lexical error", re.M)
STATES: re.Pattern[str] = re.compile(r"([\d,]+) distinct states found")


@dataclass(frozen=True)
class SpecFaultInjectionTest:
    id: str
    what: str
    file: str
    old: str
    new: str
    model: str
    fails: str
    # Further replacements a rule spread over several steps needs, applied in order after (old, new).
    more: tuple[tuple[str, str], ...] = ()
    caught: bool = True
    reason: str = ""


@dataclass(frozen=True)
class DisabledPart:
    """A spec being changed, by its file name, whose FI tests are left out, and why."""

    part: str
    reason: str


# Empty unless a spec is being changed (docs/VERIFICATION.md, Fault-injection testing).
DISABLED: list[DisabledPart] = [
    DisabledPart("Lifetimes.tla", "nodes are culled by their potential to change"),
]


def lines(*parts: str) -> str:
    """Joins `parts` with newlines: one replacement spanning several lines of a spec."""
    return "\n".join(parts)


# The seed's re-framing of an unframed wave (SeedStep), undone: the wave is taken and forgotten.
SEED_REFRAME: tuple[tuple[str, str], ...] = (
    (r"/\ plan' = [plan EXCEPT ![p] = @ \cup {[f |-> w.s, e |-> e, ca |-> w.ca, wr |-> {}] : w \in RS}]",
     r"/\ plan' = plan"),
    (r"LET again == UNION {{<<w.s, c, e>> : c \in Kids(w.s, w.ca)} : w \in RS} IN", r"LET again == {} IN"),
)

FAULT_INJECTION_TESTS: list[SpecFaultInjectionTest] = [
    # Scheduling: the 2026-12-01 table, every rule on the current models.
    SpecFaultInjectionTest(
        "S1", "Waits count each release a parent owes (finding 1)", "Scheduling.tla",
        "![c][e].w[a] = @ + 1, ![c][e].rn = FALSE]\n", "![c][e].w[a] = 1, ![c][e].rn = FALSE]\n",
        "MCSharedTarget", "NoStuckWait",
        more=((r"![c][e].w[a] = @ + 1, ![c][e].rn = FALSE, ![c][e].fm = TRUE]",
               r"![c][e].w[a] = 1, ![c][e].rn = FALSE, ![c][e].fm = TRUE]"),),
    ),
    SpecFaultInjectionTest(
        "S2", "A successor releases with its predecessor's stamp (finding 2)", "Scheduling.tla",
        r"IF first /\ it > 0 /\ ~sv[e].rel THEN [sv[e] EXCEPT !.ca = Max(@, it)] ELSE sv[e]]]", "sv[e]]]",
        "MCCutChain", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S3", "An absorbed change joins the run in flight (finding 4)", "Scheduling.tla",
        r"THEN IF en0.nw > 0 /\ Unreleased(sx)", r"THEN IF en0.nw > 0 /\ Unreleased(sx) /\ ~sx.run.on",
        "MCAbsorb", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S4", "A late failure tells the children", "Scheduling.tla",
        r"![p].fl = cur /\ ~loc[p].first]", r"![p].fl = FALSE]",
        "MCRecover", "ResilienceConsistent",
    ),
    SpecFaultInjectionTest(
        "S5", "An absorbed change joins a handover", "Scheduling.tla",
        r"THEN IF en0.nw > 0 /\ Unreleased(sx)", r"THEN IF en0.nw > 0 /\ Unreleased(sx) /\ sx.run.on",
        "MCWhole", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S6", "A walk skips a ghost parent", "Scheduling.tla",
        r"IF c \in ghost \/ a \in ghost", r"IF c \in ghost",
        "MCDispose", "NoStuckWait",
    ),
    SpecFaultInjectionTest(
        "S7", "Survivors rerun", "Scheduling.tla",
        r"LET rr == {c \in loc[p].rr : c \notin ghost}  e == nextE IN", r"LET rr == {}  e == nextE IN",
        "MCDispose", "ResilienceConsistent",
    ),
    SpecFaultInjectionTest(
        "S8", "A whole node's run waits while an entry of it does", "Scheduling.tla",
        r"try == ~s.run.on /\ ~WholeWait(n, s) /\ st", r"try == ~s.run.on /\ st",
        "MCWhole", "WholeTogether",
    ),
    SpecFaultInjectionTest(
        "S10", "A gated node does not start", "Scheduling.tla",
        r'/\ st # "gated" /\ DOMAIN served', r"/\ DOMAIN served",
        "MCCreator", "CreatorFirst",
    ),
    SpecFaultInjectionTest(
        "S11", "Settling, joining and finishing wake gated nodes", "Scheduling.tla",
        r"w0 == [w EXCEPT !.rs = @ \cup s.gt,", r"w0 == [w EXCEPT !.rs = @,",
        "MCCreator", "Progress",
        more=(
            (r"s2, [w EXCEPT !.rs = @ \cup s.gt,", r"s2, [w EXCEPT !.rs = @,"),
            (lines(r"         /\ rs' = [rs EXCEPT ![p] = @ \cup s.gt]", r"         /\ IF r.restart /\ ~sh"),
             lines(r"         /\ rs' = rs", r"         /\ IF r.restart /\ ~sh")),
        ),
    ),
    SpecFaultInjectionTest(
        "S12", "A reflow makes its node run", "Scheduling.tla",
        r"IF ~(en0.fo \/ en0.rf \/ en0.nw > ranAt[n])", r"IF ~(en0.fo \/ en0.nw > ranAt[n])",
        "MCReflowBack", "ReflowRan",
    ),
    SpecFaultInjectionTest(
        "S13", "A shutdown tells the children of the dropped run's propagation windows", "Scheduling.tla",
        r"ChildDelTo(p, IF n \in ghost THEN {} ELSE loc[p].snap,", r"ChildDelTo(p, {},",
        "MCShutdown", "ResilienceConsistent",
    ),
    SpecFaultInjectionTest(
        "S14", "A node decides nothing before its seed", "Scheduling.tla",
        r"    ELSE IF n \in unseeded THEN <<s, w>>" + "\n", "",
        "MCCreate", "SeededFirst",
    ),
    SpecFaultInjectionTest(
        "S15", "Linking opens entries in the propagation windows a parent still owes", "Scheduling.tla",
        r"LinkEps(c) == {e \in PropagationWindow : \E q \in Parents[c] : OwesPropagationWindow(q, e)}", r"LinkEps(c) == {}",
        "MCCreateFramed", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S16", "A poll's creations are delivered with its batch", "Scheduling.tla",
        r'![p].cs = {<<x, "first">> : x \in newN} \cup ', r"![p].cs = ",
        "MCCreateRun", "Progress",
    ),
    SpecFaultInjectionTest(
        "S17", "A keyed node waits until its creator's run reclaims it", "Scheduling.tla",
        r"ELSE IF n \in ghost \/ ~DecidesFor(cr, n) THEN", r"ELSE IF n \in ghost \/ ~Decides(cr) THEN",
        "MCKeyedRerun", "CreatorFirst",
    ),
    SpecFaultInjectionTest(
        "S18", "A reclaim with new captures reruns its node", "Scheduling.tla",
        r' \cup {<<x, "refresh">> : x \in {y \in chd : ~OwesRun(y)}}]', "]",
        "MCKeyedRerun", "RefreshRan",
    ),
    SpecFaultInjectionTest(
        "S19", "A write cancels the block's run", "Scheduling.tla",
        r"/\ run' = IF Stops(s, ch) /\ run[s].on THEN [run EXCEPT ![s].cx = TRUE] ELSE run", r"/\ run' = run",
        "MCBlock", "BlocksStop",
    ),
    SpecFaultInjectionTest(
        "S20", "A run start closes a stopped block's propagation windows", "Scheduling.tla",
        r"stop == n \in ghost \/ n \in killed", r"stop == n \in ghost",
        "MCBlock", "BlocksStop",
    ),
    SpecFaultInjectionTest(
        "S21", "A deferred function fires once its propagation window has settled", "Scheduling.tla",
        r"Fire(q) == o = 0 /\ \E j", r"Fire(q) == \E j",
        "MCDefer", "DeferAfterChanges",
    ),
    SpecFaultInjectionTest(
        "S22", "A deferred function holds a scope token until its writes are delivered", "Scheduling.tla",
        r"scope' = scope + 1 + Cardinality(ds)", r"scope' = scope + 1",
        "MCDefer", "TreeCounts",
    ),
    # Scheduling: the OneEnd and CutOff table.
    SpecFaultInjectionTest(
        "S23", "The one-step end wakes the nodes the run gated", "Scheduling.tla",
        r"                                     !.rs = @ \cup s.gt," + "\n", r"                                     !.rs = @," + "\n",
        "MCCreatorFramed", "Progress",
    ),
    SpecFaultInjectionTest(
        "S24", "The one-step end queues a follow-up run (D2)", "Scheduling.tla",
        r"follow == /\ ~WholeWait(n,", r"follow == FALSE /\ ~WholeWait(n,",
        "MCReflowSync", "Progress",
    ),
    SpecFaultInjectionTest(
        "S25", "A link frames the waves under way at its parents' roots again (Case N)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutJoin", "NoGlitch",
    ),
    SpecFaultInjectionTest(
        "S26", "Both re-framings, on a link and on a seed: the wave is only forgotten", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutChild", "NoGlitch",
        more=SEED_REFRAME,
    ),
    SpecFaultInjectionTest(
        "S27", "A seed frames the wave of its node's root again", "Scheduling.tla",
        SEED_REFRAME[0][0], SEED_REFRAME[0][1],
        "MCCutKeyed", "NoGlitch",
        more=SEED_REFRAME[1:],
    ),
    SpecFaultInjectionTest(
        "S28", "Framing upgrades the uncounted entries and records it meets", "Scheduling.tla",
        r"ELSE IF e \in DOMAIN ent[c] /\ ent[c][e].fm", r"ELSE IF e \in DOMAIN ent[c]",
        "MCCutJoin", "ScopeConsistent",
        more=((lines(r"                /\ Upgrade(c, e, s)",
                     r"                /\ own' = [own EXCEPT ![e] = @ + 1]",
                     r"                /\ sub' = si[1] /\ scope' = si[2]",
                     r"                /\ fr' = [fr EXCEPT ![p] = (@ \ {x}) \cup (IF counted THEN {} ELSE kids)]"),
               lines(r"                /\ UNCHANGED <<run, inh>>",
                     r"                /\ own' = [own EXCEPT ![e] = @ + 1]",
                     r"                /\ sub' = si[1] /\ scope' = si[2]",
                     r"                /\ fr' = [fr EXCEPT ![p] = @ \ {x}]")),),
    ),
    SpecFaultInjectionTest(
        "S29", "A link counts only counted obligations", "Scheduling.tla",
        lines(r"LinkEps(c) == {e \in PropagationWindow : \E q \in Parents[c] : OwesPropagationWindow(q, e)}",
              r"LinkEnt(c) ==",
              r"    [e \in LinkEps(c) |-> NewEntry([x \in Node |-> IF x \in Parents[c] /\ OwesPropagationWindow(x, e) THEN 1 ELSE 0], {}, FALSE)]"),
        lines(r"OwesAny(q, e) == e \in DOMAIN ent[q] \/ RunOwes(NS(q), e) \/ InhOwes(NS(q), e)",
              r"LinkEps(c) == {e \in PropagationWindow : \E q \in Parents[c] : OwesAny(q, e)}",
              r"LinkEnt(c) ==",
              r"    [e \in LinkEps(c) |-> NewEntry([x \in Node |-> IF x \in Parents[c] /\ OwesAny(x, e) THEN 1 ELSE 0], {}, FALSE)]"),
        "MCCutJoin", "WaitsCounted",
    ),
    SpecFaultInjectionTest(
        "S30", "An uncounted release opens an entry for a child whose resilience sees failures", "Scheduling.tla",
        r" \/ c \in FailAny \cup FailAll)", ")",
        "MCCutFail", "ResilienceConsistent",
    ),
    SpecFaultInjectionTest(
        "S31", "A seed that upgrades a runnable entry decides it again after framing", "Scheduling.tla",
        r"[Mod(@) EXCEPT !.rn = FALSE, !.hd = hold]", r"[Mod(@) EXCEPT !.hd = hold]",
        "MCCutReflow", "NoStuckWait",
    ),
    # Lifetimes: keyed nodes, holdovers and disposal.
    # The table of 2026-12-01's absorbed-change review (rc.2), on the spec with ChangesSeen.
    SpecFaultInjectionTest(
        "S32", "An uncounted release opens an entry while the child's version is newer than its change (1)",
        "Scheduling.tla",
        r"(ca > 0 /\ (Unreleased(NS(c)) \/ version[c] > ca))", r"(ca > 0 /\ Unreleased(NS(c)))",
        "MCCutChain", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S33", "An entry a run takes or joins releases with a newer version (2)", "Scheduling.tla",
        r"EntCa(n, en) == IF en.nw > 0 /\ version[n] > en.nw THEN Max(en.ca, version[n]) ELSE en.ca",
        r"EntCa(n, en) == en.ca",
        "MCCutChain", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S34", "An uncounted release opens an entry while a run or handover of the child owes a propagation window",
        "Scheduling.tla",
        r"(ca > 0 /\ (Unreleased(NS(c)) \/ version[c] > ca))", r"(ca > 0 /\ version[c] > ca)",
        "MCCutChain", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S35", "An absorbed change joins a handover, unframed", "Scheduling.tla",
        r"THEN IF en0.nw > 0 /\ Unreleased(sx)", r"THEN IF en0.nw > 0 /\ Unreleased(sx) /\ sx.run.on",
        "MCCutAbsorb", "AbsorbedReleased",
    ),
    # The commit-stamp fix (rc.2): a value lands a step before its stamp under Landing.
    SpecFaultInjectionTest(
        "S36", "A value is readable only once its stamp is taken (3, `ReadsStamped`)", "Scheduling.tla",
        "ReadsStamped == TRUE", "ReadsStamped == FALSE",
        "MCLanding", "AbsorbedReleased",
    ),
    # Sub-nodes (spec 7.6): the tables of research/ports' versions and reserved: change stamps, then the state and
    # error stamps, which were status stamps then.
    SpecFaultInjectionTest(
        "S37", "A release to a sub-node reader carries the change of the sub-nodes it reads", "Scheduling.tla",
        lines("Seen(c, q, ca, si) ==", r"    IF Filtered(c, q) /\ ca > 0"),
        lines("Seen(c, q, ca, si) ==", r"    IF FALSE /\ ca > 0"),
        "MCSubNodesDerived", "SubNodesPrecise",
    ),
    SpecFaultInjectionTest(
        "S38", "The same, but no change at all reaches a sub-node reader", "Scheduling.tla",
        r"IF ~brings /\ nw <= RanAt(c) THEN 0 ELSE Min(nw, ca)", r"IF TRUE THEN 0 ELSE Min(nw, ca)",
        "MCSubNodesDerived", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S39", "The same", "Scheduling.tla",
        r"IF ~brings /\ nw <= RanAt(c) THEN 0 ELSE Min(nw, ca)", r"IF TRUE THEN 0 ELSE Min(nw, ca)",
        "MCSubNodes", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S40", "Recovery compares the stamps of the sub-nodes read", "Scheduling.tla",
        r"\/ (s.fd /\ ~s.run.on) \/ \E q \in Parents[n] : SeenVer(n, q) > ranAt[n])",
        r"\/ (s.fd /\ ~s.run.on) \/ \E q \in Parents[n] : version[q] > ranAt[n])",
        "MCSubNodesRecover", "SubNodesPrecise",
    ),
    SpecFaultInjectionTest(
        "S41", "A release hands none only if the read sub-nodes' change is older than its own, as well as seen",
        "Scheduling.tla",
        r"IF ~brings /\ nw <= RanAt(c) THEN 0", r"IF nw <= RanAt(c) THEN 0",
        "MCSubNodesAsync", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S42", "A stabilization raises the carry of the release it rides on", "Scheduling.tla",
        r"Raise(r) == [r EXCEPT !.ca = Max(@, t)]", r"Raise(r) == [r EXCEPT !.ca = @]",
        "MCSubNodesFlickerFail", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S43", "Every child of a node that stabilizes is filtered", "Scheduling.tla",
        r"Filtered(c, q) == q \in Stabilizes \/ (", r"Filtered(c, q) == FALSE \/ (",
        "MCSubNodesFlickerFail", "SubNodesPrecise",
    ),
    SpecFaultInjectionTest(
        "S44", "A child naming no sub-nodes of a node that stabilizes reads its sub-nodes alone", "Scheduling.tla",
        r"THEN LET nw == Newest(q, EffReads(c, q))", r"THEN LET nw == Newest(q, ReadsOf(c, q))",
        "MCSubNodesFlickerFail", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S45", "The same", "Scheduling.tla",
        r"THEN LET nw == Newest(q, EffReads(c, q))", r"THEN LET nw == Newest(q, ReadsOf(c, q))",
        "MCSubNodesFlickerSource", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "L1", "Creation holds no ghost", "Lifetimes.tla",
        r"IF Supportable(n) /\ n \notin ghost THEN", r"IF Supportable(n) THEN",
        "MCDisposal", "GhostsReleased",
    ),
    SpecFaultInjectionTest(
        "L2", "A ghost is never an anchor", "Lifetimes.tla",
        r"AnchorsIn(V) == {n \in V \ ghost : anchors[n] # 0}", r"AnchorsIn(V) == {n \in V : anchors[n] # 0}",
        "MCDisposal", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L3", "Teardown sweeps the survivors", "Lifetimes.tla",
        r"TearDown(t, F \cup G, (UNION {Desc(f) : f \in F \cup G}) \ (ghost \cup G))", r"TearDown(t, F \cup G, {})",
        "MCDisposal", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L4", "A run's end sweeps the holdover it releases", "Lifetimes.tla",
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]",
              r"       /\ queue' = [queue EXCEPT ![t] = @ \cup {m \in rel : NeedsSweep(m, live)}]"),
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]", r"       /\ queue' = queue"),
        "MCKeyed", "NoLeak",
    ),
    # Lifetimes: children linked during a teardown.
    SpecFaultInjectionTest(
        "L5", "A teardown disposes of a late child whose parents are all ghosts", "Lifetimes.tla",
        r"O == {c \in late[t] \cap live : c \notin ghost /\ Parents[c] \subseteq ghost}", r"O == {}",
        "MCLateChild", "OrphansDisposed",
    ),
    # Lifetimes: rises and falls without the sweep lock.
    SpecFaultInjectionTest(
        "L6", "A rise without the lock waits for a sweep under way", "Lifetimes.tla",
        r"IF lock = None /\ letGo = {}", r"IF letGo = {}",
        "MCFastRise", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L7", "A handle added onto a rise not done takes the lock", "Lifetimes.tla",
        r"CASE anchors[n] # 0 /\ ~(FastRise /\ RisingOf(n)) ->", r"CASE anchors[n] # 0 ->",
        "MCFastRise", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L8", "Only a parent that anchors lets a fall skip its sweep, not one support holds", "Lifetimes.tla",
        r"p \notin ghost /\ anchors[p] # 0", r"p \notin ghost /\ (anchors[p] # 0 \/ p \in support)",
        "MCSkip", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L9", "No fall skips its sweep once a node has been scoped", "Lifetimes.tla",
        r"PlainlySupported(n) == scoped = {} /\ ", r"PlainlySupported(n) == ",
        "MCScopedFast", "NoLeak",
    ),
    # Rules for the models no row above names: a rule each
    # model exists to check, or an earlier row's rule on a model its table names beside the coded one.
    SpecFaultInjectionTest(
        "S46", "A frame that meets an entry already open adds a wait", "Scheduling.tla",
        lines(r"        ELSE IF e \in DOMAIN ent[c] /\ ent[c][e].fm",
              r"        THEN /\ ent' = [ent EXCEPT ![c][e].w[a] = @ + 1, ![c][e].rn = FALSE]"),
        lines(r"        ELSE IF e \in DOMAIN ent[c] /\ ent[c][e].fm", r"        THEN /\ ent' = ent"),
        "MCDiamond", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S47", "A reflow makes its node run (S12)", "Scheduling.tla",
        r"IF ~(en0.fo \/ en0.rf \/ en0.nw > ranAt[n])", r"IF ~(en0.fo \/ en0.nw > ranAt[n])",
        "MCReflow", "ReflowRan",
    ),
    SpecFaultInjectionTest(
        "S48", "A later poll's item reaches the propagation windows the run served through child windows", "Scheduling.tla",
        r"/\ ChildDel(p, loc[p].snap, Raised(loc[p].ws, TS, t), loc[p].cs, loc[p].own, loc[p].fl, ch)",
        r"/\ ChildDel(p, loc[p].snap, Raised(loc[p].ws, TS, t), loc[p].cs, 0, loc[p].fl, ch)",
        "MCAsyncChain", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S49", "A release to a sub-node reader carries the change of the sub-nodes it reads (S37)", "Scheduling.tla",
        lines("Seen(c, q, ca, si) ==", r"    IF Filtered(c, q) /\ ca > 0"),
        lines("Seen(c, q, ca, si) ==", r"    IF FALSE /\ ca > 0"),
        "MCSubNodesCut", "SubNodesPrecise",
    ),
    SpecFaultInjectionTest(
        "S50", "A stabilization raises the carry of the release it rides on (S42)", "Scheduling.tla",
        r"Raise(r) == [r EXCEPT !.ca = Max(@, t)]", r"Raise(r) == [r EXCEPT !.ca = @]",
        "MCSubNodesFlickerAsync", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S51", "A link frames the waves under way at its parents' roots again (S25)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutOutside", "NoGlitch",
    ),
    SpecFaultInjectionTest(
        "S52", "A link frames the waves under way at its parents' roots again (S25)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutJoinBeside", "NoGlitch",
    ),
    SpecFaultInjectionTest(
        "S53", "Both re-framings, on a link and on a seed (S26)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutChildBeside", "NoGlitch",
        more=SEED_REFRAME,
    ),
    SpecFaultInjectionTest(
        "S54", "Only a batch's solo sources go unframed", "Scheduling.tla",
        r"THEN {x \in ws : Solo(x[1])} ELSE {}", r"THEN ws ELSE {}",
        "MCCutMixed", "NoGlitch",
    ),
    SpecFaultInjectionTest(
        "S55", "A node its parents no longer fail is restored", "Scheduling.tla",
        r"ELSE IF s.bp /\ (~force \/ s.run.on) THEN [s EXCEPT !.bp = FALSE] ELSE s", r"ELSE s",
        "MCResilience", "ResilienceConsistent",
    ),
    SpecFaultInjectionTest(
        "S57", "A settled propagation window starts its cut reruns", "Scheduling.tla",
        r"\E L \in {IF o = 0 THEN SetToSeq(hooks[e]) ELSE <<>>}", r"\E L \in {<<>>}",
        "MCWriteBack", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S58", "A settled propagation window starts its cut reruns", "Scheduling.tla",
        r"\E L \in {IF o = 0 THEN SetToSeq(hooks[e]) ELSE <<>>}", r"\E L \in {<<>>}",
        "MCBinding", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S59", "A settled propagation window starts its cut reruns", "Scheduling.tla",
        r"\E L \in {IF o = 0 THEN SetToSeq(hooks[e]) ELSE <<>>}", r"\E L \in {<<>>}",
        "MCCutWriteBack", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S60", "A write to a feed's output stops nothing", "Scheduling.tla",
        r"Stops(s, ch) == s \in Blocks /\ (s \in Feeds => ch = {OwnValue})", r"Stops(s, ch) == s \in Blocks",
        "MCOutputsFeed", "FeedsRun",
    ),
    SpecFaultInjectionTest(
        "S87", "A write to a feed's own value stops its block", "Scheduling.tla",
        r"Stops(s, ch) == s \in Blocks /\ (s \in Feeds => ch = {OwnValue})", r"Stops(s, ch) == s \in Blocks \ Feeds",
        "MCOutputsFeedOwn", "FeedsRun",
    ),
    SpecFaultInjectionTest(
        "S61", "A superseded run's items and emits are discarded", "Scheduling.tla",
        r"LET pub == chg /\ r.on /\ ~r.cx /\ n \notin ghost", r"LET pub == chg /\ r.on /\ n \notin ghost",
        "MCOutputsWhole", "SupersededDiscarded",
    ),
    SpecFaultInjectionTest(
        "S62", "A reader of an output sees its node's failure, emitted or not", "Scheduling.tla",
        r"FailedFor(c, q) == FailedSeen(q)",
        r"FailedFor(c, q) == FailedSeen(q) /\ (SubNodesOf(q) # {} => \E x \in EffReads(c, q) : Emitted(q, x))",
        "MCOutputsFail", "OutputsFail",
    ),
    SpecFaultInjectionTest(
        "S63", "An entry whose change is newer than its node's run in flight reruns the node", "Scheduling.tla",
        r"IN IF ~(en0.fo \/ en0.rf \/ en0.nw > ranAt[n])",
        r"IN IF ~(en0.fo \/ en0.rf \/ (en0.nw > ranAt[n] /\ ~s.run.on))",
        "MCOutputsWhole", "AbsorbedReleased",
    ),
    # Scheduling: the ParentFilter table (research/rc3-optimizations/subnode-readers).
    SpecFaultInjectionTest(
        "S64", "A write frames and releases only the readers of the sub-nodes it changed", "Scheduling.tla",
        r"ReachIn(c, q, t, cs) == ~ParentFilter \/ q \notin Sources \/ Stabilized(q, t, cs) \/ SeesChange(c, q, t)",
        r"ReachIn(c, q, t, cs) == TRUE",
        "MCSubNodesReachCut", "WritesReachReaders",
    ),
    SpecFaultInjectionTest(
        "S65", "A write frames the list its release goes to", "Scheduling.tla",
        r"DelivFrIn(ws, tg, cs) == UNION {{<<x[1], c, y[1]>> : c \in KidsIn(x[1], x[2], cs)} : x \in Wrote(ws), y \in tg}",
        r"DelivFrIn(ws, tg, cs) == UNION {{<<x[1], c, y[1]>> : c \in Children(x[1])} : x \in Wrote(ws), y \in tg}",
        "MCSubNodesReach", "NoStuckWait",
    ),
    SpecFaultInjectionTest(
        "S66", "A framed write releases the list its framing counted", "Scheduling.tla",
        r"UNION {RelToW(x.f, x.e, x.ca, x.wr, TRUE) : x \in plan[p]}",
        r"UNION {RelTo(x.f, x.e, x.ca, x.wr) : x \in plan[p]}",
        "MCSubNodesReach", "WritesReachReaders",
    ),
    SpecFaultInjectionTest(
        "S67", "A link frames a wave again through the readers its write reached", "Scheduling.tla",
        r"c \in {x \in made \cup NewN : w.s \in Parents[x] /\ Reach(x, w.s, w.ca)}",
        r"c \in {x \in made \cup NewN : w.s \in Parents[x]}",
        "MCSubNodesReachLink", "NoStuckWait",
    ),
    SpecFaultInjectionTest(
        "S68", "A delivery that stabilized a state or an error reaches every child", "Scheduling.tla",
        r"ReachIn(c, q, t, cs) == ~ParentFilter \/ q \notin Sources \/ Stabilized(q, t, cs) \/ SeesChange(c, q, t)",
        r"ReachIn(c, q, t, cs) == ~ParentFilter \/ q \notin Sources \/ SeesChange(c, q, t)",
        "MCSubNodesReachFlicker", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S69", "A delivery stabilizes before it frames", "Scheduling.tla",
        r"\/ /\ ~(ParentFilter /\ n \in Sources)", r"\/ /\ TRUE",
        "MCSubNodesReachFlicker", "ScopeConsistent",
    ),
    SpecFaultInjectionTest(
        "S70", "A seed frames a wave again through the readers its write reached", "Scheduling.tla",
        r"LET again == UNION {{<<w.s, c, e>> : c \in Kids(w.s, w.ca)} : w \in RS} IN",
        r"LET again == UNION {{<<w.s, c, e>> : c \in Children(w.s)} : w \in RS} IN",
        "MCSubNodesReachReflow", "NoStuckWait",
    ),
    # Scheduling: a node reflowed from its own body (spec 7.4, Case W).
    SpecFaultInjectionTest(
        "S71", "A node reflowed from its own body reruns only its children", "Scheduling.tla",
        r"SelfOf(ws, n) == {x \in Reflowed(ws) : x[1] = n}", r"SelfOf(ws, n) == {}",
        "MCSelfReflow", "CutsNeedCycles",
    ),
    # Scheduling: a seed holds its entry until its children are framed (spec 7.2, Framing).
    SpecFaultInjectionTest(
        "S72", "A seed's entry is decided only once the seed's children are framed", "Scheduling.tla",
        r"Undecided(en) == Ready(en.w) /\ ~en.rn /\ ~en.hd", r"Undecided(en) == Ready(en.w) /\ ~en.rn",
        "MCReflowTwice", "NoStuckWait",
    ),
    # Scheduling: the state and error stamped apart (spec 3.4, 7.6).
    SpecFaultInjectionTest(
        "S73", "A reader of a node's state or error takes from a release only the change of the stamp it reads",
        "Scheduling.tla",
        r"THEN LET nw == Newest(q, EffReads(c, q))",
        r"THEN LET nw == Newest(q, IF EffReads(c, q) \subseteq StabilizedStamps THEN StabilizedStamps ELSE EffReads(c, q))",
        "MCFlickerApart", "SubNodesPrecise",
    ),
    # Scheduling: flicker suppression (FlickerSuppression, ReadsStabilized; spec 3.4, 7.6, 9.2).
    SpecFaultInjectionTest(
        "S74", "An entry settling with a release stabilizes its node's state", "Scheduling.tla",
        r"s3 == IF RunOwes(s, e) \/ InhOwes(s, e) THEN s2 ELSE [s2 EXCEPT !.sk = StabilizeSk(n, Shows(s), s.ps, @)]",
        r"s3 == s2",
        "MCFlickerFail", "StabilizedAtRest",
    ),
    SpecFaultInjectionTest(
        "S75", "A run's poll stabilizes its node's state as it ends (after_poll)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(loc[p].n, ShowsFailed(loc[p].n), loc[p].n \in passing')", r"/\ stabilized' = stabilized",
        "MCFlickerRecover", "ResilienceConsistent",
    ),
    SpecFaultInjectionTest(
        "S76", "A first poll ending its run in one section stabilizes its node's state (end_first_poll)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(n, Shows(s), FALSE)", r"/\ stabilized' = stabilized",
        "MCFlickerFail", "StabilizedAtRest",
    ),
    SpecFaultInjectionTest(
        "S77", "A run start that closes its records stabilizes its node's state (close_served)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(n, fails \/ ShowsFailed(n), n \in passing)", r"/\ stabilized' = stabilized",
        "MCFlickerDispose", "-",
        caught=False, reason="redundant at this grain: the failure that fails the start reaches the node again as a release, "
        "whose settle stabilizes it; what the stabilization adds is the stamp its releases carry, which "
        "Stabilizes models",
    ),
    SpecFaultInjectionTest(
        "S78", "A retired ghost stabilizes its state (retire's close_served)", "Scheduling.tla",
        r"!.sk = StabilizeSk(n, Shows(s1), FALSE, @)", r"!.sk = @",
        "MCFlickerDispose", "StabilizedAtRest",
    ),
    SpecFaultInjectionTest(
        "S79", "A node a shutdown gives up stabilizes its failure (abandon)", "Scheduling.tla",
        r"!.sk = StabilizeSk(n, s1.fd \/ n \notin ghost, FALSE, @)", r"!.sk = @",
        "MCFlickerShutdown", "StabilizedAtRest",
    ),
    SpecFaultInjectionTest(
        "S80", "Resilience reads its parents' stabilized state", "Scheduling.tla",
        r'FailedSeen(q) == IF ReadsStabilized THEN stabilized[q] # "ready" ELSE FailedLive(q)', r"FailedSeen(q) == FailedLive(q)",
        "MCFlickerDispose", "CausesStabilized",
    ),
    SpecFaultInjectionTest(
        "S81", "A run ending with no successor stabilizes its node's state (end_unsuperseded)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(n, Shows(s) \/ sh, FALSE)", r"/\ stabilized' = stabilized",
        "MCFlickerShutdown", "-",
        caught=False, reason="redundant at this grain: the run's last poll stabilized the same state, and at a shutdown abandon "
        "stabilizes the failure before its child windows reach the children; the stabilization's own effect is the stamp its "
        "releases carry",
    ),
    SpecFaultInjectionTest(
        "S82", "A suspending poll's emits end a replacement run's protection", "Scheduling.tla",
        r"ends == emits /\ s.run.on /\ s.run.replaced", r"ends == FALSE /\ emits /\ s.run.on /\ s.run.replaced",
        "MCEmitter", "EmitEndsProtection",
    ),
    SpecFaultInjectionTest(
        "S83", "Emits equal to the outputs' values end it too", "Scheduling.tla",
        r'emits == loc[p].out = "susp" /\ (it > 0 \/ loc[p].em)', r'emits == loc[p].out = "susp" /\ it > 0',
        "MCEmitter", "EmitEndsProtection",
    ),
    SpecFaultInjectionTest(
        "S84", "The protection ends after the poll's release, not as the emit commits", "Scheduling.tla",
        r"/\ run' = [x \in Node |-> IF x \in wr /\ x \in Blocks",
        r"""/\ run' = [x \in Node |-> IF x = n /\ (em \/ (pub /\ out = "susp")) /\ r.on /\ ~r.cx /\ r.replaced
                                     THEN LET w == \E e \in DOMAIN ent[n] : ent[n][e].rn /\ Ready(ent[n][e].w)
                                          IN [r EXCEPT !.replaced = FALSE, !.restart = @ \/ w, !.cx = @ \/ w]
                                     ELSE IF x \in wr /\ x \in Blocks""",
        "MCEmitterStarved", "EmittedPollReleases",
    ),
    SpecFaultInjectionTest(
        "S85", "A release hands a child every change it brings, one its run in flight read too", "Scheduling.tla",
        r"brings == nw >= ca \/ (q \in TwoEmits /\ nw > si)", r"brings == nw >= ca",
        "MCEmitterTwice", "EmitsReachReaders",
    ),
    SpecFaultInjectionTest(
        "S86", "An emit of a block a write stopped is refused", "Scheduling.tla",
        r"pub == chg /\ r.on /\ ~r.cx /\ n \notin ghost", r"pub == chg /\ r.on /\ n \notin ghost",
        "MCOwnFeed", "SupersededDiscarded",
    ),
    SpecFaultInjectionTest(
        "S88", "A node stabilizes nothing while a run's Pending passes", "Scheduling.tla",
        r"FlickerSuppression /\ (~ps \/ fd \/ n \in ghost) THEN", r"FlickerSuppression THEN",
        "MCFlickerPassing", "PassingShowsNothing",
    ),
    SpecFaultInjectionTest(
        "S89", "A run superseded in its first poll shows nothing as that suspends", "Scheduling.tla",
        r'IF r.on /\ ~r.restart /\ ~r.cx /\ loc[p].out = "susp" THEN', r'IF r.on /\ loc[p].out = "susp" THEN',
        "MCFlickerPassing", "PassingShowsNothing",
    ),
    # Scheduling: a failure through the parents is a state, not the end of a run (spec 9.2).
    SpecFaultInjectionTest(
        "S101", "A parent's failure lets the run in flight go on", "Scheduling.tla",
        r"sf == [s EXCEPT !.bp = TRUE,", r"sf == [s EXCEPT !.run = IF @.on THEN [@ EXCEPT !.restart = TRUE, !.cx = TRUE] ELSE @, !.bp = TRUE,",
        "MCRecoverRunning", "FailuresEndNoRun",
    ),
    SpecFaultInjectionTest(
        "S102", "Its window is released with those that the run has yet to release", "Scheduling.tla",
        r"IN IF Unreleased(sf) THEN Join(n, e, sf, w) ELSE Settle(n, e, sf, w)", r"IN Settle(n, e, sf, w)",
        "MCFlickerRunning", "-",
        caught=False, reason="conservative: settled at once, it tells the node's children of the failure sooner, and of what "
        "the run brings after that; joining tells them both in one release",
    ),
    SpecFaultInjectionTest(
        "S103", "The run's first release shows what its parents have failed the node with meanwhile", "Scheduling.tla",
        r"!.sk = IF first THEN StabilizeSk(n, Shows(s), s.ps, @) ELSE @,", r"!.sk = @,",
        "MCFlickerRunning", "ResilienceConsistent",
    ),
    SpecFaultInjectionTest(
        "S104", "A node that failed by itself beneath its parents' failure reruns as they recover", "Scheduling.tla",
        r"(s.pv \/ (s.fd /\ ~s.run.on) \/ \E q", r"(s.pv \/ \E q",
        "MCRecoverOwn", "OwnFailureRetried",
    ),
    SpecFaultInjectionTest(
        "S105", "A node whose last run its inputs still match recovers without another", "Scheduling.tla",
        r"force == ~GivesWay(n) /\ s.bp /\ (", r"force == ~GivesWay(n) /\ s.bp /\ (TRUE \/ ",
        "MCRecoverRunning", "RecoversPrecisely",
    ),
    SpecFaultInjectionTest(
        "S106", "A node with a run in flight is failed by its parents no longer than they fail it", "Scheduling.tla",
        r"IF s.bp /\ (~force \/ s.run.on) THEN", r"IF s.bp /\ ~force THEN",
        "MCRecoverInFlight", "RecoversWhileItRuns",
    ),
    SpecFaultInjectionTest(
        "S107", "A reflow of a node its parents fail waits for the run in flight, which goes on as they recover", "Scheduling.tla",
        r"GivesWay(n) /\ ~(ReflowOnly(en, n) /\ s.run.on)", r"GivesWay(n)",
        "MCWaitingRecovers", "RecoveriesLetReflowsWait",
    ),
    SpecFaultInjectionTest(
        "S91", "A reflow or a forced rerun a parent's failure prevents is owed", "Scheduling.tla",
        r"!.pv = @ \/ Outlasts(en), !.su", r"!.pv = @, !.su",
        "MCRecoverPrevented", "ReflowRan",
    ),
    SpecFaultInjectionTest(
        "S92", "So is one a start prevents", "Scheduling.tla",
        r"\/ \E e \in take : Outlasts(s.ent[e]))", r"\/ FALSE)",
        "MCRecoverPrevented", "ReflowRan",
    ),
    # Scheduling: input that waits for a run which has released (WaitingSettles, spec 7.2, 7.3 item 4).
    SpecFaultInjectionTest(
        "S93", "Input that waits for a run which has released settles its window", "Scheduling.tla",
        r"Waits(n, en, r) == /\ WaitingSettles",
        r"Waits(n, en, r) == /\ FALSE",
        "MCWaitingReflow", "FlushNeverAwaits",
    ),
    SpecFaultInjectionTest(
        "S94", "Input that waited out the poll which released settles with it", "Scheduling.tla",
        r'r \in {IF WaitingSettles /\ loc[p].out = "susp" THEN', r"r \in {IF FALSE THEN",
        "MCWaiting", "FlushNeverAwaits",
    ),
    SpecFaultInjectionTest(
        "S95", "Input that settled reruns the node as the run ends", "Scheduling.tla",
        r"IF run[n].on /\ ~run[n].restart /\ n \notin ghost THEN SetToSeq(run[n].late) ELSE <<>>", r"<<>>",
        "MCWaitingReflow", "ReflowRan",
    ),
    SpecFaultInjectionTest(
        "S96", "Input that settled reruns the node once a poll of the run that emitted has released", "Scheduling.tla",
        r"\E L \in {IF ends THEN SetToSeq({x \in s.run.late : ~ReflowOnly(x, n)}) ELSE <<>>},", r"\E L \in {<<>>},",
        "MCWaitingEmit", "AbsorbedReleased",
    ),
    SpecFaultInjectionTest(
        "S97", "A superseded run hands on the writers of the input that settled while it waited", "Scheduling.tla",
        r"THEN [r.sv[e] EXCEPT !.wr = @ \cup wr]", r"THEN r.sv[e]",
        "MCWaitingCycle", "WritersKept",
    ),
    SpecFaultInjectionTest(
        "S98", "Input that settled reruns the node on the chain it came by", "Scheduling.tla",
        r"[NewEntry(NoWait, l.wr, l.fo) EXCEPT", r"[NewEntry(NoWait, {}, l.fo) EXCEPT",
        "MCWaitingCycle", "WritersKept",
    ),
    SpecFaultInjectionTest(
        "S99", "Input waits for a run that took over only released windows until its own first poll has released",
        "Scheduling.tla",
        r"/\ ~r.fp /\ \A f", r"/\ \A f",
        "MCWaitingFramed", "FlushWaitsForFirstPolls",
    ),
    SpecFaultInjectionTest(
        "S100", "A change such a run read joins it until then", "Scheduling.tla",
        r"IF s.run.on THEN s.run.fp \/", r"IF s.run.on THEN",
        "MCWaitingFramed", "FlushWaitsForFirstPolls",
    ),
    SpecFaultInjectionTest(
        "L10", "A rise walks from its node when support has let go of a node alive", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} THEN UNION {Rehold(n, A) : n \in R} ELSE {}}", r"\E re \in {{}}",
        "MCReturn", "SupportHolds",
    ),
    SpecFaultInjectionTest(
        "L11", "A sweep trusts no node support holds inside the region it searches", "Lifetimes.tla",
        r"sup == FixIn(A \cup ((support \cap V) \ R), Elig, V)", r"sup == FixIn(A \cup (support \cap V), Elig, V)",
        "MCReturn", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L12", "A walk continues past the node it starts from", "Lifetimes.tla",
        r"IN {m \in DownIn({c \in SuccIn(n, V) : c \notin Stop}, Stop, V) \cup ({n} \ Stop) : Supportable(m)}",
        r"IN {m \in DownIn({n} \ Stop, Stop, V) : Supportable(m)}",
        "MCScoped", "SupportHolds",
    ),
    SpecFaultInjectionTest(
        "L13", "A new writer holds again what support let go of downstream", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} /\ n \in SupportedBy(Anchors, {}) THEN Rehold(n, Anchors) ELSE {}}", r"\E re \in {{}}",
        "MCWriter", "SupportHolds",
    ),
    SpecFaultInjectionTest(
        "L14", "A generation holds its members", "Lifetimes.tla",
        r"    + Cardinality({c \in live : n \in gen[c]})" + "\n", "",
        "MCGeneration", "RefsHeld",
    ),
    SpecFaultInjectionTest(
        "L15", "A rise walks from its node when support has let go of a node alive (L10)", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} THEN UNION {Rehold(n, A) : n \in R} ELSE {}}", r"\E re \in {{}}",
        "MCReturnFast", "SupportHolds",
    ),
    SpecFaultInjectionTest(
        "L16", "A new writer holds again what support let go of downstream (L13)", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} /\ n \in SupportedBy(Anchors, {}) THEN Rehold(n, Anchors) ELSE {}}", r"\E re \in {{}}",
        "MCWriterFast", "SupportHolds",
    ),
    SpecFaultInjectionTest(
        "L17", "A generation holds its members (L14)", "Lifetimes.tla",
        r"    + Cardinality({c \in live : n \in gen[c]})" + "\n", "",
        "MCGenerationFast", "RefsHeld",
    ),
    SpecFaultInjectionTest(
        "L18", "A run's end sweeps the holdover it releases (L4)", "Lifetimes.tla",
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]",
              r"       /\ queue' = [queue EXCEPT ![t] = @ \cup {m \in rel : NeedsSweep(m, live)}]"),
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]", r"       /\ queue' = queue"),
        "MCKeyedFast", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L19", "Creation holds no ghost (L1)", "Lifetimes.tla",
        r"IF Supportable(n) /\ n \notin ghost THEN", r"IF Supportable(n) THEN",
        "MCDisposalFast", "GhostsReleased",
    ),
    SpecFaultInjectionTest(
        "L20", "A teardown disposes of a late child whose parents are all ghosts (L5)", "Lifetimes.tla",
        r"O == {c \in late[t] \cap live : c \notin ghost /\ Parents[c] \subseteq ghost}", r"O == {}",
        "MCLateChildFast", "OrphansDisposed",
    ),
    # Lifetimes: the TrustStarts table (research/rc3-optimizations/creation-sweeps).
    SpecFaultInjectionTest(
        "L21", "A starting point's check trusts what support holds, but not itself", "Lifetimes.tla",
        r"s \in FixIn(A \cup ((support \cap V) \ {s}), Elig, V)", r"s \in FixIn(A \cup (support \cap V), Elig, V)",
        "MCReturnTrust", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L22", "A starting point's check trusts nothing while a writer is registered", "Lifetimes.tla",
        r"still == IF TrustStarts /\ reg = {}", r"still == IF TrustStarts",
        "MCTrustWriter", "NoLeak",
    ),
    # Lifetimes: counted support (Counted) with helping.
    SpecFaultInjectionTest(
        "L23", "A crossing makes its +-1s before it releases its node's lock (H1)", "Lifetimes.tla",
        r"Gathered(t, S, d, sp, xr) == ApplyK(t, Delta(S, d), sp, xr) /\ UNCHANGED todo",
        r"Gathered(t, S, d, sp, xr) == /\ todo' = [todo EXCEPT ![t] = Push(@, S, d > 0)]"
        "\n" r"                              /\ xing' = [xing EXCEPT ![t] = @ \ xr] /\ UNCHANGED <<cnt, fl, cand>>",
        "MCFastRiseCounted", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L26", "A rise finishes the lagging cascades below it before its handle is the caller's",
        "Lifetimes.tla",
        r"Below(S) == BelowF(S, S)", r"Below(S) == {}",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L27", "A trial reads the counts again before letting go", "Lifetimes.tla",
        r"\E D \in {{n \in W : cnt[n] # tr[t].rd[n]}} :", r"\E D \in {{}} :",
        "MCTrialRise", "-",
        caught=False, reason="redundant: the first read follows the claim, so an increment after it finds the mark and leaves a flag, which stops the let-go",
    ),
    SpecFaultInjectionTest(
        "L28", "A decrement that leaves a looped node above zero makes it a candidate", "Lifetimes.tla",
        r"IsCand(n, an, sp) == n \in Looped /\ an[n] = 0 /\ ~\E p \in InE(n) : p \in sp /\ p \notin Looped",
        r"IsCand(n, an, sp) == FALSE",
        "MCTrialRise", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L29", "A writer's registration spreads the marks", "Lifetimes.tla",
        lines(r"       /\ wb' = wb \cup AncF[n]",
              r"       /\ wa' = wa \cup ((UNION {DescF[x] : x \in Targets[n]}) \cap made)"),
        lines(r"       /\ wb' = wb \cup {n}", r"       /\ wa' = wa \cup Targets[n]"),
        "MCTrialWriter", "NoLeak",
    ),
    SpecFaultInjectionTest(
        "L30", "A crossing reads the count under the node's lock", "Lifetimes.tla",
        lines(r"SyncUp(n, d) == Want(n) /\ n \notin supd", r"SyncDown(n, d) == ~Want(n) /\ n \in supd"),
        lines(r"SyncUp(n, d) == d = 1 /\ n \notin supd", r"SyncDown(n, d) == d = -1 /\ n \in supd"),
        "MCFastRiseCounted", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L31", "A trial cut short by a flag makes its candidates candidates again", "Lifetimes.tla",
        r"    /\ cand' = [cand EXCEPT ![t] = @ \cup tr[t].roots]", r"    /\ cand' = cand",
        "MCTrialWriter", "NoLeak",
    ),
    # Lifetimes: the mark of a cascade in flight, which bounds a rise's walk.
    SpecFaultInjectionTest(
        "L32", "A rise walks below a node marked with a cascade in flight", "Lifetimes.tla",
        r"Below(S) == BelowF(S, S)", r"Below(S) == S",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L33", "A mark stays while a node below it is marked", "Lifetimes.tla",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : ~Lagging(c) /\ c \notin inflt",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : ~Lagging(c)",
        "MCReturnCounted", "-",
        caught=False, reason="conservative: needs two cascades in flight on other threads below a third rise, past these models' size",
    ),
    SpecFaultInjectionTest(
        "L34", "A mark stays while a node below it lags", "Lifetimes.tla",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : ~Lagging(c) /\ c \notin inflt",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : c \notin inflt",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L35", "A crossing up that leaves a node behind marks its node", "Lifetimes.tla",
        r"              /\ inflt' = MarkIf(n, OutE(n))", r"              /\ inflt' = inflt",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecFaultInjectionTest(
        "L36", "A node support let go of, with nothing left that can reach it, starts no run", "Lifetimes.tla",
        r"IF LetGoOf(n, support) THEN owing \cup {n} ELSE owing \ {n}", r"owing \ {n}",
        "MCRunTask", "LetGoStartsNoRun",
    ),
    SpecFaultInjectionTest(
        "L37", "Settling a node that something reaches again takes the run it owes", "Lifetimes.tla",
        r"IF n \in owing /\ ~LetGoOf(n, sp) THEN", r"IF FALSE THEN",
        "MCRunTask", "OwedRunComes",
    ),
    SpecFaultInjectionTest(
        "L38", "A scoped node with an outside handle declines no run", "Lifetimes.tla",
        r"/\ anchors[n] = 0 /\ heldBy[n] = None /\ n \notin sp", r"/\ heldBy[n] = None /\ n \notin sp",
        "MCRunTask", "DeclineSound",
    ),
    # AsyncBlock: what replaces, starts and stops one block (spec 7.3 items 4 and 5, 7.4, 8).
    SpecFaultInjectionTest(
        "A1", "A refresh moves the run id with the block it brings", "AsyncBlock.tla",
        r"Replace(Brought) /\ refresh'", r"block' = Brought /\ runs' = runs /\ refresh'",
        "MCAsyncBlock", "LeavesItsOwn",
        more=((lines("seeds' = brings", r"    /\ UNCHANGED <<runs, block, due,"),
               lines("seeds' = brings", r"    /\ runs' = runs + 1 /\ UNCHANGED <<block, due,")),),
    ),
    SpecFaultInjectionTest(
        "A2", "A write replaces the block, started or not", "AsyncBlock.tla",
        r"\/ Replace(NoBlock) /\ pending'", r"\/ Replace([block EXCEPT !.alone = {}]) /\ pending'",
        "MCAsyncBlock", "AtRest",
    ),
    SpecFaultInjectionTest(
        "A3", "An item asks again whether its block is in place once it has compared", "AsyncBlock.tla",
        "IF IsCurrent THEN value' = slot.id", "IF TRUE THEN value' = slot.id",
        "MCAsyncBlock", "LandsInPlace",
    ),
    SpecFaultInjectionTest(
        "A4", "A cut rerun is the refused block's alone", "AsyncBlock.tla",
        r"IF block.code /\ runs = refused", "IF block.code",
        "MCAsyncBlock", "LeavesItsOwn",
    ),
    SpecFaultInjectionTest(
        "A5", "A write or a refresh stops only the block it replaced", "AsyncBlock.tla",
        r'(slot.stage # "none" /\ slot.id # runs)', '(slot.stage # "none")',
        "MCAsyncBlock", "AtRest",
    ),
    SpecFaultInjectionTest(
        "A6", "A write succeeds in the step that replaces the block", "AsyncBlock.tla",
        r"\/ Replace(NoBlock) /\ pending' = FALSE", r"\/ Replace(NoBlock) /\ pending' = pending",
        "MCAsyncBlock", "PendingUntilItsItem",
        more=((r"/\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, slot, pending, left>>",
               r"/\ pending' = FALSE /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, slot, left>>"),),
    ),
    SpecFaultInjectionTest(
        "A7", "A replaced block's run ends without a success", "AsyncBlock.tla",
        "pending' = (pending /\\ slot.id # runs)", "pending' = FALSE",
        "MCAsyncBlock", "ReplacedEndsNoSuccess",
    ),
    # OutputLoads, LoadProgress and LoadCycle: outputs as nodes, and the loads a body emits (spec 3.7, 7.3 item 4, 7.4).
    SpecFaultInjectionTest(
        "E1", "A load asks again whether it is current once it has compared", "OutputLoads.tla",
        lines(
            r"            /\ UNCHANGED <<out, standing>>",
            r"    /\ UNCHANGED <<host, dueV, parent, blockV, writer, windowV, seen, left>>",
        ),
        lines(
            "            /\\ out' = [out EXCEPT ![l.n].val = l.t, ![l.n].phase = \"ready\"] /\\ UNCHANGED standing",
            r"    /\ UNCHANGED <<host, dueV, parent, blockV, writer, windowV, seen, left>>",
        ),
        "MCLoadsOwnRuns", "LatestStands",
    ),
    SpecFaultInjectionTest(
        "E2", "A body's value drops what its output awaits", "OutputLoads.tla",
        "Written(@, v) EXCEPT !.input = host.input]]",
        """In(@, "ready") EXCEPT !.val = v, !.input = host.input]]""",
        "MCLoadsFail", "PendingUntilFirst",
    ),
    SpecFaultInjectionTest(
        "E3", "A write to an output does not stop the block", "OutputLoads.tla",
        r"""host' = IF n = 0 THEN Superseded(host) ELSE host
                   /\ writer'""",
        r"""host' = Superseded(host)
                   /\ writer'""",
        "MCLoadsWrite", "ItsOwn",
    ),
    SpecFaultInjectionTest(
        "E4", "A write to a source node's own value leaves its outputs' loads", "OutputLoads.tla",
        r"/\ out' = Followed(n, [out EXCEPT ![n] = Written(@, v)])",
        r"/\ out' = Followed(n, [m \in Names |-> IF m = n THEN Written(out[m], v) ELSE IF n = 0 THEN [out[m] EXCEPT !.held = NoLoads] ELSE out[m]])",
        "MCLoadsWrite", "Independent",
    ),
    SpecFaultInjectionTest(
        "E5", "What becomes of the host-node reaches the readers of the outputs that fail with it", "OutputLoads.tla",
        r"""With(n) == {n} \cup IF n = 0 THEN FailWithHost ELSE {}""",
        'With(n) == {n}',
        "MCLoadsOwn", "ReadersCurrent",
    ),
    SpecFaultInjectionTest(
        "E6", "An output its body never emitted is Pending until its first value", "OutputLoads.tla",
        r"shown == [n \in Names |-> IF n = 0 THEN out[0] ELSE Showing(out[n], ls)]",
        r"""shown == [n \in Names |-> IF n = 0 THEN out[0] ELSE IF how = "ended" /\ out[n].phase = "pending" /\ ~Awaits(out[n]) THEN In(out[n], "ready") ELSE Showing(out[n], ls)]""",
        "MCLoadsFail", "PendingUntilFirst",
    ),
    SpecFaultInjectionTest(
        "E7", "An earlier run's load goes on though a later body ends without emitting its output", "OutputLoads.tla",
        r"shown == [n \in Names |-> IF n = 0 THEN out[0] ELSE Showing(out[n], ls)]",
        r"""shown == [n \in Names |-> IF n = 0 THEN out[0] ELSE IF how = "ended" /\ Awaits(out[n]) /\ LatestBy(out[n]) = "earlier" THEN [In(out[n], "ready") EXCEPT !.held = NoLoads] ELSE Showing(out[n], ls)]""",
        "MCLoadsFail", "PendingUntilFirst",
    ),
    SpecFaultInjectionTest(
        "E8", "Input that waits for a suspended, protected run holds no window open", "OutputLoads.tla",
        r"""IF waits /\ ~host.first
          THEN rerun' = TRUE""",
        """IF FALSE
          THEN rerun' = TRUE""",
        "MCLoadsSuspend", "FlushReturns",
    ),
    SpecFaultInjectionTest(
        "E9", "A body emits nothing once its run is superseded", "OutputLoads.tla",
        r'CanEmit(n) == /\ host.stage = "polling" /\ ~host.cancelled /\ writeLock = 0',
        r'CanEmit(n) == /\ host.stage = "polling" /\ writeLock = 0',
        "MCLoadsSupersede", "SupersededDiscarded",
    ),
    SpecFaultInjectionTest(
        "E10", "A first poll releases its windows while its loads are awaited", "OutputLoads.tla",
        r"IF first /\ ~host.cancelled THEN host.serves",
        r"IF first /\ ~host.cancelled /\ starting = {} THEN host.serves",
        "MCLoadsFail", "FlushReturns",
    ),
    SpecFaultInjectionTest(
        "E11", "A run releases each window once", "OutputLoads.tla",
        "!.serves = IF host.cancelled THEN @ ELSE {}]",
        "!.serves = @]",
        "MCLoadsFail", "ReleasedOnce",
    ),
    SpecFaultInjectionTest(
        "E12", "A body's panic fails the outputs that do not withstand it", "OutputLoads.tla",
        """out' = Followed(0, [out EXCEPT ![0] = In(@, "failed")])""",
        """out' = [out EXCEPT ![0] = In(@, "failed")]""",
        "MCLoadsFailWithHost", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E13", "An output that fails with its host-node goes on awaiting what it did", "OutputLoads.tla",
        "THEN [o[n] EXCEPT !.inherits = fails]",
        "THEN [o[n] EXCEPT !.inherits = fails, !.held = IF fails THEN NoLoads ELSE @]",
        "MCLoadsFailWithHost", "Independent",
    ),
    SpecFaultInjectionTest(
        "E14", "A disposal drops what the node awaits", "OutputLoads.tla",
        '![n] = [In(@, "ghost") EXCEPT !.inherits = FALSE, !.held = NoLoads, !.shown = "ghost"]]',
        '![n] = [In(@, "ghost") EXCEPT !.inherits = FALSE, !.shown = "ghost"]]',
        "MCLoadsDispose", "DisposedStays",
    ),
    SpecFaultInjectionTest(
        "E15", "A node with a run to make on its parents' last change makes it once they fail it no more", "OutputLoads.tla",
        r"OwesARun == host.input # parent.input \/ (~InFlight /\ FailedByItself)",
        r"OwesARun == ~InFlight /\ FailedByItself",
        "MCLoadsParents", "PendingHasCause",
    ),
    SpecFaultInjectionTest(
        "E16", "and one that failed by itself, or whose output did that fails with it, runs again then", "OutputLoads.tla",
        r"OwesARun == host.input # parent.input \/ (~InFlight /\ FailedByItself)",
        "OwesARun == host.input # parent.input",
        "MCLoadsFailWithHost", "RecoversPrecisely",
    ),
    SpecFaultInjectionTest(
        "E17", "An equal write from outside drops what the node awaits", "OutputLoads.tla",
        "       /\\ out' = Followed(n, [out EXCEPT ![n] = Written(@, v)])",
        "       /\\ out' = IF v = out[n].val THEN out ELSE Followed(n, [out EXCEPT ![n] = Written(@, v)])",
        "MCLoadsWrite", "BlockStops",
    ),
    SpecFaultInjectionTest(
        "E18", "A landing reaches its output's readers", "OutputLoads.tla",
        r"Deliver(IF next \cup waits = {} THEN Brought(l) ELSE Parts(Names))",
        'Deliver({})',
        "MCLoadsFail", "InItsOwnWindows",
    ),
    SpecFaultInjectionTest(
        "E19", "A run's start keeps what an output awaits", "OutputLoads.tla",
        "IF n # 0 THEN aged(out[n])",
        "IF n # 0 THEN [out[n] EXCEPT !.held = NoLoads]",
        "MCLoadsWrite", "Independent",
    ),
    SpecFaultInjectionTest(
        "E20", "A parent's failure fails the outputs that do not withstand it", "OutputLoads.tla",
        r"/\ Settles(Inherited([out EXCEPT ![0].inherits = TRUE], TRUE))",
        r"/\ Settles([out EXCEPT ![0].inherits = TRUE])",
        "MCLoadsParents", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E21", "An emit to a disposed output is dropped", "OutputLoads.tla",
        r"CanEmit(n) /\ n \in Awaited /\ ~IsGhost(n)",
        r"CanEmit(n) /\ n \in Awaited",
        "MCLoadsDispose", "DisposedStays",
    ),
    SpecFaultInjectionTest(
        "E22", "What waited for a protected load starts once that has landed or failed", "OutputLoads.tla",
        r"IN IF (~protected \/ under = <<>>) /\ h.waits.t # 0",
        "IN IF FALSE",
        "MCLoadsSupersede", "PendingHasCause",
    ),
    SpecFaultInjectionTest(
        "E23", "A protected load that fails while another waits fails nothing", "OutputLoads.tla",
        'l.fails -> IF waitsOn THEN x.phase ELSE "failed"',
        'l.fails -> "failed"',
        "MCLoadsSupersede", "LatestStands",
    ),
    SpecFaultInjectionTest(
        "E24", "A load that takes the place of an earlier run's is protected", "LoadProgress.tla",
        r"THEN protected \cup {n} ELSE protected",
        r"THEN protected ELSE protected",
        "MCLoadProgress", "EveryEmitLands",
    ),
    SpecFaultInjectionTest(
        "E25", "A later load of a run takes the place of that run's own, protected or not", "LoadProgress.tla",
        r'IF under[n] = "earlier" /\ n \in protected',
        r"IF n \in protected",
        "MCLoadProgressTwice", "WaitsBesideAnEarlierOne",
    ),
    SpecFaultInjectionTest(
        "E26", "The loads a superseded run handed over go on", "LoadProgress.tla",
        r"/\ takesOver' = TRUE /\ UNCHANGED loadV",
        r"""/\ takesOver' = TRUE /\ under' = [n \in Names |-> "none"] /\ protected' = {} /\ waits' = under' /\ UNCHANGED <<spent, turn, landed>>""",
        "MCLoadProgress", "EveryEmitLands",
    ),
    SpecFaultInjectionTest(
        "E27", "Input that waited for a run supersedes it once it is suspended", "LoadProgress.tla",
        r"IF due THEN Superseded ELSE guarded' = FALSE",
        r"guarded' = FALSE",
        "MCLoadProgressSuspend", "ChangeIsRun",
    ),
    SpecFaultInjectionTest(
        "E28", "Input waits for a run that took over from a superseded one", "LoadProgress.tla",
        r"guarded' = takesOver",
        r"guarded' = FALSE",
        "MCLoadProgress", "EveryEmitLands",
    ),
    SpecFaultInjectionTest(
        "E29", "A load made in a body carries the writers of its chain, and that body", "LoadCycle.tla",
        r"{[w EXCEPT !.writers = @ \cup {i}] : w \in ws}",
        r"ws",
        "MCLoadCycle", "CycleEnds",
    ),
    SpecFaultInjectionTest(
        "E30", "The loads a poll handed over start, though its body panicked in it", "OutputLoads.tla",
        r"starting == {l \in ofThePoll : UnderWay(l)}",
        r"""starting == {l \in ofThePoll : UnderWay(l) /\ how # "panicked"}""",
        "MCLoadsPanics", "EachHasATask",
    ),
    SpecFaultInjectionTest(
        "E31", "A node that awaits a load shows Pending once the load's first poll has ended", "OutputLoads.tla",
        r'(x.phase = "pending" /\ ~FirstPollIsDue(x, ls))]',
        'x.phase = "pending"]',
        "MCLoadsFail", "FirstPollShows",
    ),
    SpecFaultInjectionTest(
        "E32", "A window waits for the first polls of the loads handed over there", "OutputLoads.tla",
        r" /\ (\A l \in loads : x[1] \notin l.serves)",
        "",
        "MCLoadsFail", "FirstPollsWait",
    ),
    SpecFaultInjectionTest(
        "E33", "It waits for no load once that has been polled", "OutputLoads.tla",
        r"HandedOn((loads \ {l}) \cup {[l EXCEPT !.first = FALSE, !.serves = {}, !.made = {}, !.later = FALSE]}, out)",
        r"HandedOn((loads \ {l}) \cup {[l EXCEPT !.first = FALSE]}, out)",
        "MCLoadsFail", "FlushReturns",
    ),
    SpecFaultInjectionTest(
        "E34", "What waited for a protected load is first polled in the windows that one lands in", "OutputLoads.tla",
        r"!.serves = @ \cup ws, !.made = k.serves \cup ws, !.from = 0]",
        r"!.serves = {}, !.made = k.serves \cup ws, !.from = 0]",
        "MCLoadsSupersede", "SettlesWithTheChange",
    ),
    SpecFaultInjectionTest(
        "E35", "A load that fails drops nothing that its code handed over", "OutputLoads.tla",
        """Gave(x.held, l.t, IF l.fails THEN "nothing" ELSE how)""",
        "Gave(x.held, l.t, how)",
        "MCLoadsNested", "LatestStands",
    ),
    SpecFaultInjectionTest(
        "E36", "What the code of a dropped load hands over is dropped", "OutputLoads.tla",
        """LoadGives(l) ==
    /\\ l.stage = "running" /\\ UnderWay(l) /""",
        """LoadGives(l) ==
    /\\ l.stage = "running" /""",
        "MCLoadsNested", "DroppedGivesNothing",
        more=(
            ("Beside(h, by, t) == [h EXCEPT", r'Beside(h, by, t) == IF \A i \in DOMAIN h.under : h.under[i] # by THEN Placed(h, t, "run") ELSE [h EXCEPT'),
            (r"       \/ /\ out' = Followed(l.n, [out EXCEPT ![l.n] = Given(@, [l", r"       \/ /\ UnderWay(l) /\ out' = Followed(l.n, [out EXCEPT ![l.n] = Given(@, [l"),
            (r'(l.stage \in {"unstarted", "waiting", "running"} \/', r'(l.stage \in {"unstarted", "waiting"} \/ (l.stage = "running" /\ l.emits = 0) \/'),
        ),
    ),
    SpecFaultInjectionTest(
        "E37", "A refresh stops the block before it writes what the next one emitted", "OutputLoads.tla",
        r"stopped' = TRUE /\ host' = Superseded(host)",
        r"stopped' = TRUE /\ host' = host",
        "MCLoadsRefresh", "BlockStops",
    ),
    SpecFaultInjectionTest(
        "E38", "The run of a block that emits nothing ends at once, though its load is awaited", "OutputLoads.tla",
        "!.emitted = IF HandsOver THEN {0} ELSE {},",
        "!.emitted = {},",
        "MCLoadsBlock", "AtRest",
    ),
    SpecFaultInjectionTest(
        "E39", "A protected run that is suspended before it has emitted settles the windows of the input that waits", "OutputLoads.tla",
        r'how = "suspended" /\ host.emitted = {} THEN entries',
        "FALSE THEN entries",
        "MCLoadsSuspend", "FlushReturns",
    ),
    SpecFaultInjectionTest(
        "E40", "Input that waited for a protected run supersedes it once it has emitted", "OutputLoads.tla",
        r"!.cancelled = @ \/ (ends /\ (entries # {} \/ rerun)),",
        "!.cancelled = @,",
        "MCLoadsSuspend", "FlushReturns",
    ),
    SpecFaultInjectionTest(
        "E41", "A load waits beside an earlier run's protected one", "LoadProgress.tla",
        r'IF under[n] = "earlier" /\ n \in protected',
        r"IF FALSE",
        "MCLoadProgress", "EveryEmitLands",
    ),
    SpecFaultInjectionTest(
        "E42", "A load that has emitted an item protects nothing from then on", "LoadProgress.tla",
        r"""/\ protected' = protected \ {n} /\ waits' = [waits EXCEPT ![n] = "none"]
""",
        r"""/\ protected' = (IF kind = "items" THEN protected ELSE protected \ {n}) /\ waits' = [waits EXCEPT ![n] = "none"]
""",
        "MCLoadProgressItems", "EveryEmitLands",
    ),
    SpecFaultInjectionTest(
        "E43", "A load that waited is first polled on the writers of both chains", "LoadCycle.tla",
        r"[w EXCEPT !.writers = @ \cup UNION {o.writers : o \in {x \in origin : x.scope = w.scope}}]",
        r"w",
        "MCLoadCycleHanded", "ChainsKept",
    ),
    SpecFaultInjectionTest(
        "E44", "and in a child of each window it was made in of another scope", "LoadCycle.tla",
        r"\cup {o \in origin : \A w \in landing : w.scope # o.scope}",
        r"\cup {}",
        "MCLoadCycleHanded", "ChainsKept",
    ),
    SpecFaultInjectionTest(
        "E45", "A new child waits for the records that wait for first polls", "FirstPolls.tla",
        r"Waiting({c}, Owing, 1)",
        r"Waiting({c}, Entries \cup (IF RunOwes THEN In(run.records) ELSE {}), 1)",
        "MCFirstPolls", "ReleasedOnce",
    ),
    SpecFaultInjectionTest(
        "E46", "A run that starts takes those records over", "FirstPolls.tla",
        r"Plus(One(ready), waits)",
        r"One(ready)",
        "MCFirstPolls", "ReleasedOnce",
        more=((r"/\ waits' = None /\ read' = version", r"/\ UNCHANGED waits /\ read' = version"),),
    ),
    SpecFaultInjectionTest(
        "E47", "Teardown closes their tokens", "FirstPolls.tla",
        r"Minus(Minus(Minus(tokens, One(Entries)), run.records), waits)",
        r"Minus(Minus(tokens, One(Entries)), run.records)",
        "MCFirstPollsFreed", "HeldOpen",
    ),
    SpecFaultInjectionTest(
        "E48", "A release folds into an entry its window has reopened", "FirstPolls.tla",
        r"/\ owes' = Waiting(linked, In(rs) \ Entries, -1)",
        r"/\ owes' = Waiting(linked, In(rs), -1)",
        "MCFirstPolls", "ReleasedOnce",
    ),
    SpecFaultInjectionTest(
        "E49", "The hand-over of a poll's loads counts as a first poll", "FirstPolls.tla",
        r"/\ given' = given + 1 /\ count' = count + 1",
        r"/\ given' = given + 1 /\ count' = count",
        "MCFirstPolls", "TakenInWaits",
        more=((r'OneLess(None, [run EXCEPT !.stage = "delivers"])', r'''run' = [run EXCEPT !.stage = "delivers"] /\ UNCHANGED <<count, waits, owes, tokens>>'''),),
    ),
    SpecFaultInjectionTest(
        "E50", "A change a run read waits for the first polls due, not for that run alone", "FirstPolls.tla",
        r"IF RunOwes /\ (count = 0 \/ run.records[w] > 0)",
        r"IF RunOwes",
        "MCFirstPolls", "TakenInWaits",
    ),
    SpecFaultInjectionTest(
        "E51", "A load dropped before its first poll has ended hands its windows on", "OutputLoads.tla",
        r"[l EXCEPT !.serves = @ \cup UNION {k.serves : k \in {d \in dropped : d.n = l.n}}]",
        r"l",
        "MCLoadsSupersede", "SettlesWithTheChange",
    ),
    SpecFaultInjectionTest(
        "E52", "A load that waits for one in its first poll holds its windows", "OutputLoads.tla",
        r"""[l EXCEPT !.stage = "waiting", !.serves = @ \cup ws, !.later = ~first]""",
        r"""[l EXCEPT !.stage = "waiting", !.later = ~first]""",
        "MCLoadsSupersede", "SettlesWithTheChange",
    ),
    SpecFaultInjectionTest(
        "E53", "What a load's code hands over holds the windows of that poll from then on", "OutputLoads.tla",
        r"serves |-> l.serves, made",
        r"serves |-> {}, made",
        "MCLoadsNestedAgain", "SettlesWithTheChange",
    ),
    SpecFaultInjectionTest(
        "E54", "The windows a dropped load hands on keep their writers", "LoadCycle.tla",
        r"first |-> ws \cup dropped,",
        r"first |-> ws \cup {[w EXCEPT !.writers = {}] : w \in dropped},",
        "MCLoadCycleHanded", "WindowsGoOn",
    ),
    SpecFaultInjectionTest(
        "E55", "and so do those a load held as it waited, with what it took over", "LoadCycle.tla",
        r"load[i].waits \cup load[i].held)]]",
        r"load[i].waits)]]",
        "MCLoadCycleHanded", "ChainsKept",
    ),
    SpecFaultInjectionTest(
        "E56", "and though its run was superseded meanwhile", "OutputLoads.tla",
        r"starting == {l \in ofThePoll : UnderWay(l)}",
        r"starting == {l \in ofThePoll : UnderWay(l) /\ ~host.cancelled}",
        "MCLoadsSupersede", "EachHasATask",
    ),
    SpecFaultInjectionTest(
        "E57", "A body's panic drops nothing that its run handed over for the host-node's own value", "OutputLoads.tla",
        """over == IF LatestBy(x) = "earlier" THEN""",
        r"""over == IF LatestBy(x) = "earlier" \/ how = "panicked" THEN""",
        "MCLoadsOwn", "FailuresEndNothing",
    ),
    SpecFaultInjectionTest(
        "E58", "What the outputs await of a block goes on as a keyed refresh gives the node another", "OutputLoads.tla",
        r"""/\ out' = [out EXCEPT ![0].held = NoLoads] /\ loads' = HandedOn(loads, out')""",
        r"""/\ out' = [n \in Names |-> [out[n] EXCEPT !.held = NoLoads]] /\ loads' = HandedOn(loads, out')""",
        "MCLoadsRefreshKept", "Independent",
    ),
    SpecFaultInjectionTest(
        "E59", "A host-node's disposal leaves the outputs that withstand its failures as they were", "OutputLoads.tla",
        "ELSE Inherited(out, GhostFails)",
        r"ELSE [m \in Names |-> IF IsGhost(m) THEN out[m] ELSE [out[m] EXCEPT !.inherits = GhostFails]]",
        "MCLoadsDispose", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E60", "An output with a value is Ready while its body awaits", "OutputLoads.tla",
        "IF n # 0 THEN aged(out[n])",
        """IF n # 0 THEN [aged(out[n]) EXCEPT !.phase = IF @ = "ghost" THEN @ ELSE "pending"]""",
        "MCLoadsFail", "PendingHasCause",
    ),
    SpecFaultInjectionTest(
        "E61", "The loads of a run whose body panicked go on", "LoadProgress.tla",
        r"""guarded' = FALSE /\ UNCHANGED <<takesOver, loadV>>
       ELSE""",
        r"""guarded' = FALSE /\ UNCHANGED takesOver
            /\ (UNCHANGED loadV \/ (under' = [n \in Names |-> "none"] /\ protected' = {} /\ waits' = under' /\ UNCHANGED <<spent, turn, landed>>))
       ELSE""",
        "MCLoadProgress", "EveryEmitLands",
    ),
    SpecFaultInjectionTest(
        "E62", "An output is failed by its host-node no more once that has recovered", "OutputLoads.tla",
        "THEN [o[n] EXCEPT !.inherits = fails]",
        r"THEN [o[n] EXCEPT !.inherits = @ \/ fails]",
        "MCLoadsFailWithHost", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E63", "It then shows what it is by itself, Pending or failed as well", "OutputLoads.tla",
        "THEN [o[n] EXCEPT !.inherits = fails]",
        r"""THEN [o[n] EXCEPT !.inherits = fails, !.phase = IF o[n].inherits /\ ~fails THEN "ready" ELSE @]""",
        "MCLoadsFailWithHost", "PendingUntilFirst",
    ),
    SpecFaultInjectionTest(
        "E64", "A failure of the host-node's own load fails the outputs that do not withstand it", "OutputLoads.tla",
        """Inherited(o, State(o[0]) = "failed")""",
        "Inherited(o, FALSE)",
        "MCLoadsOwn", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E65", "The host-node is Pending until its body has decided, though a load of an earlier one lands", "OutputLoads.tla",
        r'\/ n = 0 /\ h.by = "earlier"',
        r"\/ FALSE",
        "MCLoadsOwnRuns", "HostAwaitsItsBody",
    ),
    SpecFaultInjectionTest(
        "E66", "What the host-node's own value awaits ends with the block a keyed refresh replaces", "OutputLoads.tla",
        r"""/\ out' = [out EXCEPT ![0].held = NoLoads] /\ loads' = HandedOn(loads, out')
    /\ parent'""",
        r"""/\ UNCHANGED <<out, loads>>
    /\ parent'""",
        "MCLoadsBlock", "BlockStops",
    ),
    SpecFaultInjectionTest(
        "E67", "A body's end drops what an earlier run handed over for the host-node's own value", "OutputLoads.tla",
        """over == IF LatestBy(x) = "earlier" THEN""",
        "over == IF FALSE THEN",
        "MCLoadsOwnRuns", "SupersededDiscarded",
    ),
    SpecFaultInjectionTest(
        "E68", "Under `disposed: FAIL`, a host-node's disposal fails the outputs that do not withstand its failures", "OutputLoads.tla",
        "ELSE Inherited(out, GhostFails)",
        "ELSE Inherited(out, FALSE)",
        "MCLoadsDisposeWrite", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E69", "A host-node's disposal disposes of no output", "OutputLoads.tla",
        """after == [told EXCEPT ![n] = [In(@, "ghost") EXCEPT !.inherits = FALSE, !.held = NoLoads, !.shown = "ghost"]]""",
        r"""after == [m \in Names |-> IF n = 0 \/ m = n THEN [In(told[m], "ghost") EXCEPT !.inherits = FALSE, !.held = NoLoads, !.shown = "ghost"] ELSE told[m]]""",
        "MCLoadsDispose", "ItsOwn",
    ),
    SpecFaultInjectionTest(
        "E70", "Under `disposed: MASK` or `PEND`, a host-node's disposal ends the failure its outputs have from it", "OutputLoads.tla",
        "ELSE Inherited(out, GhostFails)",
        "ELSE IF GhostFails THEN Inherited(out, TRUE) ELSE out",
        "MCLoadsDisposeMask", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E71", "What a poll of a load does settles in the load's own windows, not in those of a load it dropped", "OutputLoads.tla",
        """LET gives == [l EXCEPT !.stage = "gave", !.emits = @ - 1, !.wrote = {n}] IN""",
        r"""LET theirs == UNION {k.serves : k \in {d \in loads : d.n = n /\ IsCurrent(d) /\ d.first}}
           gives == [l EXCEPT !.stage = "gave", !.emits = @ - 1, !.wrote = {n},
                              !.serves = IF theirs = {} THEN @ ELSE theirs] IN""",
        "MCLoadsElsewhere", "InItsOwnWindows",
    ),
    SpecFaultInjectionTest(
        "E72", "What it emits to another output reaches that output's readers too", "OutputLoads.tla",
        r"Brought(l) == Parts(UNION {With(n) : n \in {l.n} \cup l.wrote})",
        "Brought(l) == Parts(With(l.n))",
        "MCLoadsElsewhere", "InItsOwnWindows",
    ),
    SpecFaultInjectionTest(
        "E73", "Nothing the code of a dropped load emits to another output lands", "OutputLoads.tla",
        r"/\ UnderWay(l) /\ l.emits > 0 /\ writeLock = 0 /\ OfTheLastRun(l)",
        r"/\ l.emits > 0 /\ writeLock = 0 /\ OfTheLastRun(l)",
        "MCLoadsElsewhereAgain", "DroppedGivesNothing",
    ),
    SpecFaultInjectionTest(
        "E74", "nor what it emits once a write from outside dropped it", "OutputLoads.tla",
        r"/\ UnderWay(l) /\ l.emits > 0 /\ writeLock = 0 /\ OfTheLastRun(l)",
        r"/\ l.emits > 0 /\ writeLock = 0 /\ OfTheLastRun(l)",
        "MCLoadsElsewhereDrop", "DroppedGivesNothing",
        more=(('    /\\ out[l.n].held.by = "run"\n    /\\ ~host.cancelled', r"    /\ ~host.cancelled"),),
    ),
    SpecFaultInjectionTest(
        "E75", "The code of a load emits to other outputs only while its run is the last", "OutputLoads.tla",
        """    /\\ out[l.n].held.by = "run"
    /\\ ~host.cancelled
    /\\ ~handed.on
""",
        "",
        "MCLoadsElsewhereRerun", "SupersededDiscarded",
    ),
    SpecFaultInjectionTest(
        "E78", "An output that a host-node's disposal would fail is failed by it, not disposed of", "OutputLoads.tla",
        """after == [told EXCEPT ![n] = [In(@, "ghost") EXCEPT !.inherits = FALSE, !.held = NoLoads, !.shown = "ghost"]]""",
        r"""after == [m \in Names |-> IF m \in With(n) THEN [In(told[m], "ghost") EXCEPT !.inherits = FALSE, !.held = NoLoads, !.shown = "ghost"] ELSE told[m]]""",
        "MCLoadsDisposeMask", "ItsOwn",
    ),
    SpecFaultInjectionTest(
        "E79", "Under `disposed: FAIL`, a host-node's disposal goes on failing such an output though the host-node had failed before", "OutputLoads.tla",
        "ELSE Inherited(out, GhostFails)",
        r"""ELSE Inherited(out, GhostFails /\ State(out[0]) # "failed")""",
        "MCLoadsDisposeWrite", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E80", "A node that has no run to make shows what it is by itself once its parents fail it no more, without a run", "OutputLoads.tla",
        r"/\ IF OwesARun THEN Due",
        r"/\ IF TRUE THEN Due",
        "MCLoadsParents", "RecoversPrecisely",
    ),
    SpecFaultInjectionTest(
        "E81", "A write or an emit of the value there reaches no reader of it", "OutputLoads.tla",
        r"""IF v # out[n].val THEN Parts({n}) ELSE""",
        r"""IF TRUE THEN Parts({n}) ELSE""",
        "MCLoadsEqual", "EqualPropagatesNothing",
    ),
    SpecFaultInjectionTest(
        "E82", "A landing of the value there reaches no reader of it", "OutputLoads.tla",
        r""" \ IF l.equal THEN {<<l.n, "value">>} ELSE {}
\* The poll""",
        r"""
\* The poll""",
        "MCLoadsEqual", "EqualPropagatesNothing",
    ),
    SpecFaultInjectionTest(
        "E83", "A poll that ends a wait with the value there tells the readers of the state alone", "OutputLoads.tla",
        r"""# out[n].shown} \X {"state"})""",
        r"""# out[n].shown} \X {"value", "state"})""",
        "MCLoadsEqual", "EqualPropagatesNothing",
    ),
    SpecFaultInjectionTest(
        "E84", "A write of the value there that ends a wait tells the readers of the state", "OutputLoads.tla",
        r"""IF out[n].phase # "ready" THEN {<<n, "state">>} ELSE {}""",
        r"""{}""",
        "MCLoadsEqual", "Independent",
    ),
    SpecFaultInjectionTest(
        "E86", "An emit or a write of what an output holds from `init` or its default is an equal one", "OutputLoads.tla",
        r"IF v # out[n].val THEN Parts({n}) ELSE",
        r"IF v # out[n].val \/ ~out[n].given THEN Parts({n}) ELSE",
        "MCLoadsEqualDispose", "EqualPropagatesNothing",
    ),
    SpecFaultInjectionTest(
        "E87", "It ends the output's wait for a first value all the same", "OutputLoads.tla",
        """Written(x, v) == [In(x, "ready")""",
        r"""Written(x, v) == [In(x, IF v = x.val /\ ~x.given /\ x.phase = "pending" THEN "pending" ELSE "ready")""",
        "MCLoadsEqualFails", "PendingHasCause",
    ),
    SpecFaultInjectionTest(
        "E88", "A parents' failure stops no run", "OutputLoads.tla",
        r"""ELSE host
       /\ handed' = IF joins""",
        r"""ELSE IF parent'.failed THEN Superseded(host) ELSE host
       /\ handed' = IF joins""",
        "MCLoadsFailWithHost", "FailuresEndNothing",
    ),
    SpecFaultInjectionTest(
        "E91", "The host-node's own value from the code of a load ends the failure its outputs have from it", "OutputLoads.tla",
        "out' = Followed(n, [out EXCEPT ![n] = [Written(@, Number) EXCEPT !.input = l.input]])",
        "out' = [out EXCEPT ![n] = [Written(@, Number) EXCEPT !.input = l.input]]",
        "MCLoadsElsewhereOwn", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E94", "A host-node whose load failed, but that waits for a later write, has not failed", "OutputLoads.tla",
        r"""/\ out' = Followed(l.n, [out EXCEPT ![l.n] = Given(@, l, "last", v)])""",
        r"""/\ out' = (IF l.n = 0 /\ l.fails THEN Inherited([out EXCEPT ![l.n] = Given(@, l, "last", v)], TRUE) ELSE Followed(l.n, [out EXCEPT ![l.n] = Given(@, l, "last", v)]))""",
        "MCLoadsOwnFails", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E95", "A disposal reruns nobody", "OutputLoads.tla",
        r"""/\ writer' = IF n = 0 THEN {m \in FailWithHost : ~IsGhost(m)} \X {"state"} ELSE {}""",
        r"""/\ writer' = Parts(With(n))""",
        "MCLoadsDispose", "DisposalRerunsNobody",
    ),
    SpecFaultInjectionTest(
        "E96", "What a body emitted in the poll its node is disposed in is delivered", "OutputLoads.tla",
        r"""moved == host.changed \cup""",
        r"""moved == (IF IsGhost(0) THEN {} ELSE host.changed) \cup""",
        "MCLoadsEqualDispose", "ReadersCurrent",
    ),
    SpecFaultInjectionTest(
        "E97", "and so is a wait that it ended with the value there", "OutputLoads.tla",
        r"""THEN [host EXCEPT !.cancelled = TRUE, !.first = FALSE, !.serves = {}]""",
        r"""THEN [host EXCEPT !.cancelled = TRUE, !.first = FALSE, !.serves = {},
                                               !.changed = {c \in @ : <<c[1], "value">> \in @}]""",
        "MCLoadsEqualDispose", "ReadersCurrent",
    ),
    SpecFaultInjectionTest(
        "E98", "The loads of a block that never ran start as its node is disposed of", "OutputLoads.tla",
        r"loads' = HandedOn(Starting({Window}), out')",
        r"loads' = HandedOn(loads, out')",
        "MCLoadsUnstarted", "EachHasATask",
    ),
    SpecFaultInjectionTest(
        "E99", "and with the run that is left of it once a write has put an end to it", "OutputLoads.tla",
        r"/\ loads' = Starting(entries \cup handed.windows)",
        r"/\ UNCHANGED loads",
        "MCLoadsUnstarted", "EachHasATask",
    ),
    SpecFaultInjectionTest(
        "E100", "A failure that may end keeps a disposed parent's last item for the run it holds back", "OutputLoads.tla",
        r"HeldBack == parent.failed /\ ~parent.forGood /\ OwesARun",
        r"HeldBack == FALSE",
        "MCLoadsLastItem", "LastChangeReaches",
    ),
    SpecFaultInjectionTest(
        "E101", "and one that can't end keeps nothing", "OutputLoads.tla",
        r"HeldBack == parent.failed /\ ~parent.forGood /\ OwesARun",
        r"HeldBack == parent.failed /\ OwesARun",
        "MCLoadsLastItem", "ItemLetGo",
    ),
    SpecFaultInjectionTest(
        "E102", "A second disposal of the parent lets go of nothing", "OutputLoads.tla",
        r"""/\ ParentsEnd /\ parent.item = "kept" /\ parent' = parent""",
        r"""/\ ParentsEnd /\ parent.item = "kept" /\ parent' = [parent EXCEPT !.item = "gone"]""",
        "MCLoadsLastItem", "RunsOnTheItem",
    ),
    SpecFaultInjectionTest(
        "E103", "The item stays while a run on the last change is due", "OutputLoads.tla",
        r"/\ ~InFlight /\ entries = {} /\ ~handed.on /\ ~rerun",
        r"/\ ~InFlight /\ ~handed.on /\ ~rerun",
        "MCLoadsLastItem", "RunsOnTheItem",
    ),
    SpecFaultInjectionTest(
        "E104", "A run yet to begin doesn't, while the parents fail the node", "OutputLoads.tla",
        r"""/\ IF parent.failed
       THEN /\ Release""",
        r"""/\ IF FALSE
       THEN /\ Release""",
        "MCLoadsParents", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E105", "No write ends the failure an output has from its host-node", "OutputLoads.tla",
        "!.given = TRUE, !.held = NoLoads]",
        "!.given = TRUE, !.held = NoLoads, !.inherits = FALSE]",
        "MCLoadsDisposeWrite", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E106", "A Pending that a failure hid shows once the first poll of the load awaited since has ended", "OutputLoads.tla",
        "EXCEPT !.held = held, !.showable = FALSE]",
        "EXCEPT !.held = held]",
        "MCLoadsParents", "FirstPollShows",
    ),
    SpecFaultInjectionTest(
        "E107", "A landing that ends a failure leaves the node Pending where a later write is to come", "OutputLoads.tla",
        'IF x.held.waits.t # 0 THEN "pending"',
        'IF x.held.waits.t # 0 THEN (IF x.phase = "failed" THEN "ready" ELSE x.phase)',
        "MCLoadsOwnRuns", "LatestStands",
    ),
    SpecFaultInjectionTest(
        "E108", "A run still in flight as the parents recover is not made again, though the one before it failed", "OutputLoads.tla",
        r"OwesARun == host.input # parent.input \/ (~InFlight /\ FailedByItself)",
        r"OwesARun == host.input # parent.input \/ FailedByItself",
        "MCLoadsFailWithHost", "RecoversPrecisely",
    ),
    SpecFaultInjectionTest(
        "E109", "A value of an earlier run's load ends no failure of the run after it", "OutputLoads.tla",
        'ELSE IF waitsOn THEN x.phase ELSE "ready"',
        r'ELSE IF waitsOn /\ x.phase # "failed" THEN x.phase ELSE "ready"',
        "MCLoadsOwnRuns", "LatestStands",
    ),
    SpecFaultInjectionTest(
        "E110", "A run in flight goes on as the parents recover, and the node inherits their failure no more", "OutputLoads.tla",
        "FailsNoMore == IF InFlight THEN Followed(0, [out EXCEPT ![0].inherits = FALSE]) ELSE out",
        "FailsNoMore == out",
        "MCLoadsParents", "InheritsWhileItFails",
    ),
    SpecFaultInjectionTest(
        "E111", "What a run's first poll hands over is first polled in the windows the run serves", "OutputLoads.tla",
        "!.serves = @ \\cup ws, !.made = l.serves \\cup ws,\n",
        "!.serves = {Window}, !.made = {Window},\n",
        "MCLoadsSupersede", "SettlesWithTheChange",
        more=((r"waiting' = waiting \cup IF first THEN {}", r"waiting' = waiting \cup IF first /\ starting = {} THEN {}"),),
    ),
    SpecFaultInjectionTest(
        "E112", "What a load's first poll hands over is first polled in that poll's windows", "OutputLoads.tla",
        r"started(k) == [k EXCEPT !.stage",
        r"started(k) == IF k \in handedOver THEN [k EXCEPT !.stage = "
        '"running", '
        r"!.serves = {Window}, !.made = {Window}, !.from = 0] ELSE [k EXCEPT !.stage",
        "MCLoadsNested", "SettlesWithTheChange",
        more=((r"/\ IF first THEN UNCHANGED windowV", r"/\ IF first /\ next \cap handedOver = {} THEN UNCHANGED windowV"),),
    ),
    SpecFaultInjectionTest(
        "E113", "What the code of a load emits to another output lands though the run's body has panicked since", "OutputLoads.tla",
        r"/\ out' = Followed(n, [out EXCEPT ![n] = [Written(@, Number) EXCEPT !.input = l.input]])",
        r"""/\ out' = IF out[0].phase = "failed" THEN out ELSE Followed(n, [out EXCEPT ![n] = [Written(@, Number) EXCEPT !.input = l.input]])""",
        "MCLoadsElsewhereFails", "AtRest",
    ),
]


def apply(fi_test: SpecFaultInjectionTest, text: str) -> str:
    """`text` with every replacement of `fi_test` made; raises ValueError if an old text is not there once."""
    for old, new in ((fi_test.old, fi_test.new), *fi_test.more):
        count: int = text.count(old)
        if count != 1:
            raise ValueError(f"{fi_test.id}: {count} occurrences in {fi_test.file} of {old!r}")
        text = text.replace(old, new)
    return text


def inject(fi_test: SpecFaultInjectionTest, dest: Path) -> Path:
    """Copies docs/tla into `dest` with `fi_test`'s fault and returns `dest`; models are under dest/models."""
    shutil.copytree(TLA, dest, dirs_exist_ok=True)
    spec: Path = dest / fi_test.file
    spec.write_text(apply(fi_test, (TLA / fi_test.file).read_text(encoding="utf-8")), encoding="utf-8", newline="\n")
    return dest


def violation(output: str) -> str | None:
    """The property TLC's output reports violated, `temporal properties` if it does not name it, None if none."""
    if SPEC_ERROR.search(output):
        return None
    named: re.Match[str] | None = VIOLATED.search(output)
    if named:
        return next(group for group in named.groups() if group)
    if "Temporal properties were violated" in output:
        return TEMPORAL
    if "Deadlock reached" in output:
        return "deadlock"
    error: re.Match[str] | None = re.search(r"^Error: (.*)$", output, re.M)
    return f"Error: {error.group(1)}" if error else None


def temporal_names(models: Path, model: str) -> list[str]:
    """The PROPERTIES of `model` that are not action properties, which TLC would name."""
    cfg: str = (models / f"{model}.cfg").read_text(encoding="utf-8")
    found: re.Match[str] | None = re.search(r"^PROPERTIES\s+(.*)$", cfg, re.M)
    if not found:
        return []
    specs: str = "".join(p.read_text(encoding="utf-8") for p in models.parent.glob("*.tla"))
    return [name for name in found.group(1).split()
            if not re.search(rf"^{name}\s*==\s*\[\]\[", specs, re.M)]



def tlc(models: Path, model: str, minutes: float | None, heap: int) -> tuple[str, float]:
    """TLC's output on `model` in `models`, one worker, at most `heap` % of memory; and its seconds."""
    started: float = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="tlc-states-") as states:
        command: list[str] = [
            "java", "-XX:+UseParallelGC", f"-XX:MaxRAMPercentage={heap}", "-DTLA-Library=..", "-cp", str(jar()),
            # A small fingerprint set and a share of the heap, as several runs may share the machine (--jobs).
            "tlc2.TLC", "-workers", "1", "-fpmem", "0.0625", "-metadir", states, model,
        ]
        proc: subprocess.Popen[str] = subprocess.Popen(
            command, cwd=models, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
            errors="replace",
        )
        output: str
        try:
            output = proc.communicate(timeout=minutes * 60 if minutes else None)[0]
        except subprocess.TimeoutExpired:
            proc.kill()
            output = proc.communicate()[0] + f"\n(stopped after {minutes} minutes)\n"
    return output, time.monotonic() - started


@dataclass(frozen=True)
class Outcome:
    model: str
    violated: str | None
    states: str
    seconds: float
    note: str


def heap_share(jobs: int) -> int:
    """The percentage of memory each of `jobs` TLC processes may take: together what one alone may."""
    return max(10, HEAP // jobs)


def check(fi_test: SpecFaultInjectionTest, model: str, minutes: float | None, heap: int) -> Outcome:
    """Runs TLC on `model` with `fi_test`'s fault and reports what it found."""
    with tempfile.TemporaryDirectory(prefix=f"tla-{fi_test.id}-") as tmp:
        dest: Path = inject(fi_test, Path(tmp) / "tla")
        named: re.Match[str] | None = NAME.fullmatch(model)
        # MODEL/D is searched to depth D through the module tlc.py writes for it.
        module: str = shallow(named[1], named[2], dest / "models") if named and named[2] else model
        output: str
        seconds: float
        output, seconds = tlc(dest / "models", module, minutes, heap)
        found: str | None = violation(output)
        if found == TEMPORAL:
            names: list[str] = temporal_names(dest / "models", module)
            found = names[0] if len(names) == 1 else f"{TEMPORAL} ({' '.join(names)})"
        counts: list[str] = STATES.findall(output)
        note: str = ""
        if SPEC_ERROR.search(output):
            note = "the spec with the fault does not parse"
        elif "stopped after" in output:
            note = "timed out"
        elif found is None and "No error has been found" not in output:
            note = "TLC did not finish: " + " | ".join(output.strip().splitlines()[-3:])
    return Outcome(model, found, counts[-1] if counts else "?", seconds, note)


def against_tier(
    fi_test: SpecFaultInjectionTest, rows: list[str], minutes: float | None, heap: int,
) -> tuple[Outcome | None, int, float]:
    """The first of `rows`, its own model's first, that catches `fi_test`; how many ran, and their seconds in all."""
    ordered: list[str] = sorted(rows, key=lambda r: r.split("/")[0] != fi_test.model)
    spent: float = 0.0
    for ran, row in enumerate(ordered, start=1):
        out: Outcome = check(fi_test, row, minutes, heap)
        spent += out.seconds
        if out.violated is not None and not out.note:
            return out, ran, spent
    return None, len(ordered), spent


def tier_main(chosen: list[SpecFaultInjectionTest], tiers: list[str], jobs: int, minutes: float | None) -> int:
    """Prints which row of the tiers catches each FI test, then the share caught."""
    rows: list[str] = [name for name, row in read_counts().items() if row[2] in tiers]
    jar()  # once, before the runs that share it start
    missed: list[str] = []
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        runs: dict[Future[tuple[Outcome | None, int, float]], SpecFaultInjectionTest] = {
            pool.submit(against_tier, t, rows, minutes, heap_share(jobs)): t for t in chosen
        }
        for done in as_completed(runs):
            fi_test: SpecFaultInjectionTest = runs[done]
            out, ran, spent = done.result()
            if out is None:
                missed.append(fi_test.id)
                print(f"{fi_test.id:4} missed by all {ran} rows ({spent:.0f} s): {fi_test.what}", flush=True)
            else:
                print(f"{fi_test.id:4} caught by {out.model:23} {out.violated:22} {out.states:>9} states, "
                      f"row {ran}, {spent:.0f} s", flush=True)
    caught: int = len(chosen) - len(missed)
    print(f"{'+'.join(tiers)} tier: {caught} of {len(chosen)} FI tests caught ({caught / max(len(chosen), 1):.0%})"
          + (f"; missed: {' '.join(sorted(missed))}" if missed else ""))
    return 0


def enabled() -> list[SpecFaultInjectionTest]:
    """The FI tests whose spec is not disabled."""
    specs: set[str] = {disabled.part for disabled in DISABLED}
    return [t for t in FAULT_INJECTION_TESTS if t.file not in specs]


def print_disabled() -> None:
    """A line for each disabled spec: how many FI tests it takes out, and why."""
    for disabled in DISABLED:
        count: int = sum(t.file == disabled.part for t in FAULT_INJECTION_TESTS)
        print(f"{count} disabled: {disabled.part} ({disabled.reason})", flush=True)


def stale() -> list[str]:
    """Each FI test whose fault can no longer be injected into its spec, or whose id repeats."""
    seen: set[str] = set()
    found: list[str] = []
    for fi_test in FAULT_INJECTION_TESTS:
        if fi_test.id in seen:
            found.append(f"{fi_test.id}: the id repeats")
        seen.add(fi_test.id)
    for fi_test in enabled():
        try:
            apply(fi_test, (TLA / fi_test.file).read_text(encoding="utf-8"))
        except ValueError as error:
            found.append(str(error))
    return found


def main(argv: list[str]) -> int:
    idle: list[str] = [d.part for d in DISABLED if d.part not in {t.file for t in FAULT_INJECTION_TESTS}]
    for part in idle:
        print(f"disabled spec {part} has no FI test", file=sys.stderr)
    if idle:
        return 1
    if "--check" in argv:
        print_disabled()
        problems: list[str] = stale()
        for problem in problems:
            print(f"stale FI test {problem}")
        return 1 if problems else 0
    known: set[str] = {t.id for t in FAULT_INJECTION_TESTS}
    ids: list[str] = []
    models: list[str] = []
    minutes: float | None = None
    after_models: bool = False
    listing: bool = False
    tiers: list[str] = []
    jobs: int = 1
    args: list[str] = list(argv)
    while args:
        arg: str = args.pop(0)
        if arg == "--list":
            listing = True
        elif arg == "--models":
            after_models = True
        elif arg == "--minutes":
            minutes = float(args.pop(0))
        elif arg == "--tier" and args:
            tiers = args.pop(0).split(",")
        elif arg == "--jobs" and args and args[0].isdigit():
            jobs = max(1, int(args.pop(0)))
        elif arg.startswith("-"):
            print(f"unknown option {arg}", file=sys.stderr)
            return 2
        elif arg in known or not after_models:
            ids.append(arg)
        else:
            models.append(arg)
    unknown: list[str] = [i for i in ids if i not in known]
    unknown += [f"model {x}" for x in models
                if not ((named := NAME.fullmatch(x)) and (TLA / "models" / f"{named[1]}.cfg").is_file())]
    if unknown:
        print(f"unknown: {' '.join(unknown)}", file=sys.stderr)
        return 2
    chosen: list[SpecFaultInjectionTest] = [t for t in FAULT_INJECTION_TESTS if not ids or t.id in ids]
    if listing:
        for fi_test in chosen:
            if fi_test.id in ids or fi_test in enabled():
                apply(fi_test, (TLA / fi_test.file).read_text(encoding="utf-8"))
            mark: str = "" if fi_test.caught else f"  (missed: {fi_test.reason})"
            print(f"{fi_test.id:4} {fi_test.model:22} {fi_test.fails:22} {fi_test.what}{mark}")
        return 0
    if not ids:
        print_disabled()
        chosen = enabled()
    if tiers:
        return tier_main(chosen, tiers, jobs, minutes)
    failed: bool = False
    if jobs > 1:
        jar()  # once, before the runs that share it start
    pairs: list[tuple[SpecFaultInjectionTest, str]] = [(t, model) for t in chosen for model in models or [t.model]]
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        runs: dict[Future[Outcome], SpecFaultInjectionTest] = {
            pool.submit(check, t, model, minutes, heap_share(jobs)): t for t, model in pairs
        }
        for done in as_completed(runs):
            finished: SpecFaultInjectionTest = runs[done]
            out: Outcome = done.result()
            model: str = out.model
            caught: bool = out.violated is not None and not out.note
            own: bool = model == finished.model
            prop: str = out.violated or "-"
            if caught and own and out.violated != finished.fails:
                prop += f" (the table says {finished.fails})"
            extra: str = f" [{out.note}]" if out.note else ""
            if own and not caught and not finished.caught:
                extra += f" [expected: {finished.reason}]"
            failed |= own and finished.caught and not caught
            print(f"{finished.id:4} {model:22} {'caught' if caught else 'missed':6} {prop:22} "
                  f"{out.states:>10} states {out.seconds:7.1f} s{extra}", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
