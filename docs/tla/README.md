<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# TLA+ models

Seven TLA+ specifications of the engine, checked by TLC on the small graphs in [`models/`](models):

- [`Scheduling.tla`](Scheduling.tla): the scheduling protocol (design spec §6.3, §7.2–7.4, §8, §9,
  §10.4, §11.3, §11.4);
- [`Lifetimes.tla`](Lifetimes.tla): node lifetimes, support (counted per node; the sweeps it replaced
  stay as a record), keyed nodes and disposal (§10.1–10.5);
- [`AsyncBlock.tla`](AsyncBlock.tla): one keyed async source block under writes, refreshes and cut reruns (§7.3, §7.4,
  §8);
- [`OutputLoads.tla`](OutputLoads.tla): one host-node whose outputs have a state and a value of their own, and the
  values its body hands over to be awaited (§3.6, §3.7, §7.3, §8, §9);
- [`LoadProgress.tla`](LoadProgress.tla): that those land though the node's inputs change for ever (§7.3 item 4);
- [`LoadCycle.tla`](LoadCycle.tla): that a write cycle through such values ends (§7, rule 6, §7.4), and on which writers'
  chains they are first polled;
- [`FirstPolls.tla`](FirstPolls.tla): when a node settles a propagation window that waits for them (§7.2, §7.3).

