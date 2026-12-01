<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Survey: making TLC fast without checking less

What the literature, TLC's documentation and source and the TLA+ community offer for checking lithia's
models faster, and how each technique would apply to `docs/tla/Scheduling.tla` and
`docs/tla/Lifetimes.tla`. Research only: nothing here was run. The techniques are numbered L1 to L18; a
ranked list for lithia follows them, then the sources.

Two notes on the evidence:

- **TLC's internals** are quoted from its source at tlaplus/tlaplus `faafd17` (master, 2026-12-01),
  read for this survey and marked *(source: file)*. Such claims describe the code, not a measurement;
  the ones a hypothesis would rest on should be confirmed with `-coverage` first (L18).
- **The TLC lithia runs moves.** `docs/tla/tlc.sh` fetches the rolling `v1.8.0` release. The copies
  fetched into this machine's checkouts report `Implementation-Version: 2.0 2026-11-19` and
  `2.0 2026-11-28`. A measurement must pin one jar (by checksum) for `BASE` and the branch, or it
  measures TLC's changes too.

## What lithia spends, and what may change

- From `docs/tla/README.md`: checking `Terminates` makes a full search 2.6 to 2.9 times as long as the
  same search with the invariants alone, and the invariants add 10 to 30 % to the bare search. All 62
  models check `Terminates`: the 46 scheduling models under `\A p \in Procs : WF_vars(ProcNext(p))`, the
  16 lifetimes models under `WF_vars(Internal)`.
- The full models take minutes to hours: `MCWhole` 2.5 M states, `MCSharedTarget` 1.16 M, `MCReflow`
  1.1 M, `MCDiamond` about 26 M in about four hours (stopped at 270 minutes in `extended.yml`).
- The equivalence gate of [`PROTOCOL.md`](../PROTOCOL.md) sorts every technique into one of three kinds,
  used below:
  - **Kind A, same state space and less work per state.** Exact: the gate is the same distinct states
    and depth on every model.
  - **Kind B, fewer states by an equivalence** (symmetry, views, dead data, merged steps). Needs an
    argument for each property the model checks, `Terminates` included.
  - **Kind C, fewer states and less checked** (smaller constants, constraints). Only as a complement,
    as the quick tier already is.

## Techniques

### L1. Symmetry sets (`SYMMETRY`, `Permutations`)

**What.** Model values that play interchangeable roles are declared a symmetry set. TLC stores and
expands one representative per orbit of states under the permutations of the set, so up to `n!` fewer
states for `n` values.

**TLC.** `SYMMETRY Perms` in the `.cfg`, with `Perms == Permutations(S)` from the `TLC` module, where `S`
is a set of model values (integers cannot be permuted). Available since TLC2 (Specifying Systems §14.3.4,
"Taking Advantage of Symmetry"). TLC finds the representative by applying every permutation to every
variable and keeping the smallest: `O(|perms| * |variables|)` per generated state, the "constructive
orbit problem" *(source: `tool/TLCStateMut.java`, `fingerPrint`)*. TLC does not check that a declared set
is symmetric. The undocumented `-Dtlc2.tool.impl.ModelConfig.nosymmetry=true` ignores the `SYMMETRY` line
*(source: `tool/impl/ModelConfig.java`)*, so one `.cfg` can serve a symmetric and an unsymmetric run.

**Soundness.** For invariants and action properties, sound if the next-state relation and the property
are invariant under the permutations; `Init` need not be, since TLC reduces the states it finds. `CHOOSE`
over a symmetry set is the one operator that breaks symmetry silently (Toolbox help). For liveness TLC
prints "Declaring symmetry during liveness checking is dangerous. It might cause TLC to miss violations of
the stated liveness properties" *(source: `output/MP.java`, raised in `tool/AbstractChecker.java`)*.
Lamport (2015) adds that a reported violation is real but its trace may be wrong. The theory says when it
is sound: checking the plain quotient preserves a temporal formula if the permutations also preserve its
propositions (Emerson and Sistla, 1994). Fairness per process, `WF_vars(A(p))` for each `p`, has
propositions (`ENABLED A(p)`, `<<A(p)>>_vars`) that a permutation does not preserve. The quotient then
needs edges labelled with permutations, which TLC does not keep. Fairness over the whole group, one
`WF_vars(\E p \in S : A(p))`, is preserved, and the plain quotient is sound for it.

**Reported.** Up to `3! = 6` for three values (Toolbox help). learntla's worked example: 8 241 961 to
1 374 882 distinct states (6x). Kuppe (2018) shows the limit: even with symmetry, qspinlock grows from
7 states with one process to 10^4, 3.6x10^7 and over 1.2x10^10 with two, three and four. The net time
gain is smaller than the state ratio by the canonicalisation cost.

**lithia.**
- *Writers in Scheduling.* 17 models run two outside writers with the same batch and no deferral
  (`MCAsyncChain`, `MCCreateRun`, `MCCreator`, `MCCreatorFramed`, `MCCutChain`, `MCCutFail`, `MCCutKeyed`,
  `MCDiamond`, `MCGenerator`, `MCKeyedRerun`, `MCLanding`, `MCPortsAsync`, `MCPortsCut`, `MCRecover`,
  `MCResilience`, `MCSupersede`, `MCWhole`), and `MCCutAbsorb` runs three. A writer's id occurs only as
  an index of the per-process variables (`pc`, `loc`, `fr`, `plan`, `rl`, `sp`, `hk`, `cl`, `cd`, `sd`,
  `ev`, `rs`) and in `Batches`, `DeferJ` and `Defers`. An outside write is routed with an empty writer set
  (`tg == {<<e, {}>>}` in `W_Deliver`), so writer ids never reach `wr` sets, entries or epochs. Up to 2x
  states on 17 models and 6x on `MCCutAbsorb`. Cost: `Procs`, `InitLoc`, `W_Deliver` and `DeferProc`
  index writers by `1..Len(Batches)`; symmetry needs `Batches` as a function on a set of model values.
  The five models with `DeferredBy` stay unsymmetric.
