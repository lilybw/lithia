#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Replays the rules the mutation tables of docs/tla/README.md undo, each in a copy of docs/tla, and
checks that TLC finds a violation on the row's model. The working tree is never changed.

  tla_mutations.py [--check] [--list] [--minutes M] [--models MODEL... | --tier TIER --jobs N] [ID ...]

`--check` names each mutation whose text a spec no longer holds once, and exits 1 if there is one;
`--list` checks that every mutation applies and prints it; `--models` checks each mutation against those
models instead of its own (an argument naming a mutation is an ID wherever it stands); `--tier` runs each
mutation on the models of counts.tsv's tiers until one catches it, its own model's rows first, N mutations
at a time, and reports how many the tier catches; `--minutes` stops TLC after M. Exits 1 if a mutation
that should be caught is not caught by its own model. The jar is TLA_TOOLS, else target/tla2tools.jar,
fetched if missing; TLC runs with one worker.

IDs follow the tables: S1-S22 the 2026-12-01 table of Scheduling (which supersedes the two before
it; no S9: the yield it undid is gone), S23-S31 the OneEnd and CutOff table, S32-S36 the absorbed-change table, S37-S45 the sub-node
tables, L1-L9 the three tables of Lifetimes, S46-S59 and L10-L20 the tables of rules for the models
none of those names (no S56: it duplicated S42), S60-S63 the outputs table, S64-S70 the ParentFilter
table, S71 the self-reflow table, S72 the seed-hold table, S73 the stamped-apart table, S74-S81 the
flicker-suppression table, L21-L22 the TrustStarts table, L23-L31 the counted-support table (no L24 or
L25: the fall's help they undid is gone), L32-L35 the cascade mark's, L36-L38 the run tasks', S82-S86 the
emitters table, S90-S92 the stopped-runs table, S93-S100 the waiting-input table and L114-L120 the table of rules in
the engine's steps.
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
from tlc import NAME, jar, read_counts, shallow  # noqa: E402  (tlc.py beside this script)

ROOT: Path = Path(__file__).resolve().parents[2]
TLA: Path = ROOT / "docs/tla"
VIOLATED: re.Pattern[str] = re.compile(
    r"^Error: (?:Invariant (\w+) is violated|Action property (\w+) is violated|Temporal property (\w+) was violated)", re.M
)
TEMPORAL: str = "temporal properties"
SPEC_ERROR: re.Pattern[str] = re.compile(r"\*\*\* Parse Error|Semantic errors:|\*\*\* Errors:|Lexical error", re.M)
STATES: re.Pattern[str] = re.compile(r"([\d,]+) distinct states found")


@dataclass(frozen=True)
class SpecMutation:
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


def lines(*parts: str) -> str:
    """Joins `parts` with newlines: one replacement spanning several lines of a spec."""
    return "\n".join(parts)


# The seed's re-framing of an unframed wave (SeedStep), undone: the wave is taken and forgotten.
SEED_REFRAME: tuple[tuple[str, str], ...] = (
    (r"/\ plan' = [plan EXCEPT ![p] = @ \cup {[f |-> w.s, e |-> e, ca |-> w.ca, wr |-> {}] : w \in RS}]",
     r"/\ plan' = plan"),
    (r"LET again == UNION {{<<w.s, c, e>> : c \in Kids(w.s, w.ca)} : w \in RS} IN", r"LET again == {} IN"),
)

MUTATIONS: list[SpecMutation] = [
    # Scheduling: the 2026-12-01 table, every rule on the current models.
    SpecMutation(
        "S1", "Waits count each release a parent owes (finding 1)", "Scheduling.tla",
        "![c][e].w[a] = @ + 1, ![c][e].rn = FALSE]\n", "![c][e].w[a] = 1, ![c][e].rn = FALSE]\n",
        "MCSharedTarget", "NoStuckWait",
        more=((r"![c][e].w[a] = @ + 1, ![c][e].rn = FALSE, ![c][e].fm = TRUE]",
               r"![c][e].w[a] = 1, ![c][e].rn = FALSE, ![c][e].fm = TRUE]"),),
    ),
    SpecMutation(
        "S2", "A successor releases with its predecessor's stamp (finding 2)", "Scheduling.tla",
        r"IF first /\ it > 0 /\ ~sv[e].rel THEN [sv[e] EXCEPT !.ca = Max(@, it)] ELSE sv[e]]]", "sv[e]]]",
        "MCCutChain", "ScopeConsistent",
    ),
    SpecMutation(
        "S3", "An absorbed change joins the run in flight (finding 4)", "Scheduling.tla",
        r"THEN IF en0.nw > 0 /\ Unreleased(sx)", r"THEN IF en0.nw > 0 /\ Unreleased(sx) /\ ~sx.run.on",
        "MCAbsorb", "AbsorbedReleased",
    ),
    SpecMutation(
        "S4", "A late failure tells the children", "Scheduling.tla",
        r"![p].fl = cur /\ ~loc[p].first]", r"![p].fl = FALSE]",
        "MCRecover", "ResilienceConsistent",
    ),
    SpecMutation(
        "S5", "An absorbed change joins a handover", "Scheduling.tla",
        r"THEN IF en0.nw > 0 /\ Unreleased(sx)", r"THEN IF en0.nw > 0 /\ Unreleased(sx) /\ sx.run.on",
        "MCWhole", "AbsorbedReleased",
    ),
    SpecMutation(
        "S6", "A walk skips a ghost parent", "Scheduling.tla",
        r"IF c \in ghost \/ a \in ghost", r"IF c \in ghost",
        "MCDispose", "NoStuckWait",
    ),
    SpecMutation(
        "S7", "Survivors rerun", "Scheduling.tla",
        r"LET rr == {c \in loc[p].rr : c \notin ghost}  e == nextE IN", r"LET rr == {}  e == nextE IN",
        "MCDispose", "ResilienceConsistent",
    ),
    SpecMutation(
        "S8", "A whole node's run waits while an entry of it does", "Scheduling.tla",
        r"try == ~s.run.on /\ ~WholeWait(n, s) /\ st", r"try == ~s.run.on /\ st",
        "MCWhole", "WholeTogether",
    ),
    SpecMutation(
        "S10", "A gated node does not start", "Scheduling.tla",
        r'/\ st # "gated" /\ DOMAIN served', r"/\ DOMAIN served",
        "MCCreator", "CreatorFirst",
    ),
    SpecMutation(
        "S11", "Settling, joining and finishing wake gated nodes", "Scheduling.tla",
        r"w0 == [w EXCEPT !.rs = @ \cup s.gt,", r"w0 == [w EXCEPT !.rs = @,",
        "MCCreator", "Progress",
        more=(
            (r"s2, [w EXCEPT !.rs = @ \cup s.gt,", r"s2, [w EXCEPT !.rs = @,"),
            (lines(r"         /\ rs' = [rs EXCEPT ![p] = @ \cup s.gt]", r"         /\ IF r.restart /\ ~sh"),
             lines(r"         /\ rs' = rs", r"         /\ IF r.restart /\ ~sh")),
        ),
    ),
    SpecMutation(
        "S12", "A reflow makes its node run", "Scheduling.tla",
        r"IF ~(en0.fo \/ en0.rf \/ en0.nw > ranAt[n])", r"IF ~(en0.fo \/ en0.nw > ranAt[n])",
        "MCReflowBack", "ReflowRan",
    ),
    SpecMutation(
        "S13", "A shutdown tells the children of the dropped run's propagation windows", "Scheduling.tla",
        r"ChildDelTo(p, IF n \in ghost THEN {} ELSE loc[p].snap,", r"ChildDelTo(p, {},",
        "MCShutdown", "ResilienceConsistent",
    ),
    SpecMutation(
        "S14", "A node decides nothing before its seed", "Scheduling.tla",
        r"    ELSE IF n \in unseeded THEN <<s, w>>" + "\n", "",
        "MCCreate", "SeededFirst",
    ),
    SpecMutation(
        "S15", "Linking opens entries in the propagation windows a parent still owes", "Scheduling.tla",
        r"LinkEps(c) == {e \in PropagationWindow : \E q \in Parents[c] : OwesPropagationWindow(q, e)}", r"LinkEps(c) == {}",
        "MCCreateFramed", "ScopeConsistent",
    ),
    SpecMutation(
        "S16", "A poll's creations are delivered with its batch", "Scheduling.tla",
        r'![p].cs = {<<x, "first">> : x \in newN} \cup ', r"![p].cs = ",
        "MCCreateRun", "Progress",
    ),
    SpecMutation(
        "S17", "A keyed node waits until its creator's run reclaims it", "Scheduling.tla",
        r"ELSE IF n \in ghost \/ ~DecidesFor(cr, n) THEN", r"ELSE IF n \in ghost \/ ~Decides(cr) THEN",
        "MCKeyedRerun", "CreatorFirst",
    ),
    SpecMutation(
        "S18", "A reclaim with new captures reruns its node", "Scheduling.tla",
        r' \cup {<<x, "refresh">> : x \in {y \in chd : ~OwesRun(y)}}]', "]",
        "MCKeyedRerun", "RefreshRan",
    ),
    SpecMutation(
        "S19", "A write cancels the block's run", "Scheduling.tla",
        r"/\ run' = IF Stops(s, ch) /\ run[s].on THEN [run EXCEPT ![s].cx = TRUE] ELSE run", r"/\ run' = run",
        "MCBlock", "BlocksStop",
    ),
    SpecMutation(
        "S20", "A run start closes a stopped block's propagation windows", "Scheduling.tla",
        r"stop == n \in ghost \/ n \in killed", r"stop == n \in ghost",
        "MCBlock", "BlocksStop",
    ),
    SpecMutation(
        "S21", "A deferred function fires once its propagation window has settled", "Scheduling.tla",
        r"Fire(q) == o = 0 /\ \E j", r"Fire(q) == \E j",
        "MCDefer", "DeferAfterChanges",
    ),
    SpecMutation(
        "S22", "A deferred function holds a scope token until its writes are delivered", "Scheduling.tla",
        r"scope' = scope + 1 + Cardinality(ds)", r"scope' = scope + 1",
        "MCDefer", "TreeCounts",
    ),
    # Scheduling: the OneEnd and CutOff table.
    SpecMutation(
        "S23", "The one-step end wakes the nodes the run gated", "Scheduling.tla",
        r"                                     !.rs = @ \cup s.gt," + "\n", r"                                     !.rs = @," + "\n",
        "MCCreatorFramed", "Progress",
    ),
    SpecMutation(
        "S24", "The one-step end queues a follow-up run (D2)", "Scheduling.tla",
        r"follow == /\ ~WholeWait(n,", r"follow == FALSE /\ ~WholeWait(n,",
        "MCReflowSync", "Progress",
    ),
    SpecMutation(
        "S25", "A link frames the waves under way at its parents' roots again (Case N)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutJoin", "NoGlitch",
    ),
    SpecMutation(
        "S26", "Both re-framings, on a link and on a seed: the wave is only forgotten", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutChild", "NoGlitch",
        more=SEED_REFRAME,
    ),
    SpecMutation(
        "S27", "A seed frames the wave of its node's root again", "Scheduling.tla",
        SEED_REFRAME[0][0], SEED_REFRAME[0][1],
        "MCCutKeyed", "NoGlitch",
        more=SEED_REFRAME[1:],
    ),
    SpecMutation(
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
    SpecMutation(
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
    SpecMutation(
        "S30", "An uncounted release opens an entry for a child whose resilience sees failures", "Scheduling.tla",
        r" \/ c \in FailAny \cup FailAll)", ")",
        "MCCutFail", "ResilienceConsistent",
    ),
    SpecMutation(
        "S31", "A seed that upgrades a runnable entry decides it again after framing", "Scheduling.tla",
        r"[Mod(@) EXCEPT !.rn = FALSE, !.hd = hold]", r"[Mod(@) EXCEPT !.hd = hold]",
        "MCCutReflow", "NoStuckWait",
    ),
    # Lifetimes: keyed nodes, holdovers and disposal.
    # The table of 2026-12-01's absorbed-change review (rc.2), on the spec with ChangesSeen.
    SpecMutation(
        "S32", "An uncounted release opens an entry while the child's version is newer than its change (1)",
        "Scheduling.tla",
        r"(ca > 0 /\ (Unreleased(NS(c)) \/ version[c] > ca))", r"(ca > 0 /\ Unreleased(NS(c)))",
        "MCCutChain", "AbsorbedReleased",
    ),
    SpecMutation(
        "S33", "An entry a run takes or joins releases with a newer version (2)", "Scheduling.tla",
        r"EntCa(n, en) == IF en.nw > 0 /\ version[n] > en.nw THEN Max(en.ca, version[n]) ELSE en.ca",
        r"EntCa(n, en) == en.ca",
        "MCCutChain", "AbsorbedReleased",
    ),
    SpecMutation(
        "S34", "An uncounted release opens an entry while a run or handover of the child owes a propagation window",
        "Scheduling.tla",
        r"(ca > 0 /\ (Unreleased(NS(c)) \/ version[c] > ca))", r"(ca > 0 /\ version[c] > ca)",
        "MCCutChain", "AbsorbedReleased",
    ),
    SpecMutation(
        "S35", "An absorbed change joins a handover, unframed", "Scheduling.tla",
        r"THEN IF en0.nw > 0 /\ Unreleased(sx)", r"THEN IF en0.nw > 0 /\ Unreleased(sx) /\ sx.run.on",
        "MCCutAbsorb", "AbsorbedReleased",
    ),
    # The commit-stamp fix (rc.2): a value lands a step before its stamp under Landing.
    SpecMutation(
        "S36", "A value is readable only once its stamp is taken (3, `ReadsStamped`)", "Scheduling.tla",
        "ReadsStamped == TRUE", "ReadsStamped == FALSE",
        "MCLanding", "AbsorbedReleased",
    ),
    # Sub-nodes (spec 7.6): the tables of research/ports' versions and reserved: change stamps, then the state and
    # error stamps, which were status stamps then.
    SpecMutation(
        "S37", "A release to a sub-node reader carries the change of the sub-nodes it reads", "Scheduling.tla",
        lines("Seen(c, q, ca, si) ==", r"    IF Filtered(c, q) /\ ca > 0"),
        lines("Seen(c, q, ca, si) ==", r"    IF FALSE /\ ca > 0"),
        "MCSubNodesDerived", "SubNodesPrecise",
    ),
    SpecMutation(
        "S38", "The same, but no change at all reaches a sub-node reader", "Scheduling.tla",
        r"IF ~brings /\ nw <= RanAt(c) THEN 0 ELSE Min(nw, ca)", r"IF TRUE THEN 0 ELSE Min(nw, ca)",
        "MCSubNodesDerived", "AbsorbedReleased",
    ),
    SpecMutation(
        "S39", "The same", "Scheduling.tla",
        r"IF ~brings /\ nw <= RanAt(c) THEN 0 ELSE Min(nw, ca)", r"IF TRUE THEN 0 ELSE Min(nw, ca)",
        "MCSubNodes", "AbsorbedReleased",
    ),
    SpecMutation(
        "S40", "Recovery compares the stamps of the sub-nodes read", "Scheduling.tla",
        r"force == s.bp /\ (s.st \/ \E q \in Parents[n] : SeenVer(n, q) > ranAt[n])",
        r"force == s.bp /\ (s.st \/ \E q \in Parents[n] : version[q] > ranAt[n])",
        "MCSubNodesRecover", "SubNodesPrecise",
    ),
    SpecMutation(
        "S41", "A release hands none only if the read sub-nodes' change is older than its own, as well as seen",
        "Scheduling.tla",
        r"IF ~brings /\ nw <= RanAt(c) THEN 0", r"IF nw <= RanAt(c) THEN 0",
        "MCSubNodesAsync", "AbsorbedReleased",
    ),
    SpecMutation(
        "S42", "A stabilization raises the carry of the release it rides on", "Scheduling.tla",
        r"Raise(r) == [r EXCEPT !.ca = Max(@, t)]", r"Raise(r) == [r EXCEPT !.ca = @]",
        "MCSubNodesFlickerFail", "ScopeConsistent",
    ),
    SpecMutation(
        "S43", "Every child of a node that stabilizes is filtered", "Scheduling.tla",
        r"Filtered(c, q) == q \in Stabilizes \/ (", r"Filtered(c, q) == FALSE \/ (",
        "MCSubNodesFlickerFail", "SubNodesPrecise",
    ),
    SpecMutation(
        "S44", "A child naming no sub-nodes of a node that stabilizes reads its sub-nodes alone", "Scheduling.tla",
        r"THEN LET nw == Newest(q, EffReads(c, q))", r"THEN LET nw == Newest(q, ReadsOf(c, q))",
        "MCSubNodesFlickerFail", "ScopeConsistent",
    ),
    SpecMutation(
        "S45", "The same", "Scheduling.tla",
        r"THEN LET nw == Newest(q, EffReads(c, q))", r"THEN LET nw == Newest(q, ReadsOf(c, q))",
        "MCSubNodesFlickerSource", "AbsorbedReleased",
    ),
    SpecMutation(
        "L1", "Creation holds no ghost", "Lifetimes.tla",
        r"IF Supportable(n) /\ n \notin ghost THEN", r"IF Supportable(n) THEN",
        "MCDisposal", "GhostsReleased",
    ),
    SpecMutation(
        "L2", "A ghost is never an anchor", "Lifetimes.tla",
        r"AnchorsIn(V) == {n \in V \ ghost : anchors[n] # 0}", r"AnchorsIn(V) == {n \in V : anchors[n] # 0}",
        "MCDisposal", "NoLeak",
    ),
    SpecMutation(
        "L3", "Teardown sweeps the survivors", "Lifetimes.tla",
        r"TearDown(t, F \cup G, (UNION {Desc(f) : f \in F \cup G}) \ (ghost \cup G))", r"TearDown(t, F \cup G, {})",
        "MCDisposal", "NoLeak",
    ),
    SpecMutation(
        "L4", "A run's end sweeps the holdover it releases", "Lifetimes.tla",
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]",
              r"       /\ queue' = [queue EXCEPT ![t] = @ \cup {m \in rel : NeedsSweep(m, live)}]"),
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]", r"       /\ queue' = queue"),
        "MCKeyed", "NoLeak",
    ),
    # Lifetimes: children linked during a teardown.
    SpecMutation(
        "L5", "A teardown disposes of a late child whose parents are all ghosts", "Lifetimes.tla",
        r"O == {c \in late[t] \cap live : c \notin ghost /\ Parents[c] \subseteq ghost}", r"O == {}",
        "MCLateChild", "OrphansDisposed",
    ),
    # Lifetimes: rises and falls without the sweep lock.
    SpecMutation(
        "L6", "A rise without the lock waits for a sweep under way", "Lifetimes.tla",
        r"IF lock = None /\ letGo = {}", r"IF letGo = {}",
        "MCFastRise", "LetGoSound",
    ),
    SpecMutation(
        "L7", "A handle added onto a rise not done takes the lock", "Lifetimes.tla",
        r"CASE anchors[n] # 0 /\ ~(FastRise /\ RisingOf(n)) ->", r"CASE anchors[n] # 0 ->",
        "MCFastRise", "LetGoSound",
    ),
    SpecMutation(
        "L8", "Only a parent that anchors lets a fall skip its sweep, not one support holds", "Lifetimes.tla",
        r"p \notin ghost /\ anchors[p] # 0", r"p \notin ghost /\ (anchors[p] # 0 \/ p \in support)",
        "MCSkip", "NoLeak",
    ),
    SpecMutation(
        "L9", "No fall skips its sweep once a node has been scoped", "Lifetimes.tla",
        r"PlainlySupported(n) == scoped = {} /\ ", r"PlainlySupported(n) == ",
        "MCScopedFast", "NoLeak",
    ),
    # Rules for the models no row above names: a rule each
    # model exists to check, or an earlier row's rule on a model its table names beside the coded one.
    SpecMutation(
        "S46", "A frame that meets an entry already open adds a wait", "Scheduling.tla",
        lines(r"        ELSE IF e \in DOMAIN ent[c] /\ ent[c][e].fm",
              r"        THEN /\ ent' = [ent EXCEPT ![c][e].w[a] = @ + 1, ![c][e].rn = FALSE]"),
        lines(r"        ELSE IF e \in DOMAIN ent[c] /\ ent[c][e].fm", r"        THEN /\ ent' = ent"),
        "MCDiamond", "ScopeConsistent",
    ),
    SpecMutation(
        "S47", "A reflow makes its node run (S12)", "Scheduling.tla",
        r"IF ~(en0.fo \/ en0.rf \/ en0.nw > ranAt[n])", r"IF ~(en0.fo \/ en0.nw > ranAt[n])",
        "MCReflow", "ReflowRan",
    ),
    SpecMutation(
        "S48", "A later poll's item reaches the propagation windows the run served through child windows", "Scheduling.tla",
        r"/\ ChildDel(p, loc[p].snap, Raised(loc[p].ws, TS, t), loc[p].cs, loc[p].own, loc[p].fl, ch)",
        r"/\ ChildDel(p, loc[p].snap, Raised(loc[p].ws, TS, t), loc[p].cs, 0, loc[p].fl, ch)",
        "MCAsyncChain", "ScopeConsistent",
    ),
    SpecMutation(
        "S49", "A release to a sub-node reader carries the change of the sub-nodes it reads (S37)", "Scheduling.tla",
        lines("Seen(c, q, ca, si) ==", r"    IF Filtered(c, q) /\ ca > 0"),
        lines("Seen(c, q, ca, si) ==", r"    IF FALSE /\ ca > 0"),
        "MCSubNodesCut", "SubNodesPrecise",
    ),
    SpecMutation(
        "S50", "A stabilization raises the carry of the release it rides on (S42)", "Scheduling.tla",
        r"Raise(r) == [r EXCEPT !.ca = Max(@, t)]", r"Raise(r) == [r EXCEPT !.ca = @]",
        "MCSubNodesFlickerAsync", "ScopeConsistent",
    ),
    SpecMutation(
        "S51", "A link frames the waves under way at its parents' roots again (S25)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutOutside", "NoGlitch",
    ),
    SpecMutation(
        "S52", "A link frames the waves under way at its parents' roots again (S25)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutJoinBeside", "NoGlitch",
    ),
    SpecMutation(
        "S53", "Both re-framings, on a link and on a seed (S26)", "Scheduling.tla",
        r"Reframed(NewN) == {w \in LinkWaves(NewN) : own[w.e] > 0}", r"Reframed(NewN) == {}",
        "MCCutChildBeside", "NoGlitch",
        more=SEED_REFRAME,
    ),
    SpecMutation(
        "S54", "Only a batch's solo sources go unframed", "Scheduling.tla",
        r"THEN {x \in ws : Solo(x[1])} ELSE {}", r"THEN ws ELSE {}",
        "MCCutMixed", "NoGlitch",
    ),
    SpecMutation(
        "S55", "A node its parents no longer fail is restored", "Scheduling.tla",
        r"s0 == IF s.bp /\ ~force THEN [s EXCEPT !.fd = FALSE, !.bp = FALSE] ELSE s", r"s0 == s",
        "MCResilience", "ResilienceConsistent",
    ),
    SpecMutation(
        "S57", "A settled propagation window starts its cut reruns", "Scheduling.tla",
        r"\E L \in {IF o = 0 THEN SetToSeq(hooks[e]) ELSE <<>>}", r"\E L \in {<<>>}",
        "MCWriteBack", "ScopeConsistent",
    ),
    SpecMutation(
        "S58", "A settled propagation window starts its cut reruns", "Scheduling.tla",
        r"\E L \in {IF o = 0 THEN SetToSeq(hooks[e]) ELSE <<>>}", r"\E L \in {<<>>}",
        "MCBinding", "ScopeConsistent",
    ),
    SpecMutation(
        "S59", "A settled propagation window starts its cut reruns", "Scheduling.tla",
        r"\E L \in {IF o = 0 THEN SetToSeq(hooks[e]) ELSE <<>>}", r"\E L \in {<<>>}",
        "MCCutWriteBack", "ScopeConsistent",
    ),
    SpecMutation(
        "S60", "A write to a feed's output stops nothing", "Scheduling.tla",
        r"Stops(s, ch) == s \in Blocks /\ (s \in Feeds => ch = {OwnValue})", r"Stops(s, ch) == s \in Blocks",
        "MCOutputsFeed", "FeedsRun",
    ),
    SpecMutation(
        "S87", "A write to a feed's own value stops its block", "Scheduling.tla",
        r"Stops(s, ch) == s \in Blocks /\ (s \in Feeds => ch = {OwnValue})", r"Stops(s, ch) == s \in Blocks \ Feeds",
        "MCOutputsFeedOwn", "FeedsRun",
    ),
    SpecMutation(
        "S61", "A superseded run's items and emits are discarded", "Scheduling.tla",
        r"LET pub == chg /\ r.on /\ ~r.cx /\ n \notin ghost", r"LET pub == chg /\ r.on /\ n \notin ghost",
        "MCOutputsWhole", "SupersededDiscarded",
    ),
    SpecMutation(
        "S62", "A reader of an output sees its node's failure, emitted or not", "Scheduling.tla",
        r"FailedFor(c, q) == FailedSeen(q)",
        r"FailedFor(c, q) == FailedSeen(q) /\ (SubNodesOf(q) # {} => \E x \in EffReads(c, q) : Emitted(q, x))",
        "MCOutputsFail", "OutputsFail",
    ),
    SpecMutation(
        "S63", "An entry whose change is newer than its node's run in flight reruns the node", "Scheduling.tla",
        r"IN IF ~(en0.fo \/ en0.rf \/ en0.nw > ranAt[n])",
        r"IN IF ~(en0.fo \/ en0.rf \/ (en0.nw > ranAt[n] /\ ~s.run.on))",
        "MCOutputsWhole", "AbsorbedReleased",
    ),
    # Scheduling: the ParentFilter table (research/rc3-optimizations/subnode-readers).
    SpecMutation(
        "S64", "A write frames and releases only the readers of the sub-nodes it changed", "Scheduling.tla",
        r"ReachIn(c, q, t, cs) == ~ParentFilter \/ q \notin Sources \/ Stabilized(q, t, cs) \/ SeesChange(c, q, t)",
        r"ReachIn(c, q, t, cs) == TRUE",
        "MCSubNodesReachCut", "WritesReachReaders",
    ),
    SpecMutation(
        "S65", "A write frames the list its release goes to", "Scheduling.tla",
        r"DelivFrIn(ws, tg, cs) == UNION {{<<x[1], c, y[1]>> : c \in KidsIn(x[1], x[2], cs)} : x \in Wrote(ws), y \in tg}",
        r"DelivFrIn(ws, tg, cs) == UNION {{<<x[1], c, y[1]>> : c \in Children(x[1])} : x \in Wrote(ws), y \in tg}",
        "MCSubNodesReach", "NoStuckWait",
    ),
    SpecMutation(
        "S66", "A framed write releases the list its framing counted", "Scheduling.tla",
        r"UNION {RelToW(x.f, x.e, x.ca, x.wr, TRUE) : x \in plan[p]}",
        r"UNION {RelTo(x.f, x.e, x.ca, x.wr) : x \in plan[p]}",
        "MCSubNodesReach", "WritesReachReaders",
    ),
    SpecMutation(
        "S67", "A link frames a wave again through the readers its write reached", "Scheduling.tla",
        r"c \in {x \in made \cup NewN : w.s \in Parents[x] /\ Reach(x, w.s, w.ca)}",
        r"c \in {x \in made \cup NewN : w.s \in Parents[x]}",
        "MCSubNodesReachLink", "NoStuckWait",
    ),
    SpecMutation(
        "S68", "A delivery that stabilized a state or an error reaches every child", "Scheduling.tla",
        r"ReachIn(c, q, t, cs) == ~ParentFilter \/ q \notin Sources \/ Stabilized(q, t, cs) \/ SeesChange(c, q, t)",
        r"ReachIn(c, q, t, cs) == ~ParentFilter \/ q \notin Sources \/ SeesChange(c, q, t)",
        "MCSubNodesReachFlicker", "AbsorbedReleased",
    ),
    SpecMutation(
        "S69", "A delivery stabilizes before it frames", "Scheduling.tla",
        r"\/ /\ ~(ParentFilter /\ n \in Sources)", r"\/ /\ TRUE",
        "MCSubNodesReachFlicker", "ScopeConsistent",
    ),
    SpecMutation(
        "S70", "A seed frames a wave again through the readers its write reached", "Scheduling.tla",
        r"LET again == UNION {{<<w.s, c, e>> : c \in Kids(w.s, w.ca)} : w \in RS} IN",
        r"LET again == UNION {{<<w.s, c, e>> : c \in Children(w.s)} : w \in RS} IN",
        "MCSubNodesReachReflow", "NoStuckWait",
    ),
    # Scheduling: a node reflowed from its own body (spec 7.4, Case W).
    SpecMutation(
        "S71", "A node reflowed from its own body reruns only its children", "Scheduling.tla",
        r"SelfOf(ws, n) == {x \in Reflowed(ws) : x[1] = n}", r"SelfOf(ws, n) == {}",
        "MCSelfReflow", "CutsNeedCycles",
    ),
    # Scheduling: a seed holds its entry until its children are framed (spec 7.2, Framing).
    SpecMutation(
        "S72", "A seed's entry is decided only once the seed's children are framed", "Scheduling.tla",
        r"Undecided(en) == Ready(en.w) /\ ~en.rn /\ ~en.hd", r"Undecided(en) == Ready(en.w) /\ ~en.rn",
        "MCReflowTwice", "NoStuckWait",
    ),
    # Scheduling: the state and error stamped apart (spec 3.4, 7.6).
    SpecMutation(
        "S73", "A reader of a node's state or error takes from a release only the change of the stamp it reads",
        "Scheduling.tla",
        r"THEN LET nw == Newest(q, EffReads(c, q))",
        r"THEN LET nw == Newest(q, IF EffReads(c, q) \subseteq StabilizedStamps THEN StabilizedStamps ELSE EffReads(c, q))",
        "MCFlickerApart", "SubNodesPrecise",
    ),
    # Scheduling: flicker suppression (FlickerSuppression, ReadsStabilized; spec 3.4, 7.6, 9.2).
    SpecMutation(
        "S74", "An entry settling with a release stabilizes its node's state", "Scheduling.tla",
        r"s3 == IF RunOwes(s, e) \/ InhOwes(s, e) THEN s2 ELSE [s2 EXCEPT !.sk = StabilizeSk(n, s.fd, s.ps, @)]",
        r"s3 == s2",
        "MCFlickerFail", "StabilizedAtRest",
    ),
    SpecMutation(
        "S75", "A run's poll stabilizes its node's state as it ends (after_poll)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(loc[p].n, failed[loc[p].n], loc[p].n \in passing')", r"/\ stabilized' = stabilized",
        "MCFlickerRecover", "ResilienceConsistent",
    ),
    SpecMutation(
        "S76", "A first poll ending its run in one section stabilizes its node's state (end_first_poll)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(n, s.fd, FALSE)", r"/\ stabilized' = stabilized",
        "MCFlickerFail", "StabilizedAtRest",
    ),
    SpecMutation(
        "S77", "A run start that closes its records stabilizes its node's state (close_served)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(n, fails \/ failed[n], n \in passing')", r"/\ stabilized' = stabilized",
        "MCFlickerDispose", "-",
        caught=False, reason="redundant at this grain: the failure that fails the start reaches the node again as a release, "
        "whose settle stabilizes it; what the stabilization adds is the stamp its releases carry, which "
        "Stabilizes models",
    ),
    SpecMutation(
        "S78", "A retired ghost stabilizes its state (retire's close_served)", "Scheduling.tla",
        r"!.sk = StabilizeSk(n, s1.fd, FALSE, @)", r"!.sk = @",
        "MCFlickerDispose", "StabilizedAtRest",
    ),
    SpecMutation(
        "S79", "A node a shutdown gives up stabilizes its failure (abandon)", "Scheduling.tla",
        r"!.sk = StabilizeSk(n, s1.fd \/ n \notin ghost, FALSE, @)", r"!.sk = @",
        "MCFlickerShutdown", "StabilizedAtRest",
    ),
    SpecMutation(
        "S80", "Resilience reads its parents' stabilized state", "Scheduling.tla",
        r'FailedSeen(q) == IF ReadsStabilized THEN stabilized[q] # "ready" ELSE FailedLive(q)', r"FailedSeen(q) == FailedLive(q)",
        "MCFlickerDispose", "CausesStabilized",
    ),
    SpecMutation(
        "S81", "A run ending with no successor stabilizes its node's state (end_unsuperseded)", "Scheduling.tla",
        r"/\ stabilized' = StabilizedNow(n, s.fd \/ sh, FALSE)", r"/\ stabilized' = stabilized",
        "MCFlickerShutdown", "-",
        caught=False, reason="redundant at this grain: the run's last poll stabilized the same state, and at a shutdown abandon "
        "stabilizes the failure before its child windows reach the children; the stabilization's own effect is the stamp its "
        "releases carry",
    ),
    SpecMutation(
        "S82", "A suspending poll's emits end a replacement run's protection", "Scheduling.tla",
        r"ends == emits /\ s.run.on /\ s.run.replaced", r"ends == FALSE /\ emits /\ s.run.on /\ s.run.replaced",
        "MCEmitter", "EmitEndsProtection",
    ),
    SpecMutation(
        "S83", "Emits equal to the outputs' values end it too", "Scheduling.tla",
        r'emits == loc[p].out = "susp" /\ (it > 0 \/ loc[p].em)', r'emits == loc[p].out = "susp" /\ it > 0',
        "MCEmitter", "EmitEndsProtection",
    ),
    SpecMutation(
        "S84", "The protection ends after the poll's release, not as the emit commits", "Scheduling.tla",
        r"/\ run' = [x \in Node |-> IF x \in wr /\ x \in Blocks",
        r"""/\ run' = [x \in Node |-> IF x = n /\ (em \/ (pub /\ out = "susp")) /\ r.on /\ ~r.cx /\ r.replaced
                                     THEN LET w == \E e \in DOMAIN ent[n] : ent[n][e].rn /\ Ready(ent[n][e].w)
                                          IN [r EXCEPT !.replaced = FALSE, !.restart = @ \/ w, !.cx = @ \/ w]
                                     ELSE IF x \in wr /\ x \in Blocks""",
        "MCEmitterStarved", "EmittedPollReleases",
    ),
    SpecMutation(
        "S85", "A release hands a child every change it brings, one its run in flight read too", "Scheduling.tla",
        r"brings == nw >= ca \/ (q \in TwoEmits /\ nw > si)", r"brings == nw >= ca",
        "MCEmitterTwice", "EmitsReachReaders",
    ),
    SpecMutation(
        "S86", "An emit of a block a write stopped is refused", "Scheduling.tla",
        r"pub == chg /\ r.on /\ ~r.cx /\ n \notin ghost", r"pub == chg /\ r.on /\ n \notin ghost",
        "MCOwnFeed", "SupersededDiscarded",
    ),
    SpecMutation(
        "S88", "A node stabilizes nothing while a run's Pending passes", "Scheduling.tla",
        r"FlickerSuppression /\ (~ps \/ fd \/ n \in ghost) THEN", r"FlickerSuppression THEN",
        "MCFlickerPassing", "PassingShowsNothing",
    ),
    SpecMutation(
        "S89", "A run superseded in its first poll shows nothing as that suspends", "Scheduling.tla",
        r'IF r.on /\ ~r.restart /\ ~r.cx /\ loc[p].out = "susp" THEN', r'IF r.on /\ loc[p].out = "susp" THEN',
        "MCFlickerPassing", "PassingShowsNothing",
    ),
    SpecMutation(
        "S90", "A run a parent's failure stops is no last run of its node", "Scheduling.tla",
        r"force == s.bp /\ (s.st \/ \E q \in Parents[n] : SeenVer(n, q) > ranAt[n])",
        r"force == s.bp /\ \E q \in Parents[n] : SeenVer(n, q) > ranAt[n]",
        "MCRecoverStopped", "StoppedRunsRerun",
    ),
    SpecMutation(
        "S91", "A reflow or a forced rerun a parent's failure prevents is owed", "Scheduling.tla",
        r"!.st = @ \/ s.run.on \/ Outlasts(en) \/", r"!.st = @ \/ s.run.on \/",
        "MCRecoverPrevented", "ReflowRan",
    ),
    SpecMutation(
        "S92", "So is one a start prevents", "Scheduling.tla",
        r"\/ \E e \in take : Outlasts(s.ent[e]))", r"\/ FALSE)",
        "MCRecoverPrevented", "ReflowRan",
    ),
    # Scheduling: input that waits for a run which has released (WaitingSettles, spec 7.2, 7.3 item 4).
    SpecMutation(
        "S93", "Input that waits for a run which has released settles its window", "Scheduling.tla",
        r"Waits(n, en, r) == /\ WaitingSettles",
        r"Waits(n, en, r) == /\ FALSE",
        "MCWaitingReflow", "FlushNeverAwaits",
    ),
    SpecMutation(
        "S94", "Input that waited out the poll which released settles with it", "Scheduling.tla",
        r'r \in {IF WaitingSettles /\ loc[p].out = "susp" THEN', r"r \in {IF FALSE THEN",
        "MCWaiting", "FlushNeverAwaits",
    ),
    SpecMutation(
        "S95", "Input that settled reruns the node as the run ends", "Scheduling.tla",
        r"IF run[n].on /\ ~run[n].restart /\ n \notin ghost THEN SetToSeq(run[n].late) ELSE <<>>", r"<<>>",
        "MCWaitingReflow", "ReflowRan",
    ),
    SpecMutation(
        "S96", "Input that settled reruns the node once a poll of the run that emitted has released", "Scheduling.tla",
        r"\E L \in {IF ends THEN SetToSeq({x \in s.run.late : ~ReflowOnly(x, n)}) ELSE <<>>},", r"\E L \in {<<>>},",
        "MCWaitingEmit", "AbsorbedReleased",
    ),
    SpecMutation(
        "S97", "A superseded run hands on the writers of the input that settled while it waited", "Scheduling.tla",
        r"THEN [r.sv[e] EXCEPT !.wr = @ \cup wr]", r"THEN r.sv[e]",
        "MCWaitingCycle", "WritersKept",
    ),
    SpecMutation(
        "S98", "Input that settled reruns the node on the chain it came by", "Scheduling.tla",
        r"[NewEntry(NoWait, l.wr, l.fo) EXCEPT", r"[NewEntry(NoWait, {}, l.fo) EXCEPT",
        "MCWaitingCycle", "WritersKept",
    ),
    SpecMutation(
        "S99", "Input waits for a run that took over only released windows until its own first poll has released",
        "Scheduling.tla",
        r"/\ ~r.fp /\ \A f", r"/\ \A f",
        "MCWaitingFramed", "FlushWaitsForFirstPolls",
    ),
    SpecMutation(
        "S100", "A change such a run read joins it until then", "Scheduling.tla",
        r"IF s.run.on THEN s.run.fp \/", r"IF s.run.on THEN",
        "MCWaitingFramed", "FlushWaitsForFirstPolls",
    ),
    SpecMutation(
        "L10", "A rise walks from its node when support has let go of a node alive", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} THEN UNION {Rehold(n, A) : n \in R} ELSE {}}", r"\E re \in {{}}",
        "MCReturn", "SupportHolds",
    ),
    SpecMutation(
        "L11", "A sweep trusts no node support holds inside the region it searches", "Lifetimes.tla",
        r"sup == FixIn(A \cup ((support \cap V) \ R), Elig, V)", r"sup == FixIn(A \cup (support \cap V), Elig, V)",
        "MCReturn", "NoLeak",
    ),
    SpecMutation(
        "L12", "A walk continues past the node it starts from", "Lifetimes.tla",
        r"IN {m \in DownIn({c \in SuccIn(n, V) : c \notin Stop}, Stop, V) \cup ({n} \ Stop) : Supportable(m)}",
        r"IN {m \in DownIn({n} \ Stop, Stop, V) : Supportable(m)}",
        "MCScoped", "SupportHolds",
    ),
    SpecMutation(
        "L13", "A new writer holds again what support let go of downstream", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} /\ n \in SupportedBy(Anchors, {}) THEN Rehold(n, Anchors) ELSE {}}", r"\E re \in {{}}",
        "MCWriter", "SupportHolds",
    ),
    SpecMutation(
        "L14", "A generation holds its members", "Lifetimes.tla",
        r"    + Cardinality({c \in live : n \in gen[c]})" + "\n", "",
        "MCGeneration", "RefsHeld",
    ),
    SpecMutation(
        "L15", "A rise walks from its node when support has let go of a node alive (L10)", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} THEN UNION {Rehold(n, A) : n \in R} ELSE {}}", r"\E re \in {{}}",
        "MCReturnFast", "SupportHolds",
    ),
    SpecMutation(
        "L16", "A new writer holds again what support let go of downstream (L13)", "Lifetimes.tla",
        r"\E re \in {IF letGo # {} /\ n \in SupportedBy(Anchors, {}) THEN Rehold(n, Anchors) ELSE {}}", r"\E re \in {{}}",
        "MCWriterFast", "SupportHolds",
    ),
    SpecMutation(
        "L17", "A generation holds its members (L14)", "Lifetimes.tla",
        r"    + Cardinality({c \in live : n \in gen[c]})" + "\n", "",
        "MCGenerationFast", "RefsHeld",
    ),
    SpecMutation(
        "L18", "A run's end sweeps the holdover it releases (L4)", "Lifetimes.tla",
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]",
              r"       /\ queue' = [queue EXCEPT ![t] = @ \cup {m \in rel : NeedsSweep(m, live)}]"),
        lines(r"       /\ hover' = [hover EXCEPT ![c] = {}]", r"       /\ queue' = queue"),
        "MCKeyedFast", "NoLeak",
    ),
    SpecMutation(
        "L19", "Creation holds no ghost (L1)", "Lifetimes.tla",
        r"IF Supportable(n) /\ n \notin ghost THEN", r"IF Supportable(n) THEN",
        "MCDisposalFast", "GhostsReleased",
    ),
    SpecMutation(
        "L20", "A teardown disposes of a late child whose parents are all ghosts (L5)", "Lifetimes.tla",
        r"O == {c \in late[t] \cap live : c \notin ghost /\ Parents[c] \subseteq ghost}", r"O == {}",
        "MCLateChildFast", "OrphansDisposed",
    ),
    # Lifetimes: the TrustStarts table (research/rc3-optimizations/creation-sweeps).
    SpecMutation(
        "L21", "A starting point's check trusts what support holds, but not itself", "Lifetimes.tla",
        r"s \in FixIn(A \cup ((support \cap V) \ {s}), Elig, V)", r"s \in FixIn(A \cup (support \cap V), Elig, V)",
        "MCReturnTrust", "NoLeak",
    ),
    SpecMutation(
        "L22", "A starting point's check trusts nothing while a writer is registered", "Lifetimes.tla",
        r"still == IF TrustStarts /\ reg = {}", r"still == IF TrustStarts",
        "MCTrustWriter", "NoLeak",
    ),
    # Lifetimes: counted support (Counted) with helping.
    SpecMutation(
        "L23", "A crossing makes its +-1s before it releases its node's lock (H1)", "Lifetimes.tla",
        r"Gathered(t, S, d, sp, xr) == ApplyKX(t, Delta(S, d), sp, xr, {}) /\ UNCHANGED todo",
        r"Gathered(t, S, d, sp, xr) == /\ todo' = [todo EXCEPT ![t] = Push(@, S, d > 0)]"
        "\n" r"                              /\ xing' = [xing EXCEPT ![t] = @ \ xr] /\ UNCHANGED <<cnt, fl, cand>>",
        "MCFastRiseCounted", "LetGoSound",
    ),
    SpecMutation(
        "L26", "A rise finishes the lagging cascades below it before its handle is the caller's",
        "Lifetimes.tla",
        r"Below(S) == BelowF(S, S)", r"Below(S) == {}",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecMutation(
        "L27", "A trial reads the counts again before letting go", "Lifetimes.tla",
        r"\E D \in {{n \in W : cnt[n] # tr[t].rd[n]}} :", r"\E D \in {{}} :",
        "MCTrialRise", "-",
        caught=False, reason="redundant: the first read follows the claim, so an increment after it finds the mark and leaves a flag, which stops the let-go",
    ),
    SpecMutation(
        "L28", "A decrement that leaves a looped node above zero makes it a candidate", "Lifetimes.tla",
        r"IsCand(n, an, sp) == n \in Looped /\ an[n] = 0 /\ ~\E p \in InE(n) : p \in sp /\ p \notin Looped",
        r"IsCand(n, an, sp) == FALSE",
        "MCTrialRise", "NoLeak",
    ),
    SpecMutation(
        "L29", "A writer's registration spreads the marks", "Lifetimes.tla",
        lines(r"       /\ wb' = wb \cup AncF[n]",
              r"       /\ wa' = wa \cup ((UNION {DescF[x] : x \in Targets[n]}) \cap made)"),
        lines(r"       /\ wb' = wb \cup {n}", r"       /\ wa' = wa \cup Targets[n]"),
        "MCTrialWriter", "NoLeak",
    ),
    SpecMutation(
        "L30", "A crossing reads the count under the node's lock", "Lifetimes.tla",
        "[] SyncUp(n) ->", r"[] x[2] = 1 /\ n \notin supd ->",
        "MCFastRiseCounted", "LetGoSound",
        more=(("[] SyncDown(n) ->", r"[] x[2] = -1 /\ n \in supd ->"),),
    ),
    SpecMutation(
        "L31", "A trial cut short by a flag makes its candidates candidates again", "Lifetimes.tla",
        r"    /\ cand' = [cand EXCEPT ![t] = IF Flagged(tr[t].W) = {} THEN @ ELSE @ \cup tr[t].roots]",
        r"    /\ cand' = cand",
        "MCTrialWriter", "NoLeak",
    ),
    # Lifetimes: the mark of a cascade in flight, which bounds a rise's walk.
    SpecMutation(
        "L32", "A rise walks below a node marked with a cascade in flight", "Lifetimes.tla",
        r"Below(S) == BelowF(S, S)", r"Below(S) == S",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecMutation(
        "L33", "A mark stays while a node below it is marked", "Lifetimes.tla",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : ~Lagging(c) /\ ~InFlight(c)",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : ~Lagging(c)",
        "MCReturnCounted", "-",
        caught=False, reason="conservative: needs two cascades in flight on other threads below a third rise, past these models' size",
    ),
    SpecMutation(
        "L34", "A mark stays while a node below it lags", "Lifetimes.tla",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : ~Lagging(c) /\ ~InFlight(c)",
        r"Settled(m) == m \notin live \/ \A c \in OutE(m) : ~InFlight(c)",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecMutation(
        "L35", "A crossing up that leaves a node behind marks its node", "Lifetimes.tla",
        r"              /\ inflt' = MarkIf(n, OutE(n))", r"              /\ inflt' = inflt",
        "MCReturnCounted", "LetGoSound",
    ),
    SpecMutation(
        "L36", "A node support let go of, with nothing left that can reach it, starts no run", "Lifetimes.tla",
        r"IF LetGoOf(n, support) THEN owing \cup {n} ELSE owing \ {n}", r"owing \ {n}",
        "MCRunTask", "LetGoStartsNoRun",
    ),
    SpecMutation(
        "L37", "Settling a node that something reaches again takes the run it owes", "Lifetimes.tla",
        r"IF n \in owing /\ ~LetGoOf(n, sp) THEN", r"IF FALSE THEN",
        "MCRunTask", "OwedRunComes",
    ),
    SpecMutation(
        "L38", "A scoped node with an outside handle declines no run", "Lifetimes.tla",
        r"/\ anchors[n] = 0 /\ heldBy[n] = None /\ n \notin sp", r"/\ heldBy[n] = None /\ n \notin sp",
        "MCRunTask", "DeclineSound",
    ),
    # Work, with AtWork: what starts it, and what ends it.
    SpecMutation(
        "L39", "A node's first run is due once it is registered with its targets", "Lifetimes.tla",
        r"\E t \in Thread : creating[t].node = n /\ creating'[t].node = None}",
        r"\E t \in Thread : creating[t].node # n /\ creating'[t].node = n}",
        "MCWorkWriter", "WorkNeedsPotential",
    ),
    SpecMutation(
        "L40", "A node is at work until its last value is delivered", "Lifetimes.tla",
        r"/\ n \in atwork /\ ~\E a \in arriving : a[1] = n" "\n" r"    /\ atwork' = atwork \ {n}",
        r"/\ n \in atwork" "\n" r"    /\ atwork' = atwork \ {n}",
        "MCWorkChain", "WorkNeedsPotential",
    ),
    # One more emission for a node at work that nothing reaches any more, with OneMore.
    SpecMutation(
        "L41", "A node at work as support falls keeps it", "Lifetimes.tla",
        r"KeptAtWork(n) == OneMore /\ n \in atwork /\ n \notin ghost \cup AskedToGo",
        r"KeptAtWork(n) == FALSE",
        "MCLastChain", "WorkIsNotCutShort",
    ),
    SpecMutation(
        "L42", "The last emission is the latest run's, not an overtaken one's", "Lifetimes.tla",
        lines(r"    /\ overtaken' = overtaken \ {n}",
              r"    /\ UNCHANGED <<atwork, oneMore, emitted, unheard, closed, struck, replaced, blocking, stirred, rvars>>"),
        lines(r"    /\ overtaken' = overtaken \ {n}",
              r"    /\ emitted' = IF n \in oneMore THEN [emitted EXCEPT ![n] = @ + 1] ELSE emitted",
              r"    /\ UNCHANGED <<atwork, oneMore, unheard, closed, struck, replaced, blocking, stirred, rvars>>"),
        "MCLastChain", "LastChangeSeen",
    ),
    SpecMutation(
        "L43", "A node ends once its last value is delivered", "Lifetimes.tla",
        r"    /\ n \in oneMore /\ emitted[n] > 0 /\ ~Delivering(n) /\ Idle(t)",
        r"    /\ n \in oneMore /\ emitted[n] > 0 /\ Idle(t)",
        "MCLastChain", "OneEnds",
    ),
    SpecMutation(
        "L44", "A node with one more emission emits nothing after it", "Lifetimes.tla",
        lines(r"    /\ OneMore => n \in Body", r"    /\ n \in oneMore => emitted[n] = 0"),
        r"    /\ OneMore => n \in Body",
        "MCLastChain", "AtMostOneMoreEmission",
    ),
    SpecMutation(
        "L46", "An increment of a node with one more emission lifts that", "Lifetimes.tla",
        r"Behind(n) == cnt[n] = 0 \/ n \notin supd \/ n \in oneMore", r"Behind(n) == cnt[n] = 0 \/ n \notin supd",
        "MCLastLoopFed", "-", caught=False,
        reason="redundant: the rise walks on through marked nodes itself, and waits, before its handle is the caller's (L61, L110)",
    ),
    SpecMutation(
        "L47", "The limit does not strike a node that is delivering a value", "Lifetimes.tla",
        r"    /\ n \in oneMore \cap atwork \cap Body /\ emitted[n] = 0 /\ ~Delivering(n) /\ Idle(t)",
        r"    /\ n \in oneMore \cap atwork \cap Body /\ emitted[n] = 0 /\ Idle(t)",
        "MCLastChain", "OneEnds",
    ),
    SpecMutation(
        "L48", "What a creator's next run lets go of is replaced, not left behind", "Lifetimes.tla",
        r"/\ n \notin replaced" "\n" r"                 /\ ~\E t",
        r"/\ TRUE" "\n" r"                 /\ ~\E t",
        "MCLastMaker", "ReplacedIsLetGo",
        more=((
            lines(r"       /\ hover' = [hover EXCEPT ![c] = gen[c] \cap Keyed]",
                  r"       /\ IF c \in supd THEN ApplyK(t, Delta(rel, -1), supd, {}) ELSE"),
            lines(r"       /\ hover' = [hover EXCEPT ![c] = gen[c] \cap Keyed]",
                  r"       /\ IF c \in supd THEN ApplyKX(t, Delta(rel, -1), supd, {}, SettleLeft(rel)) ELSE"),
        ),),
    ),
    SpecMutation(
        "L49", "What a creator that is gone made is settled as any other node", "Lifetimes.tla",
        "SettleLeft(S) == IF OneMore THEN", "SettleLeft(S) == IF FALSE THEN",
        "MCLastMaker", "LeftBehindIsOrdinary",
    ),
    SpecMutation(
        "L50", "Settling a node that has a count lifts its one more emission", "Lifetimes.tla",
        "THEN oneMore \\cup {n}\n                 ELSE oneMore \\ {n})",
        "THEN oneMore \\cup {n}\n                 ELSE IF n \\notin supd' THEN oneMore \\ {n} ELSE oneMore)",
        "MCLastChain", "Progress",
    ),
    SpecMutation(
        "L51", "A node made as its creator ends is held as any other", "Lifetimes.tla",
        r"(Supportable(n) \/ (OneMore /\ ~held /\ c # None))", "Supportable(n)",
        "MCLastMaker", "LeftBehindIsOrdinary",
    ),
    SpecMutation(
        "L52", "A write not delivered yet is work of its source", "Lifetimes.tla",
        r"KeptAtWork(n) == OneMore /\ n \in atwork", r"KeptAtWork(n) == OneMore /\ n \in atwork \cap Body",
        "MCLastChain", "WorkIsNotCutShort",
    ),
    SpecMutation(
        "L53", "The limit does not strike after the last emission", "Lifetimes.tla",
        r"    /\ n \in oneMore \cap atwork \cap Body /\ emitted[n] = 0 /\ ~Delivering(n) /\ Idle(t)",
        r"    /\ n \in oneMore \cap atwork \cap Body /\ ~Delivering(n) /\ Idle(t)",
        "MCLastChain", "OneEnds",
    ),
    SpecMutation(
        "L54", "What an ended creator held over for its run is replaced", "Lifetimes.tla",
        r"    /\ replaced' = replaced \cup hover[n]", r"    /\ replaced' = replaced",
        "MCLastKeyed", "HeldOverIsReplaced",
    ),
    SpecMutation(
        "L55", "A trial lets go of no loop with a node at work", "Lifetimes.tla",
        "{IF OneMore THEN ReachW(L \\cap stirred, L) ELSE {}}", "{{}}",
        "MCLastLoop", "WorkIsHeld",
    ),
    SpecMutation(
        "L56", "A trial learns of work that arrives at a node it has claimed", "Lifetimes.tla",
        r"stirred' = IF mark[n] # None THEN stirred \cup {n} ELSE stirred", "stirred' = stirred",
        "MCLastLoop", "WorkIsHeld",
    ),
    SpecMutation(
        "L57", "A trial reads a node's work as it claims it", "Lifetimes.tla",
        r"stirred' = {n \in stirred \cup atwork :", r"stirred' = {n \in stirred :",
        "MCLastLoop", "WorkIsHeld",
    ),
    SpecMutation(
        "L58", "A loop is tried again where work the trial saw is over before its node has one more emission", "Lifetimes.tla",
        r"cand' = IF n \in stirred \ atwork THEN [cand EXCEPT ![t] = @ \cup tr[t].roots] ELSE cand", "cand' = cand",
        "MCLastLoop", "NoLeak",
    ),
    SpecMutation(
        "L59", "A loop's nodes at rest have one more emission too", "Lifetimes.tla",
        r"oneMore' = IF n \in supd THEN", r"oneMore' = IF n \in supd \cap atwork THEN",
        "MCLastLoop", "NotDueWhileFed",
    ),
    SpecMutation(
        "L60", "A trial that carries out an increment lifts the one more emission", "Lifetimes.tla",
        lines(r"ELSE [tr[u] EXCEPT !.old = @ \ {t}]]",
              r"            /\ xing' = [xing EXCEPT ![t] = @ \cup tr[t].owed \cup {<<m, 0>> : m \in tr[t].W}]"),
        lines(r"ELSE [tr[u] EXCEPT !.old = @ \ {t}]]",
              r"            /\ xing' = [xing EXCEPT ![t] = @ \cup tr[t].owed \cup {<<m, 0>> : m \in tr[t].W \ oneMore}]"),
        "MCLastLoopFed", "EndsUnreached",
    ),
    SpecMutation(
        "L61", "A node with one more emission below one that has none lags, and a rise helps it", "Lifetimes.tla",
        lines(r"\/ /\ m \in oneMore"), lines(r"\/ /\ FALSE"),
        "MCLastTriangle", "EndsUnreached",
    ),
    SpecMutation(
        "L62", "A cascade marks a node above one with one more emission", "Lifetimes.tla",
        r"u \notin supd \/ u \in oneMore \/", r"u \notin supd \/",
        "MCLastTriangle", "EndsUnreached",
    ),
    SpecMutation(
        "L63", "A trial lets go of what no work in the loop reaches", "Lifetimes.tla",
        r"ReachW(L \cap stirred, L)", r"(IF L \cap stirred = {} THEN {} ELSE L)",
        "MCLastLoopsInARow", "NoLeak",
    ),
    SpecMutation(
        "L64", "A trial whose walk counted a node that has ended since walks again", "Lifetimes.tla",
        r"Cardinality({u \in W \cap supd : n \in OutE(u)})", r"Cardinality({u \in W : n \in OutE(u)})",
        "MCLastLoopFed", "EndsUnreached",
    ),
    SpecMutation(
        "L65", "A disposed node's children have its last value before they lose the edge from it", "Lifetimes.tla",
        r"    /\ OneMore => ~\E a \in arriving : a[1] \in disposing[t]", "    /\\ TRUE",
        "MCLastDisposed", "WorkNeedsPotential",
    ),
    SpecMutation(
        "L66", "What was written to a source before it was disposed of is delivered", "Lifetimes.tla",
        r"IF OneMore THEN arriving \cup UNION {DeliveriesOf(n) : n \in WrittenAndDisposed} ELSE arriving", "arriving",
        "MCLastDisposed", "LastChangeSeen",
    ),
    SpecMutation(
        "L67", "A node at work below a scoped one has its last emission", "Lifetimes.tla",
        r"n \notin ghost \cup AskedToGo", r"n \notin ghost \cup AskedToGo \cup BlockedOf(anchors, scoped)",
        "MCLastScoped", "WorkIsNotCutShort",
    ),
    SpecMutation(
        "L68", "A scoped node with a body has no last emission", "Lifetimes.tla",
        r"AskedToGo == replaced \cup (scoped \cap Body)", r"AskedToGo == replaced",
        "MCLastScoped", "ScopedRunIsCancelled",
    ),
    SpecMutation(
        "L69", "A scoped source goes once what was written to it is delivered", "Lifetimes.tla",
        r"AskedToGo == replaced \cup (scoped \cap Body)", r"AskedToGo == replaced \cup scoped",
        "MCLastPrice", "LastChangeSeen",
    ),
    SpecMutation(
        "L70", "A node below a scoped one blocks what reads it only once it is let go of", "Lifetimes.tla",
        r"ELSE IF OneMore THEN {n \in Node : an[n] = 0", r"ELSE IF FALSE THEN {n \in Node : an[n] = 0",
        "MCLastPrice", "LetGoSound",
    ),
    SpecMutation(
        "L71", "A scoped node's readers have its last value before they are blocked", "Lifetimes.tla",
        r"anchors[n] # 0 \/ (OneMore /\ Delivering(n)) ELSE", "anchors[n] # 0 ELSE",
        "MCLastScoped", "NothingComesOnceBlocked",
    ),
    SpecMutation(
        "L72", "A rise above another thread's cascade in flight waits for it", "Lifetimes.tla",
        r"\/ InFlight(u) THEN", r"\/ mark[u] # None THEN",
        "MCLastPrice", "EndsUnreached",
    ),
    SpecMutation(
        "L73", "What ends below a scoped node still blocks what reads it", "Lifetimes.tla",
        r"/\ blocking' = IF BlocksOnceLetGo(n, supd \ {n}) THEN blocking \cup {n} ELSE blocking", r"/\ blocking' = blocking",
        "MCLastPriceRates", "GoneInTheEnd",
    ),
    SpecMutation(
        "L74", "It blocks for good, whatever handle is cloned as it ends", "Lifetimes.tla",
        r"ELSE blocking \ ({n} \ closed)", r"ELSE blocking \ {n}",
        "MCLastPriceRates", "GoneInTheEnd",
    ),
    SpecMutation(
        "L75", "A node let go of below a scoped one declines what a parent that lives gives it", "Lifetimes.tla",
        r"(c \in replaced \cup blocking /\ ~Want(c))", r"(c \in replaced /\ ~Want(c))",
        "MCLastPriceRates", "WorkOnlyWhereSupported",
    ),
    SpecMutation(
        "L76", "A parent that lives does not lift the last emission of a node below a scoped one", "Lifetimes.tla",
        r"(CannotChange(p) /\ Want(p))" + "\n                       /\\ m \\notin BlockedOf(anchors, scoped)",
        r"(CannotChange(p) /\ Want(p))",
        "MCLastPriceRates", "MarksLift",
    ),
    SpecMutation(
        "L77", "Scoping a node that has ended changes nothing", "Lifetimes.tla",
        r"/\ Outside(t) /\ n \notin closed", r"/\ Outside(t)",
        "MCLastPriceRates", "GoneInTheEnd",
    ),
    SpecMutation(
        "L78", "The limit strikes a node whose body hangs", "Lifetimes.tla",
        r"/\ n \in oneMore \cap atwork \cap Body /\ emitted[n] = 0", r"/\ FALSE /\ emitted[n] = 0",
        "MCLastForever", "UnreachedIsCulled",
    ),
    SpecMutation(
        "L79", "Work that arrives at a claimed node does not stop the trial", "Lifetimes.tla",
        "onto, rs, inflt, locked>>\n       ELSE LifetimesStay",
        "onto, rs, inflt, locked>>\n"
        "       ELSE /\\ fl' = IF mark[a[2]] # None THEN [fl EXCEPT ![mark[a[2]]] = @ \\cup {a[2]}] ELSE fl\n"
        "            /\\ UNCHANGED <<made, live, hold, leased, ended, anchors, support, heldBy, gen, hover, reg, scoped, bodies,\n"
        "                           creating, ghost, disposing, late, budget, rising, swept, cnt, supd, wa, wb, todo, xing,\n"
        "                           cand, tr, mark, lend, onto, rs, inflt, locked>>",
        "MCLastForever", "UnreachedIsCulled",
    ),
    SpecMutation(
        "L80", "A due run is declined for what was asked, not because nothing reaches the node yet", "Lifetimes.tla",
        r"(n \in replaced /\ LetGoOf(n, support))", r"LetGoOf(n, support)",
        "MCLastRunMaker", "DeclineOnlyWhereAsked",
    ),
    SpecMutation(
        "L81", "A replaced node that only a task keeps starts no run", "Lifetimes.tla",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled \/ (n \in replaced /\ LetGoOf(n, support))",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled",
        "MCLastRunMaker", "CancelledStartsNoRun",
    ),
    SpecMutation(
        "L82", "A scoped node without a handle starts no run, though a reader holds it", "Lifetimes.tla",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled",
        r"DeclinesRun(n) == n \in ghost \/ (n \in Cancelled /\ LetGoOf(n, support))",
        "MCLastRunScoped", "CancelledStartsNoRun",
    ),
    SpecMutation(
        "L83", "A node disposed of starts no run", "Lifetimes.tla",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled", r"DeclinesRun(n) == n \in Cancelled",
        "MCLastRunDisposed", "CancelledStartsNoRun",
    ),
    SpecMutation(
        "L84", "The limit of a run that is due begins as it starts", "Lifetimes.tla",
        "/\\ Idle(t)\n    /\\ n \\notin due", "/\\ Idle(t)",
        "MCLastRun", "LastRunStarts",
    ),
    SpecMutation(
        "L85", "A node's work is not over while its run is due", "Lifetimes.tla",
        r"/\ n \notin oneMore \cup due /\ (OneMore", r"/\ n \notin oneMore /\ (OneMore",
        "MCLastRun", "DueIsAtWork",
    ),
    SpecMutation(
        "L86", "A run that has not started emits nothing", "Lifetimes.tla",
        r"/\ n \in atwork \ due /\ Visible(n)", r"/\ n \in atwork /\ Visible(n)",
        "MCLastRun", "DueIsAtWork",
    ),
    SpecMutation(
        "L87", "A creator's end replaces what it held over, not what its last run made", "Lifetimes.tla",
        r"/\ replaced' = replaced \cup hover[n]", r"/\ replaced' = replaced \cup gen[n]",
        "MCLastMaker", "HeldOverIsReplaced",
    ),
    SpecMutation(
        "L88", "What a creator disposed of in mid-run held over is replaced", "Lifetimes.tla",
        r"/\ (heldBy[n] \in live' \ ghost' \/ n \in hover[heldBy[n]])", r"/\ heldBy[n] \in live' \ ghost'",
        "MCLastKeyedDisposed", "HeldOverIsReplaced",
    ),
    SpecMutation(
        "L89", "A rise that lifts the one more emission forgets that the last is out", "Lifetimes.tla",
        r"/\ emitted' = IF n \in oneMore \cap oneMore' THEN emitted ELSE [emitted EXCEPT ![n] = 0]", r"/\ emitted' = emitted",
        "MCLastChainLonger", "LastChangeSeen",
    ),
    SpecMutation(
        "L90", "A handle does not lift the last emission of a node that can't change", "Lifetimes.tla",
        r"IF kept \/ (n \in oneMore \cap supd' /\ (CannotChange(n) \/ mark[n] # None)) THEN", "IF kept THEN",
        "MCLastHeldConstant", "DueOnceNothingChangesIt",
    ),
    SpecMutation(
        "L91", "A held node has its last emission once its last parent is gone", "Lifetimes.tla",
        r"NewlyConstant == {c", r"NewlyConstant == {c \in {} : TRUE} \cap {c",
        "MCLastHeldConstant", "DueOnceNothingChangesIt",
    ),
    SpecMutation(
        "L92", "A node is no constant before its parents' last values are delivered", "Lifetimes.tla",
        r" /\ \A a \in arriving : a[1] # p)", ")",
        "MCLastDisposed", "LastChangeSeen",
    ),
    SpecMutation(
        "L93", "A keyed node its creator holds is no constant", "Lifetimes.tla",
        r"/\ m \in Keyed => heldBy[m] = None", r"/\ TRUE",
        "MCLastKeyedDisposed", "EndsUnreached",
    ),
    SpecMutation(
        "L94", "A scoped node's run stops with its last handle", "Lifetimes.tla",
        r"IF n \in supd' \ Cancelled' \/", r"IF n \in supd' \cup scoped \/",
        "MCLastRunScoped", "CancelledRunStops",
    ),
    SpecMutation(
        "L95", "The run of a replaced node that nothing holds stops", "Lifetimes.tla",
        r"(n \in replaced /\ ~LetGoOf(n, support')) THEN atwork", r"n \in replaced THEN atwork",
        "MCLastRunMaker", "-",
        caught=False, reason="redundant: nothing keeps it, so it is freed, and its run goes with it",
    ),
    SpecMutation(
        "L96", "Disposing of a node reruns nothing that reads it", "Lifetimes.tla",
        r"/\ atwork' = ((atwork \cup FirstRuns) \cap live') \ ghost'",
        r"/\ atwork' = ((atwork \cup FirstRuns \cup {c \in AtWork \cap Body \cap supd' : Parents[c] \cap (ghost' \ ghost) # {}}) \cap live') \ ghost'",
        "MCLastDisposed", "DisposalRerunsNobody",
    ),
    SpecMutation(
        "L97", "What a run held over is looked at as it ends, though its creator was let go of", "Lifetimes.tla",
        r"ELSE xing' = [xing EXCEPT ![t] = @ \cup SettleLeft(rel)] /\ UNCHANGED <<cnt, fl, cand>>",
        "ELSE UNCHANGED <<xing, cnt, fl, cand>>",
        "MCLastKeyedMade", "ReplacedIsLetGo",
    ),
    SpecMutation(
        "L98", "The children of a node whose run is cancelled are looked at again", "Lifetimes.tla",
        r"/\ oneMore' = NewlyConstant \cup", r"/\ oneMore' =",
        "MCLastScoped", "DueOnceNothingChangesIt",
    ),
    SpecMutation(
        "L101", "A scoped node a handle came back to blocks nothing, though its rise is not carried out yet", "Lifetimes.tla",
        r"StillBlocking(an) == {b \in blocking : b \in closed \/ an[b] = 0}", "StillBlocking(an) == blocking",
        "MCLastPriceLoop", "LetGoSound",
    ),
    SpecMutation(
        "L102", "A trial whose walk lost an edge walks again", "Lifetimes.tla",
        r"\E again \in {OneMore /\ \E n", r"\E again \in {FALSE /\ \E n",
        "MCLastMakerLoop", "Progress",
    ),
    SpecMutation(
        "L103", "A replaced node a reader holds runs", "Lifetimes.tla",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled \/ (n \in replaced /\ LetGoOf(n, support))",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled \/ n \in replaced",
        "MCLastRunReplaced", "DeclineOnlyWhereAsked",
    ),
    SpecMutation(
        "L104", "The hold for a disposed parent's last value does not have a replaced node run", "Lifetimes.tla",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled \/ (n \in replaced /\ LetGoOf(n, support))",
        r"DeclinesRun(n) == n \in ghost \cup Cancelled"
        r" \/ (n \in replaced /\ LetGoOf(n, support) /\ PP(n) \cap UNION {disposing[t] : t \in Thread} = {})",
        "MCLastReplacedDisposed", "CancelledStartsNoRun",
    ),
    SpecMutation(
        "L105", "A node is no constant before its first run", "Lifetimes.tla",
        r"/\ \A t \in Thread : creating[t].node # m", r"/\ TRUE",
        "MCLastMaker", "LastChangeSeen",
    ),
    SpecMutation(
        "L106", "The run of a replaced node a reader holds goes on", "Lifetimes.tla",
        r"IF n \in supd' \ Cancelled' \/ (n \in replaced /\ ~LetGoOf(n, support')) THEN atwork", r"IF n \in supd' \ Cancelled' THEN atwork",
        "MCLastRunReplaced", "WorkIsNotCutShort",
    ),
    SpecMutation(
        "L107", "What a node a trial has claimed is brought in line with is left to that trial", "Lifetimes.tla",
        r"LeftToTrial(x) == mark", r"LeftToTrial(x) == FALSE /\ mark",
        "MCLastMakerLoop", "Acyclic",
    ),
    SpecMutation(
        "L108", "The last value of a parent that can't change gives a reader at rest its last emission", "Lifetimes.tla",
        "oneMore' = oneMore \\cup NewlyConstant\n       ELSE UNCHANGED ovars", "oneMore' = oneMore\n       ELSE UNCHANGED ovars",
        "MCLastScoped", "DueOnceNothingChangesIt",
    ),
    SpecMutation(
        "L110", "A rise waits for the trial that has claimed a node it is to bring in line", "Lifetimes.tla",
        r"Flaggable(m) == Lagging(m)", r"Flaggable(m) == FALSE /\ Lagging(m)",
        "MCLastMakerLoop", "EndsUnreached",
    ),
    SpecMutation(
        "L111", "What support held for a last emission goes once the node is replaced, though a rise came first",
        "Lifetimes.tla", r"ELSE IF n \in replaced THEN support \ {n} ELSE support", "ELSE support",
        "MCLastKeyedMade", "ReplacedIsLetGo",
    ),
    SpecMutation(
        "L112", "A node of a loop whose one more emission was lifted is tried again", "Lifetimes.tla",
        r"TriedAgain(n) == IF Lifted(n) /\ IsCand(n, anchors, supd) THEN {n} ELSE {}", "TriedAgain(n) == {}",
        "MCLastPriceLoop", "NotDueWhileFed",
    ),
    SpecMutation(
        "L113", "A node a trial has claimed is lifted by that trial, once it has marked the rest", "Lifetimes.tla",
        r" \/ SyncDown(x[1]) \/ Lifted(x[1]))", r" \/ SyncDown(x[1]))", "MCLastPriceLoop", "NotDueWhileFed",
        more=((r"/\ (CannotChange(n) \/ mark[n] # None)) THEN", r"/\ CannotChange(n)) THEN"),),
    ),
    SpecMutation(
        "L114", "A rise walks on below a claimed node, whose trial may have let go of what it reaches", "Lifetimes.tla",
        r"m \in {u \in S \cap supd : InFlight(u)}", r"m \in {u \in S \cap supd : u \in inflt}",
        "MCRiseAboveTrial", "LetGoSound",
    ),
    SpecMutation(
        "L115", "A crossing up that finds a claimed node leaves its node marked", "Lifetimes.tla",
        r"\/ InFlight(u) THEN", r"\/ u \in inflt THEN",
        "MCRiseAboveTrial", "BehindIsShown",
    ),
    SpecMutation(
        "L116", "A mark stays while a node below it is claimed", "Lifetimes.tla",
        r"~Lagging(c) /\ ~InFlight(c)", r"~Lagging(c) /\ c \notin inflt",
        "MCRiseAboveTrial", "BehindIsShown",
    ),
    SpecMutation(
        "L117", "A trial cut short by a flag leaves the nodes still supported marked as it gives up its claims", "Lifetimes.tla",
        r"inflt' = IF tr[t].marks /\ m \in supd THEN inflt \cup {m} ELSE inflt", r"inflt' = inflt",
        "MCTrialPassedBy", "BehindIsShown",
    ),
    SpecMutation(
        "L118", "A fall shows the node let go of before it reads the count that decides", "Lifetimes.tla",
        r"    /\ supd' = supd \ {x[1]}", r"    /\ supd' = supd",
        "MCRaisedInItsFall", "BehindIsShown",
        more=((r"       /\ IF Keep(n)", r"       /\ IF FALSE"),
              (lines(r"Delta(OutE(n), -1), supd, {x}, BlockBelow(n, supd))", r"               /\ UNCHANGED supd"),
               lines(r"Delta(OutE(n), -1), supd \ {n}, {}, BlockBelow(n, supd \ {n}))",
                     r"               /\ supd' = supd \ {n}"))),
    ),
    SpecMutation(
        "L119", "A trial marks a node under its lock, so that no lift of what it read before takes the mark", "Lifetimes.tla",
        r"m \in tr[t].claims /\ Unlocked(m)", r"m \in tr[t].claims",
        "MCTrialPassedBy", "-", caught=False,
        reason="It needs the mark of a node its trial let nothing of go from yet, set before the trial, lifted while the "
        "trial claims, is flagged and marks: no small model comes to it. The engine takes the lock all the same.",
    ),
    SpecMutation(
        "L120", "A trial shows a node let go of before it reads the flag that decides", "Lifetimes.tla",
        lines(r"    /\ supd' = supd \ {n}", r"    /\ locked' = IF n \in supd"),
        lines(r"    /\ supd' = supd", r"    /\ locked' = IF n \in supd"),
        "MCRiseAboveTrial", "LetGoSound",
        more=((lines(r"n \in tr[t].L /\ locked[n] = t", r"    /\ IF Flagged(tr[t].W) = {}"),
               lines(r"n \in tr[t].L /\ locked[n] = t", r"    /\ IF TRUE")),
              (lines(r"            /\ ApplyK(t, Delta(OutE(n), -1), supd, {})",
                     r"            /\ tr' = [tr EXCEPT ![t].L = @ \ {n}]", r"            /\ UNCHANGED supd"),
               lines(r"            /\ ApplyK(t, Delta(OutE(n), -1), supd \ {n}, {})",
                     r"            /\ tr' = [tr EXCEPT ![t].L = @ \ {n}]", r"            /\ supd' = supd \ {n}"))),
    ),
    # AsyncBlock: what replaces, starts and stops one block (spec 7.3 items 4 and 5, 7.4, 8).
    SpecMutation(
        "A1", "A refresh moves the run id with the block it brings", "AsyncBlock.tla",
        r"Replace(Brought) /\ refresh'", r"block' = Brought /\ runs' = runs /\ refresh'",
        "MCAsyncBlock", "LeavesItsOwn",
        more=((lines("seeds' = brings", r"    /\ UNCHANGED <<runs, block, due,"),
               lines("seeds' = brings", r"    /\ runs' = runs + 1 /\ UNCHANGED <<block, due,")),),
    ),
    SpecMutation(
        "A2", "A write replaces the block, started or not", "AsyncBlock.tla",
        r"\/ Replace(NoBlock) /\ pending'", r"\/ Replace([block EXCEPT !.alone = {}]) /\ pending'",
        "MCAsyncBlock", "AtRest",
    ),
    SpecMutation(
        "A3", "An item asks again whether its block is in place once it has compared", "AsyncBlock.tla",
        "IF IsCurrent THEN value' = slot.id", "IF TRUE THEN value' = slot.id",
        "MCAsyncBlock", "LandsInPlace",
    ),
    SpecMutation(
        "A4", "A cut rerun is the refused block's alone", "AsyncBlock.tla",
        r"IF block.code /\ runs = refused", "IF block.code",
        "MCAsyncBlock", "LeavesItsOwn",
    ),
    SpecMutation(
        "A5", "A write or a refresh stops only the block it replaced", "AsyncBlock.tla",
        r'(slot.stage # "none" /\ slot.id # runs)', '(slot.stage # "none")',
        "MCAsyncBlock", "AtRest",
    ),
    SpecMutation(
        "A6", "A write succeeds in the step that replaces the block", "AsyncBlock.tla",
        r"\/ Replace(NoBlock) /\ pending' = FALSE", r"\/ Replace(NoBlock) /\ pending' = pending",
        "MCAsyncBlock", "PendingUntilItsItem",
        more=((r"/\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, slot, pending, left>>",
               r"/\ pending' = FALSE /\ UNCHANGED <<runs, block, refresh, seeds, due, cuts, slot, left>>"),),
    ),
    SpecMutation(
        "A7", "A replaced block's run ends without a success", "AsyncBlock.tla",
        "pending' = (pending /\\ slot.id # runs)", "pending' = FALSE",
        "MCAsyncBlock", "ReplacedEndsNoSuccess",
    ),
]


def apply(m: SpecMutation, text: str) -> str:
    """`text` with every replacement of `m` made; raises ValueError if an old text is not there once."""
    for old, new in ((m.old, m.new), *m.more):
        count: int = text.count(old)
        if count != 1:
            raise ValueError(f"{m.id}: {count} occurrences in {m.file} of {old!r}")
        text = text.replace(old, new)
    return text


def mutated(m: SpecMutation, dest: Path) -> Path:
    """Copies docs/tla into `dest` with `m` applied and returns `dest`; models are under dest/models."""
    shutil.copytree(TLA, dest, dirs_exist_ok=True)
    spec: Path = dest / m.file
    spec.write_text(apply(m, (TLA / m.file).read_text(encoding="utf-8")), encoding="utf-8", newline="\n")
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
    """The percentage of memory each of `jobs` TLC processes may take: together three quarters."""
    return max(10, 75 // jobs)


def check(m: SpecMutation, model: str, minutes: float | None, heap: int) -> Outcome:
    """Runs TLC on `model` with `m` applied and reports what it found."""
    with tempfile.TemporaryDirectory(prefix=f"tla-{m.id}-") as tmp:
        dest: Path = mutated(m, Path(tmp) / "tla")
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
            note = "the mutated spec does not parse"
        elif "stopped after" in output:
            note = "timed out"
        elif found is None and "No error has been found" not in output:
            note = "TLC did not finish: " + " | ".join(output.strip().splitlines()[-3:])
    return Outcome(model, found, counts[-1] if counts else "?", seconds, note)


def against_tier(
    m: SpecMutation, rows: list[str], minutes: float | None, heap: int,
) -> tuple[Outcome | None, int, float]:
    """The first of `rows`, its own model's first, that catches `m`; how many ran, and their seconds in all."""
    ordered: list[str] = sorted(rows, key=lambda r: r.split("/")[0] != m.model)
    spent: float = 0.0
    for ran, row in enumerate(ordered, start=1):
        out: Outcome = check(m, row, minutes, heap)
        spent += out.seconds
        if out.violated is not None and not out.note:
            return out, ran, spent
    return None, len(ordered), spent


def tier_main(chosen: list[SpecMutation], tiers: list[str], jobs: int, minutes: float | None) -> int:
    """Prints which row of the tiers catches each mutation, then the share caught."""
    rows: list[str] = [name for name, row in read_counts().items() if row[2] in tiers]
    jar()  # once, before the runs that share it start
    missed: list[str] = []
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        runs: dict[Future[tuple[Outcome | None, int, float]], SpecMutation] = {
            pool.submit(against_tier, m, rows, minutes, heap_share(jobs)): m for m in chosen
        }
        for done in as_completed(runs):
            m: SpecMutation = runs[done]
            out, ran, spent = done.result()
            if out is None:
                missed.append(m.id)
                print(f"{m.id:4} missed by all {ran} rows ({spent:.0f} s): {m.what}", flush=True)
            else:
                print(f"{m.id:4} caught by {out.model:23} {out.violated:22} {out.states:>9} states, "
                      f"row {ran}, {spent:.0f} s", flush=True)
    caught: int = len(chosen) - len(missed)
    print(f"{'+'.join(tiers)} tier: {caught} of {len(chosen)} mutations caught ({caught / len(chosen):.0%})"
          + (f"; missed: {' '.join(sorted(missed))}" if missed else ""))
    return 0


def stale() -> list[str]:
    """Each mutation that no longer applies to its spec, or whose id repeats."""
    seen: set[str] = set()
    found: list[str] = []
    for m in MUTATIONS:
        try:
            apply(m, (TLA / m.file).read_text(encoding="utf-8"))
        except ValueError as error:
            found.append(str(error))
        if m.id in seen:
            found.append(f"{m.id}: the id repeats")
        seen.add(m.id)
    return found


def main(argv: list[str]) -> int:
    if "--check" in argv:
        problems: list[str] = stale()
        for problem in problems:
            print(f"stale mutation {problem}")
        return 1 if problems else 0
    known: set[str] = {m.id for m in MUTATIONS}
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
    chosen: list[SpecMutation] = [m for m in MUTATIONS if not ids or m.id in ids]
    if listing:
        for m in chosen:
            apply(m, (TLA / m.file).read_text(encoding="utf-8"))
            mark: str = "" if m.caught else f"  (not caught: {m.reason})"
            print(f"{m.id:4} {m.model:22} {m.fails:22} {m.what}{mark}")
        return 0
    if tiers:
        return tier_main(chosen, tiers, jobs, minutes)
    failed: bool = False
    if jobs > 1:
        jar()  # once, before the runs that share it start
    pairs: list[tuple[SpecMutation, str]] = [(m, model) for m in chosen for model in models or [m.model]]
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        runs: dict[Future[Outcome], SpecMutation] = {
            pool.submit(check, m, model, minutes, heap_share(jobs)): m for m, model in pairs
        }
        for done in as_completed(runs):
            mutation: SpecMutation = runs[done]
            out: Outcome = done.result()
            model: str = out.model
            caught: bool = out.violated is not None and not out.note
            own: bool = model == mutation.model
            prop: str = out.violated or "-"
            if caught and own and out.violated != mutation.fails:
                prop += f" (the table says {mutation.fails})"
            extra: str = f" [{out.note}]" if out.note else ""
            if own and not caught and not mutation.caught:
                extra += f" [expected: {mutation.reason}]"
            failed |= own and mutation.caught and not caught
            print(f"{mutation.id:4} {model:22} {'caught' if caught else 'missed':6} {prop:22} "
                  f"{out.states:>10} states {out.seconds:7.1f} s{extra}", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