Each step is one lock section or one atomic operation of the engine. In `Scheduling.tla`, three steps of
a process's own bookkeeping, which no other process can tell apart from the step before them, are taken
inside that step: the close loop's end (`Closing`), the drain's end (`EndDrain`) and an empty first-poll
delivery (see [Merged steps](#merged-steps)).

[`models/counts.tsv`](models/counts.tsv) gives each model's tier. The quick tier ([Running](#running))
checks every model in minutes, on each push of a work branch (`rc4/feature/…`); `ci.yml` checks the
others whole on pull requests and on `nightly`. The largest, `MCCutKeyed` (1 843 017 states, 17 minutes
on one worker), runs in `extended.yml`, which a release candidate must pass, so a failing model blocks a
release.

Since the merged steps and termination without fairness (2026-12-03), every model's whole search
finishes. `MCDiamond` and `MCCutKeyed` were recorded as bounded before, explored for 270 minutes without
an error, and two CI runs had ended `MCDiamond` at exactly 4 770 513 states, a complete search the
bounded check could not tell from a stop. `tlc.py` still takes a bounded row (`bounded MINUTES` in
`counts.tsv`). It passes only if TLC reached that bound without an error or finished the search, whose
figures it then prints for `--record`; a TLC that stops early fails, with its exit status and last lines.

## Scheduling

### What it models

- outside writers, each delivering one batch as a root window: it writes the sources in it and
  reflows the derived nodes in it;
- run tasks (`Slots` per node): starting a run, polling its body (which may write or reflow its
  targets, its own node among them, change its value or not, suspend to poll again, for a feed or an
  emitter with the emits it made, or panic),
  the poll's delivery, releasing or handing over its propagation windows, supersession, protection of a replacement
  run and its end after the release of a poll that emitted, and the fast path's task boundaries;
- cut reruns, started when their propagation window settles;
- framing, seeding reflowed nodes, releases, deciding and settling entries, counted waits, and the
  propagation window tree's token accounting;
- a seed's hold (`RunReason::FRAMING` in `engine/graph/scheduling/entries.rs`): a seed that frames its node's children marks the
  node's entry (`hd`), which no step decides (`Undecided`) until the seeding process evaluates the node
  and lifts the holds its seeds took on it (`Lifted`); a delivery or a cut rerun frames after the
  node's lock, so without the hold another step's evaluation could start a run that releases the
  children first;
- a node reflowed from its own body (spec 7.4, Case W; `reruns_on_reflow` in `engine/protocol/deliver.rs`): its
  run's delivery takes the reflow as a source's write, framing the node's children and releasing them
  with the reflow's stamp, beside the poll's item if it has one (one release, with the newer stamp, in a
  later poll's child windows); the node is neither seeded nor evaluated, so it is not cut and does not
  rerun for it, and its value is published after the reflow's stamp. Other reflows are seeded. Only the
  `MCSelfReflow…` models have a node among its own `Targets`;
- panics and resilience: only the current run fails its node, a child fails through its parents when
  its resilience gives way, when its entry becomes ready or its run would start. That failure (`byPar`) is a state,
  apart from one of its own (`failed`), and ends no run: the one in flight goes on, publishes and releases, the
  failure's window among its own if it has yet to release (`Join`), and a run not begun doesn't begin (`T_Start`).
  Once they no longer fail it, the node reruns if a parent changed since its last run started, if that run failed, or
  if the failure prevented one the stamps don't ask for, a reflow or a forced rerun (`prevented`); otherwise it shows
  what it does by itself, without a run. A cut writer's rerun is no forced rerun in this sense;
- `batches: WHOLE`: a node defers its run while another of its entries waits, up to a bound;
- creator order: a created node waits, registered with its creator, while the creator may still
  replace it, and is woken when the creator settles, starts or ends a run;
- disposal: ghosts under each one's write lock, their entries, handovers and runs retired, `disposed =
  FAIL` ghosts counted as failed parents, and the survivors' reruns;
- creation: a node made from outside, or by its creator's first poll, is linked to its parents and
  opens an entry, waiting on them, in each propagation window a parent still owes; those entries wait for the
  creation's seed, delivered with the batch that made the node, which is its first run;
- keyed nodes: a run of their creator holds them back until its first poll reclaims them, maybe with
  new captures, which reruns them unless a run of theirs is owed already;
- async source blocks: a created source whose first run is its block; a write cancels that run, or
  keeps it from starting, and its late items are discarded;
- `defer`: a batch's deferred function holds a scope token, fires once the batch's propagation window settles, runs
  as a writer of its own, and returns the token once its writes are delivered;
- runtime shutdown: from then on no task is polled again; a dropped task's run finalizes without a
  successor, and its node settles its runnable entries, closes its handover, fails, and tells the
  children of the propagation windows the run served;
- a run whose first poll ended with nothing to deliver, neither superseded nor cancelled, ends in one
  lock section (`end_first_poll`, step `T_End`, constant `OneEnd`): what the snapshot, the delivery
  with nothing in it, the release and `finalize` do, in that order, with the release's drain carried
  out after the end instead of before it, so another thread can see the node idle while that release
  is on its way;
- the walk cut-off (constant `CutOff`): an outside batch of writes alone leaves each written source
  whose region is solo (`Solo`: no node linked below it has two parents or `batches: WHOLE`)
  unframed, records its wave, and releases its children uncounted. An uncounted release opens an
  entry only for a change the child has not seen, for a change its last run absorbed (while a run or
  handover still owes a propagation window, or once the child's version is newer than the change), or for a
  resilience that sees failures. Framing upgrades the uncounted entries and records it meets. A link
  under a source with a wave under way, or a seed in its region and propagation window, frames the wave again
  from the source (Case N). Entries and records carry `fm` and releases `cn`, always `TRUE` without
  the cut-off;
- a commit's two halves (constant `Landing`): an outside write of a source or block, and a body's
  item, put the value in the node's cell in one step and take its stamp in the next (`W_Stamp`,
  `T_Stamp`). `readAt` holds the clock reading from which a run may have read a node's value, which
  `ChangesSeen` judges carriers by; `ReadsStamped`, the engine's rule, makes it the stamp's own step,
  since the landing holds the value cell's lock across the swap and the stamp. A body's writes to its
  targets and reflows stay one step.

- sub-nodes (constants `SubNodes` and `Reads`, spec 7.6): a node with sub-nodes
  changes some of them with each change of its value (any but none for a write or a published value,
  all for a reflow or a body's write), each sub-node keeping the stamp of its last change (`sver`); a
  child reading only some sub-nodes of a parent takes, from each release of that parent, the newest
  change of those sub-nodes capped at the release's carry, where it records the entry's newest change and
  where an uncounted release decides whether to open an entry; the recovery test compares the same.
  The engine gives the child an edge to each sub-node it reads, waits on each and releases each apart,
  each taking its sub-node's change under the child's lock; the model holds one wait per parent and
  releases a child's edges to one parent as one, with the newest of those changes. The entry waits on
  every edge, so no step decides it while some are released and others not, and the releases only raise
  its newest change and add writers, which commute: the edges' releases are a left mover into one. That
  holds for counted releases alone. An uncounted one waits on no edge, so the entry could be decided
  between two of them, but no child with several edges takes one: it ends the cut-off of its parents'
  source, as one with several parents does, and a write whose wave is under way as it is linked is framed
  again, its releases then counted. Which change an edge takes depends on what the release brings; a
  release says so apart from its newest change only for a node in `TwoEmits` (below), as elsewhere each
  item and each write has one stamp.
  Both constants are `{}` in every model but the `MCSubNodes…` ones, which explore exactly the states
  they did without them.
- state and error stamps (constants `Stabilizes` and `Apart`, spec 3.4, 7.6, State and error stamps): a
  node that stabilizes has a state and an error stamp (`StateStamp`, `ErrorStamp`) besides its sub-nodes,
  and every child of it reads only some of them, its sub-nodes unless it names others; a plain node, which
  has the two stamps too, is one with a single sub-node, its value. `Stabilize` moves the stamps of what
  changed to a new stamp and raises the carry of any open obligation of the node (a run's or handover's
  unreleased record, an entry, a write's plan), and a solo write's uncounted release may carry a
  stabilized stamp too: a superset of where the engine stabilizes (`VisibleState::stabilize` at each release),
  with any change stabilized at any of them, bounded by `MaxClock`. Without `Apart` both stamps move
  together; with it, a stabilization moves the state's alone, as a rerun's `Pending` that keeps its error
  does, the error's alone, as failing anew does, or both (`StabilizedSets`). `Stabilizes` is `{}` in every
  model but the `MCSubNodesFlicker…`, `MCSubNodesReachFlicker…` and `MCFlicker…` ones, and `Apart`
  `FALSE` in every model but the `MCFlicker…` ones.
- outputs (constants `Feeds`, `Unemitted` and `Items`, spec 3.7, rc.3): a node's outputs are its
  sub-nodes, so an emit is an item and a write that changes the sub-nodes it names, committed when made, or
  refused once its run is superseded; a feed, an async source block with outputs, is written one sub-node at
  a time, and a write to an output stops nothing, so the block keeps running and its later items, its emits,
  replace what was written, while one to the feed's own value, the sub-node `OwnValue` where the model names
  it, stops the block as it stops any (`Stops`); a feed's poll emits once, publishing in the step of the
  poll; an output is pending until an item or a write first changes it, unless its node was made
  with it emitted (`Emitted`), and it takes its node's failure and disposal first (`OutState`), so a
  reader under `resilience: NONE` fails with the node through any output; with `Items`, a run notes each
  item of a parent published while it ran that changed two or more of the sub-nodes it reads, of which its
  body may have read part (`PartRead`). All three are off (`{}`, `FALSE`) in every model but the
  `MCOutputs…` ones.
- emitters (constant `Emitters`, spec 3.6, 3.7 rule 2, 7.3 item 4): async nodes whose polls emit, their own value
  or outputs, and suspend, the values changed or not (`em`), and which may return one more value as they end, as a
  body does that emits its node's value itself; an async source block among them is stopped by a write, as a
  feed is by one to its own value, and its emits after that are refused. A run that publishes nothing, a filter's, is one that changes
  no value (`chg`), which every body's may be. An emit is a write, committed when made, and a poll that
  emitted ends a replacement run's protection, whether its values changed or not, in the step that releases
  what it emitted, after the release (`T_Mark`, `protection_ends`). `{}` in every model but the `MCEmitter…`
  ones and `MCOwnFeed`.
- two emits in one poll (constant `TwoEmits`, spec 3.7 rule 2, 7.6): emitters whose runs' first polls may make a first
  emit in a step of its own (`T_Emit`), stamped as it commits, before the step that polls, creates and emits
  again or not (`T_Poll`). A child's run may so start between the two and read the first. A release of such a
  poll says after which stamp it brings the changes (`si`, `Release::since`), so a child takes a
  change its run in flight saw and joins that run (`Seen`). `wlog` logs each emit in the propagation windows it was released
  or handed over in, for `EmitsReachReaders`. `{}` in every model but `MCEmitterTwice`.
- writes filtered at the parent (constant `ParentFilter`, spec 7.6; research/rc3-optimizations,
  subnode-readers): a source's subscribers name the sub-node each reads, and a write frames and releases only the
  children reading a sub-node it changed (`Reach`, `Kids`), through the same list for its framing and
  its release, first or framed again by a link or a seed. A delivery of a write of a source that
  stabilizes may stabilize its state or error first (`W_Deliver`, `T_Rec`, `T_Child`, where
  `deliver_framed` would call `VisibleState::stabilize` before it frames): its carry is then the stabilized
  stamp (`Stabilized`) and it reaches every child; one that stabilized nothing filters. The engine's plain
  source stabilizes nothing at a write, its state being `Ready` and its error none until its disposal, so
  it always filters to the readers of its value: the models' stabilizing delivery is a superset of it.
  `Stabilize` then never raises the plan of a source's write, which the engine's delivery never raises
  after framing. Derived nodes' releases are not filtered. Off in every model
  but the `MCSubNodesReach…` ones.
- flicker suppression (constants `FlickerSuppression` and `ReadsStabilized`, spec 3.4, 7.6, 9.2;
  `graph/flicker.rs`): `stabilized[n]` is each node's stabilized state, which its readers and children
  see, by the kind its phase decides (`KindOf`): failed, a ghost under `disposed: FAIL`, or neither. With
  `FlickerSuppression` a node stabilizes its state where the engine calls `VisibleState::stabilize`: an entry
  settling with a release (`Settle`), a run start that closes its records and a retired ghost
  (`close_served`), every poll's end (`T_Snap`), a first poll ending its run in one section (`T_End`), a
  run ending with no successor (`Fin`; at a shutdown, the failure it records first) and a node a shutdown
  gives up (`T_Abandon`). With `ReadsStabilized` resilience reads its parents' stabilized state, as
  `parent_failures` does, instead of their live one (`FailedSeen`), so a run's failure counts for its
  children only once a stabilization has passed it on. A run's `Pending` passes (`passing`) from its start
  until a poll leaves it suspended, an item, its end or a failure, or its successor's where it was superseded,
  though that poll suspended, and the node stabilizes nothing meanwhile (`StabilizeSk`). A `Pending` that shows counts as not failed, as
  no step reads it, and the error's identity is left out: a node failing anew from `Failed` stabilizes only
  its error, which the loom models check (`crates/test/tests/loom/flicker.rs`). A write to an async source
  block clears its failure, which the spec does not model: `ASSUME` keeps blocks from failing where
  `FlickerSuppression` is on. Both constants are `FALSE` in every model but the `MCFlicker…` ones whose
  names follow the state they stabilize (`MCFlickerFail`, `MCFlickerRecover`, `MCFlickerDispose`,
  `MCFlickerShutdown`, `MCFlickerPassing`).

- input that waits for a run (constant `WaitingSettles`, spec §7.2, §7.3 item 4, §11.3): an entry that waits for a run
  which has released, a protected one or, for a reflow, any, settles its window at once, unchanged, and the run keeps
  what it came for (`late`, the engine's `RunSlot::waiting_input`: one record, the newest window with the writers, the
  newest change and the other reasons of all that wait, as a model has one scope). Entries that waited out the poll that
  released settle in the same step (`T_Mark`); an entry of a run that has not released waits as before, so a join of
  synchronous nodes stays glitch-free. As a poll that emitted ends the run's protection (`T_Mark`), or as the run ends
  (`T_Fin`), that step opens an entry in a new child window of the kept one (`OpenLate`), held until the task has framed
  the node's children and evaluates it, a reflow only at the end. A run superseded first hands `late` over with its
  windows, each of which keeps its writers. A run has released once its own first poll has (`fp`), whatever the runs
  before it released, and until then an entry whose change it read joins it (`FlushWaitsForFirstPolls`). The engine
  always does so. The constant is `TRUE` in the `MCWaiting…` models and in `MCCutAsync`, `MCReflow` and
  `MCFlickerPassing`, and `FALSE` in the others, where an entry that waits stays open until the run lets it go: those
  without an async node have no input that waits, and those with one hold the same states either way (not compared for
  `MCEmitterStarved`, `MCEmitterTwice` and `MCFlickerApart`).

The engine always takes both, so every Scheduling model sets `OneEnd = TRUE` and `CutOff = TRUE`.
`Landing` is off in every model but `MCLanding`: under `ReadsStamped` the step that lands a value
changes nothing another step reads, so it only adds interleavings (51 752 states against `MCCutChain`'s
50 769).
With both `FALSE` the spec is the one before them, next-state relation and all: `counts.tsv` at
1.0.0-rc.1 holds those models' counts, which the combined spec reproduces.

A process's pending frame visits, seeds, releases and resumes are sets, handled in every order: a
superset of the engine's. Bodies are abstract: a run writes any subset of its targets, freely while the
clock stays within `MaxClock`, and changes its value or not; a node outside `Changing` never changes.

Not modelled: lifetimes (in `Lifetimes.tla`) and the rerun rate, a diagnostic that counts run starts
and warns without changing any step. A created node stays held by its creator, a node is created at
most once, and every run of a keyed node's creator reclaims it at its first poll. After a shutdown no
run starts on the fast path either, though a poll under way may still start one. A block has no
creator, so none is keyed: that a refreshed block runs once and delivers, whenever its run starts and
its refresh is delivered, and that its node shows what it did until then (spec §8; §10.1, Keyed nodes),
`AsyncBlock.tla` ([below](#asyncblock)), the loom models (`crates/test/tests/loom/keyed.rs` and
`async_block.rs`) and the edge tests check.

### Merged steps

A step that reads and writes only its process's own state (or shared state no other step reads, by
updates that commute), and is the only step its process can take once reached, is merged into the step
before it (Lipton's reduction): every state in which another process moves while one stands before it
has a twin after it that every property reads alike, so TLC explores one of them.

- `CloseEnd`, the close loop's end, and a deferred function's scope token returned with it: taken in
  `CloseStep`, `DrainEnd`, `T_AfterMark` and `T_Snap` when nothing is left to close (`Closing`,
  `ScopeBack`).
- `DrainEnd`, the end of `drain_deferred` (cut reruns to `hooks`, spawned tasks to `spawned`): taken in
  `ReleaseStep`, `ResumeStep`, `FrameEnd`, `T_Mark` and `T_End` when nothing is left to release or
  resume (`EndDrain`); the action stays for the drains `T_Start`, `T_Fin`, `T_Shut`, `T_Abandon`,
  `H_Eval` and `D_Retire` start. It moves because each cut rerun it publishes is for a propagation window its
  process still holds a token of, and each task it spawns is not spawned elsewhere.
- An empty `T_Rec`: `T_Snap` goes to `t_mark` at once when a first poll has nothing to deliver.

`FrameEnd` itself stays a step: merged, `WaitsCounted` would read a plan as one owed release where its
releases are several. `T_Pick` stays too: another process's drain enables it.

Each merge rests on three facts: the merged half is a left mover (no other process's step reads what
it writes before its process could, and its shared writes commute), it is its process's only step
once reached and stays enabled, and every invariant reads the state before it as it reads the state
after it. `HooksHeld` and `SpawnOnce`, the invariants the drain's merge needs, held on every state of
twelve models before and after it. Termination carries over through `Progress` and `Acyclic`
([Termination without fairness](#termination-without-fairness)), which imply that every fair
behaviour ends quiet and stays so; `<>Quiet` alone would not, since a ghost's spawned task can leave a
quiet state (`MCDispose`). The merges took the full ci and quick models from 5 880 502 states to
1 288 491 (22 %). A merged step does in one step what took two or three, so a depth-bounded row
reaches, at the same depth, every state the unmerged row reached or its twin, and more.

### Properties

| Property | Meaning |
| --- | --- |
| `TokensConserved` | Every open token in a propagation window is held by exactly one entry, run, handover or pending close. |
| `TreeCounts` | Each propagation window's `sub` is its own count plus its child windows with open work; the scope counts root windows with open work. |
| `NoStuckWait`, `WaitsCounted` | A child waits on a parent only for releases that parent still owes it or has under way. |
| `ObligationsHeld` | An unreleased obligation holds a token, so its propagation window cannot settle before the release. |
| `ScopeConsistent` | When the scope's count is zero (`flush` returns), every node's last run started after its parents' last changes (of the sub-nodes it reads, for a node reading some), except changes not yet delivered, ghosts and nodes their parents fail. |
| `AbsorbedReleased` | Without writes from bodies or resilience, once a root window's subtree has no open work (its writer's `flush` returns), every child of a node it wrote or reflowed has released a run that started after it; and until another outside write is made or delivered, so is every node further down: below each node on the written node's chains of single synchronous parents whose value was published after its parent's change, which it may have read, each child has released a run started after that value (`ChangesSeen`); a node that may run with no change reaching it (created, keyed, reflowed, a survivor) carries nothing. A node reading only some sub-nodes of a parent is reached only by a change of a sub-node it reads. With `Landing`, a value published after its parent's value became readable carries it, and a write landed but not stamped counts as a later write. |
| `NoGlitch` | Without writes from bodies, no run serving a propagation window publishes its first item after a run of one of its children took that window: judged by values, as `CutOff` needs, since a wave framed again releases stamps already published. With `CutOff` off, the earlier form: no run starts on an entry while a parent still owes the window. |
| `ResilienceConsistent` | When the scope's count is zero and no failure is still to be delivered, a node is failed through its parents exactly when its resilience gives way to their failures. |
| `PreventedRunsRerun` | When the scope's count is zero, a node whose reflow or forced rerun a parent's failure prevented has run since, or is still failed through its parents. |
| `FailuresEndNoRun` | An action property: a step that fails a node through its parents leaves the run in flight as it was, neither superseded nor cancelled by it (9.2). |
| `RecoversPrecisely` | An action property: a node whose parents fail it no longer reruns only for a change it reads since its last run started, a run they prevented, or a failure of its own. |
| `RecoversWhileItRuns` | An action property: a run in flight that is asked to begin again as the parents recover shows them failed no more. |
| `RecoveriesLetReflowsWait` | An action property: and is asked to only for a change it has yet to read, not for a reflow that waits for it (7.2). Not for the models with cuts, whose prevented rerun is owed too. |
| `OwnFailureRetried` | An action property: nor is it left with a failure of its own from before they recovered. |
| `WholeTogether` | A `batches: WHOLE` node's run, started below the bound, leaves no entry of it waiting. |
| `CreatorFirst` | A created node's run never starts while its creator may still replace or keep it. |
| `ReflowRan` | When the scope's count is zero, every reflowed node has run since its last reflow; a node's reflow of itself from its body asks no run of it. |
| `CutsNeedCycles` | Every cut decided or queued names, on its chain, a writer whose body writes or reflows a node other than itself, at or above the cut node: a cut needs a write cycle, and a node reflowed from its own body is not cut (7.4, Case W). |
| `GhostsRetired` | A retired ghost never has an entry, a handover, a run or a queued run again. |
| `SurvivorsRerun` | When the scope's count is zero, every survivor of a disposal has run since. |
| `SeededFirst` | A created node never starts a run before its creation is delivered. |
| `FeedsRun` | A write to an output of a feed never stops its block, and one to its own value always does: the block is stopped, and its run cancelled, by such a write or its disposal alone (3.7 rule 4). |
| `EmitEndsProtection` | A suspended run that emitted in its last poll, its values changed or not, is protected no more, unless it is being superseded already (7.3 item 4, Case BS). |
| `EmittedPollReleases` | A run that took over another's propagation windows and emitted in its first poll has released every window it serves by that poll's end, however much input waits, so input that never pauses starves no reader (7.3 item 4, Case BS). |
| `EmitsReachReaders` | Once a propagation window the emits of a poll in `TwoEmits` were released in has no open work in its subtree, every reader of a sub-node one of them changed has released a run started after that emit (7.2, 7.6). |
| `SupersededDiscarded` | Nothing a superseded body emits lands, nor what the code of its loads emits to the host-node's own value and to other outputs from then on, and no output goes back to an older run's value, but where a later run failed it (§7, rule 5). |
| `ReadsWhole` | With `Items`, when the scope's count is zero, no node's last run may have read part of a parent's item, unless that item is still to be delivered: a run that may have is always followed by another (3.7 rule 2). |
| `OutputsFail` | When the scope's count is zero and every failure is delivered, a reader under `resilience: NONE` of any output of a failed node, or of a node disposed of under `disposed: FAIL`, is failed through it, the output emitted or not (3.7 rule 5). |
| `SubNodesPrecise` | A node reading only some sub-nodes of a parent, or any child of a node that stabilizes, never starts a run unless a sub-node it reads, or a parent read whole, changed since its last run started, or it runs for another reason (its first run, a reflow, a disposal's or cut's rerun, a reclaim with new captures). A stabilized change thus reruns only readers of the stamp it moved, the state's or the error's. |
| `WritesReachReaders` | With `ParentFilter`, a write's release reaches only children reading a sub-node it changed, unless its delivery stabilized a state or an error (7.6). |
| `FirstRuns` | When the scope's count is zero, every created node whose creation is delivered has run, unless its parents fail it or a write stopped it, as a block, before it started. |
| `RefreshRan` | When the scope's count is zero, every keyed node reclaimed with new captures has run since. |
| `BlocksStop` | A block a write stopped has no run in flight that may still publish. |
| `DeferAfterChanges` | A deferred function fires only once every node its batch's writes reached, as `AbsorbedReleased` counts them, has released a run started after the change. |
| `WritersKept` | With `WaitingSettles`, a run a node starts after another reflowed it carries that writer in the window of the reflow and those that descend from it, until the node writes there itself: input that waited for a run keeps its writers whether that run ended or was superseded (§7.4). |
| `FlushNeverAwaits` | With `WaitingSettles`, no window is open once every task is idle or suspended, but for a deferred function's scope token: `flush` waits for no async result (§11.3). |
| `DefersRan` | When the scope's count is zero, every deferred function has run and delivered its writes. |
| `StabilizedAtRest` | With `FlickerSuppression`, in a quiet state every node's stabilized state, which its readers and children see, is the state it holds, and no run's `Pending` is left passing, but beneath a failure through the parents that prevented a run: every change of a node's state is stabilized before its work ends. |
| `PassingShowsNothing` | With `FlickerSuppression`, an action property: no step changes what a node stabilized while a run's `Pending` passes, nor as it stops passing, but for a failure or a run that nothing superseded, judged before the step, so a superseded run's own poll shows nothing whether it ends or suspends (7.3 item 4, 7.6). |
| `CausesStabilized` | With `FlickerSuppression`, an action property: a step that fails a node through its parents finds them stabilized failing, enough for its resilience to give way, as their readers see them (9.2). |
| `Terminates` | Under weak fairness, every behaviour reaches a state with no work left. Checked as `Progress` and `Acyclic` together, which imply it. |
| `Progress` | Every state is quiet or has a step some process's weak fairness forces (`ENABLED <<ProcNext(p)>>_vars`; `Stabilize` is not fair, so it does not count). |
| `Acyclic` | Under `Unfair`, the spec without fairness, no behaviour changes the state forever: the state graph has no cycle. With `Progress`, a fair behaviour ends, in a quiet state. |

With `WaitingSettles`, `ScopeConsistent`, `AbsorbedReleased`, `ReflowRan` and `DeferAfterChanges` leave out a node whose
rerun is still to come (`OwedLater`), as `flush` and `defer` do not wait for it: they are checked for it in every later
state, the last included, where no rerun is left to come.

"Without writes from bodies" (`NoBodyWrites`) leaves out a node's reflow of itself from its body,
which cuts nothing, so `AbsorbedReleased` and `NoGlitch` are checked in the `MCSelfReflow…` models
too. `CutsNeedCycles` runs on those and on every model with a body that writes or reflows
(`MCWriteBack`, `MCCutAsync`, `MCBinding`, `MCSharedTarget`, `MCReflowBack`, `MCCutWriteBack`, `MCCutReflow`,
`MCSubNodesReachReflow`, `MCSubNodesReachFlickerBody`), and holds there.

### Models

| Model | Graph and load | States |
| --- | --- | --: |
| `MCDiamond` | A diamond under two outside writes: glitch freedom, supersession and handover. One side never changes its value. | 637 673 |
| `MCAsyncChain` | A chain of three nodes under two outside writes, the middle one async and polling twice: child windows and protected runs. | 156 845 |
| `MCSharedTarget` | Two runs serving one propagation window write the same source, whose region is a chain. | 180 238 |
| `MCWriteBack` | A body writes its own parent beside a join (Case P): cuts and cut reruns. | 335 |
| `MCBinding` | A two-way binding of two sources: a write cycle through two writers. | 322 |
| `MCAbsorb` | Two writers, each writing one parent of a join: a run started for one write reads the other before that write's propagation window reaches it. | 11 989 |
| `MCRecover` | An async node whose value changes and that may panic at any poll, under two writes: its child (`resilience: NONE`) fails while it is failed, and reruns once it recovers with a new value. | 120 269 |
| `MCResilience` | The same with a grandchild under `resilience: PARTIAL` on both, and values that never change, so a recovered child is restored without a run. | 43 989 |
| `MCRecoverRunning` | A node that may panic and its child (`resilience: NONE`), both synchronous, under two writes and a third the second defers: a failure can reach the child as it runs, which goes on, so the child doesn't rerun once the node recovers to an equal value. | 134 880 |
| `MCRecoverInFlight` | A node whose value changes and that may panic and its async child (`resilience: NONE`), under three writes, two of them once the first has settled: the parent can fail and recover while the child's run is suspended. | 227 780 |
| `MCWaitingRecovers` | An async node and its parent (`resilience: NONE`), in one order of events: a reflow of the node, a write that may fail the parent, a second reflow, which waits for the run of the first, and a write by which the parent recovers. | 18 492 |
| `MCRecoverOwn` | The same nodes, of which the child may panic too, under a reflow of it, a write, and another once that has settled: a child that failed by itself, and which its parent then fails as well, runs again as that recovers to an equal value. | 38 412 |
| `MCRecoverPrevented` | The same nodes under a write, a reflow of the child and a write that waits for the reflow's window: the failure can prevent the reflow, in the child's decision or as its run would start, and the reflow is owed once the node recovers. | 16 827 |
| `MCWhole` | A `batches: WHOLE` join of a source and an async node on it, under two writes: a propagation window that becomes ready while the other still waits is deferred, and the run takes both. | 580 831 |
| `MCCreator` | A source read by a creator and by the node its run created, under two writes: the created node waits while its creator may still replace it. | 81 173 |
| `MCCreatorFramed` | The same with the created node under `batches: WHOLE`, so the writes are framed: the creator's one-step end wakes the node it gated. | 97 563 |
| `MCWaiting` | Three writes into an async node with a child, two deferred by the first: the last waits for a protected run. | 746 032 |
| `MCWaitingEmit` | The same without the child, for polls that may emit: a run that suspended without an emit reruns once a later poll has emitted. | 28 092 |
| `MCWaitingReflow` | A write into an async node defers a reflow of it, which waits for the run to end. | 46 010 |
| `MCWaitingFramed` | An async node on a source and on a derived node of another, which a node beside it writes as the first changes: a run that took over only windows released before is in its first poll when the derived node's change comes, which it read or came too soon for, and `flush` waits for that poll. | 90 189 |
| `MCWaitingCycle` | A write cycle between an async node, which writes its reader's source, and that reader, which reflows it: the reflow waits for the node's run, which ends, or a later write supersedes. | 535 695 |
| `MCWaitingDispose` | Two reflows of an async node, the second maybe waiting for the first's run as the node is disposed of. | 84 916 |
| `MCWaitingGhost` | The same with the node's parent disposed of, which fails the node (`disposed: FAIL`, `resilience: NONE`). | 138 939 |
| `MCWaitingFail` | The same with a write that may fail the parent as the second reflow waits: the run goes on, and what waits for it doesn't begin. | 144 417 |
| `MCReflow` | A write to a source and a reflow of the async node below it: the node reruns, a run already under way is waited for, and the child sees the reflow as a change. | 377 001 |
| `MCReflowSync` | The same with a synchronous middle node: a reflow reaching it while its run is in flight waits for that run, which ends at its first poll in one step and must start a follow-up run. | 12 135 |
| `MCReflowBack` | A child whose body reflows its parent (Case P with a reflow): the parent reruns on the child's chain, and the child, cut, reruns once the propagation window settles. | 206 |
| `MCSelfReflow` | A node whose body reflows itself (Case W), over a source, and a join of it and a second source, under a write of each: the join reruns for the reflow, and the node is neither cut nor rerun by it. | 22 152 |
| `MCSelfReflowAsync` | The same node async, polling twice, over a chain: a reflow of itself in a later poll reaches its child through child windows, with the poll's item or alone. | 1 680 |
| `MCReflowTwice` | Two writers reflow one derived node with a child: each seed holds the node's entry until it has framed the child, whichever delivery evaluates the node first. | 14 429 |
| `MCCutAsync` | An async body writes its own parent (Case P) in each of two polls, beside a join: the writer is cut in the propagation window it serves and in its later poll's child window, and the two cut reruns overlap each other and its run. | 60 654 |
| `MCDispose` | Disposing of a node a write reaches: its run is torn down, the child it fails (`disposed: FAIL`, `resilience: NONE`) fails, and the other survivor reruns. | 33 825 |
| `MCCreate` | A node created from outside below an async node a write reaches (Case N): its entries in the propagation windows its parent still owes wait for its seed, and it runs its first run. | 56 240 |
| `MCCreateFramed` | The same with its parent under `batches: WHOLE`, so the source's region is not solo and the write is framed: the new node's entries wait on the counted obligations its parent still owes. | 20 065 |
| `MCCreateRun` | A node its creator's run creates, reading the creator, under two writes: it is seeded in the propagation windows the run serves, waits on the creator there, and starts once decided. | 31 705 |
| `MCKeyedRerun` | A keyed node without parents that its creator's runs reclaim, under two writes: it waits until reclaimed, and a reclaim with new captures reruns it, also while a run of its is under way. | 16 689 |
| `MCBlock` | An async source block, created from outside, and its child, under a write: the write stops the block, before it starts or while it runs, and its late items are discarded. | 6 433 |
| `MCDefer` | A writer of a source an async node reads defers a function that writes the source again: the function runs once the writer's propagation window has settled, and `flush` waits for it. | 208 |
| `MCShutdown` | An async node and its child (`resilience: NONE`) under a write while the runtime shuts down: dropped tasks give their nodes up, which fail, their children fail with them, and `flush` returns. | 398 |
| `MCCutChain` | A source over a reader and its child under two writes: each write goes unframed, its wave opening entries as it goes, and a reader keeping its value stops it. | 10 833 |
| `MCCutJoin` | Case N: a run an unframed write released creates a join of its node and that node's child while the wave is on its way to the child; the link frames the wave again. | 456 |
| `MCCutChild` | Case N with one parent: the created node's parent is still to be reached by the wave, and its seed lands in the wave's propagation window. | 434 |
| `MCCutKeyed` | A keyed node in the region, reclaimed with new captures by the run of a second write: its refresh seed frames the wave again. | 1 843 017 |
| `MCCutWriteBack` | A body in the region writes the region's source again, framing the propagation window over the wave's uncounted work. | 246 |
| `MCCutReflow` | A body reflows a node of the region in the wave's propagation window. | 13 818 |
| `MCCutAbsorb` | A source and its reader under three writes: a run for the first reads the second and the third supersedes it, so the second's uncounted release finds its change in the handover. | 98 446 |
| `MCLanding` | `MCCutChain` with `Landing` on: a run of the reader may read the second write while it lands, before its stamp. | 11 202 |
| `MCCutFail` | A node that may panic over a child under `resilience: NONE` and a grandchild under `PARTIAL`, under two writes: an uncounted release still tells them. | 4 145 |
| `MCCutJoinBeside`, `MCCutChildBeside` | `MCCutJoin` and `MCCutChild` with the creator beside the region, not in its chain. | 31 388, 16 302 |
| `MCCutOutside` | A join in the region created from outside while the wave is on its way. | 58 676 |
| `MCCutMixed` | One batch writes a solo source and a source over a diamond. | 16 389 |
| `MCSubNodes` | A source with two sub-nodes, a reader of each and their join, under a write and one its batch defers: each write changes some sub-nodes, the join frames the writes. | 7 293 |
| `MCSubNodesCut` | A source with two sub-nodes and a reader of each, a solo region, under two racing writes: uncounted releases open a reader's entry only for a change of its sub-node. | 105 321 |
| `MCSubNodesAsync` | An async reader of one sub-node of a source with two, under two racing writes: a change of the other sub-node while its run is in flight neither supersedes it nor starts another. | 24 257 |
| `MCSubNodesDerived` | A derived node with two sub-nodes over a source, a reader of each and their join, under a write and one its batch defers: a run changes some of its sub-nodes. | 1 681 |
| `MCSubNodesRecover` | A child (`resilience: NONE`) of a node that may panic and of one sub-node of a source, under a write and one its batch defers: once the failing parent recovers unchanged, the child reruns only if its sub-node changed. | 1 137 |
| `MCSubNodesFlickerFail` | A derived node with two sub-nodes that stabilizes and may panic, under a write: a reader of its state stamp and a child reading its sub-nodes by default; failures are delivered beside stabilized changes. | 5 210 |
| `MCSubNodesFlickerSource` | A source with two sub-nodes that stabilizes, its state's reader and a default reader, under a write and one its batch defers: solo writes carry stabilized stamps on uncounted releases. | 1 954 |
| `MCSubNodesReach` | `MCSubNodes` with `ParentFilter`: a framed write frames and releases only the readers of the sub-nodes it changed. | 6 575 |
| `MCSubNodesReachCut` | `MCSubNodesCut` with `ParentFilter`: an unframed write's uncounted release reaches only the readers of its sub-nodes. | 44 665 |
| `MCSubNodesReachRecover` | `MCSubNodesRecover` with `ParentFilter`: a child under `resilience: NONE` that a write to the other sub-node no longer reaches still fails and recovers with its other parent. | 1 102 |
| `MCSubNodesReachLink` | `MCCutOutside` with sub-nodes and `ParentFilter`: a source with two sub-nodes, a reader of each and their join, created from outside while an unframed write's wave is on its way, which the link frames again through the readers it reached. | 277 236 |
| `MCSubNodesReachFlicker` | `MCSubNodesReach` with a source that stabilizes, read through one value sub-node and its state by one child and through the other by the second: a framed write whose delivery stabilized reaches every child, one that stabilized nothing only the readers of what it changed. | 17 297 |
| `MCSubNodesReachFlickerBody` | The source of `MCSubNodesReachFlicker` written by a body (a child of a second source): the run's delivery stabilizes first, or filters. | 912 |
| `MCSubNodesReachReflow` | `MCCutReflow` with sub-nodes and `ParentFilter`: a reader of the second sub-node reflows the reader of the first in the propagation window of an unframed write that reached only it, and the seed frames the wave again through that write's readers alone. | 14 270 |
| `MCSubNodesFlickerAsync` | An async node with one sub-node that stabilizes, whose runs suspend: a reader of its state stamp and a reader of its value and state stamp. | 110 908 |
| `MCFlickerPlain` | Plain nodes stabilize their state and error, each through its own stamp: a plain source under a write, read by its state's reader alone, and a plain derived node of it that may panic, read by its state's reader and its error's, with `ParentFilter`: each reader reruns only for a change of the stamp it reads, and a write whose delivery stabilizes nothing reaches no reader of the source's state. | 464 916 |
| `MCFlickerApart` | `MCSubNodesFlickerAsync` with `Apart`, a reader of its state and one of its error: a stabilization between polls moves either stamp or both, and each reader reruns only for its own. | 403 082 |
| `MCOutputsFeed` | A feed with two outputs, created from outside, and a reader of each, under a write to one output: the block keeps running and emitting, and each write or item reruns only the readers of what it names. | 597 654 |
| `MCOutputsFeedOwn` | A feed with its own value and an output, created from outside, and a reader of each, under a write to either: one to the output stops nothing, one to the own value stops the block, whose emits after that are refused. | 429 430 |
| `MCOutputsWhole` | A derived node with two outputs over a source, and a reader of both, under two racing writes: a run's one emit names both outputs, which land together, a superseded run's is refused, and a reader's run that may have read part of an item is never its last. | 45 073 |
| `MCEmitter` | An async derived host-node on a source, under two writes, whose suspending polls emit, changing its value or not, and which may return one more: a replacement run's poll that emitted releases, then ends its protection. | 170 153 |
| `MCEmitterTwice` | An emitter with two outputs, whose first polls may emit twice and return one more, and a reader of the first output and of a source of its own, each source written once: the reader's run for its own source may start between the emits, and the propagation window waits for it. | 1 131 004 |
| `MCEmitterStarved` | The host-node of `MCEmitter` alone under three writes, its values never changing: the third write waits for the run that took over at the second, whose poll releases before it is superseded. | 791 452 |
| `MCOwnFeed` | An async source block that emits its node's own value as it goes, created from outside, and its child, under a write: its emits stop nothing, the write stops it, and an emit it makes after that is refused. | 33 343 |
| `MCOutputsFail` | A derived node with two outputs that may panic and is disposed of under `disposed: FAIL`, and a reader under `resilience: NONE` of the output its runs may never emit, under a write: the reader fails with the node. | 2 352 |
| `MCFlickerFail` | `MCCutFail` with `FlickerSuppression` and `ReadsStabilized`: a failure, a failure through parents and a recovery without a run are each stabilized, and the child and grandchild fail on what was stabilized. | 4 177 |
| `MCFlickerRecover` | `MCRecover` with both: an async node's failure in a later poll is stabilized as the poll ends, before the child windows that carry it. | 119 933 |
| `MCFlickerRunning` | A node that may panic, its async child and that one's own (both `resilience: NONE`) under two writes: a failure that reaches the child in its first poll shows as that releases, and the reader fails with it. | 51 857 |
| `MCFlickerDispose` | `MCDispose` with both: a ghost under `disposed: FAIL` is stabilized as it is retired, and its child fails only then. | 39 980 |
| `MCFlickerShutdown` | `MCShutdown` with both: a run a shutdown drops stabilizes its failure, and a node given up stabilizes it as it is abandoned. | 398 |
| `MCFlickerPassing` | An async node whose runs may panic, suspend or end, under three writes, the second made once the first has settled, with both: a rerun after a failure is superseded within its first poll, which ends or suspends, and the node shows its failure until the next run decides. A `Ready` node's flicker to `Pending` is not told apart, nor are blocks a refresh replaces: the edge tests and loom check those. No model sets `FlickerSuppression` with `Blocks` or `TwoEmits` non-empty, so none exercises the `passing` steps `Scheduling.tla` has for them (in `WStamp`, `T_Emit` and `T_Poll`). | 144 318 |

States are the distinct states TLC finds once it has explored every behaviour, with `OneEnd` and
`CutOff` on and the steps of [Merged steps](#merged-steps) merged. The `MCCut…` models name the cut-off's cases, whose sources are
solo; the others' writes are cut off too wherever their sources are solo. One model per state space:
`MCSupersede` (a synchronous chain under two writes) explored exactly `MCCutChain`'s states and
`MCPortsTold` the behaviours of `MCSubNodesFlickerFail` without a panic, so both were removed on 2026-12-02
and their rules moved to those models (the tables give the states on the new model). Each model's
`MaxPropagationWindows` is the number of propagation window ids its behaviours use, and `MaxHooks` is 0 where no cut rerun is
ever made: an audit of every reachable state set them on 2026-12-02, leaving every count as it was.
`MCWhole`, `MCDiamond` and `MCCutKeyed` keep larger bounds. A model whose behaviours change needs its
bounds checked again: `NoAnomaly` fails when a propagation window id or a hook slot runs out.

### Findings

TLC's first runs found two races in v0.4.0.1, and the loom model written for the first exposed a third.
Each is reproduced in the engine by a loom model and fixed in v0.4.0.2:

1. Two runs serving one propagation window that wrote the same source each released its children, through one wait
   per child. One delivery's release could reach a child while the other still framed the child's
   region, so a node below waited forever and the propagation window never settled.
2. A run superseded after publishing its value dropped the value's stamp, so its children never reran
   if the run replacing it computed an equal value. The successor now releases with that stamp.
3. A parent framed again in a propagation window while its earlier release there was still under way gave its
   child two releases for one wait; the one carrying no change could arrive first and settle the child,
   which then never saw the change.

The fix for the first and third: a child counts the releases each parent owes it, and each release
reaches exactly the children its framing counted. For the second, the run that takes over a superseded
run's propagation windows releases with the stamp of the item it published. Undoing either fix in the model fails it
again: waits that do not count break `NoStuckWait` on `MCSharedTarget`, and dropping the successor's
stamp breaks `ScopeConsistent` on `MCCutChain`.

The architectural review of 2026-11-22 found a fourth, which the model missed because `ScopeConsistent`
checks only that runs started: a run started after a write, but before the write's propagation window reached its
node, absorbed the change, so the write's entry settled unchanged and its propagation window could settle, `flush`
returning, before the run published. `AbsorbedReleased` and `MCAbsorb` catch it (2 937 states, 3
seconds). The fix in v0.5.0: such an entry joins the run in flight while that run has not released, and
otherwise settles with the node's current version. With it, `MCAbsorb` passes: 265 525 states, depth 77,
3 minutes.

Extending the model to generators, `batches: WHOLE`, creator order, resilience, reflows and disposal
(2026-11-25) found three more faults in v0.5.0's engine, each fixed with a test that fails without it:

1. A run that failed after it had released its propagation windows, in a later poll of an async body or after a
   generator's item, put its node into `Failed`, but nothing told its children: one under
   `resilience: NONE` or `PARTIAL` stayed `Ready` until the next change reached it.
   `ResilienceConsistent` fails on `MCRecover` in 28 seconds. Such a run now tells its children through
   child windows, as an item that changed nothing would. Edge tests:
   `a_failure_after_the_first_suspension_reaches_strict_children`, and, for a run that fails after its
   emits, `a_host_failing_after_an_emit_fails_its_strict_children`.
2. The absorbed change of the fourth finding had a second form: when the run that read it was
   superseded and had handed its propagation windows over before the write's entry was decided, the entry settled,
   and `flush` could return before any value that includes the write. `AbsorbedReleased` fails on
   `MCWhole`. The entry now joins the handover, and the successor releases it. A whole node whose run
   waits behind a propagation window also starts it once that window joins, or settles with only a handover left; it
   could otherwise wait forever. Loom model: `a_change_absorbed_by_a_superseded_run_waits_for_its_successor`
   (the edge test that staged it with sleeps stopped reaching the handover once `flush` ran the
   successor itself).
3. A node disposed of while a write's framing walk was on its way below it released its surviving
   children when it was retired, before the walk reached them; the walk then made them wait on the
   ghost, which never released again, so the propagation window never settled. `NoStuckWait` fails on `MCDispose` in
   3 seconds. A walk now opens no entry below a ghost, whose survivors rerun anyway. Loom model:
   `a_write_frames_through_a_node_being_disposed`.

Undoing each feature's rule in the model fails it, on two shared cores here:

| Undone | Fails | Model | Time |
| --- | --- | --- | --- |
| A late failure tells the children | `ResilienceConsistent` | `MCRecover` | 28 s |
| An absorbed change joins a handover | `AbsorbedReleased` | `MCWhole` | 27 min |
| A walk skips a ghost parent | `NoStuckWait` | `MCDispose` | 3 s |
| Survivors rerun | `ResilienceConsistent` | `MCDispose` | 4 s |
| A whole node's run waits while an entry of it does | `WholeTogether` | `MCWhole` | 16 s |
| A gated node does not start | `CreatorFirst` | `MCCreator` | 5 s |
| Settling, joining and finishing wake gated nodes | `Terminates` | `MCCreator` | 10 min |
| A reflow makes its node run | `ReflowRan` | `MCReflowBack` | 5 s |

Extending the model to creation, keyed reruns, async source blocks, `defer` and shutdown (2026-11-27)
found one more fault in v0.5.0's engine: a run task dropped because its runtime shut down failed its
node, but told none of its children, which had been released already, at the run's first poll or as it
finalized: one under `resilience: NONE` or `PARTIAL` stayed `Ready` beside its failed parent.
`ResilienceConsistent` fails on `MCShutdown` in 46 seconds. The node now tells the children of the
propagation windows the dropped run served through child windows, as a run failing after its release does. Edge
test: `a_runtime_shutting_down_fails_the_strict_children_of_its_runs`; fault-injection (FI) test W8.

Undoing each new rule fails the model:

| Undone | Fails | Model | Time |
| --- | --- | --- | --- |
| A shutdown tells the children of the dropped run's propagation windows | `ResilienceConsistent` | `MCShutdown` | 7 s |
| A node decides nothing before its seed | `SeededFirst` | `MCCreate` | 9 s |
| Linking opens entries in the propagation windows a parent still owes | `ScopeConsistent` | `MCCreate` | 2.5 min |
| A poll's creations are delivered with its batch | `Terminates` | `MCCreateRun` | 31 s |
| A keyed node waits until its creator's run reclaims it | `CreatorFirst` | `MCKeyedRerun` | 33 s |
| A reclaim with new captures reruns its node | `RefreshRan` | `MCKeyedRerun` | 7 s |
| A write cancels the block's run | `BlocksStop` | `MCBlock` | 3 s |
| A run start closes a stopped block's propagation windows | `BlocksStop` | `MCBlock` | 4 s |
| A deferred function fires once its propagation window has settled | `DeferAfterChanges` | `MCDefer` | 2 s |
| A deferred function holds a scope token until its writes are delivered | `DefersRan` | `MCDefer` | 3 s |

Modelling a run's end in one lock section (`OneEnd`, 2026-11-30, scheduling research H5) and the walk
cut-off (`CutOff`, 2026-11-30, research H16) found one fault, in H16's own design before adoption: a
seed upgraded a runnable entry that then ran before its children were framed (`NoStuckWait` on
`MCCutReflow`); the seed decides such an entry again once its children are framed. Undoing their
rules, on the models as they are (both constants on; states and times as for the 2026-12-03 tables
below):

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| The one-step end wakes the nodes the run gated | `Progress` | `MCCreatorFramed` | 32 521, 12 s |
| The one-step end queues a follow-up run (D2) | `Progress` | `MCReflowSync` | 3 108, 2 s |
| A link frames the waves under way at its parents' roots again (Case N) | `NoGlitch` | `MCCutJoin` | 289, 1 s |
| Both re-framings, on a link and on a seed: the wave is only forgotten | `NoGlitch` | `MCCutChild` | 215, 1 s |
| A seed frames the wave of its node's root again | `NoGlitch` | `MCCutKeyed` | 27 852, 14 s |
| Framing upgrades the uncounted entries and records it meets | `ScopeConsistent` | `MCCutJoin`, `MCCutWriteBack` | 262, 1 s; 415 at 2026-12-01 |
| A link counts only counted obligations | `WaitsCounted` | `MCCutJoin` | 11, 1 s |
| An uncounted release opens an entry for a child whose resilience sees failures | `ResilienceConsistent` | `MCCutFail` | 1 664, 2 s |
| A seed that upgrades a runnable entry decides it again after framing | `NoStuckWait` | `MCCutReflow` | 1 051, 2 s |

H16 found, with `OneEnd` off, that removing the seed's re-framing alone fails neither `MCCutChild`
nor `MCCutReflow` (the link frames the wave already in the first, and the second writes from bodies,
so it checks no glitch), and removing the link's for single-parent nodes fails nothing in
`MCCutChild` (the seed's catches it): each covers the other there, and only `MCCutKeyed`, a node
seeded in the wave's propagation window with no link before, needs the seed's alone.

Every rule undone in the tables above still fails a model with both constants on. In this table and
those after it, the states and time are those of `tla_fault_injection.py` on the rule's own model, on one
worker, on 2026-12-03, with the [merged steps](#merged-steps) and [termination without
fairness](#termination-without-fairness): the states TLC had explored when it met the violation,
fewer than before the merged steps for most rules. The rules that failed only `Terminates` fail
`Progress`, at the first stuck state. A figure dated 2026-12-01 is for a model no rule of the script
names, from that day's spec.

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| Waits count each release a parent owes (finding 1) | `NoStuckWait` | `MCSharedTarget` | 8 155, 4 s |
| A successor releases with its predecessor's stamp (finding 2) | `ScopeConsistent` | `MCCutChain` | 9 120, 5 s |
| An absorbed change joins the run in flight (finding 4) | `AbsorbedReleased` | `MCAbsorb` | 1 730, 2 s |
| A late failure tells the children | `ResilienceConsistent` | `MCRecover` | 6 299, 4 s |
| An absorbed change joins a handover | `AbsorbedReleased` | `MCWhole` | 262 184, 2.1 min |
| A walk skips a ghost parent | `NoStuckWait` | `MCDispose` | 146, 1 s |
| Survivors rerun | `ResilienceConsistent` | `MCDispose` | 102, 1 s |
| A whole node's run waits while an entry of it does | `WholeTogether` | `MCWhole` | 2 966, 3 s |
| A gated node does not start | `CreatorFirst` | `MCCreator` | 82, 1 s |
| Settling, joining and finishing wake gated nodes | `Progress` | `MCCreator` | 56 711, 21 s |
| A reflow makes its node run | `ReflowRan` | `MCReflowBack` | 138, 1 s |
| A shutdown tells the children of the dropped run's propagation windows | `ResilienceConsistent` | `MCShutdown` | 165, 1 s |
| A node decides nothing before its seed | `SeededFirst` | `MCCreate` | 700, 2 s |
| Linking opens entries in the propagation windows a parent still owes | `ScopeConsistent` | `MCCreateFramed` | 5 676, 4 s |
| A poll's creations are delivered with its batch | `Progress` | `MCCreateRun` | 3 103, 3 s |
| A keyed node waits until its creator's run reclaims it | `CreatorFirst` | `MCKeyedRerun` | 6 117, 3 s |
| A reclaim with new captures reruns its node | `RefreshRan` | `MCKeyedRerun` | 273, 1 s |
| A write cancels the block's run | `BlocksStop` | `MCBlock` | 71, 1 s |
| A run start closes a stopped block's propagation windows | `BlocksStop` | `MCBlock` | 70, 1 s |
| A deferred function fires once its propagation window has settled | `DeferAfterChanges` | `MCDefer` | 6, 1 s |
| A deferred function holds a scope token until its writes are delivered | `TreeCounts`, and `DefersRan` without it | `MCDefer` | 3, 1 s |

A review of rc.2 (2026-12-01) found that `AbsorbedReleased` and `DeferAfterChanges` checked only the
written node's children, and `ScopeConsistent` one count for every scope at once, so no property saw a
change that reached a node but not the nodes below it before its writer's `flush` returned. Both
follow the change down the written node's chains of single synchronous parents (`ChangesSeen`), and
found two faults in rc.2's engine, each fixed in both with a loom model that fails without the fix:

1. An uncounted release whose change the child's last run had absorbed was dropped once that run had
   released, though its item had gone out only in another writer's propagation window: the second writer's
   `flush` returned before the node below had run on a value that includes its write.
   `AbsorbedReleased` fails on `MCCutChain` (2 018 states, 3 s). Such a release opens the child's
   entry while the child's version is newer than the change, and `Decide` settles it with that
   version, as it does a framed one; a child whose value is older than the change still stops it.
   Loom model `a_change_absorbed_by_a_released_run_reaches_the_end_of_the_chain`, FI test W19.
2. A body reads its parents after its run starts, so a run can read a change stamped after its
   start. The change's own entry then reruns the node, whose equal value released nothing, while the
   value that includes the change had gone out only in the first run's propagation window: framed or not, `flush`
   returned early. With carried changes judged by when a value was published, not when its run
   started, `AbsorbedReleased` fails on `MCCutChain` (26 013 states, depth 27, 56 s). An entry a run
   takes or joins releases with at least the node's version when that version is newer than the
   entry's change (`entry_carry`, `EntCa`). Loom model
   `a_change_read_after_its_run_started_reaches_the_end_of_the_chain`, FI test W20.
3. Found by loom in the same review, not by TLC, as `Scheduling.tla` committed in one step: a commit
   put a value in the cell before it took its stamp, so a run could read the value first and publish
   under an older stamp than the change's. Then no stamp showed that the run had absorbed the change,
   and the writer's `flush` returned before the nodes below had run on that run's value (loom model
   `a_change_read_as_it_lands_reaches_the_end_of_the_chain`). `Landing` splits a commit into the
   step that lands the value and the step that stamps it; with the value readable from where it
   lands (`ReadsStamped` false), `AbsorbedReleased` fails on `MCLanding` (58 732 states, depth 30, 92 s), on loom's trace.
   A commit takes its stamp and stores its version before it releases the value cell's lock;
   FI test W21.

The edge test of W6 no longer caught its fault at rc.2: its `flush` runs the successor itself
on the fast path before it returns, so settling beside the handover went unseen. The loom model
`a_change_absorbed_by_a_superseded_run_waits_for_its_successor` catches it, framed; `MCCutAbsorb`
checks the handover under the cut-off.

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| An uncounted release opens an entry while the child's version is newer than its change (1) | `AbsorbedReleased` | `MCCutChain` | 959, 2 s |
| An entry a run takes or joins releases with a newer version (2) | `AbsorbedReleased` | `MCCutChain` | 6 283, 4 s |
| An uncounted release opens an entry while a run or handover of the child owes a propagation window | `AbsorbedReleased` | `MCCutChain` | 433, 2 s |
| An absorbed change joins a handover, unframed | `AbsorbedReleased` | `MCCutAbsorb` | 78 580, 26 s |
| An absorbed change joins the run in flight (finding 4, rerun) | `AbsorbedReleased` | `MCAbsorb` | 1 730, 2 s |
| A value is readable only once its stamp is taken (3, `ReadsStamped`) | `AbsorbedReleased` | `MCLanding` | 14 636, 6 s |


Two rules guard framed regions only, and stop failing models whose sources are solo, so each
has a twin of its old model whose source is not: linking opens entries only for counted obligations,
so in `MCCreate`, whose write is cut off, the link frames the wave again instead; and the one-step
end's wake fails nothing in `MCCreator`, `MCCreateRun` or `MCKeyedRerun`, whose writes are cut off.
`MCCreateFramed` and `MCCreatorFramed` put a node under `batches: WHOLE`, which makes the source's
region not solo, and fail again.

Sub-nodes (2026-12-01, spec 7.6; research/ports) found no fault. Undoing their rules:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A release to a sub-node reader carries the change of the sub-nodes it reads | `SubNodesPrecise` | `MCSubNodesDerived`; `MCSubNodes`, `MCSubNodesAsync` | 91, 1 s; 63, 539 at 2026-12-01 |
| The same, but no change at all reaches a sub-node reader | `ScopeConsistent` | `MCSubNodesCut` | 364 at 2026-12-01 |
| The same | `AbsorbedReleased` first, and `ScopeConsistent` without it | `MCSubNodesDerived` | 105, 1 s; 517 without `AbsorbedReleased` |
| The same | `AbsorbedReleased` | `MCSubNodes` | 62, 1 s |
| Recovery compares the stamps of the sub-nodes read | `SubNodesPrecise` | `MCSubNodesRecover` | 838, 2 s |
| A release hands none only if the read sub-nodes' change is older than its own, as well as seen | `AbsorbedReleased` | `MCSubNodesAsync`; `MCSubNodesCut` | 2 906, 2 s; 19 066 at 2026-12-01 |

The state and error stamps, as status stamps (2026-12-01, spec 7.6; research/ports), found no fault. Undoing their rules:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A stabilization raises the carry of the release it rides on | `ScopeConsistent` | `MCSubNodesFlickerFail` | 527, 1 s |
| Every child of a node that stabilizes is filtered | `SubNodesPrecise` | `MCSubNodesFlickerFail` | 615, 2 s |
| A child naming no sub-nodes of a node that stabilizes reads its sub-nodes alone | `ScopeConsistent` | `MCSubNodesFlickerFail` | 378, 1 s |
| The same | `AbsorbedReleased` | `MCSubNodesFlickerSource` | 35, 1 s |

In `MCSubNodesFlickerSource` undoing the first two fails nothing: a write is always a change of some
sub-node, so the state's reader runs for it whether or not its release carries the stabilized stamp, and a
child read unfiltered runs for it rightly. The model checks that stabilized stamps on writes, framed or not,
break nothing; the derived models check that they reach their readers and no one else.

Two rules fail no property here. Handing none for a seen, older change (instead of that change)
spares a writer's scope from waiting on an unrelated sub-node reader's run: the edge test
`a_write_to_one_sub_node_does_not_wait_for_a_reader_of_another` and FI test P4 check it, and it
shrinks `MCSubNodesCut` from 530 977 states to 479 857 and `MCSubNodesAsync` from 90 217 to 85 321.
Capping the change a release hands a sub-node reader at the release's carry: without it (and before the
first rule) `MCSubNodesCut` explores 546 247 states and `MCSubNodesAsync` 90 609, and every property
holds. The cap is kept so a sub-node reader takes from each write exactly what a plain child would,
minus writes that change none of its sub-nodes. `MCSubNodes` with its writes racing instead of deferred ran
28 minutes without finishing or failing; it is a candidate for `extended.yml`.

Filtering writes at the parent (`ParentFilter`, 2026-12-05; research/rc3-optimizations, subnode-readers)
found no fault. Its models explore fewer states than their twins without it (`MCSubNodesReachCut` 44 665
against `MCSubNodesCut`'s 105 321): the releases to readers of unchanged sub-nodes are gone. Undoing its rules:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A write frames and releases only the readers of the sub-nodes it changed | `WritesReachReaders` | `MCSubNodesReachCut` | 8, 1 s |
| A write frames the list its release goes to | `NoStuckWait` | `MCSubNodesReach` | 32, 1 s |
| A framed write releases the list its framing counted | `WritesReachReaders` | `MCSubNodesReach` | 17, 1 s |
| A link frames a wave again through the readers its write reached | `NoStuckWait` | `MCSubNodesReachLink` | 466, 2 s |
| A delivery that stabilized a state or an error reaches every child | `AbsorbedReleased` | `MCSubNodesReachFlicker` | 27, 1 s |
| A delivery stabilizes before it frames | `ScopeConsistent` | `MCSubNodesReachFlicker` | 5 901, 4 s |
| A seed frames a wave again through the readers its write reached | `NoStuckWait` | `MCSubNodesReachReflow` | 312, 1 s |

The order of stabilizing and framing matters: with `Stabilize` free to raise a framed write's carry after its
framing (the order undone), the write of sub-node 2 frames only its reader, the stabilized carry
then releases both children, and the state's reader, never framed, drops its counted release and misses the
state (`MCSubNodesReachFlicker`, depth 29). The engine stabilizes in `deliver_framed` before
`written_readers`, so the list it frames is the list it releases. A seed frames a wave again in
`MCSubNodesReachReflow`: the write changes sub-node 2, reaching node 4 alone, whose run reflows node 2 in
the wave's propagation window; framing node 2 from the source there (the seed's rule undone) leaves it waiting on a
release that goes only to node 4. Undoing the stabilizing rule on `MCSubNodesReachFlickerBody` fails
`ScopeConsistent` (70 states); undoing the order there fails nothing, since a body's write changes
every sub-node of a source in the model, so its framing and release lists are the same either way. A later poll's delivery
(`T_Child`) stabilizes the same way, but no `MCSubNodesReach…` model has an async run writing a source
that stabilizes, so that step is not reached.

`NoGlitch` has two forms. Under `CutOff` a wave framed again releases stamps already published, so
the obligation form (no run starts on an entry while a parent still owes the propagation window) flags runs that
are right; the value form takes its place there: a run that publishes its first item for a propagation window it
still owes is a glitch if a run of one of its children took that propagation window already. Both were run side by
side on the models before the constants (both off, with the propagation windows each slot took recorded in every
model, 2026-12-01):

- With no fault, the value form flags nothing in `MCAbsorb` (347 149 states) or `MCCreate` (202 032).
- The obligation form fails under none of the rules above tried against it (finding 2's and 4's
  undone on `MCAbsorb`, linking's and seeding's on `MCCreate`), nor under three of four glitch
  faults written for this check (a run starts on an entry that is not ready; a link waits on no
  parent; a frame stops at the first node) on `MCAbsorb` or `MCCreate`. The fourth, a frame that
  meets an entry already open adds no wait, fails it on `MCDiamond` (19 595 states).
- That one the value form does not flag in `MCDiamond` (6 083 421 states in 30 minutes): its other
  side never changes, so the join that started before that side released computed the right value.
  With both sides changing (`MCDiamond` with `Changing = {2, 3}`) it flags it at 110 821 states, in
  25 seconds, and on the final `MCDiamond` that fault fails `ScopeConsistent` (131 383 states):
  the side's release, arriving after the join ran, finds no wait and is dropped.

So the value form catches every glitch the obligation form catches that publishes a wrong value, and
what it lets pass, a run started early on values that happen to be current, the other invariants
catch when it matters. Both forms stay in the spec, chosen by `CutOff`.

Every model has a rule of its own (2026-12-02). Thirteen models no table above named got one: a rule
the model exists to check, or a rule above on a model that checks it too, rerun there (`MCSubNodesCut`
was named beside the model the code ran). The frame rule is the one the
`NoGlitch` comparison above found on `MCDiamond`.

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A frame that meets an entry already open adds a wait | `ScopeConsistent` | `MCDiamond` | 47 221, 23 s |
| A reflow makes its node run | `ReflowRan` | `MCReflow` | 1 385, 2 s |
| A later poll's item reaches the propagation windows the run served through child windows | `ScopeConsistent` | `MCAsyncChain` | 4 032, 3 s |
| A release to a sub-node reader carries the change of the sub-nodes it reads | `SubNodesPrecise` | `MCSubNodesCut` | 558, 2 s |
| A stabilization raises the carry of the release it rides on | `ScopeConsistent` | `MCSubNodesFlickerAsync` | 314, 1 s |
| A link frames the waves under way at its parents' roots again | `NoGlitch` | `MCCutOutside`, `MCCutJoinBeside` | 2 655, 862; 2-3 s |
| Both re-framings, on a link and on a seed | `NoGlitch` | `MCCutChildBeside` | 2 111, 2 s |
| Only a batch's solo sources go unframed | `NoGlitch` | `MCCutMixed` | 2 803, 3 s |
| A node its parents no longer fail is restored | `ResilienceConsistent` | `MCResilience` | 32 077, 16 s |
| A settled propagation window starts its cut reruns | `ScopeConsistent` | `MCWriteBack`, `MCBinding`, `MCCutWriteBack` | 240, 306, 117; 1-2 s |

A failure through the parents is a state, not the end of a run (9.2): the child's run goes on, and is the node's last run
as the parents recover, so a value that matches its inputs shows again without another. Only what the stamps don't ask
for is owed, a reflow or a forced rerun the failure prevented, which 7.2 makes runnable whatever they say. Tests in
`crates/validation/tests/validation/bt_resilience_recovers_by_state.rs` and beside `decide` and `start_run`. Undoing each
rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A parent's failure lets the run in flight go on | `FailuresEndNoRun` | `MCRecoverRunning` | 12 794, 16 s |
| The run's first release shows what its parents have failed the node with meanwhile | `ResilienceConsistent` | `MCFlickerRunning` | 47 751, 35 s |
| A node that failed by itself beneath its parents' failure reruns as they recover | `OwnFailureRetried` | `MCRecoverOwn` | 32 382, 26 s |
| A node with a run in flight is failed by its parents no longer than they fail it | `RecoversWhileItRuns` | `MCRecoverInFlight` | 120 281, 100 s |
| A node whose last run its inputs still match recovers without another | `RecoversPrecisely` | `MCRecoverRunning` | 19 852, 15 s |
| A reflow or a forced rerun a parent's failure prevents is owed | `ReflowRan` | `MCRecoverPrevented` | 14 495, 13 s |
| So is one a start prevents | `ReflowRan` | `MCRecoverPrevented` | 16 466, 17 s |
| A reflow of a node its parents fail waits for the run in flight, which goes on as they recover | `RecoveriesLetReflowsWait` | `MCWaitingRecovers` | 1 352, 13 s |

That the failure's window is released with those the run has yet to release fails nothing when undone (`MCFlickerRunning`,
47 873 states): settled at once, it tells the node's children of the failure sooner, and of what the run brings after
that. The models check only the reflow half of the last two rules: no forced rerun meets a failure in them, and
that half (a disposed parent, a keyed refresh, and what a cut rerun carries on) is checked by the Rust tests.

Two rules first tried did not fail in 12 minutes: a replacement run's first item reaching propagation windows its
predecessor released (`MCAsyncChain`, 256 000 states) and filtering every child of a node that
stabilizes (`MCSubNodesFlickerAsync`, 374 776 states).

Outputs (2026-12-04, spec 3.7, ahead of rc.3's code) found no fault in the protocol. Outputs are
sub-nodes, so most of their rules were checked already: an emit changes only the sub-nodes it names and only
their readers run (rule 2's first part and rule 3: `SubNodesPrecise` on `MCSubNodesDerived`), a write of
one output reruns only its readers (rule 4's first part, `MCSubNodesCut`), outputs chain through nodes
with sub-nodes (`MCSubNodesDerived`), and a stabilized state reaches only readers of the state stamp
(`MCSubNodesFlickerFail`). An output's handle is its node's with the output's index (7.6) and a dependency
on an output is one on its node, so rules 1 and 7 add nothing to `Lifetimes.tla`. Undoing the new
rules:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A write to an output of a feed stops nothing | `FeedsRun` | `MCOutputsFeed` | 4, 1 s |
| A write to a feed's own value stops its block | `FeedsRun` | `MCOutputsFeedOwn` | 4, 1 s |
| A superseded run's items, and the emits in them, are discarded | `SupersededDiscarded` | `MCOutputsWhole` | 690, 1 s |
| A reader of an output sees its node's failure, the output emitted or not | `OutputsFail` | `MCOutputsFail` | 864, 1 s |
| An entry whose change is newer than its node's run in flight reruns the node | `AbsorbedReleased` first, and `ReadsWhole` without it | `MCOutputsWhole` | 5 328, 3 s; 37 210, 13 s |

Rule 2 says a reader of several outputs, or of an output and the node, never sees part of a run. An
item changes its sub-nodes in one step, so no state holds part of one; but a body reads one sub-node at a
time while other propagation windows' runs publish. With `ReadsWhole` replaced by "no run may read part of an
item", `MCOutputsWhole` fails at depth 21 (14 284 states): two writes race, the reader's run for the
first write's propagation window starts, the derived node's run for the second publishes an item changing both
outputs, and the reader's body may read one output before that item and the other after it. The
second propagation window then reruns the reader, which is what `ReadsWhole` checks: a run that may have read part
of an item is never a node's last, and within one propagation window no reader runs before its parent's item
(`NoGlitch`).

A source node's body is evaluated when the node is created, so a synchronous body's emits are its
outputs' first values: such a node is, from then on, a source with sub-nodes (`Init`), and a write after
`node!` returns replaces them. The clause of rule 4 that keeps the emit of a write and an emit in one
batch applies to the emits of later polls, such as a feed's. Here a write to a feed's output and the
feed's item naming it are ordered by their commits, each one step (under the node's write lock in the
engine): the later is kept. An emit commits when it is made, so it replaces a write made before it, while
its poll runs or before the block's first poll, and a write made after it, in the same poll too, is kept
until the next emit.

A node reflowed from its own body (2026-12-12, spec 7.4 Case W) was seeded like any reflowed derived
node: its own writer was on the chain, so the seed was cut and the node reran once its propagation window settled.
The engine now delivers such a reflow as a source's write (`reruns_on_reflow`): the node's children are
framed and released with the reflow's stamp, and the node is neither seeded nor evaluated. The models
follow; no earlier model has a node among its own `Targets`, so every count holds. In
`MCSelfReflowAsync` the reflow of a later poll goes out through the poll's child windows, in the release
of the poll's item when it has one, with the newer stamp. Undoing the rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A node reflowed from its own body reruns only its children | `CutsNeedCycles` | `MCSelfReflow`, `MCSelfReflowAsync` | 926, 106; 1-2 s |

The children reran under the old rule too, through the cut entry's settling, so the extra cut and the
node's cut rerun are all that tells the rules apart: with `CutsNeedCycles` off and a hook slot to rerun
in, `MCSelfReflow` passes undone (36 248 states). `MCSelfReflowAsync` undone, with two hook slots and
four propagation windows, failed `NoStuckWait` (4 417 states, depth 40): the cut rerun started while the node's first
run was still polling. That was the engine fault below, not this rule's; with the seed's hold it passes
undone but for `CutsNeedCycles` (51 141 states, depth 84). Taking the reflow out of the first poll's
delivery fails `ScopeConsistent` on both models, and `AbsorbedReleased` on `MCSelfReflow` without it;
taking it out of a later poll's, or releasing the item there without the reflow's stamp, fails
`ScopeConsistent` on `MCSelfReflowAsync`.

A seed's entry could be decided before the seed had framed its node's children (2026-12-12, spec 7.2,
Framing). `MCWriteBack` with its writer async, polling twice (`MaxPolls = 2`, `MaxPropagationWindows = 5`), failed
`NoStuckWait` at depth 61 (27 958 states), on the rc.3 candidate and before the self-reflow change
alike; no model had an async cut writer. The writer is cut in the propagation window it serves (1) and, after its
second poll writes again, in that poll's child window (2), so two cut reruns of it wait on two propagation windows.
Propagation window 2 settles first: its rerun H1 seeds the writer in window 3 and frames its child there. Propagation window 1
settles: H2 seeds it in propagation window 4, opening the entry under the writer's lock, and is to frame the child
next. H1 evaluates the writer and decides every ready entry, propagation window 4's among them; the run started for
both ends at its first poll and releases the child in 3 and 4; in 4 the child has no entry yet, so that
release is ignored. H2 then frames the child in 4, waiting on a release that has gone: propagation window 4 never
settles. The engine takes these steps: `rerun_cut` (`engine/protocol/propagate.rs`) calls `seed`, which opens
the entry in one section of the node's lock and calls `frame` after releasing it, then `evaluate_ready_entries`, which
decides every entry with no waits that is not runnable; `decide` queues a run, `start_run` takes the
runnable entries, `end_first_poll` releases the subscribers, and `release_children` ignores a counted
release that finds no entry. Nothing in the engine kept another step's `evaluate_ready_entries` out of that window, so
a `flush` could hang. Cut reruns are one way in: two outside writers reflowing one derived node do the
same in 16 steps (`MCReflowTwice` without the fix, 1 418 states), as does any delivery that seeds a node
another step evaluates, and the loom model `concurrent_reflows_of_one_node_settle` hangs the engine so
(FI test W23).

The engine now holds such an entry (`RunReason::FRAMING`): a seed that frames its node's children marks it,
`decide`'s callers (`evaluate_ready_entries`, `release_children`) leave it alone (`OpenEntry::is_undecided`), and the
seeding step's own `evaluate_ready_entries` lifts the holds its seeds took, from the list `seed` and `seed_reflow`
return to `deliver_framed` and `rerun_cut`, then decides. The model's entries carry `hd`, set by
`SeedStep` and `H_Seed` (`hold`), lifted by the evaluate step (`Lifted`), and read by `Undecided`.
`MCReflowTwice` and `MCCutAsync` pass. Of the old models, the hold moves `MCCutReflow` (14 390 to 13 818
states) and `MCSubNodesReachReflow` (14 842 to 14 270), whose bodies reflow a node another delivery
evaluates: with the hold recorded but not obeyed `MCSubNodesReachReflow` explores its old 14 842 states
and passes, so the 572 states gone are those where another step decided a held entry, none of which
hung there. Every other count holds. The failing configuration, fixed, runs out of propagation window ids with
five or six (`NoAnomaly`: each cut rerun writes again) and passed 1.36 million states unfinished with
seven, so `MCCutAsync` keeps the writer to three clock ticks: the outside write and one write per poll.

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A seed's entry is decided only once the seed's children are framed | `NoStuckWait` | `MCReflowTwice`, `MCCutAsync` | 1 418, 15 891; 3 s, 12 s |

A node's state and error stamped apart (2026-12-20, spec 3.4, 7.6) found no fault. The error is kept
apart from the state, so a stabilization may move either stamp alone: a rerun's `Pending` that keeps its
error moves the state's, failing anew from `Failed` the error's. `Apart` lets `Stabilize` and a
stabilizing delivery move the state's stamp, the error's or both (`StabilizedSets`); off, both move
together and every earlier model explores the states it did. Plain nodes now stabilize as well: a node without sub-nodes of its own is one with a single
sub-node, its value, and a plain source's writes go only to the readers of its value, as `ParentFilter`
has a source's go. `MCFlickerApart` and `MCFlickerPlain` check the two with `Apart`. Undoing the rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A reader of a node's state or error takes from a release only the change of the stamp it reads | `SubNodesPrecise` | `MCFlickerApart`, `MCFlickerPlain` | 3 395, 188; 1-3 s |

Without `Apart` the rule undone fails nothing: both stamps then move together, so a reader of either takes the
same change from a release whichever it reads.

Flicker suppression (2026-12-21, then called the told state; spec 3.4, 7.6, 9.2) adds the state each
node last stabilized (`stabilized`), where the engine stabilizes it, and resilience reading it
(`ReadsStabilized`), as `parent_failures` has since rc.4; off, every earlier model explores the states it
did. A run a shutdown drops stabilizes its failure as it ends, a step before `T_Abandon` records it and
opens the child windows that carry it, so `FailUndelivered` takes that window in too when
`FlickerSuppression` is on. The `MCFlicker…` models pass; `MCFlickerShutdown` explores as many
states as `MCShutdown`, its stabilized state following from the rest, and is kept for the properties and
the rule (S79) it checks. The loom models written beside them (`crates/test/tests/loom/flicker.rs`)
found two engine bugs, both in how a stabilized change reaches a child that read the state before it,
and both fixed with an FI test:

1. A write to an async source stabilizes its state before its release, which carries the change it
   stabilized. A run of the source ending on another thread, with nothing left to release, could
   stabilize the write's change first: the delivery then found it stabilized already, and its release
   carried the value's stamp alone, so a child whose run started between the two read the old state and
   took nothing from the release. The delivery now carries the newest stabilized stamp, and a
   stabilization stays busy until its stamp is set, so a stabilization that finds the state stabilized
   already finds the stamp too. Loom model
   `a_block_failing_while_written_ends_stabilized_as_it_holds`, FI tests W24 and P27 (with
   `a_stabilization_that_finds_the_state_stabilized_already_sees_its_stamp`).
2. An async source's run start entered `Pending` under its node's scheduling lock alone, so a write that
   stopped the block could land between its check of the write count and that step: the write's
   success cleared a `Pending` that the start then set again, and the stopped run's end stabilized
   `Ready` with nothing left to release, for no child. The run now enters `Pending` as it takes its block, under
   the lock of the block, which a write replaces as it lands. Same loom model, FI test W25.

The model does not represent either: it leaves out `Pending` where it shows, and the stabilized stamps a stabilization carries, which `Stabilizes` models apart. That a passing `Pending`
stabilizes nothing (2026-12-25) moved no count of the four models before `MCFlickerPassing`, whose two
writes at most supersede no rerun of a failed node. Undoing each rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| An entry settling with a release stabilizes its node's state | `StabilizedAtRest` | `MCFlickerFail` | 3 550; 8 s |
| A run's poll stabilizes its node's state as it ends (after_poll) | `ResilienceConsistent` | `MCFlickerRecover` | 23 404; 23 s |
| A first poll ending its run in one section stabilizes its node's state (end_first_poll) | `StabilizedAtRest` | `MCFlickerFail` | 4 209; 10 s |
| A retired ghost stabilizes its state (retire's close_served) | `StabilizedAtRest` | `MCFlickerDispose` | 57 380; 39 s |
| A node a shutdown gives up stabilizes its failure (abandon) | `StabilizedAtRest` | `MCFlickerShutdown` | 52; 2 s |
| Resilience reads its parents' stabilized state | `CausesStabilized` | `MCFlickerDispose` | 198; 2 s |
| A node stabilizes nothing while a run's `Pending` passes | `PassingShowsNothing` | `MCFlickerPassing` | 25 288; 15 s |
| A run superseded in its first poll shows nothing as that suspends | `PassingShowsNothing` | `MCFlickerPassing` | 25 290; 18 s |

Two stabilizations fail nothing when undone, on any of the four models: a run start's that closes its
records, since the failure that fails the start reaches the node again as a release whose settle
stabilizes it, and a run end's with no successor, since its last poll stabilized the same state and, at a
shutdown, abandon stabilizes the failure before its child windows reach the children. Each still carries
its stabilized stamp to the releases it makes, which `Stabilizes` models; `tla_fault_injection.py` keeps both as tests that are missed (S77, S81).

Emitters (2026-12-24) model what yield's generators did for protection: a derived host-node's poll that
emits and suspends ends a replacement run's protection, so a body that never ends is superseded by
later input, and does so even when every value it emitted equals its output's, which publishes nothing.
The engine missed the second (found in review): its sink leaves such an emit out, so the poll published
nothing and the run stayed protected. Edge test
`an_emit_of_its_outputs_own_value_ends_the_protection_of_a_run_that_took_over`, FI test E8.

With emits as writes, the engine first ended the protection as an emit committed, in the middle of the
poll: input that waited superseded the run there, it released nothing, and its successor did the same, so
input that never paused starved the readers. `EmitEndsProtection` held, as it asks only that the
protection ends; `EmittedPollReleases` asks for the release. A second fault was hidden while a poll emitted
once, with one stamp: a release dropped a poll's first emit for a child whose run in flight had read it, so
the child settled beside that run, and the propagation window closed before it had released. Edge tests in
`crates/test/tests/edge/emits.rs`, FI tests E10 and P29. Undoing each
rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A suspending poll's emits end a replacement run's protection | `EmitEndsProtection` | `MCEmitter` | 25 009, 14 s |
| Emits equal to the outputs' values end it too | `EmitEndsProtection` | `MCEmitter` | 25 009, 15 s |
| The protection ends after the poll's release, not as the emit commits | `EmittedPollReleases` | `MCEmitterStarved` | 540 739, 212 s |
| A release hands a child every change it brings, one its run in flight read too | `EmitsReachReaders` | `MCEmitterTwice` | 54 710, 30 s |
| An emit of a block a write stopped is refused | `SupersededDiscarded` | `MCOwnFeed` | 111, 1 s |

## Lifetimes

### What it models

- outside handles on each thread, cloned, sent to another thread and dropped, with each node's atomic
  anchor count; the last drop raises a starting point;
- internal handles: a body's captures, which a body may clone into an outside handle, and the handles a
  block took over, which count as outside handles once its lease ends;
- creation in three steps: the node linked with its handle, then its creator's generation and support's
  self-reference, then its writer edges;
- a creator's next run releasing its generation, while its keyed members wait in the holdover, still
  held, until the run reclaims them or ends and releases them; and `.scoped()`;
- freeing as a step of its own once nothing holds a node: its targets and generation become starting
  points, and its body, with what it captured, is dropped later;
- sweeps under the sweep lock, with their exact checks that may give up, the region, the trust of held
  nodes outside it, and the references they hold until after the lock; walks that hold again what support
  let go of, when a count rises from zero and when a writer registers;
- with `FastRise`, rises from zero without the lock: the count rises in one step, marked rising, and the
  rise ends in another, taking the lock and walking if a sweep holds it or support has let go of a node
  that still lives; a sweep may read as zero any count that was zero while it ran, though not the count
  of a node created meanwhile, which starts at one; and a handle added onto a count still rising takes
  the lock. With `SkipSupported`, a count that falls to zero raises no
  starting point while a parent anchors and no node has been scoped. Both are off in the models above
  them in the table, which keep their counts, and on in the others;
- with `TrustStarts` (research/rc3-optimizations, creation-sweeps), a sweep's check of a starting point
  counts a node support holds, other than the starting point, as supported, while no writer is
  registered (the engine, while it swept: while none ever was, `ANY_WRITER`): without writer edges support
  flows from older nodes to newer ones only. Off in every model but the `MC…Trust` ones and `MCTrustWriter`;
- disposal: the freed branch becomes ghosts, which are never anchors, then is torn down in one
  operation: support's references, bodies and generations are released, the ghosts leave their parents,
  and their members, targets and surviving descendants are swept once it ends; a node created with only
  torn-down ghosts for parents is disposed of at once, and one created under a torn-down creator is held
  by neither its creator nor support; a node linked to a ghost after the walk, before the ghost was torn
  down, is handled by that teardown: disposed of with it if all its parents are ghosts, swept as a
  survivor otherwise;
- with `Counted`, design option B of `research/ownership` in place of sweeps: a support count per node,
  changed atomically, and crossings of zero made under the node's own lock, which make a ±1 on each node
  the node's edges reach before they release it, so a cascade not yet done shows as lagging nodes; a
  mark on a node whose crossing up, or registration, left a node below it behind, lifted once nothing its
  edges reach lags or is marked; a rise, creation or lease's end that crosses the lagging nodes below what
  it raised before its handle is the caller's, walking below a node only while it is marked;
  the marks *written above* and *writes below*,
  spread at a writer's registration and inherited at creation; candidates, and trials at the end of an
  operation that claim looped nodes by their marks, read their counts twice and let go of what only the
  walk counts; increments into claimed nodes that leave a flag for the trial to carry out. A handle from
  a rise, a creation or a lease's end is the caller's once that operation's crossings are made, and an
  anchor added onto a rise not done waits for it; a writer's edges count from when its creation returns.
  Off in the models above `MCTrialRise` in the table,
  which keep their counts. What it found is in `research/ownership/experiments/counted-model.md`;
- with `Runs`, the runs of the nodes it names, as far as they bear on lifetimes: a task takes a strong
  reference to the node a write queued, starts its run or declines it, and drops the reference once the
  run has ended, suspended or been declined, which may be after support let go of the node. A node that
  support or its creator let go of, and that no anchor, capture or child reaches, declines a run and owes
  it: settling a node that something reaches again takes the run it owes, which a task then starts, unless
  a run that started since has served it. The run's delivery is `Scheduling.tla`'s, as any seed's. Empty in
  every model but `MCRunTask`.

The engine follows `Counted` (spec §10.1): `MCTrialRise`, `MCTrialTrial`, `MCTrialWriter` and the
`MC…Counted` models describe its lifetimes. The models without it, the `MC…Trust` ones among them, describe
the sweeps counted support replaced and keep their counts as their record.

A sweep reads anchor counts while other threads drop handles, so it may count any anchor that fell
during it. Not modelled: values and the rest of scheduling (in `Scheduling.tla`). The loom models and the edge
tests cover those.

### Properties

| Property | Meaning |
| --- | --- |
| `CountsExact` | Every anchor count is the number of outside handles. |
| `RefsHeld` | A node's parents, generation and captures live while it does, until disposal tears it down. |
| `LetGoSound` | Support never lets go of a node an anchor reaches, unless it is scoped or disposed of. |
| `NoLeak` | Once lithia has nothing left to do, support holds only nodes an anchor reaches. |
| `SupportHolds` | Once lithia has nothing left to do, support holds every unscoped top-level node with parents that an anchor reaches, except ghosts. |
| `GenerationsExact` | A node is in its creator's generation exactly when it names that creator, and a holdover holds only keyed members of it. |
| `GhostsReleased` | A torn-down ghost holds nothing, and support never holds it. |
| `OrphansDisposed` | Once lithia has nothing left to do, a node whose parents are all ghosts is a ghost too. |
| `Terminates` | Under weak fairness, every behaviour reaches a state with nothing left to do. Checked as `Progress` and `Acyclic` together, which imply it. |
| `Progress` | Every state is quiescent or lithia has a step left (`ENABLED <<Internal>>_vars`; outside steps are not fair, so they do not count). |
| `CountsMatch` | With `Counted`: once lithia has nothing left to do, every count is its anchor plus its in-edges from supported nodes, and every node's state follows its count. |
| `SupportExact` | With `Counted`: once lithia has nothing left to do, the supported nodes are exactly those an anchor reaches. |
| `MarksLift` | With `Counted`: once lithia has nothing left to do, some mark of a cascade in flight can be lifted, so none is stuck and every behaviour ends with none. |
| `LastRefSound` | A node support's self-reference would hold loses its last strong reference only when no anchor reaches it. |
| `LetGoStartsNoRun` | With `Runs`: a node that support or its creator let go of, and that no anchor, capture or child reaches, starts no run. |
| `DeclineSound` | With `Runs`: a run is declined only where no anchor reaches the node. |
| `OwedRunComes` | With `Runs`: once lithia has nothing left to do, no node that something reaches owes a run. |
| `Acyclic` | Under `Unfair`, the spec without fairness, no behaviour changes the state forever: the state graph has no cycle. With `Progress`, a fair behaviour ends quiescent and stays so. |

### Models

| Model | Graph and load | States |
| --- | --- | --: |
| `MCReturn` | An effect `e` on `a` and its child on `e` and `y`: handles move between threads, bodies clone what they captured, and a block's lease ends. | 23 240 |
| `MCWriter` | An effect on `x` kept alive by its child; a writer of `x` is created. | 66 731 |
| `MCGeneration` | An effect creates a node in its run, a top-level effect on that node is created, and the creator's next run releases it. | 78 358 |
| `MCScoped` | A scoped effect, its dependent, and a writer whose body keeps the dependent alive. | 77 166 |
| `MCKeyed` | An effect creates a keyed source in its run, and a top-level effect on it is created, which only the creation edge supports; the creator's next run holds the source over, then reclaims it or ends and releases it. | 53 870 |
| `MCDisposal` | Sources `a` and `b`, an effect `e` on both and a child `d` of `e`, created later: disposing of `b` leaves `e` a survivor that `a` alone supports; disposing of `e` takes `d` with it, or `d` is created with only a ghost for a parent. | 71 693 |
| `MCLateChild` | Sources `a` and `b`, and effects `c` on `a` and `d` on both, created while `a`'s disposal is under way: linked after the walk, before `a` closed, `c` is disposed of and `d` survives; linked after `a` closed, a child disposes of itself. | 13 842 |
| `MCFastRise` | A source `a` and an effect `e` on it that only support holds: `a`'s last handle drops while two threads clone `a` from `e`'s body, one rising from zero without the lock and one adding onto that rise. | 1 211 |
| `MCSkip` | A source `a`, an effect `p` on it and an effect `m` on `p`: `a`'s and `m`'s last handles drop on two threads, so `m`'s fall may skip its sweep while `a`'s sweep lets go of `p`. | 2 840 |
| `MC…Fast` | Each model above `MCFastRise` with `FastRise` and `SkipSupported` on: `MCReturnFast` 36 236, `MCWriterFast` 91 167, `MCGenerationFast` 101 780, `MCScopedFast` 117 418, `MCKeyedFast` 87 730, `MCDisposalFast` 93 074, `MCLateChildFast` 12 695. | 540 100 |
| `MC…Trust` | Each `…Fast` model with `TrustStarts` on: `MCReturnTrust` 36 236, `MCWriterTrust` 91 167, `MCGenerationTrust` 101 792, `MCScopedTrust` 117 418, `MCKeyedTrust` 87 735, `MCDisposalTrust` 93 074, `MCLateChildTrust` 12 695. | 540 117 |
| `MCTrustWriter` | A source `x`, an effect `d` on it and an effect `w` on `d` that writes `x`: support flows round the cycle, so once `x`'s last handle drops, the node behind its starting point, `w`, owes its support to `x`. | 5 470 |
| `MCTrialRise` | With `Counted`: a source `a` and an effect `e` on `a` that writes `a`, a support loop; one thread drops `a`'s last handle and runs the trial, the other clones `a` out of `e`'s body or creates an effect on `a` at any point of it. | 6 192 |
| `MCTrialTrial` | With `Counted`: the same loop, `a`'s and `e`'s last handles dropped on two threads, so two trials meet. | 1 596 |
| `MCTrialWriter` | With `Counted`: the same loop made by `e`'s registration on one thread while the other drops `a`'s last handle. | 685 |
| `MCHubRise` | With `Counted`: a derived hub `h` on a source `a`, which only support holds, with two effects on it; one thread takes a handle on `h` from zero out of an effect's body, the other may drop `a`'s last handle. | 3 197 |
| `MC…Counted` | Each graph above `MC…Fast` with `Counted`: `MCReturnCounted` 35 848, `MCWriterCounted` 69 203, `MCGenerationCounted` 40 275, `MCScopedCounted` 51 838, `MCKeyedCounted` 36 579, `MCDisposalCounted` 42 478, `MCLateChildCounted` 10 818, `MCFastRiseCounted` 1 496, `MCSkipCounted` 1 431. | 289 966 |
| `MCRunTask` | With `Counted` and `Runs`: a source `a` and an effect `e` on it, whose last handles drop, `e` scoped or not, while tasks start and end `e`'s runs and `e`'s body may clone `a`, raising it again. | 4 139 |

### Findings

The model found five faults in v0.4.0.2's lifetimes, fixed in v0.5.0 (spec §10.1):

1. A block's lease ended before its handles counted as outside handles. A leased handle dropped on
   another thread in between took an anchor off a count that did not include it: a sweep could take the
   wrapped count for an anchor, and the rise that followed went unnoticed. The handles now count before
   the lease ends.
2. A count that rose from zero inside an operation walked downstream only when the operation ended. A
   handle dropped on another thread in between lowered the count again and swept; the walk that followed
   held again nodes no anchor reached, which leaked. A rise now happens under the sweep lock, with its
   walk.
3. A sweep could miss a rise that happened while it ran, and let go of a node the new anchor reached.
   Rises under the sweep lock rule that out.
4. A walk from a scoped node stopped at it, so a scoped node that was an anchor again did not hold
   again what depended on it. A walk now always continues past the node it starts from.
5. A writer created after support let go of a node downstream of its targets did not hold it again, so
   the node was freed once its other holder went, while the writer still wrote its input. A new writer
   now walks too.

Undoing each fix in the model fails it again: the lease order breaks `LetGoSound` on `MCReturn`, the
deferred walk breaks `LetGoSound` and `NoLeak` on `MCReturn`, a walk that stops at its starting node
breaks `SupportHolds` on `MCScoped`, no walk when a writer registers breaks `SupportHolds` on `MCWriter`,
no walk at a rise breaks `SupportHolds` on `MCReturn`, and trusting held nodes inside the region breaks
`NoLeak` on `MCReturn`. In the engine, the loom model
`a_moved_out_handle_drops_while_its_lease_ends_and_support_has_let_go` and the edge tests
`a_scoped_node_that_is_an_anchor_again_holds_what_depends_on_it` and
`a_new_writer_holds_again_what_support_let_go_of` fail on v0.4.0.2 and pass now.

Extending the model to keyed nodes, holdovers and disposal (2026-11-25) found one more: a node created
as a child of a node being disposed could be freed with it and torn down before its creation stored
support's reference to it, so support held a ghost until its last handle dropped. `GhostsReleased`
fails on `MCDisposal` in 13 seconds. Creation now stores the reference under the lock teardown takes it
with, and only for a node that is not a ghost.

Undoing each rule of the new parts fails the model:

| Undone | Fails | Model | Time |
| --- | --- | --- | --- |
| Creation holds no ghost | `GhostsReleased` | `MCDisposal` | 13 s |
| A ghost is never an anchor | `NoLeak` | `MCDisposal` | 5 min |
| Teardown sweeps the survivors | `NoLeak` | `MCDisposal` | 35 s |
| A run's end sweeps the holdover it releases | `NoLeak` | `MCKeyed` | 4 min |

Extending it to children linked to a node while disposal tears it down (2026-11-27) found no fault:
the engine's teardown already hands back the children linked after its walk. Undoing that fails the
model:

| Undone | Fails | Model | Time |
| --- | --- | --- | --- |
| A teardown disposes of a late child whose parents are all ghosts | `OrphansDisposed` | `MCLateChild` | 5 s |

Taking the sweep lock out of rises and falls that change nothing (2026-11-28) was modelled before it was
written. Undoing each part of it fails the model:

| Undone | Fails | Model | Time |
| --- | --- | --- | --- |
| A rise without the lock waits for a sweep under way | `LetGoSound` | `MCFastRise` | 2 s |
| A handle added onto a rise not done takes the lock | `LetGoSound` | `MCFastRise` | 2 s |
| Only a parent that anchors lets a fall skip its sweep, not one support holds | `NoLeak` | `MCSkip` | 4 s |
| No fall skips its sweep once a node has been scoped | `NoLeak` | `MCScopedFast` | 12 s |

Each model with no rule above got one (2026-12-02): the v0.4.0.2 fixes the findings name, as code,
and each base model's rule on its `…Fast` twin, which exists to show that `FastRise` and
`SkipSupported` keep what the base model checks.

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A rise walks from its node when support has let go of a node alive | `SupportHolds` | `MCReturn`, `MCReturnFast` | 2 589, 2 213; 2 s |
| A sweep trusts no node support holds inside the region it searches | `NoLeak` | `MCReturn` | 751, 2 s |
| A walk continues past the node it starts from | `SupportHolds` | `MCScoped` | 28 019, 11 s |
| A new writer holds again what support let go of downstream | `SupportHolds` | `MCWriter`, `MCWriterFast` | 18 780, 15 037; 9-10 s |
| A generation holds its members | `RefsHeld` | `MCGeneration`, `MCGenerationFast` | 309, 299; 1-2 s |
| A run's end sweeps the holdover it releases | `NoLeak` | `MCKeyedFast` | 37 575, 19 s |
| Creation holds no ghost | `GhostsReleased` | `MCDisposalFast` | 9 623, 5 s |
| A teardown disposes of a late child whose parents are all ghosts | `OrphansDisposed` | `MCLateChildFast` | 725, 2 s |

Trusting what support holds in a starting point's check (2026-12-05; research/rc3-optimizations,
creation-sweeps) found no fault. It adds states only where a creator's generation is swept
(`MCGenerationTrust` 12 more than `MCGenerationFast`, `MCKeyedTrust` 5 more); elsewhere what a trusting
check decides is what an exact one decides had it run before the fall still to be swept, so the states are
the same (a chain `a`, `d1`, `d2` whose `a` and `d2` fall on two threads explores 4 695 states with and
without it). Undoing each part of the rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A starting point's check trusts what support holds, but not itself | `NoLeak` | `MCReturnTrust` | 25 913, 12 s |
| A starting point's check trusts nothing while a writer is registered | `NoLeak` | `MCTrustWriter` | 184, 1 s |

Modelling counted support (option B of `research/ownership`, 2026-12-09) before it is built found that it
loses nodes: a rise and a fall of one node on two threads can leave the rise's ±1s on the falling
thread's worklist after the rising operation has returned its handle, and a later fall frees an effect
the rise reaches (`LastRefSound`, `MCReturnCounted`, 18 states; also `MCWriterCounted`,
`MCGenerationCounted`, `MCScopedCounted`). Helping repairs it without a lock: a crossing makes its ±1s
before it releases its node's lock, and a rise crosses the lagging nodes below what it raised before its
handle is the caller's. Every model then keeps every property. A mark on each node whose crossing left a
node below it behind, lifted once nothing below lags or is marked, bounds that walk to where a cascade is
in flight: with nothing marked a rise walks the node it raised alone, in every model (`MCHubRise` is the
hub of the known bug in `docs/known_bugs.md`). The traces, the rules the model needed, and what the walks
cost are in `research/ownership/experiments/counted-model.md`. Undoing each rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A crossing makes its ±1s before it releases its node's lock | `LetGoSound` | `MCFastRiseCounted` | 1 475, 5 s |
| A rise finishes the lagging cascades below it before its handle is the caller's | `LetGoSound` | `MCReturnCounted` | 30 674, 45 s |
| A decrement that leaves a looped node above zero makes it a candidate | `NoLeak` | `MCTrialRise` | 2, 1 s |
| A writer's registration spreads the marks | `NoLeak` | `MCTrialWriter` | 177, 2 s |
| A crossing reads the count under the node's lock | `LetGoSound` | `MCFastRiseCounted` | 1 374, 4 s |
| A trial cut short by a flag makes its candidates candidates again | `NoLeak` | `MCTrialWriter` | 672, 3 s |
| A rise walks below a node marked with a cascade in flight | `LetGoSound` | `MCReturnCounted` | 30 674, 71 s |
| A mark stays while a node below it lags | `LetGoSound` | `MCReturnCounted` | 35 285, 86 s |
| A crossing up that leaves a node behind marks its node | `LetGoSound` | `MCReturnCounted` | 23 651, 58 s |

Modelling the reference a run's task holds (2026-12-27) shows the run the engine once started: `a`'s last handle
drops while a task that ends `e`'s run still holds `e`, support lets go of `e`, and a write starts `e` again. The rule
of spec §7.2 declines that run. It needs a second: `e`'s body may have cloned `a` meanwhile, and support then holds
`e` again though it missed the write, so `e` owes the run, which settling it brings. Undoing each rule:

| Undone | Fails | Model | States, time |
| --- | --- | --- | --- |
| A node support let go of, with nothing left that can reach it, starts no run | `LetGoStartsNoRun` | `MCRunTask` | 462, 2 s |
| Settling a node that something reaches again takes the run it owes | `OwedRunComes` | `MCRunTask` | 3 652, 5 s |
| A scoped node with an outside handle declines no run | `DeclineSound` | `MCRunTask` | 43, 1 s |

A trial's second read of the counts fails nothing on any counted model: a flag covers every increment
after its first read (L27, kept as not caught). Neither does a mark that stays while a node below it is
marked (L33, kept): it needs two cascades in flight on other threads below a third rise. A fall that
helped the cascades above it before letting go (the repair's first form) failed nothing once rises finish
below themselves, and is gone, as the engine never had it.

A creator's next run sweeping the members it releases fails nothing in `MCGeneration` or
`MCGenerationFast` (68 491 and 90 428 states): the released node's parent is its creator's parent,
the only anchor there, so a creator that can run is reached through it and the node it releases is
still reached through the same parent.

### Input that waits for a run

Undoing each rule of `WaitingSettles`:

| Undone | Model | Fails |
| --- | --- | --- |
| Input that waits for a run which has released settles its window (S93) | `MCWaitingReflow` | `FlushNeverAwaits` |
| Input that waited out the poll which released settles with it (S94) | `MCWaiting` | `FlushNeverAwaits` |
| Input that settled reruns the node as the run ends (S95) | `MCWaitingReflow` | `ReflowRan` |
| Input that settled reruns the node once a poll of the run that emitted has released (S96) | `MCWaitingEmit` | `AbsorbedReleased` |
| A superseded run hands on the writers of the input that settled while it waited (S97) | `MCWaitingCycle` | `WritersKept` |
| Input that settled reruns the node on the chain it came by (S98) | `MCWaitingCycle` | `WritersKept` |
| Input waits for a run that took over only released windows until its own first poll has released (S99) | `MCWaitingFramed` | `FlushWaitsForFirstPolls` |
| A change such a run read joins it until then (S100) | `MCWaitingFramed` | `FlushWaitsForFirstPolls` |

## AsyncBlock

[`AsyncBlock.tla`](AsyncBlock.tla) is one keyed async source and all that moves its block (design spec §7.3 items 4
and 5, §7.4, §8, §10.1): writes from outside, its creator's refreshes, the seeds that bring each block, the writer
check that refuses one and the cut rerun that follows, a run's start, its polls and items, and its end. A block may
emit and then return in one poll or over several. `Scheduling.tla` has async source blocks that no creator refreshes;
this spec leaves out what that one has, the node's children and the propagation windows' accounting, so every order
of these steps is searched whole.

A run's id names a write or a block from when it is brought, as `BlockAndComparator::replace` moves it with what it
replaces, so the value is modelled as the id of the run whose item shows. A write replaces the block and succeeds under
the block's lock and stores its value after that, under the write lock alone: a refresh may bring a block in between.

| Property | Holds |
| --- | --- |
| `AtRest` | With nothing left to do, every run and load has ended, every window is closed, and each node has by itself the value and the state its latest write leaves it with, whatever failure it inherits, and shows its state. |
| `LeavesItsOwn` | What a block leaves alone is what it was itself refused for, so no later block's writes are lost. |
| `LandsInPlace` | What lands is an item of the block in place, or what a write that took its place stores: a replaced block's items land no more. |
| `PendingUntilItsItem` | The node is `Pending` from its block's start until its first item, whatever lands or ends meanwhile. |
| `ReplacedEndsNoSuccess` | A replaced block's run ends without a success, and so leaves the node as it was. |

| Model | What it adds | States |
| --- | --- | --- |
| `MCAsyncBlock` | Two refreshes and two writes, each block emitting once at most before it returns its value. | 29 015 |

Undoing each rule (`tla_fault_injection.py`):

| Undone | Fails |
| --- | --- |
| A refresh moves the run id with the block it brings (A1) | `LeavesItsOwn` |
| A write replaces the block, started or not (A2) | `AtRest` |
| An item asks again whether its block is in place once it has compared (A3) | `LandsInPlace` |
| A cut rerun is the refused block's alone (A4) | `LeavesItsOwn` |
| A write or a refresh stops only the block it replaced (A5) | `AtRest` |
| A write succeeds in the step that replaces the block (A6) | `PendingUntilItsItem` |
| A replaced block's run ends without a success (A7) | `ReplacedEndsNoSuccess` |

## OutputLoads, LoadProgress, LoadCycle and FirstPolls

[`OutputLoads.tla`](OutputLoads.tla) models a host-node and its outputs. An output is a node, with a state and a value of
its own (§9.2); an emit is one write per name; and an emitted value that must be awaited, a load, is handed to a task of
its own while the body goes on. One host-node, derived or a source, has runs that are superseded, a body that emits,
suspends, ends or panics, loads that land or fail and whose code may emit in turn, writes, loads, refreshes and
disposals from outside, parents that fail it and recover, and readers of its outputs' values and states. `standing` holds
what each name's latest write leaves it with, by the rules alone, for the properties to compare with what the engine's
steps gave.

A host-node is no parent of its outputs. A parent's change always reruns a child, while no run of a body has to write an
output: to an output, its host-node is a writer, as anyone with a handle can be, and helps to keep it alive. A failure
of the host-node reaches an output only as that output's own `resilience` says. So:

- the host-node's `Pending`, and the runs, ends and panics of its body, are its own: an output with a value stays `Ready`
  while the body awaits, and is `Pending` while it awaits a load itself, and until its first value;
- a panic of the body, a parent's failure and a failure of the host-node's own load fail the host-node, and of its outputs
  those with `resilience: NONE` (`FailWithHost`). A failure is a state, and ends nothing: the run in flight goes on, but
  for the body that panicked, and every load does, and what they give lands;
- such an output inherits the failure for as long as the host-node has failed, and no write to it ends that, by an emit or
  from outside; beneath it the output is what its own writes made of it, and shows that again, `Pending` as well, once the
  host-node recovers. A failure of a node's own, of its body or its load, ends with the next thing that lands there;
- the host-node inherits its parents' failure in the same way. A run due while they fail it doesn't begin. Once they
  recover it runs if they changed since its last run, or if it, or an output that fails with it, failed by itself and no
  run is under way; else, or while a run in flight goes on until that one begins, it shows what it is by itself;
- a host-node whose own load failed, but that waits for a later write of its value, has not failed, nor do its outputs;
- the host-node's disposal disposes of no output, and is no change: nobody reruns for it, not even a reader of the
  host-node's state, and every change before it is still delivered. What the body emitted in the poll that it is disposed
  in lands, and the loads it handed over to outputs in that poll start as the poll ends; what it emits after is dropped.
  Loads that a block handed over for its outputs as the node was made start with the disposal, or with a write that
  replaces the block, if that had yet to run (`Unstarted`);
- under `disposed: FAIL` (`GhostFails`) the disposal fails the outputs with `resilience: NONE`, and for good, as a
  disposed node never recovers. Under `MASK` and `PEND` it fails none, and one that had failed with the host-node alone
  shows what it is by itself. The others live on as they
  were, with what they await;
- a parent's disposal (`ParentsEnd`) is no change either: the node keeps the parent's last item until it is at rest, and a
  second disposal takes nothing from it. Where another parent's failure holds back its run on that item, it keeps it for
  as long as that failure may end, and runs on it then; once the other parent is disposed of too, it lets go;
- a write, an emit or a landing of a value equal to the one there is the latest write as any other: it drops what the
  node awaits and leaves it `Ready`. It propagates to nobody, but that readers of the state learn that a wait or a
  failure is over. That holds for an output's first value too, which is compared with what the output holds from `init`
  or its default;
- a write to the host-node's own value stops its body, and drops what that value awaits, not what its outputs await;
- a value of an earlier run's load leaves the failure of the body after it standing, as that is the later write. Where a
  later load is still awaited the node is `Pending` for that;
- the host-node's own value belongs to its body: a keyed refresh and a write to it drop what it awaits, and the end of a
  body, by a panic or not, what an earlier run left it. A change of a parent leaves it, as it does an output's.

A load is its output's own run:

- it goes on however the run that handed it over ends: superseded, panicked, ended, or its block replaced by a keyed
  refresh or stopped by a write;
- a later run's load takes its place, protected from then on, and the loads of the runs after that wait beside it, the
  newest alone; one starts, unprotected, once the protected load has landed, emitted an item, or failed with nothing its
  code handed over still to come;
- a later load of the same run takes the place of that run's own;
- a value, a write or load from outside and a disposal of the output drop both, and what the code of a dropped load hands
  over is dropped with it. A failure drops neither: a load that fails leaves what its code handed over to land;
- its first poll belongs to the propagation windows of the poll that handed it over, which wait for it but not for its
  result; one that waited is first polled in the windows the protected load lands in;
- dropped before that first poll has ended, it hands those windows, with their writers, to the load that takes its place;
  where a value or nothing does, they settle with that;
- one that waits for a load still in its first poll holds its windows until that poll ends: with a value, it starts in
  them; without one, they settle, as its node then awaits an async result;
- the output shows `Pending` only once that first poll has ended without the value;
- its code may emit to the host-node's own value or to another output (`Elsewhere`) while the run that handed it over
  stands, as that run's body would, also once the body has panicked or the parents have failed the host-node: a newer run
  and a write to the own value each end that, while what the code gives its own output still lands;
- what one poll of it does settles in the load's own windows: those of a load it drops there are for that output's readers
  alone.

A block that emits nothing is a run that ends at once and a load of the host-node (`HandsOver`).

Consequences of these rules that no property forbids:

- an output without a value, whose host-node has stopped, panicked or been disposed before emitting it, is `Pending` until
  something else writes it, and `flush` does not wait for it;
- a body that panics, or is stopped, between two emits leaves one output with the new run's value and one with the last
  run's, both `Ready`: `OfOneRun` holds only where the host-node has not failed;
- while a later run awaits before its emit, only the host-node tells of the change that run is for;
- a load that never ends holds up its own output: a later load of another run, or of the block a keyed refresh brings,
  waits beside it once it is protected;
- a replaced block's load that lands stands until something emits that output again, though the new block has read a
  later input;
- a node whose last body panicked stays `Failed` though an earlier run's load lands after it, with that value beneath the
  failure, until a later write or run;
- a load whose code handed over another and then failed leaves its node `Failed` until that other one lands;
- a body that gives the host-node its value and awaits before it emits an output leaves nobody `Pending`: the window may
  settle, and `flush` return, with that output's older value `Ready`.

A step is one lock section. A poll's emits are steps of their own, and an emit of the
value there to an output that is `Ready` and awaits nothing, which the engine compares without the lock, is one step like
the others. There are six simplifications. A reader compares what it reads with what it last
read, where the engine compares stamps; a window is framed in the step that opens it; and a change reaches the node as
it is made: `Scheduling.tla` checks stamps, framing, the window tree and writer sets, and `FirstPolls.tla` a change that
arrives after a run took it in. The nodes that fail with their host-node follow it in the step that changes it, where the
engine writes them one by one after it and looks again whether the host-node's failure is still the one they were given
(`outputs_follow_the_host`), as a load that lands beside it shares no lock with it. A failure's window that joins first
polls is stabilized at once, where the engine does so as the last of them ends. A poll's end is one step, where
`after_poll` shows the state in one lock section, wakes those that await it, and delivers in another; `Scheduling.tla` has
them apart. Numbers no longer referred to are used again, so histories that differ in numbers alone
are one, and dropped loads go before any other step (`DeadGoFirst`), as they can do nothing more. One whose code is
about to emit to another output goes on for as long as it likes, so that the models show that nothing it emits lands.

[`LoadProgress.tla`](LoadProgress.tla) is the same node under parents that may change for ever, with neither windows nor
readers. Its states repeat, so what lands is a temporal property, under weak fairness of the run's steps and of each load
that resolves; two loads of one output are told apart, as fairness to one is none to the next. A body that emits a value
and then a load for the same output is not in its models: each run's value drops the load before it, so that one may
starve by the rules.

[`LoadCycle.tla`](LoadCycle.tla) is a ring of source nodes, each loaded by the body that reads the one before it, or by a
reader of that body's output. Windows are told apart by their scope and their writers.

[`FirstPolls.tla`](FirstPolls.tla) counts what a node owes its children in each window while first polls are due: the
entries its parents' changes open, the records of the run that takes them, and those that wait for first polls alone. A
change that a released run had read before it arrived joins the first polls still due, or a run that starts meanwhile, and
the hand-over of a poll's loads counts as a first poll, so nothing settles between the two.

Left out of all four: a load that lands, or what its code emits, between the failures of two states of one node, as a
parent's failure takes them in turn; what a run on a disposed parent's last item makes, which starts with that item
too, and that a child held back is not kept alive for it; a keyed node that becomes a constant as its creator lets go
of it; `reflow`; the error beside the state, and so the "host disposed" of a disposal; what a load's code writes to
other nodes; a node's lifetime and with it the support an edge gives ([`Lifetimes.tla`](Lifetimes.tla)); and its
runtime's shutdown, which fails what it drops as a panic does. No property looks for a `Pending` that passes unshown.

| Property | Holds |
| --- | --- |
| `AtRest` | With nothing left to do, every run and load has ended, every window is closed, and each node has the value and the state its latest write leaves it with, or is `Failed` with its host-node. |
| `Independent` | A run's start, end and panic, a refresh, a write to the host-node, and its failures and disposal leave what an output is by itself as it was, with its loads. |
| `InheritsWhileItFails` | The host-node is failed by its parents, and an output with `resilience: NONE` by its host-node, exactly as long as that has failed, or for good after a disposal under `disposed: FAIL`: no write, load or run of their own ends it. |
| `FailuresEndNothing` | A parent's failure leaves the run in flight and every node's own state and loads as they were; a body's panic drops nothing its run handed over, nor a load's failure what its code did. |
| `RunsOnTheItem` | No run starts once the last item of a disposed parent has gone. |
| `LastChangeReaches` | At rest without that item, what every run emits is of a run on the last change before the disposal, unless another parent's failure is for good. |
| `ItemLetGo` | At rest, the node keeps such an item only while a failure that may end holds it back. |
| `RecoversPrecisely` | As its parents recover unchanged, the host-node reruns if a change of theirs has yet to be run on, or a failure of its own or of such an output is left with no run under way, and else shows at once what it is by itself. |
| `EqualPropagatesNothing` | A write, an emit or a landing of the value there reaches no reader of it, and one of the state only where it ends a wait or a failure. |
| `PendingUntilFirst` | An output is never `Ready` before something has given it a value, be that equal to what it held. |
| `HostAwaitsItsBody` | The host-node is `Pending` while a body of it is under way that has not given it its value. |
| `LatestStands` | What lands is the latest write, or an earlier run's load that the last run has yet to follow with its own, or an item of a load that goes on; what fails a node by itself is its latest write, its body, or a load whose code handed over another. |
| `SupersededDiscarded` | Nothing a superseded body emits lands, nor what the code of its loads emits to the host-node's own value and to other outputs from then on, and no output goes back to an older run's value (§7, rule 5). |
| `DroppedGivesNothing` | Nothing the code of a dropped load emits lands, on its own output or another. |
| `OfOneRun` | At rest, the outputs every run emits hold what the last run emitted, but for one that failed or whose host-node did. |
| `ItsOwn` | A write, landing or failure changes its own node alone, and a write to an output does not stop the block. |
| `BlockStops` | A write to a source node's own value stops its block and what that value awaits, as a keyed refresh does. |
| `DisposedStays` | Nothing lands on a disposed output. |
| `DisposedAlone` | A disposal disposes of one node: no output goes with its host-node, nor it with one. |
| `DisposalRerunsNobody` | A disposal tells no reader anything, but that the outputs which fail with the host-node have. |
| `EachHasATask` | Each load a node awaits has a task, or waits beside one that has: nothing is awaited for ever, whatever became of the run that emitted it. |
| `PendingHasCause` | A `Pending` node has a load or a run under way for it. |
| `FirstPollShows` | No node that awaits a load is shown `Pending` before the load's first poll has ended (§7.6). |
| `FirstPollsWait` | A window releases a reader only once every load handed over there has been polled. |
| `InItsOwnWindows` | What a poll of a load does, to its own output and to others, reaches their readers in the load's own windows. |
| `FlushReturns` | With only loads and suspended bodies to wait for, no window is open. |
| `ReadersCurrent` | With every window closed, each reader has read the value and the state that stand, but for what is yet to be delivered. |
| `SettlesWithTheChange` | When a window settles, each output every run emits has the value of a run that read the window's change, or it or its host-node tells its readers that it is `Pending`, for no first poll the window waits for, or has failed, unless its body has given that a value already and awaits before it emits the output: `flush` returns with nothing older than the write (§7.2). |
| `ReleasedOnce` | No window is released twice; `AtRest` has that each is released. In `FirstPolls`, each child waits in a window for one release by the node, if it owes one, and one by each load it waited for. |
| `EveryEmitLands` | In `LoadProgress`, each emit a due run makes lands in the end, that run's or a later one's, but for a load that never resolves. |
| `ChangeIsRun` | In `LoadProgress`, every change of the parents gets its run, though it may wait for the protected one in flight. |
| `WaitsBesideAnEarlierOne` | In `LoadProgress`, a load waits only beside a protected one of an earlier run. |
| `CycleEnds` | In `LoadCycle`, once outside writes stop, nothing is awaited and no body has a run to make (§7, rule 6). |
| `ChainsKept` | In `LoadCycle`, a load that waited is first polled on every chain it and the load before it were made on. |
| `WindowsGoOn` | In `LoadCycle`, what a body hands over takes on the windows of the load it drops, each on a chain with that window's writers. |
| `HeldOpen` | In `FirstPolls`, a window has the tokens of those that hold it, no more and no fewer. |
| `TakenInWaits` | In `FirstPolls`, a change that a run read settles only once the first polls of that run's loads have ended. |

`Acyclic` is checked with them, but in `LoadProgress` and `LoadCycle`, so every behaviour of the other two comes to rest.

| Model | What it covers | States |
| --- | --- | --: |
| `MCLoadsSupersede` | An output whose load, which may panic, every run emits, under two changes of a parent: one goes on, one is protected and one waits. | 92 528 |
| `MCLoadsPanics` | The same with a body that may panic in every run, after its emit or before. | 62 781 |
| `MCLoadsPair` | An output each run gives a value and one it gives a load, and a reader of both, under two changes of a parent. | 351 798 |
| `MCLoadsEmit` | A body of two polls that emits a value or a load up to twice, under a change of a parent. | 374 902 |
| `MCLoadsNested` | Loads whose own code emits a value or hands over another load, and may panic after it, under a change of a parent. | 627 680 |
| `MCLoadsNestedAgain` | The same under two changes, without readers and panics: the windows alone. | 882 035 |
| `MCLoadsSuspend` | A body that may suspend before or after it emits a load, under two changes of a parent. | 967 295 |
| `MCLoadsOwn` | A source node's own load, which may panic as its body may, beside an output that fails with the host-node. | 257 545 |
| `MCLoadsOwnRuns` | A derived node whose runs give its own value or a load of it, or panic, under two changes of a parent. | 117 184 |
| `MCLoadsOwnFails` | The loads that two runs hand over for the node's own value, which may fail, with an output that fails with it. | 122 008 |
| `MCLoadsWrite` | A source node whose block loads its own value or its output, under two writes or loads from outside. | 202 917 |
| `MCLoadsEqual` | A source node whose block gives its output a value or a load, up to twice in two polls, under one write or load from outside, where each value may equal the one there. | 1 173 932 |
| `MCLoadsBlock` | A block that emits nothing, whose own value is a load, written, loaded or refreshed meanwhile. | 43 230 |
| `MCLoadsRefresh` | A keyed refresh while the block's run emits, and its loads, or a write, are on their way. | 445 905 |
| `MCLoadsRefreshKept` | Keyed refreshes of blocks that may panic, while a load of a replaced one is on its way and the new one may emit nothing. | 261 320 |
| `MCLoadsFail` | A body and loads that may panic, under a change of a parent. | 37 900 |
| `MCLoadsWithstand` | An output that withstands the failures of its host-node, its body's panics and its parents' failures alike, under two changes. | 768 860 |
| `MCLoadsFailWithHost` | The same with `resilience: NONE`. | 928 581 |
| `MCLoadsParents` | A parent that changes, fails the node and recovers while an output with `resilience: NONE`, which every run emits, awaits its load. | 40 391 |
| `MCLoadsLastItem` | A parent that changes and is then disposed of, while another one fails the node, recovers or is disposed of too. | 97 958 |
| `MCLoadsDispose` | One of two loaded outputs disposed of, or the host-node, which one of them fails with. | 5 128 |
| `MCLoadsDisposeWrite` | A source node disposed of under `disposed: FAIL`, or failed by its body first, whose output with `resilience: NONE` is emitted, written and loaded meanwhile. | 98 041 |
| `MCLoadsDisposeMask` | The same under `MASK` or `PEND`, where the output had a value and a panic of the body fails it too. | 109 624 |
| `MCLoadsElsewhere` | A load whose own code emits a value or a load to its own output, or to another one. | 79 901 |
| `MCLoadsElsewhereDrop` | The same under a write or a load from outside, which may drop that load while its code runs. | 39 762 |
| `MCLoadsElsewhereAgain` | The same where a later poll of the body drops it, as it emits the output once more. | 56 736 |
| `MCLoadsElsewhereRerun` | The same in a derived node, whose parent changes while that code runs. | 69 676 |
| `MCLoadsElsewhereFails` | The code of an output's load emits the host-node's own value, whose parents or body may fail it meanwhile. | 542 222 |
| `MCLoadsElsewhereOwn` | A source node whose own load may fail, while the code of an output's load emits its own value, and with an output that fails with it. | 69 480 |
| `MCLoadsEqualFails` | An output with `resilience: NONE` whose first value may equal what it holds from `init`, and a parent that fails the node. | 10 322 |
| `MCLoadsEqualDispose` | A source node disposed of in a poll that gave its output a value that may equal the one there. | 37 309 |
| `MCLoadsUnstarted` | A load that a block handed over for its output as the node was made, which is written, loaded or disposed of before the block has run. | 262 485 |
| `MCLoadProgress` | A value, two loads and one that never resolves, under changes that never stop. | 7 380 |
| `MCLoadProgressTwice` | Two loads a run for one output. | 155 |
| `MCLoadProgressSuspend` | A body that emits a value and two loads, one of which never resolves, and is then suspended for ever. | 325 |
| `MCLoadProgressItems` | A load whose code emits a value and then awaits for ever, beside one that lands. | 1 777 |
| `MCLoadCycle` | Two bodies that each load what the other reads, under two writes from outside. | 169 |
| `MCLoadCycleHanded` | Two bodies whose outputs await what they were handed, each output's reader writing what the other body reads. | 4 587 |
| `MCFirstPolls` | Three changes in two windows, two loads and runs of two polls, over a child linked before and one that links meanwhile. | 39 240 |
| `MCFirstPollsFreed` | The same without children, over a node that may be freed at any moment. | 13 468 |

Undoing each rule (`tla_fault_injection.py`):

| Undone | Model | Fails |
| --- | --- | --- |
| A load asks again whether it is current once it has compared (E1) | `MCLoadsOwnRuns` | `LatestStands` |
| A body's value drops what its output awaits (E2) | `MCLoadsFail` | `PendingUntilFirst` |
| A write to an output does not stop the block (E3) | `MCLoadsWrite` | `ItsOwn` |
| A write to a source node's own value leaves its outputs' loads (E4) | `MCLoadsWrite` | `Independent` |
| What becomes of the host-node reaches the readers of the outputs that fail with it (E5) | `MCLoadsOwn` | `ReadersCurrent` |
| An output its body never emitted is Pending until its first value (E6) | `MCLoadsFail` | `PendingUntilFirst` |
| An earlier run's load goes on though a later body ends without emitting its output (E7) | `MCLoadsFail` | `PendingUntilFirst` |
| Input that waits for a suspended, protected run holds no window open (E8) | `MCLoadsSuspend` | `FlushReturns` |
| A body emits nothing once its run is superseded (E9) | `MCLoadsSupersede` | `SupersededDiscarded` |
| A first poll releases its windows while its loads are awaited (E10) | `MCLoadsFail` | `FlushReturns` |
| A run releases each window once (E11) | `MCLoadsFail` | `ReleasedOnce` |
| A body's panic fails the outputs that do not withstand it (E12) | `MCLoadsFailWithHost` | `InheritsWhileItFails` |
| An output that fails with its host-node goes on awaiting what it did (E13) | `MCLoadsFailWithHost` | `Independent` |
| A disposal drops what the node awaits (E14) | `MCLoadsDispose` | `DisposedStays` |
| A node with a run to make on its parents' last change makes it once they fail it no more (E15) | `MCLoadsParents` | `PendingHasCause` |
| and one that failed by itself, or whose output did that fails with it, runs again then (E16) | `MCLoadsFailWithHost` | `RecoversPrecisely` |
| An equal write from outside drops what the node awaits (E17) | `MCLoadsWrite` | `BlockStops` |
| A landing reaches its output's readers (E18) | `MCLoadsFail` | `InItsOwnWindows` |
| A run's start keeps what an output awaits (E19) | `MCLoadsWrite` | `Independent` |
| A parent's failure fails the outputs that do not withstand it (E20) | `MCLoadsParents` | `InheritsWhileItFails` |
| An emit to a disposed output is dropped (E21) | `MCLoadsDispose` | `DisposedStays` |
| What waited for a protected load starts once that has landed or failed (E22) | `MCLoadsSupersede` | `PendingHasCause` |
| A protected load that fails while another waits fails nothing (E23) | `MCLoadsSupersede` | `LatestStands` |
| A load that takes the place of an earlier run's is protected (E24) | `MCLoadProgress` | `EveryEmitLands` |
| A later load of a run takes the place of that run's own, protected or not (E25) | `MCLoadProgressTwice` | `WaitsBesideAnEarlierOne` |
| The loads a superseded run handed over go on (E26) | `MCLoadProgress` | `EveryEmitLands` |
| Input that waited for a run supersedes it once it is suspended (E27) | `MCLoadProgressSuspend` | `ChangeIsRun` |
| Input waits for a run that took over from a superseded one (E28) | `MCLoadProgress` | `EveryEmitLands` |
| A load made in a body carries the writers of its chain, and that body (E29) | `MCLoadCycle` | `CycleEnds` |
| The loads a poll handed over start, though its body panicked in it (E30) | `MCLoadsPanics` | `EachHasATask` |
| A node that awaits a load shows Pending once the load's first poll has ended (E31) | `MCLoadsFail` | `FirstPollShows` |
| A window waits for the first polls of the loads handed over there (E32) | `MCLoadsFail` | `FirstPollsWait` |
| It waits for no load once that has been polled (E33) | `MCLoadsFail` | `FlushReturns` |
| What waited for a protected load is first polled in the windows that one lands in (E34) | `MCLoadsSupersede` | `SettlesWithTheChange` |
| A load that fails drops nothing that its code handed over (E35) | `MCLoadsNested` | `LatestStands` |
| What the code of a dropped load hands over is dropped (E36) | `MCLoadsNested` | `DroppedGivesNothing` |
| A refresh stops the block before it writes what the next one emitted (E37) | `MCLoadsRefresh` | `BlockStops` |
| The run of a block that emits nothing ends at once, though its load is awaited (E38) | `MCLoadsBlock` | `AtRest` |
| A protected run that is suspended before it has emitted settles the windows of the input that waits (E39) | `MCLoadsSuspend` | `FlushReturns` |
| Input that waited for a protected run supersedes it once it has emitted (E40) | `MCLoadsSuspend` | `FlushReturns` |
| A load waits beside an earlier run's protected one (E41) | `MCLoadProgress` | `EveryEmitLands` |
| A load that has emitted an item protects nothing from then on (E42) | `MCLoadProgressItems` | `EveryEmitLands` |
| A load that waited is first polled on the writers of both chains (E43) | `MCLoadCycleHanded` | `ChainsKept` |
| and in a child of each window it was made in of another scope (E44) | `MCLoadCycleHanded` | `ChainsKept` |
| A new child waits for the records that wait for first polls (E45) | `MCFirstPolls` | `ReleasedOnce` |
| A run that starts takes those records over (E46) | `MCFirstPolls` | `ReleasedOnce` |
| Teardown closes their tokens (E47) | `MCFirstPollsFreed` | `HeldOpen` |
| A release folds into an entry its window has reopened (E48) | `MCFirstPolls` | `ReleasedOnce` |
| The hand-over of a poll's loads counts as a first poll (E49) | `MCFirstPolls` | `TakenInWaits` |
| A change a run read waits for the first polls due, not for that run alone (E50) | `MCFirstPolls` | `TakenInWaits` |
| A load dropped before its first poll has ended hands its windows on (E51) | `MCLoadsSupersede` | `SettlesWithTheChange` |
| A load that waits for one in its first poll holds its windows (E52) | `MCLoadsSupersede` | `SettlesWithTheChange` |
| What a load's code hands over holds the windows of that poll from then on (E53) | `MCLoadsNestedAgain` | `SettlesWithTheChange` |
| The windows a dropped load hands on keep their writers (E54) | `MCLoadCycleHanded` | `WindowsGoOn` |
| and so do those a load held as it waited, with what it took over (E55) | `MCLoadCycleHanded` | `ChainsKept` |
| and though its run was superseded meanwhile (E56) | `MCLoadsSupersede` | `EachHasATask` |
| A body's panic drops nothing that its run handed over for the host-node's own value (E57) | `MCLoadsOwn` | `FailuresEndNothing` |
| What the outputs await of a block goes on as a keyed refresh gives the node another (E58) | `MCLoadsRefreshKept` | `Independent` |
| A host-node's disposal leaves the outputs that withstand its failures as they were (E59) | `MCLoadsDispose` | `InheritsWhileItFails` |
| An output with a value is Ready while its body awaits (E60) | `MCLoadsFail` | `PendingHasCause` |
| The loads of a run whose body panicked go on (E61) | `MCLoadProgress` | `EveryEmitLands` |
| An output is failed by its host-node no more once that has recovered (E62) | `MCLoadsFailWithHost` | `InheritsWhileItFails` |
| It then shows what it is by itself, Pending or failed as well (E63) | `MCLoadsFailWithHost` | `PendingUntilFirst` |
| A failure of the host-node's own load fails the outputs that do not withstand it (E64) | `MCLoadsOwn` | `InheritsWhileItFails` |
| The host-node is Pending until its body has decided, though a load of an earlier one lands (E65) | `MCLoadsOwnRuns` | `HostAwaitsItsBody` |
| What the host-node's own value awaits ends with the block a keyed refresh replaces (E66) | `MCLoadsBlock` | `BlockStops` |
| A body's end drops what an earlier run handed over for the host-node's own value (E67) | `MCLoadsOwnRuns` | `SupersededDiscarded` |
| Under `disposed: FAIL`, a host-node's disposal fails the outputs that do not withstand its failures (E68) | `MCLoadsDisposeWrite` | `InheritsWhileItFails` |
| A host-node's disposal disposes of no output (E69) | `MCLoadsDispose` | `ItsOwn` |
| Under `disposed: MASK` or `PEND`, a host-node's disposal ends the failure its outputs have from it (E70) | `MCLoadsDisposeMask` | `InheritsWhileItFails` |
| What a poll of a load does settles in the load's own windows, not in those of a load it dropped (E71) | `MCLoadsElsewhere` | `InItsOwnWindows` |
| What it emits to another output reaches that output's readers too (E72) | `MCLoadsElsewhere` | `InItsOwnWindows` |
| Nothing the code of a dropped load emits to another output lands (E73) | `MCLoadsElsewhereAgain` | `DroppedGivesNothing` |
| nor what it emits once a write from outside dropped it (E74) | `MCLoadsElsewhereDrop` | `DroppedGivesNothing` |
| The code of a load emits to other outputs only while its run is the last (E75) | `MCLoadsElsewhereRerun` | `SupersededDiscarded` |
| An output that a host-node's disposal would fail is failed by it, not disposed of (E78) | `MCLoadsDisposeMask` | `ItsOwn` |
| Under `disposed: FAIL`, a host-node's disposal goes on failing such an output though the host-node had failed before (E79) | `MCLoadsDisposeWrite` | `InheritsWhileItFails` |
| A node that has no run to make shows what it is by itself once its parents fail it no more, without a run (E80) | `MCLoadsParents` | `RecoversPrecisely` |
| A write or an emit of the value there reaches no reader of it (E81) | `MCLoadsEqual` | `EqualPropagatesNothing` |
| A landing of the value there reaches no reader of it (E82) | `MCLoadsEqual` | `EqualPropagatesNothing` |
| A poll that ends a wait with the value there tells the readers of the state alone (E83) | `MCLoadsEqual` | `EqualPropagatesNothing` |
| A write of the value there that ends a wait tells the readers of the state (E84) | `MCLoadsEqual` | `Independent` |
| An emit or a write of what an output holds from `init` or its default is an equal one (E86) | `MCLoadsEqualDispose` | `EqualPropagatesNothing` |
| It ends the output's wait for a first value all the same (E87) | `MCLoadsEqualFails` | `PendingHasCause` |
| A parents' failure stops no run (E88) | `MCLoadsFailWithHost` | `FailuresEndNothing` |
| The host-node's own value from the code of a load ends the failure its outputs have from it (E91) | `MCLoadsElsewhereOwn` | `InheritsWhileItFails` |
| A host-node whose load failed, but that waits for a later write, has not failed (E94) | `MCLoadsOwnFails` | `InheritsWhileItFails` |
| A disposal reruns nobody (E95) | `MCLoadsDispose` | `DisposalRerunsNobody` |
| What a body emitted in the poll its node is disposed in is delivered (E96) | `MCLoadsEqualDispose` | `ReadersCurrent` |
| and so is a wait that it ended with the value there (E97) | `MCLoadsEqualDispose` | `ReadersCurrent` |
| The loads of a block that never ran start as its node is disposed of (E98) | `MCLoadsUnstarted` | `EachHasATask` |
| and with the run that is left of it once a write has put an end to it (E99) | `MCLoadsUnstarted` | `EachHasATask` |
| A failure that may end keeps a disposed parent's last item for the run it holds back (E100) | `MCLoadsLastItem` | `LastChangeReaches` |
| and one that can't end keeps nothing (E101) | `MCLoadsLastItem` | `ItemLetGo` |
| A second disposal of the parent lets go of nothing (E102) | `MCLoadsLastItem` | `RunsOnTheItem` |
| The item stays while a run on the last change is due (E103) | `MCLoadsLastItem` | `RunsOnTheItem` |
| A run yet to begin doesn't, while the parents fail the node (E104) | `MCLoadsParents` | `InheritsWhileItFails` |
| No write ends the failure an output has from its host-node (E105) | `MCLoadsDisposeWrite` | `InheritsWhileItFails` |
| A Pending that a failure hid shows once the first poll of the load awaited since has ended (E106) | `MCLoadsParents` | `FirstPollShows` |
| A landing that ends a failure leaves the node Pending where a later write is to come (E107) | `MCLoadsOwnRuns` | `LatestStands` |
| A run still in flight as the parents recover is not made again, though the one before it failed (E108) | `MCLoadsFailWithHost` | `RecoversPrecisely` |
| A value of an earlier run's load ends no failure of the run after it (E109) | `MCLoadsOwnRuns` | `LatestStands` |
| A run in flight goes on as the parents recover, and the node inherits their failure no more (E110) | `MCLoadsParents` | `InheritsWhileItFails` |
| What a run's first poll hands over is first polled in the windows the run serves (E111) | `MCLoadsSupersede` | `SettlesWithTheChange` |
| What a load's first poll hands over is first polled in that poll's windows (E112) | `MCLoadsNested` | `SettlesWithTheChange` |
| What the code of a load emits to another output lands though the run's body has panicked since (E113) | `MCLoadsElsewhereFails` | `AtRest` |

## Running

[`tlc.sh`](tlc.sh) fetches the TLA+ tools' current release (v1.8.0; v1.7.4 takes hours over
`Lifetimes.tla`), prints its version and runs TLC on one model; it needs Java 11 or newer. Running several
models at once needs `-Xmx` per process, since each otherwise sizes its heap for the whole machine.

```sh
cd docs/tla/models
../tlc.sh MCReturn
```

CI runs each model through [`.github/scripts/tlc.py`](../../.github/scripts/tlc.py), which also checks its
distinct states and depth against [`models/counts.tsv`](models/counts.tsv). A change to a spec or a model
that moves a count fails until `tlc.py MODEL --record` records the new figures, in the same commit and
with the reason. `tlc.py --record-from LOG` records them from a CI job's log.

### Termination without fairness

Checked as written, `Terminates` took most of a full search. Under per-process weak fairness TLC
evaluates `ENABLED` for every process in every state and keeps every fairness condition in the
behaviour graph, which took 2.6 to 2.9 times as long as the same search with the invariants alone.
Every model therefore checks two properties that together imply it, under `Unfair`, the spec without
fairness (the state space is the same, so no count moves):

- `Progress`, an invariant: every state is quiet, or some fair action has a step that changes the
  state (`ENABLED <<ProcNext(p)>>_vars`, Lifetimes `ENABLED <<Internal>>_vars`; `Stabilize` and the outside
  actions are not fair and do not count);
- `Acyclic == <>[][UNCHANGED vars]_vars`: no behaviour changes the state forever, which in a finite
  graph means it has no cycle.

With no cycle every behaviour of `Spec` ends, stuttering in a state where weak fairness leaves no
fair step enabled, and `Progress` makes that state quiet. The pair is stronger than `Terminates`: it
rejects every cycle, not only those a fair behaviour can keep to, and (Scheduling) a stuck state reached
after a quiet one. A rule that only `Terminates` caught fails `Progress`, at the first stuck state
in breadth-first order rather than after the whole graph. With no fairness left, the liveness part is
a cycle check on the behaviour graph and costs little. So the full models can run their temporal check
on one worker, which is the mitigation TLC's maintainers gave for a soundness bug in temporal checking
with several workers (2024).

### Quick tier

TLC searches breadth-first, so a safety violation shows at the depth of its shortest trace, and most of
the recorded FI tests are caught within the first few thousand states. `tlc.py --tier quick` therefore runs
the small models whole and every larger one as `MODEL/D`: searched to depth D with its invariants,
`Progress` among them, and without `Acyclic`. It searches on one worker, so the bound cuts the same
states each time. Most of these searches reach 5 to 40 thousand states in under a minute.

The tables' rules are kept as FI tests in [`.github/scripts/tla_fault_injection.py`](../../.github/scripts/tla_fault_injection.py)
(S1–S107 but S9, whose yield is gone, S56, which went into S42 with `MCPortsTold`, and S90, L1–L38 but L24 and L25,
A1–A7 and E1–E113 but E76, E77, E85, E89, E90, E92 and E93, whose rules are gone: 136 of the 162 models have at least
one), which `extended.yml` runs against their own models; `tla_fault_injection.py --tier quick` runs each against the quick
tier. On 2026-12-03 every one of the first 78 failed its own model by the property its row names, and the quick tier
caught 70. Those include all it caught before the merged steps, and, through `Progress`, the four that failed only
`Terminates`. It misses S5 and S35, an absorbed change that joins a handover, which `MCWhole` and `MCCutAbsorb` reach
only after 262 184 and 78 580 states; L2 and L4, which `NoLeak` sees only in a quiet state, deeper than the lifetimes
rows go (depth 10 and 12 would catch them, at two to three minutes each); and for the same reason L12, L13, L16 and
L18, whose `SupportHolds` and `NoLeak` hold below the lifetimes rows' depth (their models fail them whole after 15 000
to 38 000 states). Each row's depth is the shallowest tried that catches its model's first rules; `MCCutKeyed/33` and
`MCCreatorFramed/30` are the deepest. With the merged steps a row reaches further at the same depth and most rows hold
fewer states; `MCCutKeyed`, which grew from 78 011 to 117 187 states at depth 40, is searched to 33 (30 843 states, 16
s), where it still catches S27 at the same 27 852 states. On 2026-12-03 the tier took 7 minutes on one worker here (24
before the performance round of that day), less on GitHub's four-core runners with `--jobs 4`; `docs/VERIFICATION.md`
gives its time now.

`Lifetimes.tla` computes the set of live, referenced nodes once per step: TLC evaluates a definition
again at every use, and `Next` named it for every pair of threads and nodes. Every lifetimes model
explores the states it did, 1.9 to 4 times faster.

The same holds for a `LET` around an action's primed assignments: TLC checks its cached value against
the next state, which grows with each assignment, so it evaluates the definition again at every use,
even once per element of a `[q \in Procs |-> ...]`. Both specs therefore bind such values with
`\E x \in {e} :`, which TLC evaluates once and which has the same successors (`SweepEnd`, `CloseStep`,
`T_Poll`, `ReleaseStep` and the run task's steps); a `LET` inside an expression or an invariant is
evaluated once. Constant operators over nodes are lookups in constant functions, `TokensConserved` and
`WaitsCounted` sum in linear time, and `SetToSeq` recurses on `CHOOSE y \in S : TRUE`, which gives the
sequence the former `CHOOSE` over injective functions gave. Every model explores the states it did:
the lifetimes models 2.4 to 4 times faster, the scheduling searches without liveness about twice
as fast (local runs on one worker).