- *`Terminates` in Scheduling* is checked under per-process fairness, so symmetry is unsound for it
  in general. An argument for writers only, to be checked before relying on it: (1) a writer's local state
  only moves forward (`w_apply` to `done`), so no writer steps in a cycle; (2) a writer that is not done
  always has a step enabled, so in a fair cycle every writer is done. In such a cycle the writers' local
  states are equal and the swap fixes the state, so TLC's labels are exact. The safe use: symmetry in the
  invariant-only runs (the quick tier's `MODEL/D`, `tla_mutations.py`), and `nosymmetry` for the runs
  that check `Terminates`.
- *Hooks.* `MCSharedTarget` sets `MaxHooks = 2`. `CloseStep` hands out hooks lowest first (`SetToSeq(hookFree)`),
  but they return in any order. Making hooks a symmetry set needs their choice to be nondeterministic
  first, since a `CHOOSE` over model values is not symmetric. Small gain, one model.
- *Threads in Lifetimes* (`Thread == 1..T`; `T = 2` in 15 models, 3 in one). The fairness is one
  `WF_vars(Internal)` over `\E t \in Thread`, and `Quiescent`, `LetGoSound` and the invariants quantify over
  every thread: group fairness, so the quotient is sound in theory, `Terminates` included. `SumF`'s
  `CHOOSE` yields a sum that does not depend on the element chosen. `Hold0` and `Leased0` are asymmetric,
  but only in `Init`. `Thread` would become a set of model values. At most 2x on models of 1 k to 117 k
  states: little time to win.

### L2. `VIEW`

**What.** TLC fingerprints the value of a state function `View` instead of the whole state. States with
equal views count as one, and TLC expands only the first it reaches.

**TLC.** `VIEW View` in the `.cfg` (Specifying Systems §14.3.3, "Views and Fingerprints"). The `-view`
option only applies the view when printing traces. TLC checks liveness with a view without a warning; a
lasso-shaped counterexample may fail to reconstruct (issue #1045, noted in *source:
`tool/liveness/LiveWorker.java`*).

**Soundness.** Sound for invariants when states with equal views satisfy the same invariants and have
successors with equal views: the view must be a congruence for `Next` and the invariants. For liveness
it must also preserve the propositions of the property and the fairness, as in L1. The common misuse is
to leave out a history variable that an invariant reads: TLC then checks the invariant against only
the first history that reaches the state.

**Reported.** learntla: 80 081 623 states, 28 351 303 with a complete view that leaves out an auxiliary
variable, and 1 018 176 with an incomplete view that also dropped valid states.

**lithia.**
- Not to leave out anything an invariant reads, history or not: `broken`, `glitch`, `anomaly`, `pchg`,
  `wlog`, `relAt`, `readAt` and each slot's `loc[p].tk` among others.
- Useful as a measuring tool at `BASE`, without touching the spec. A view that maps dead data to a fixed
  value estimates L12. A view that sorts the writers' local states estimates L1. Either gives the
  distinct-state count of the reduction before anyone writes it.
- For the reduction itself, prefer changing the spec (L12). TLC then checks the actual states,
  `Terminates` needs no argument about views, and no view is evaluated per generated state.

### L3. State and action constraints

**What.** `CONSTRAINT P` stops TLC from expanding states that fail `P`; `ACTION_CONSTRAINT A` drops
transitions that fail `A`.

**TLC.** Both are `.cfg` keywords. A successor that fails a constraint is still checked against the
invariants and the action properties. It is neither added to the fingerprint set nor queued, so it is
checked again each time it is generated *(source: `tool/Worker.java`)*. TLC no longer warns about
constraints with liveness: the warning is commented out after Lamport called it "rather silly" *(source:
`tool/AbstractChecker.java`)*.

**Soundness.** Kind C: they check less by design. With liveness they mislead: behaviours end at the
boundary in stuttering, which reports false violations or, with weakened fairness, hides real ones
(Merz, Newcombe and Lamport, 2012; Specifying Systems §14.3.5).

**lithia.** Already used where it belongs: the quick tier's `Shallow == TLCGet("level") <= D`, with
`Terminates` replaced by `NotStuck`. Note that the invariants also run on the states one level beyond
`D`. No further use recommended.

### L4. When TLC checks liveness (`-lncheck`)

**What.** By default TLC searches the behaviour graph for violating strongly connected components (SCCs)
periodically during the search, not only at its end. Each periodic check runs over the whole graph
built so far: it is not incremental (Kuppe, 2018).

**TLC.** `-lncheck default|final|seqfinal`: `final` checks only once the state graph is complete
(current-tools; Toolbox 1.5.4's "defer liveness checking"). From the source: a periodic check runs when
the behaviour graph has grown by more than 10 % (`TLCGlobals.livenessThreshold = 0.1`), and only while
liveness checking has taken at most 20 % of the run (`livenessRatio = 0.2`). An undocumented
`-lncheck off` skips even the final check *(source: `TLCGlobals.java`, `tool/ModelChecker.java`,
`tool/liveness/LiveCheck.java`)*.

**Soundness.** Exact: the final check is the same; only early detection is lost.

**Reported.** Kuppe (2018): the periodic checks added about 40 minutes to a run of about 2 hours, and
`-lncheck final` removed them. With today's 20 % cap the saving is at most about a fifth of a run.

**lithia.**
- Every `ci` and `extended` model that runs to completion; `tlc.sh` passes no `-lncheck`. One
  argument, no spec change.
- Not as is for the bounded models (`MCDiamond`, `MCCutKeyed`): `tlc.py` kills TLC at 270 minutes, so
  with `final` they would get no liveness check at all. TLC can stop itself instead, with
  `-Dtlc2.TLC.stopAfter=SECONDS`. `ModelChecker` then reaches its final liveness check on the explored
  graph, as the periodic checks do (to confirm).
- `-lncheck off` against `default` measures what building the behaviour graph costs apart from the SCC
  search, which tells L5 and L6 apart.

### L5. Fairness formulation

**What.** TLC's liveness cost grows with the number of fairness conjuncts. TLC rewrites `WF_e(A)` as
`[]<>(~ENABLED <<A>>_e \/ <<A>>_e)`: one "always eventually" action check per conjunct. For each conjunct
it evaluates `ENABLED <<A>>_e` on every state, and on every transition the subscript (`e` on both states,
compared deeply) and `A` as a predicate on the pair *(source: `tool/liveness/Liveness.java`,
`LNAction.java`)*. `SF_e(A)` becomes a disjunction (`<>[]~ENABLED \/ []<>A`), which multiplies TLC's
cases: avoid `SF`.

**Options.**
- **One `WF_vars(Next)`** in place of `\A p \in Procs : WF_vars(ProcNext(p))`. It is weaker fairness, so
  `Terminates` under it is a stronger property: if it holds, the per-process version holds too. It fails
  spuriously only on a cycle of non-quiet states that starves an enabled process, which shows a livelock
  candidate worth knowing anyway.
- **Group fairness** (`WF_vars(\E w \in Writers : ProcNext(w))`, one conjunct per group). Weaker than
  per-process fairness for writers that alternate in being enabled, so it can miss violations; it would
  matter only together with L1.

**Soundness.** The single `WF_vars(Next)` checks more, not less, when it passes.

**Reported.** No figure for TLC that isolates this. Kuppe (2022, 2023) names the SCC search as the
bottleneck of TLC's liveness checking.

**lithia.** `Spec` in `Scheduling.tla` has one conjunct per process: six in `MCDiamond` (two writers,
three run tasks, one hook), more with disposals, creations and a shutdown. Each `ProcNext(p)` is a
disjunction of about 40 actions, whose `pc` guards fail fast, so a conjunct costs one `ENABLED` search
per state and roughly one action evaluation per transition. `Tell` is in `Next` without fairness; it
raises `clock`, so it closes no cycle. `Lifetimes.tla` already uses a single `WF_vars(Internal)`.

### L6. Replacing `Terminates` by invariants, or checking it on fewer models

**What.** A fair behaviour violates `<>Quiet` in one of two ways: (a) it stutters forever in a non-quiet
state where no fair action is enabled, or (b) it loops forever through non-quiet states. If (a) and (b)
are ruled out by safety checks, `Terminates` holds under any fairness that forbids stuttering while a
fair action is enabled, which per-process weak fairness does.
- (a) is `NotStuck` (`Quiet \/ ENABLED Next`, as `tlc.py` writes it for the quick tier), with
  `ENABLED` taken of the fair part of `Next`. `Tell` (Scheduling) and the outside actions (Lifetimes) are
  in `Next` without fairness. Both are bounded (by `clock` and by `budget`), so a state that only they can
  leave leads to a stuck state, which `NotStuck` then fails on.
- (b) says the non-quiet part of the state graph is acyclic. Either check a ranking function as an
  action property, `[][~Quiet => Rank' < Rank]_vars` with `Rank` in a well-founded order (TLC checks
  `[][A]_v` on every transition as an implied action, with no behaviour graph: *source:
  `tool/Worker.java`, `doNextCheckImplied`*), or check (b) once per spec change through `Terminates`
  under `WF_vars(Next)` (L5), which fails on any such cycle.
- TLC's deadlock check can stand in for `ENABLED Next` at no cost: with `\/ (Quiet /\ UNCHANGED vars)`
  added to `Next` (PlusCal's `Terminating` idiom) and `CHECK_DEADLOCK TRUE`, a state without successors is
  exactly a stuck one. TLC computes successors anyway, whereas `ENABLED` is a separate search per state.

**Soundness.** (a) and (b) together imply `Terminates`. A ranking that fails is a false alarm or a real
cycle, never a missed violation, so the check fails safe. PROTOCOL allows checking a property elsewhere
when the catches show nothing is lost.

**Reported.** For lithia itself: liveness is 2.6 to 2.9 times the invariant-only search. Every recorded
mutation that fails only `Terminates` is a deadlock: "settling, joining and finishing wake gated nodes"
(`MCCreator`), "a poll's creations are delivered with its batch" (`MCCreateRun`), and the one-step end's
wake and follow-up (`MCCreatorFramed`, `MCReflowSync`). `NotStuck` catches all four in the quick tier.

**lithia.** The largest single lever: the full runs would cost roughly the invariant-only search. The
cost is (b). A `Rank` for `Scheduling.tla` is a termination argument for the protocol (bounded `clock`,
`nextE`, hooks and polls, entries consumed by runs, gates and queues drained). Without it,
`Terminates` under `WF_vars(Next)` in `extended.yml` re-establishes (b) after each change, and the `ci`
tier checks `NotStuck` and the invariants.

### L7. What TLC evaluates once and what it evaluates at every use

**What.** TLC interprets expressions; its caching rules decide how often a definition is evaluated per
state. From the source and the community:
- **Zero-arity constant-level definitions** are evaluated once at startup (`SpecProcessor`, "run for
  constant operator definitions"; Lamport, 2013).
- **A constant substituted in the `.cfg` by a definition** (`Parents <- MCParents`) is not: TLC looks
  the constant up, finds the definition and evaluates its body at every reference (issue #648).
  `-Dtlc2.tool.impl.SpecProcessor.aggressiveConstantCaching=true` caches it; the comment beside it
  reports about 10 % on `PaxosMadeSimple` *(source: `tool/impl/SpecProcessor.java`,
  `tool/impl/Tool.java` `evalApplImpl`)*.
- **Operator arguments** are passed as `LazyValue`s, evaluated at most once per call. TLC's 2023 bug fix
  notes that turning this caching off (`-Dtlc2.value.impl.LazyValue.off=true`) may degrade performance
  significantly.
- **State-level definitions and operators with parameters** are evaluated at every reference. The README
  records it for `Lifetimes.tla`: computing `Vis` once per step and passing it made every lifetimes model
  1.9 to 4 times faster.
- **`LET` definitions without parameters** become `LazyValue`s, evaluated once per `LET` instance, when
  TLC evaluates an expression (`evalImplLetInKind`) or `ENABLED` (`enabledImpl`). When it generates
  successors, `getNextStatesImpl` passes a `LET`'s body on in the enclosing context: each reference in an
  action body then evaluates the definition again *(source: `tool/impl/Tool.java`)*. To confirm with
  `-coverage` before relying on it. The exact workaround binds the value by quantification,
  `\E k \in {Pending(p, e)} : ...`, which TLC evaluates once and binds as a value.
- **Function constructors** `[x \in S |-> e]` enumerate their whole domain at once (Miraldo, 2021:
  removing one cut an invariant check from 4 min 46 s to 12 s).
- **`TLCEval(e)`** forces eager evaluation (current-tools). One user cut a run from 20 to 6 minutes with
  it in a few profiled places (Jones Martins, 2022).

**Soundness.** Kind A: the same values, so the same states.

**lithia.**
- *Substituted constants.* `aggressiveConstantCaching` applies to every model: Scheduling substitutes
  `Parents`, `Targets` and `Batches`; Lifetimes `Parents`, `Targets`, `Creator`, `Hold0` and `Leased0`.
  `Children(n) == {c \in made : n \in Parents[c]}` alone evaluates `Parents` once per linked node, at each
  call. One JVM flag in `tlc.sh`, deterministic definitions only.
- *Action-level `LET`s.* Most of `Scheduling.tla`'s actions use them, and several reference their
  definitions repeatedly:
  - `CloseStep`: `New(x)` is evaluated for each epoch in `own'`, `epOn'`, `par2` and `sub2`, and `cnt`
    again in `nextE'` and `hookFree'`. Each `cnt` evaluates `ok`, `L` and `slots`, and with them
    `SetToSeq(hooks[e])` and `SetToSeq(hookFree)` (see L8). `sd2` is referenced twice (`sub'`, `scope'`),
    each time recomputing `SubDec` over `sub2`.
  - `T_Poll`: `n`, `r`, `here`, `newN`, `re`, then `pub`, `k`, `St`, `mine` and `res` inside the `\E`.
  - Also `W_Deliver`, `LinkAll`, `ReleaseStep` and `T_Start`.

### L8. Costly constructs

**What and TLC.**
- **`CHOOSE x \in S : P`** normalises `S`, and for any set but a `SUBSET`, enumerates and sorts it whole
  before testing `P` (`EnumerableValue.elements(NORMALIZED)`, *source: `value/impl/EnumerableValue.java`,
  `tool/impl/Tool.java` `OPCODE_bc`*). `SetToSeq(S) == CHOOSE f \in [1..Cardinality(S) -> S] : ...`
  therefore builds and sorts all `k^k` functions on every call: 27 for 3 elements, 256 for 4, 3 125 for 5.
- **`SUBSET S`** enumerates lazily in normal order; `\E x \in SUBSET S` still tries `2^|S|` values.
  "Construct, don't filter" (learntla): generate the few values wanted instead of filtering many.
  Conjunct order matters: Kuppe (2018) cut a run from several minutes to about 10 s by reordering one
  action's conjuncts.
- **Set comprehensions** `{x \in S : P}` stay lazy for membership tests. `Cardinality`, `UNION` and
  iteration enumerate them.
- **Records** hash every field name, character by character, each time a state is fingerprinted, which
  TLC does for every generated successor; functions on integers and tuples do not *(source:
  `value/impl/RecordValue.java`, `FcnRcdValue.java`)*.
- **`RECURSIVE` operators** are not memoised: a call recomputes its whole recursion, and over a diamond
  `Desc` visits the shared descendant once per path.
- **Sequences** copy on `\o` and `Append`, which is negligible at these lengths.

**Soundness.** Kind A when the replacement denotes the same value under TLC, including `CHOOSE`'s
choice.

**lithia.**
- *`SetToSeq`* sits in `ReleaseStep` (`DecideAll(c, SetToSeq(DOMAIN ent[c]), ...)`, up to `MaxEpochs`
  entries), `Retire` (`SettleAll(n, SetToSeq(DOMAIN s.ent), ...)`), `LinkAll` (`L`, `RL`), `CloseStep`
  (`hooks[e]`, `hookFree`) and `ChildDelTo` (`es`).
  - TLC's `CHOOSE` returns the sorted sequence: the first injective function in normal order lists `S` in
    normal order. CommunityModules' Java override of `SequencesExt!SetToSeq` returns exactly that
    (`toSetEnum().normalize()` as a tuple, *source: CommunityModules `SequencesExt.java`*).
  - For sets of integers (`DOMAIN ent[c]`, `hookFree`), a recursive `Least`-based `SetToSeq` gives the
    same sequence in plain TLA+. For sets of tuples or records, TLC's normal order is not TLA+'s `<`:
    use the override (L11).
- *Constant `CHOOSE`s* (`Creator`, `Root`) go away with L9.
- *Records.* The per-process `loc` record has 25 fields, entries 9 and runs 6, so a `MCDiamond` state
  hashes on the order of 200 field names. Tuples would remove that but cost readability: profile first.
- *`SUBSET` quantifiers* in `T_Poll` (`wr`, `chd`), `W_Deliver` (`TS`) and Lifetimes' `SweepEnd`
  (`fell`, `gaveUp`, `rose`) are the specs' nondeterminism and stay. Their filtering conjuncts already
  come before the assignments.

### L9. Memoising constant operators as constant functions

**What.** An operator with parameters whose body is constant-level is evaluated at every call. The
zero-arity constant function `F == [x \in D |-> Op(x)]` is evaluated once at startup (L7), and `F[x]` is a
lookup.

**TLC.** Plain TLA+, any version.

**Soundness.** Kind A: `F[x] = Op(x)` by definition.

**Reported.** The README's `Vis` change in `Lifetimes.tla` (1.9 to 4x) is the state-level cousin.
current-tools and the community recommend functions over operators for repeated values.

**lithia.**
- *Scheduling:* `Creator`, `MadeBy`, `KeyedOf`, `Defers`, `PortsOf`, `ReadsOf`, `EffReads`, `Filtered`,
  `PortChanges`, `Anc` and `Root`. `Root` depends only on `Parents` and `Whole`.
- *`Children`'s constant part:* `ChildOf == [n \in Node |-> {c \in Node : n \in Parents[c]}]`, then
  `Children(n) == ChildOf[n] \cap made`, equal by definition.
- *Lifetimes:* `Captures`, `Supportable`.

### L10. Caching with `TLCCache`, `TLCEval`, `TLCGet` and `TLCSet`

**What and TLC.**
- **`TLCExt!TLCCache(expr, closure)`** is in the 2026-11 jars. For a constant-level `expr`, it caches in
  a global map keyed by the closure's value. For a state-level `expr`, it caches per state under an
  `int` key, `expr.hashCode() ^ closure.hashCode() ^ value.hashCode()`, and only in the extended states
  TLC uses for simulation, the debugger, or `-Dtlc2.tool.impl.Tool.TLCStateMutExt=true`. In plain
  breadth-first model checking, states are `TLCStateMut`s, whose inherited `getCached` returns null, so
  nothing is cached *(source: `module/TLCExt.java`, `tool/TLCState.java`, `tool/TLCStateMutExt.java`)*.
- **`TLCEval`** forces evaluation (L7).
- **`TLCGet` and `TLCSet`** registers are per worker. They could hold tables precomputed in an `ASSUME`,
  but constant functions do that more simply.

**Soundness.** The state-level cache's `int` key can collide and return another expression's value: not
sound. A memo kept in `TLCSet` would need the state in its key, and grows without bound.

**lithia.** Nothing beyond L9. State-level caching is better done as `Lifetimes.tla` did, by computing a
value once per step and passing it on.

### L11. Java definition overrides

**What.** TLC evaluates a Java method in place of a TLA+ definition.

**TLC.** TLC loads `tlc2.overrides.TLCOverrides`, or the classes named in `-Dtlc2.overrides.TLCOverrides`,
which implement `ITLCOverrides` and list classes. Their methods are annotated `@TLAPlusOperator(identifier,
module)`, which receive evaluated arguments, or `@Evaluation`, which receive the unevaluated arguments,
context and states *(source: `tool/impl/SpecProcessor.java`)*. The legacy form, a class named after the
module, still works for standard modules. CommunityModules ships overrides: `SequencesExt!SetToSeq`,
`FiniteSetsExt!FoldSet`, `Quantify`, `kSubset`, and in `Functions`, among others.

**Soundness.** The TLA+ definition stays the spec; TLC alone runs the Java. That the Java computes the
same function is an open question in general (the Toolbox paper). Here the gate settles it: identical
counts on every model, and the same mutation catches.

**Reported.** Kuppe (2023) shows throughput with and without a "module overwrite" for an expensive operator.
learntla points to CommunityModules for `SortSeq` and `Permutations`.

**lithia.**
- Candidates: `SetToSeq` first (L8), then `SumP`, `MaxOf` and the recursive walks (`Desc`, `FixIn`,
  `DownIn` in `Lifetimes.tla`) if the profile shows them.
- Cost: Java sources compiled against the pinned jar in `tlc.sh` and CI, or a dependency on the
  CommunityModules jar plus `EXTENDS SequencesExt`.

### L12. Dead data: resetting values no path reads

**What.** A variable or field whose current value every path overwrites before reading it is dead. Reset
it to a fixed value where it dies, and states that differed only in dead values become one. Explicit-state
checkers do this automatically from a live-variable analysis (SPIN's data-flow optimisation, which its
`-o1` flag turns off).

**TLC.** By hand in the spec (or estimated with L2).

**Soundness.** Kind B, and exact: if no action, invariant or property reads the value before it is
written, the reset relates bisimilar states with equal propositions, so every invariant and
`Terminates` keep their verdicts. Distinct states drop, while depth may move.

**lithia.** The run tasks' locals outlive their runs:
- *Fields left stale.* `T_Poll` sets `loc[p].ws`, `own`, `out`, `cs` and `lp`; `T_Snap`, `T_End` and
  `T_Mark` set `snap`, `rel`, `cx`, `done` and `prot`; `T_Fail` sets `fl`. None is reset when the task
  goes back to `"idle"` (from `CloseEnd`, or from a `T_Start` that starts no run). `T_Start`
  resets only `first`, `polls`, `live`,
  `held` and `blk`, and adds to `tk`. If each stale field is written before it is read in the next run,
  idle tasks that differ only in them are duplicates.
- *Fields that must stay.* `YieldsHeld` reads `live` and `held`, `LaterWrite` reads `lw`, and `Stale`
  reads `tk`.
- *`tk`* (the epochs a slot took) only grows (`@ \cup DOMAIN served`), but `Stale` intersects it with
  epochs a run still owes. Epochs are never reused, so its settled epochs are dead.
- *Writers* after `"done"` keep `ws` and their per-process sets.

Each field needs its own check. The reduction is unknown until estimated with a view at `BASE`.

### L13. Partial-order reduction by hand: merging steps

**What.** Interleavings of independent steps are the main source of states. Partial-order reduction
explores a representative subset (ample, stubborn or sleep sets: Godefroid, 1996). TLC has none: its
source has no such code, and Kuppe (2023) reports that a static POR tried in TLC "didn't work too well",
with dynamic POR an open question. In TLA+ the reduction is made by hand: several steps of one process
become one action.

**Theory.**
- Lipton (1975): a sequence `R*; N; L*` of one process can be made atomic when each `R` is a right
  mover (it commutes to the right with every step of other processes, as a lock acquisition does), each
  `L` is a left mover and always enabled (as a release is), and `N` is arbitrary. A step that reads and
  writes only its process's own variables is both a left and a right mover.
- Lamport and Schneider (1989) state the safety results for invariants ("pretending atomicity").
  Cohen and Lamport (1998) give the reduction theorem in TLA, with liveness.
- TLC does not implement action composition (`\cdot`), so merged actions are written out (Lamport,
  2020).

**Soundness.** Invariants are then checked only at states outside merged sequences. An invariant that
could fail only between the merged steps is lost unless argued not to depend on them. `Terminates` needs
Cohen and Lamport's conditions: a merged sequence, once started, completes.

**Reported.** learntla's worked example: fusing labels took 10.8 M generated states to 2.35 M (534 330
distinct). Coarser grains can hide real races.

**lithia.**
- *The grain is the point.* Each step is one lock section of the engine, by design (`docs/tla/README.md`),
  and those sections read state other processes write, so most are not movers. Merging two would remove
  the interleavings the models exist to check.
- *Bookkeeping steps* are the only candidates, and each needs a mover argument against the actions that
  write what it reads:
  - `T_AfterMark` reads `run[n]`;
  - `T_Resume` reads `run` and `down`;
  - `T_Pick` reads and writes `spawned` and reads `down`;
  - `FrameEnd` writes only its own `rl`, `plan`, `ev` and `pc`, but reads `made` through `Children`.
- *Pending sets.* The frames, seeds, releases and resumes in them are handled "in every order", a
  superset of the engine's. Reducing that to one order needs those steps to commute and every invariant
  to ignore which subset is done: a POR proviso, argued property by property.
- Verdict: high effort for an unknown gain.

### L14. State-space size by constants

**What.** Smaller constants give fewer states and check less: kind C. learntla suggests about 10x per
constant halved, with a larger configuration kept for final checks. The exact variant removes slack: a
bound that no behaviour reaches still costs space and time in every state.

**TLC.** Constants in the `.cfg`.

**Soundness.** A slack bound lowered to the largest value used gives an isomorphic state graph: the same
distinct states and depth.

**lithia.**
- *`MaxEpochs`.* `Epoch == 1..MaxEpochs` sizes `own`, `sub`, `settled`, `wlog`, `hooks`, `epPar`, and
  each process's `cl` and `cd`. Epochs above the largest `nextE` stay at their initial values, but each
  costs work per state: fingerprinting, the `[x \in Epoch |-> ...]` rebuilt in several actions, and the
  `\E e \in Epoch` of `CloseStep`. If `NoAnomaly` ("out of epochs") still holds with a smaller
  `MaxEpochs`, no behaviour used more. 24 models set `MaxEpochs = 6`, `MCWhole`, `MCReflow`,
  `MCAsyncChain`, `MCRecover`, `MCCreator` and `MCCreatorFramed` among them.
- *`MaxHooks`* likewise, through `hookFree`.
- *Binding bounds.* `MaxClock`, `MaxPolls`, `WholeBound`, `Budget`, `MaxHandles` and `T` shape the
  behaviours: lowering them checks less.

### L15. TLC options and JVM tuning

**TLC options.**
- **Workers (`-workers`).** Breadth-first safety checking scales with cores (Kuppe, 2018, 2023). The
  SCC search of one liveness property is single-threaded (learntla; Kuppe, 2022). With several workers
  the reported depth may vary between runs (TLC's help). In 2024 a soundness bug in temporal checking
  with more than one worker was found, with one worker as the mitigation (Kuppe, 2024). PROTOCOL
  measures on one worker; CI runs `auto`.
- **Fingerprints (`-fpmem`, default 0.25).** The default set is `MSBDiskFPSet` inside a `MultiFPSet`
  (`fpbits` 1) *(source: `tool/fp/FPSetFactory.java`, `FPSetConfiguration.java`)*.
  `-Dtlc2.tool.fp.FPSet.impl=tlc2.tool.fp.OffHeapDiskFPSet`, with `-XX:MaxDirectMemorySize`, is
  recommended for many cores (current-tools). At lithia's sizes (26 M states × 8 B ≈ 210 MB) the set fits
  in memory, so there is little to win.
- **State queue.** The default `DiskStateQueue` serialises queued states to disk.
  - `-Dtlc2.tool.queue.IStateQueue=MemStateQueue` keeps a FIFO ring buffer in memory, in the same
    breadth-first order.
  - `StateDeque` is LIFO (`addFirst`, `poll`). It explores in another order and reports other depths,
    which would move `counts.tsv`: not usable.
  - The legacy `-Dtlc2.tool.ModelChecker.BAQueue=true` selects `DiskByteArrayQueue` *(source:
    `tool/queue/`)*.
  - Memory risk: the queue's peak on `MCDiamond`.
- **`-checkpoint 0`** disables the checkpoints taken every 30 minutes by default, which pause the
  workers to write the fingerprint set and queue. Kuppe (2018) lists checkpoints as a constant overhead.
  `MCDiamond` takes about nine.
- **`-metadir` on tmpfs** (`/dev/shm`) keeps the liveness disk graph and the queue's files in memory.
  `tlc.sh` uses `mktemp -d`, which is on disk on GitHub's runners.
- **`-noGenerateSpecTE`** skips writing the trace-exploration spec after a violation: saves time on each
  of `tla_mutations.py`'s catches.
- **`-gzip`** trades CPU for I/O on disk files; it is off by default and best left off.

**JVM.**
- `-XX:+UseParallelGC` (already in `tlc.sh`; TLC's docs: throughput matters, G1 is slower).
- `-XX:MaxRAMPercentage=75` (already), with `-Xmx` per process when several run.
- *Startup.* The quick tier starts about 60 JVMs, each parsing a 1 560-line module and warming up the
  JIT. On JDK 21, which CI uses, `-XX:+AutoCreateSharedArchive -XX:SharedArchiveFile=...` (dynamic CDS)
  shortens class loading. ty's audit found JVM startup dominating TLC's time on short runs.
- *Pin the jar* (see the notes above).
- *Do not* turn off `LazyValue` caching.

**Soundness.** Kind A, except `StateDeque`.

### L16. Depth-first and simulation modes as complements

**What and TLC.**
- **`-dfid N`** searches depth-first with iterative deepening from depth `N`. It uses little memory,
  re-explores the shallow levels, and refuses liveness properties *(source:
  `tool/DFIDModelChecker.java`; issue #548)*.
- **`-simulate [num=X]` with `-depth D`** generates random behaviours. It checks invariants, and liveness
  on lassos, on each one. It finds deep violations quickly (Kuppe, 2023, on CCF: two days of
  breadth-first search against about 10 minutes of simulation, with a longer trace) but proves nothing.

**Soundness.** Kind C: complements, never a recorded count.

**lithia.** A first pass in `tla_mutations.py` for the mutations that the breadth-first search catches
late or not in the quick tier: S5 and S35 (`MCWhole` after 775 477 states, 6.5 min; `MCCutAbsorb` after
343 635, 11 min), and L2 and L4 (`NoLeak`, only in quiet states). It would fail fast on a regression
there before the full run.

### L17. Apalache and other checkers

**Apalache** (SMT-based, now under the TLA+ Foundation) checks bounded executions and inductive
invariants. Its features page lists what bars lithia's specs:
- no liveness: "In general, we do not support checking liveness properties";
- no `CHOOSE x \in S : p` since 0.16.1, with `Some`, `FoldSet` or `FoldSeq` instead;
- `RECURSIVE` operators only with unrolling annotations, and recursive functions only when they return
  integers or Booleans;
- type annotations throughout.

`Scheduling.tla` uses `CHOOSE` (`Least`, `Creator`, `SetToSeq`, `SumP`, `MaxOf`, `Root`), more than ten
`RECURSIVE` operators, `TLCGet` in the quick tier, and records with functions of changing domains
(`Put`, `EmptyF`). A port is a rewrite. Its bounded checking proves what the quick tier proves; inductive
invariants would be a different and much stronger proof, months of work.

**Newer work.**
- Schultz (2026), "bespoke compilation": an LLM writes a C++ checker for one spec and one model,
  validated by comparing its state set with TLC's dump. Single-threaded speed-ups: 58.7x on TwoPhase,
  35.4x on a Raft model, 18.7x on Bakery. Safety only, everything in memory, and it must be regenerated
  and revalidated after every spec change.
- tla-checker (tla-rs) and ty are Rust checkers, pre-1.0, each for a subset of TLA+. ty's own audit
  finds a median 1.36x over TLC on runs of 5 seconds or more, and attributes most of its wins on shorter
  runs to TLC's JVM startup.
- Recomposition (Dardik and others, 2024) needs specs made of composable components, which lithia's
  interleaved processes are not.

Not a path for lithia's counts, which TLC records and CI checks.

### L18. Profiling to find the cost

**What and TLC.**
- `-coverage N` prints, every `N` minutes and at the end, each action's generated and distinct states
  and each expression's invocation count and enumeration cost. The Toolbox shows the same as its
  profiler, which has a "non-negligible" overhead (Kuppe, Lamport and Ricketts, 2019).
- A Java Flight Recording shows where the JVM spends its time (Kuppe, 2018).

**lithia.** The profile survey's job. It is listed here because every kind-A technique (L7 to L11, L15)
should be chosen from its numbers. The counts to read:
- the evaluation counts of the action-level `LET` definitions in `CloseStep` and `T_Poll`, which tell
  whether L7's source reading holds;
- `SetToSeq`'s share of the time;
- the generated-to-distinct ratio of each action.

## Ranked for lithia

1. **The liveness pass: L6, L5 and L4.** It is 60 to 65 % of every full run, and every catch it has made
   so far is a deadlock that `NotStuck` also catches.
   - L6 (`NotStuck` with an acyclicity check) would bring the full runs near the invariant-only time.
     Its cost is a ranking function, or a `WF_vars(Next)` check of `Terminates` kept in `extended.yml`.
   - L5 (one `WF_vars(Next)`) is a one-line change of `Spec` that checks a stronger property with
     fewer fairness conjuncts.
   - L4 (`-lncheck final`) is one argument: up to a fifth of the unbounded runs, with `stopAfter` for the
     bounded ones.
2. **Work per state: L7, L8, L9, L11 and the constant-caching flag.** Exact, so the gate is just the
   counts.
   - The concrete suspects: action-level `LET`s re-evaluated at each reference (`CloseStep`, `T_Poll`),
     `SetToSeq`'s `k^k` enumeration in `ReleaseStep`, `LinkAll` and `CloseStep`, and the substituted
     constants evaluated at every reference.
   - The size is unknown until profiled (L18). The `Vis` precedent in `Lifetimes.tla` was 1.9 to 4x.
3. **Dead data: L12.** Exact for every property, possibly a large cut in states: run tasks keep a
   dozen stale fields between runs. Estimate it with a view at `BASE` (L2) before writing it.
4. **Writer symmetry: L1, for the invariant-only runs.** Up to 2x states in 17 models and 6x in
   `MCCutAbsorb`, less the canonicalisation cost. The quick tier and `tla_mutations.py` gain; the
   `Terminates` runs gain only with the writer argument of L1, or after L6 removes liveness from them.
5. **Runtime options: L15.** `MemStateQueue`, `-checkpoint 0`, a tmpfs metadir, `-noGenerateSpecTE`,
   dynamic CDS for the quick tier, a pinned jar. Each small, cheap to measure, no spec change.
6. **Slack bounds: L14 (`MaxEpochs`).** Exact, small, mechanical.

Not recommended:
- merging steps (L13), which contradicts the models' grain and needs a proof per merge;
- Apalache and the other checkers (L17);
- constraints or smaller constants beyond the quick tier (L3, L14);
- views over history variables (L2);
- state-level `TLCCache` (L10);
- `StateDeque`, and turning off `LazyValue` (L15).

## Sources

TLC and its documentation
- TLC source, tlaplus/tlaplus at `faafd17` (2026-12-01), `tlatools/org.lamport.tlatools/src/tlc2/`:
  [Tool.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/impl/Tool.java),
  [SpecProcessor.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/impl/SpecProcessor.java),
  [TLCStateMut.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/TLCStateMut.java),
  [Worker.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/Worker.java),
  [AbstractChecker.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/AbstractChecker.java),
  [ModelChecker.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/ModelChecker.java),
  [TLCGlobals.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/TLCGlobals.java),
  [Liveness.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/liveness/Liveness.java),
  [LNAction.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/liveness/LNAction.java),
  [LiveCheck.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/liveness/LiveCheck.java),
  [LiveWorker.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/liveness/LiveWorker.java),
  [MP.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/output/MP.java),
  [TLCExt.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/module/TLCExt.java),
  [TLCStateMutExt.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/TLCStateMutExt.java),
  [EnumerableValue.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/value/impl/EnumerableValue.java),
  [RecordValue.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/value/impl/RecordValue.java),
  [IStateQueue.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/queue/IStateQueue.java),
  [StateDeque.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/queue/StateDeque.java),
  [FPSetFactory.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/fp/FPSetFactory.java),
  [DFIDModelChecker.java](https://github.com/tlaplus/tlaplus/blob/faafd1753ce53f89ea378419a697cfd2c905f3b7/tlatools/org.lamport.tlatools/src/tlc2/tool/DFIDModelChecker.java).
  `TLCExt.tla` read from the jar lithia fetches (`Implementation-Version: 2.0 2026-11-19`).
- [current-tools.md](https://github.com/tlaplus/tlaplus/blob/master/general/docs/current-tools.md): TLC's
  options, `TLCEval`, `-lncheck`, `OffHeapDiskFPSet`, `BAQueue`.
- [docs.tlapl.us, TLC command line](https://docs.tlapl.us/using:tlc:start): options and `-XX:+UseParallelGC`.
- [docs.tlapl.us, liveness checking in TLC](https://docs.tlapl.us/codebase:liveness): tableau, disk
  graph, Tarjan SCC search.
- [Toolbox help, model values and symmetry](https://course.ccs.neu.edu/cs3650/parent/tla+/toolbox/plugins/org.lamport.tla.toolbox.doc_1.5.4.201710061831/html/model/model-values.html)
  and [advanced options](https://course.khoury.northeastern.edu/cs3650/parent/tla+/toolbox/plugins/org.lamport.tla.toolbox.doc_1.5.4.201710061831/html/model/advanced-page.html)
  (Toolbox 1.5.4).
- L. Lamport, [Specifying Systems](https://lamport.azurewebsites.net/tla/book.html) (2002), §14.3.3
  "Views and Fingerprints", §14.3.4 "Taking Advantage of Symmetry", §14.3.5 "Limitations of Liveness
  Checking".
- M. A. Kuppe, L. Lamport, D. Ricketts, [The TLA+ Toolbox](https://arxiv.org/pdf/1912.10633) (F-IDE 2019):
  the profiler.
- [CommunityModules](https://github.com/tlaplus/CommunityModules) at `debd73d` (2026-12-01):
  `modules/SequencesExt.tla` and `modules/tlc2/overrides/SequencesExt.java` (`SetToSeq`).

Talks and community
- M. A. Kuppe, [State Space Explosion or: How To Fight An Uphill Battle](https://conf.tlapl.us/2018/kuppe.pdf),
  TLA+ Conference 2018: periodic liveness not incremental (+40 min on a 2 h run), `-lncheck final`,
  checkpoints, conjunct order, scaling.
- M. A. Kuppe, [TLA+: The Tools, The Language, The Application](https://fmindia.cmi.ac.in/vss/slides/markus-14032023-tla+.pdf),
  March 2023: interpretation cost, module overwrites, symmetry and liveness, POR attempts, simulation on CCF.
- L. Lamport, [Symmetry and Liveness](https://groups.google.com/g/tlaplus/c/BfGh3OA2zyM), tlaplus group, May 2015.
- S. Merz, C. Newcombe, L. Lamport, [State-constraints and liveness](https://groups.google.com/g/tlaplus/c/sHGqYSGzfN8/m/nimjciqd61UJ),
  tlaplus group, October 2012.
- M. A. Kuppe, [Possible TLC soundness bug when checking temporal properties](https://groups.google.com/g/tlaplus/c/A-YhwUfIHZ4),
  July 2024 (more than one worker).
- M. A. Kuppe, [Important TLC Bugfix: Upgrade Recommended](https://groups.google.com/g/tlaplus/c/fmxgs3cAzss/m/BB0vCaM8AwAJ),
  March 2023 (`LazyValue` caching).
- [Deferring verification of temporal properties](https://groups.google.com/g/tlaplus/c/85RwSD9K0V0/m/cKF5ZwKNCAAJ),
  February 2021 (`-lncheck`).
- J. Martins, [Reevaluations of operators in TLC](https://groups.google.com/g/tlaplus/c/PP6ErObr5s0/m/uX82jLHIAQAJ),
  2022 (`TLCEval`, 20 to 6 minutes).
- V. Miraldo, M. A. Kuppe, [How does TLC functions work under the hood?](https://groups.google.com/g/tlaplus/c/4z08fIXSrRI/m/Et3w4ymfBQAJ),
  2021 (function domains enumerated, 4 min 46 s to 12 s).
- L. Lamport, [constant definitions precomputed](https://discuss.tlapl.us/msg01543.html) and
  [LET and TLCEval](https://discuss.tlapl.us/msg00236.html), June 2013.
- W. Schultz, L. Lamport, [Supporting Action Composition in TLC](https://groups.google.com/g/tlaplus/c/C3_q3hhHCSI/m/F3OgtwIiAQAJ), May 2020.
- [TLC on the GPU](https://groups.google.com/g/tlaplus/c/lgEKB9GBUxc), February 2022 (Konnov, Kuppe:
  SCC search as liveness's bottleneck).
- H. Wayne, [Optimizing Model Checking](https://learntla.com/topics/optimization.html), learntla.
- S. Murthy, [TLC Performance and State Space Management](https://sunhick.github.io/posts/tla-plus-perf-state-mgmt/), May 2026.

Theory
- E. A. Emerson, A. P. Sistla, [Utilizing Symmetry when Model Checking under Fairness Assumptions](https://www.cs.utexas.edu/ftp/techreports/tr94-17.pdf),
  UT Austin TR 94-17 (1994; TOPLAS 1997).
- E. A. Emerson, A. P. Sistla, [Symmetry and model checking](https://doi.org/10.1007/BF00625968), FMSD 9 (1996).
- C. N. Ip, D. L. Dill, [Better verification through symmetry](https://link.springer.com/doi/10.1007/BF00625969),
  FMSD 9 (1996).
- R. J. Lipton, [Reduction: a method of proving properties of parallel programs](https://doi.org/10.1145/361227.361234),
  CACM 18(12), 1975.
- L. Lamport, F. B. Schneider, [Pretending Atomicity](https://www.cs.cornell.edu/fbs/publications/pretendingAtom.pdf),
  SRC Research Report 44, 1989.
- E. Cohen, L. Lamport, [Reduction in TLA](https://www.microsoft.com/en-us/research/publication/reduction-in-tla/),
  CONCUR 1998.
- P. Godefroid, [Partial-Order Methods for the Verification of Concurrent Systems](https://link.springer.com/book/10.1007/3-540-60761-7),
  LNCS 1032, 1996.

Other checkers
- [Apalache features](https://apalache.informal.systems/docs/apalache/features.html) and
  [repository](https://github.com/apalache-mc/apalache).
- W. Schultz, [Bespoke compilation](https://will62794.github.io/verification/llms/compilation/2026/01/20/bespoke-compilation.html), January 2026.
- [tla-checker](https://docs.rs/crate/tla-checker/0.6.1) (tla-rs) and [ty](https://github.com/alabsystems/ty).
- I. Dardik, A. Porter, E. Kang, [Recomposition](https://arxiv.org/pdf/2408.03488), FMCAD 2024.
