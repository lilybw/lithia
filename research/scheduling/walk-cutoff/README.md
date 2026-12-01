<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# walk-cutoff

H16 in [`HYPOTHESES.md`](../HYPOTHESES.md), from C4 in the [code review](../survey/code.md). Round 1,
a stacked experiment.

## Parent

H4, [`empty-bookkeeping`](../empty-bookkeeping/README.md), engine commit `e756ba1`, judged *adopt*;
it descends from the round's `BASE` `876162faeaea`. Results are given against both: the parent's
binary is `/home/claude/research-bin/empty-bookkeeping`, `BASE`'s `/home/claude/research-bin/base`.

## Hypothesis

A write's framing walk (code review §1.3) visits the whole region below the written node before
anything runs, and a release that changes nothing still walks every node below (§1.10): about 1 µs
and 1 600 instructions per node, so `avoidable` costs about 152 000 instructions per write in the
parent, 100 of its 101 nodes only settled unchanged. H3's `unordered` build, without framing
anywhere, took it to 15 698 (−90%), and is the ceiling.

Writing a source whose downstream is a tree of single-parent nodes (no join, no `batches = WHOLE`)
without framing, and letting a release open a child's entry only when it carries a change, should:

- **`avoidable`:** −80–89% instructions per write against the parent (to about 17 000–30 000; the
  cut-off pays a little for its registration and the flag, above `unordered`'s 15 698), and about
  3–6 µs per write at 1 CPU, against about 20 µs.
- **Constant, not linear:** a write cut short by `equals` costs the same over 100, 1 000 and 10 000
  nodes below the reader, within 10%; the parent's cost grows about 100-fold over that range.
- **`deep` −3–7%, `broad` −2–6%** in instructions: framing's walk goes, but each node's entry is now
  opened by its release, as in `unordered` (−5.5% and −3.7% there).
- **`tree` and `diamonds` within ±1%:** a write to one of `tree`'s sources reaches joins, so it is
  framed as today. (C4's "no diamond below" would cover `tree`, but a join with a parent outside the
  region can be reached by a second seed of the same epoch; this design cuts off only below sources
  whose downstream has no node with two parents, see Design.)
- **`create` within +3%:** each link now finds its chain root and, under the root's lock, whether
  an unframed write is in flight there.

**Disproved** if `avoidable` falls by less than 40% in instructions against the parent, or if its
cost below the reader grows with the region's size (the scaling test below: more than twice the
100-node cost at 10 000 nodes).

## Design

### What a cut-off region is

- Every node keeps its **chain root**, fixed at creation: itself if it has no parents; its parent's
  chain root if it has exactly one parent and is not `batches = WHOLE`; none otherwise (a join).
  Parents never change, so neither does the root.
- A node with no parents (a source or an async source block) keeps, under its scheduling lock, a
  **solo** flag: no node below it has two parents or `batches = WHOLE`. Its region `R(s)` is then the
  set of nodes whose chain root is `s`, an out-tree of single-parent nodes, reachable only through
  `s`. Two such regions never meet.
- **Clearing.** Linking a node with two or more parents, or with `batches = WHOLE`, clears the flag
  of each parent's chain root, under that root's lock. The flag is monotone: each root is cleared at
  most once. Only roots carry it, so clearing is one lock section per parent, not a walk.

### An unframed write

- An **outside batch** (a new root epoch) that holds only writes, no reflows, creations, reruns or
  refreshes, delivers each written root whose flag is set without framing. Under the root's lock,
  in the section that reads its subscribers, it registers the **wave** `(epoch, stamp)` in the root's
  list of unframed waves, pruning waves whose epoch has settled.
- The root's release to those subscribers is **uncounted**: it opens no bit and takes none.
- Every other delivery, including a first poll's delivery into the epochs a run serves, a child
  epoch and any root without the flag, frames as today.

### Counted and uncounted obligations

- Entries and the records a run or handover holds carry a flag, **framed**: whether the children
  were counted for their release. Releases carry it as **counted**. An entry opened by framing, a
  seed or a link is framed; one opened by an uncounted release is not (or inherits the owed
  record's, when a run owes the epoch).
- **An uncounted release** to a child:
  - with an entry in the epoch: merges its stamp, writers and origin, and applies the writer check,
    but takes no bit; an entry it finds ready and not yet decided is decided;
  - without one: opens one (with its token) if it carries a change newer than the child's last run
    start, or any change while a run or handover of the child still owes an epoch (so the entry
    joins that run, as `decide` does today); it is decided at once;
  - otherwise it is dropped, so a release that changed nothing stops the walk at the first node.
- **Framing that meets uncounted work upgrades it:** an existing unframed entry has its bit set, as
  today, is marked framed, and its children are framed too, instead of stopping there; a node whose
  run or handover owes the epoch through an unframed record has the record marked framed and its
  children framed, instead of stopping. So a later framed delivery into the epoch (a first poll's
  writes, a seed) frames below every uncounted node it reaches, and every child it counted gets a
  counted release.
- **A link** counts a new node only against framed obligations of its parents.

### Case N: frame on link (the rule kept)

Under an unframed wave, a parent the wave has not reached yet owes nothing, so a new node's link
learns nothing from it (spec §11.4 step 7), and a release under way is visible at no node. A join
linked then could run between its parents' changes, and a single-parent node seeded into the epoch
could run before its parent's change and again after it.

- **Rule.** When a node is linked, for each parent's chain root, under the root's lock (where a join
  also clears the flag), the in-flight waves registered there are taken out of the list. After the
  link's own locks are released, each wave whose epoch has not settled is **framed again from its
  root**: the linking thread holds a token of the epoch (opened only if the epoch still has one), frames
  `R(s)` through the root's current subscribers with the upgrade rules above, and releases the
  root's children, counted, with the wave's stamp and the outside batch's empty writer set. The
  token closes after the drain.
- After that walk every node of `R(s)` has a framed entry or framed obligation in the epoch, or has
  settled it; releases that were under way uncounted merge into the framed entries they reach. The
  new node's entry is counted on each parent, as it would have been had the write been framed.
- **Seeds** (a keyed refresh, a reflow from a body) landing on a node of `R(s)` in an epoch with a
  wave of `s` registered frame the wave again in the same delivery, the same way.
- Each wave is framed again at most once (it leaves the list), so a write costs at most today's
  framing, and only when a node is created or reseeded under it while it is under way.

### Other ways to keep Case N, and how they are judged

Each is a recorded attempt; the TLA+ model shows whether each rule kept is needed.

1. **Clear the flag only** (the maintainer's option 3): a join clears its roots' flags before it
   opens entries, so later writes frame, but waves already under way are left as they are. Expected
   **unsound**: a wave that passed the lowest common ancestor of the join's parents before the link
   reaches each parent unframed, and the join can run between them. The model should find it.
2. **Frame again only for joins**: single-parent creations skip the rule. Expected unsound by the
   model's glitch property (a node created under the wave, seeded into its epoch, runs before its
   parent's change and again after it; spec §7.1's "runs once, with its parents settled").
3. **Delay** (option 1): a node created under a wave skips that epoch and reruns in a child epoch
   once it settles, like a cut rerun. Not implemented unless the rule kept fails: it holds no token
   in the epoch while it waits, but a `flush` inside the creator's body would return before the new
   node's first run, and a node created below it would need the same delay.
4. **Frame on link** (option 2), as above: the rule implemented.

### TLA+

`docs/tla/Scheduling.tla`, behind a new constant **`CutOff`**, `FALSE` in every existing model:

- entries, run and handover records carry `fm` and releases `cn`, always `TRUE` with `CutOff` off, so
  no state splits and every old model keeps its count;
- `W_Deliver` delivers a batch of writes only, for each written source whose region is solo
  (`Solo`, over the nodes made so far), with uncounted releases addressed at once and the wave
  recorded in a new variable;
- `ReleaseStep` handles uncounted releases; `FrameStep` and `SeedStep` upgrade uncounted work;
- `LinkAll` (in `T_Poll` and `C_Link`) takes the waves at its parents' roots and frames them again in
  new steps between the link and the rest of the poll; `SeedStep` does the same for its node's root;
- the glitch flag, with `CutOff` on, also counts uncounted work pending at any ancestor of a parent,
  in the epoch the run takes, since such work is not visible to the parent's obligations; and
  `WaitsCounted` counts only counted releases.

New models with `CutOff` on: a chain and a creator under a solo source with an equal-value cut; a
join created mid-write under the region (Case N); a single-parent creation seeded into the write's
epoch; a solo source beside a framed one. Each rule kept is removed once to show a property fails.

### Loom

A model in `crates/test/tests/loom` of a join created by a run under an unframed region while the
write's wave is under way, whose body asserts it never sees one parent's new value with the other's
old one; it must fail with the frame-on-link rule removed.

### Scaling test

A test in `crates/test` (ignored by default, run on request) that builds a source, a reader that
keeps its value, and a chain of 100, 1 000 and 10 000 nodes below it, and times writes, so the
parent and this branch can be compared at each size.

## Guarantees

- **§7.2 Framing** ("the whole downstream region of a batch is framed before anything in it is
  released"): **narrowed.** A solo region written by an outside batch of writes only is not framed;
  its nodes are released by the cascade alone. Every node in it has one parent, so no node in it can
  run before a second path reaches it, and the region is closed: no other seed of the epoch reaches it
  except through a seed on one of its nodes or a link under it, which frame it again.
- **§7.2 Releasing** ("a release reaching a child with no entry in that epoch … is ignored"):
  **changed** for uncounted releases, which open an entry when they carry a change the child has not
  seen; counted releases keep the rule.
- **§7.2 One obligation per epoch, Case T:** kept. A node holds at most one entry per epoch; an entry
  opened while a run owes the epoch hands its release to the run, counted or not; upgrading marks
  both framed together, so a counted bit is only ever taken by a counted release.
- **§7.1 and Case N** ("a node created mid-propagation runs once, with its parents settled"): kept
  by frame on link.
- **§11.4 step 2:** narrowed as §7.2 Framing. **Step 4** ("a write's release … reaches the
  subscribers its framing walked"): an unframed write's release reaches the subscribers read under
  the root's lock in the section that registered the wave. **Step 6** (opens before closes): kept;
  an uncounted release opens its child's entry before the parent's token closes, and the re-framing
  thread holds a token of the epoch, opened only while the epoch is still open. **Step 7:** kept by
  frame on link; the link counts the new node against framed obligations only.
- **§8, `batches = WHOLE` (Case BV):** kept; such a node clears its roots' flags when linked, so no
  unframed write reaches it.
- **Glitch freedom:** kept, and checked in the model with the stricter flag above.
- Lock order: a link takes a chain root's lock after its own and its parents' locks are released;
  the re-framing walk takes one scheduling lock at a time, as framing does.

## Implementation, as built

One attempt was built, frame on link (attempt 4 above); the other Case N options were judged in the
model only, by removing the rule kept (see Results, TLA+). What changed from the design above while
building it, each found by a check:

- **Resilience.** An uncounted release that carries no change also opens an entry at a child under
  `resilience = PARTIAL` or `NONE`, so a parent's failure or recovery still reaches it (spec §9.2).
  Found by two edge tests, `a_node_failing_through_its_parent_again_stays_failed` and
  `a_non_resilient_child_whose_parent_recovers_unchanged_is_restored_without_running`, which failed
  without it: a failed run's release carries no change, and the child, never framed, ignored it.
  The default, `COMPLETE`, still stops the walk at once.
- **Ghosts.** An uncounted release opens no entry on a ghost, as framing skips ghosts; disposal reruns
  the survivors.
- **An upgraded entry is decided again.** Framing that upgrades an existing uncounted entry, or a
  seed that does, clears its runnable mark, so the node's run cannot start and release its children
  before the walk has framed them; the delivery's evaluation decides it again. Found by TLC on
  `MCCutReflow` (`NoStuckWait`, 2 314 states): a body's reflow of node 2 upgraded its runnable entry,
  node 2 ran and released before the frame of its child, and the child then waited on a release that
  had gone by. Framing already cleared the mark when it set a bit; a seed sets none.
- **Waves hold their epoch weakly**, so a root keeps no settled epoch (or its scope) alive; a wave
  whose epoch is gone or settled is dropped at the root's next write or link.
- **Glitch freedom in the model is judged by values under `CutOff`.** The pre-registered flag (uncounted
  work pending at an ancestor) failed at once on `MCCutJoin`, on no glitch: node 2 started its run on
  its source's final value while the link's re-framing was still to release the same stamp again,
  which the obligation-based flag counts as owed. With `CutOff` on, `NoGlitch` instead flags a run
  that serves an epoch and publishes its first item after a run of one of its children took that
  epoch (`Stale`): the child read the parent's old value in an epoch where the parent then changed.
  With `CutOff` off the flag is the old one, unchanged.
- **Kept mutation W3** (`.github/scripts/mutations.py`) named the release loop's old text; its text
  now names the new loop, with the same meaning.

## Results

All on `claude-cloud` (2 vCPUs, shared with other agents under one CPU lock), the system allocator,
the frozen harness of `BASE`.

### TLA+

`docs/tla/Scheduling.tla` gains the constant `CutOff`, the variable `uw` (waves under way), the fields
`fm` (entries, records) and `cn` (releases), the slot field `tk` (epochs a slot's runs took), and the
steps `t_lframe`/`t_ldrain`/`t_lclose` and `c_lframe`/`c_ldrain`/`c_lclose` that frame a wave again
after a link. With `CutOff = FALSE` every new branch is disabled and every new field constant, so the
next-state relation of every old model is the one it had; every Scheduling model's `.cfg` sets it.

**Old models, `CutOff` off, rerun here (1 worker), all at their recorded counts:**

| model | states | depth |
|---|---:|---:|
| `MCBinding` | 1 145 | 63 |
| `MCDefer` | 935 | 51 |
| `MCReflowBack` | 1 278 | 73 |
| `MCShutdown` | 1 718 | 50 |
| `MCWriteBack` | 2 645 | 78 |
| `MCBlock` | 54 156 | 69 |
| `MCResilience` | 101 481 | 101 |
| `MCKeyedRerun` | 139 861 | 75 |

**New models, `CutOff` on** (every invariant of their `.cfg` and `Terminates`; counts recorded in
`counts.tsv`):

| model | what it covers | states | depth | time |
|---|---|---:|---:|---:|
| `MCCutChain` | two unframed writes over a reader and its child; equal values stop the wave; pipelining | 285 933 | 73 | 7 min |
| `MCCutJoin` | Case N: a run the write released creates a join of its node and that node's child | 3 434 | 61 | 6 s |
| `MCCutChild` | Case N, one parent: the new node's parent is still ahead of the wave; its seed lands in the wave's epoch | 3 401 | 59 | 6 s |
| `MCCutWriteBack` | a body in the region writes its source again: a framed delivery over the wave's uncounted work | 2 012 | 73 | 3 s |
| `MCCutReflow` | a body reflows a node of the region in the wave's epoch | 252 028 | 79 | 8 min |
| `MCCutFail` | a node that may panic, children under `NONE` and `PARTIAL`, two writes | 17 643 | 44 | 25 s |

**For CI** (`extended.yml`), too large for one shared worker here: `MCCutJoinBeside` (more than 350 000
states after 10 minutes, no violation), `MCCutOutside` (more than 348 000 after 10 minutes, no
violation), `MCCutKeyed` (more than 368 000 after 10 minutes, no violation), `MCCutMixed` (more than
118 000 after 5 minutes, no violation), `MCCutChildBeside` (not run), as well as `MCDiamond`,
`MCSharedTarget`, `MCWhole` and the old models not rerun here, which should keep their counts by the
argument above:

```
gh workflow run extended.yml --ref research/scheduling/walk-cutoff -f tlc="MCCutJoinBeside MCCutChildBeside MCCutOutside MCCutKeyed MCCutMixed MCDiamond MCSharedTarget MCWhole MCSupersede MCAbsorb MCAsyncChain MCRecover MCReflow MCCreator MCGenerator MCDispose MCCreate MCCreateRun"
```

**Each rule kept, removed once** (a temporary edit of the spec, restored after each run):

| rule removed | model | result | states |
|---|---|---|---:|
| frame the waves again on a link (Case N, the rule kept) | `MCCutJoin` | `NoGlitch` violated: the join runs on node 2's new value and node 3's old one | 545 |
| both re-framings, link and seed: attempt 1 above, clear the flag only | `MCCutChild` | `NoGlitch` violated: the new node runs before its parent's change | 396 |
| frame again on a seed | `MCCutKeyed` | `NoGlitch` violated: a refreshed keyed node runs before its parent's change | 57 259 |
| frame again on a seed | `MCCutChild`, `MCCutReflow` | none: in `MCCutChild` the link frames the wave already; `MCCutReflow` checks no glitch, as bodies write | 3 401; 182 971 |
| frame again on a link for joins only: attempt 2 above | `MCCutChild` | none: the seed rule catches a single-parent node seeded into the wave's epoch | 3 383 |
| framing upgrades uncounted entries and records | `MCCutJoin`, `MCCutWriteBack` | `ScopeConsistent` violated: a node misses a change when `flush` returns | 997; 802 |
| a link counts only counted obligations | `MCCutJoin` | `WaitsCounted` violated | 26 |
| an uncounted release reaches a child whose resilience sees failures | `MCCutFail` | `ResilienceConsistent` violated | 4 979 |

So frame on link is needed for joins, and for a node seeded under a wave either it or the seed rule;
the seed rule is needed on its own for a node of the region reseeded in the wave's epoch (a keyed
refresh), which no link precedes. The clear-only option fails.

**What TLC found while the model was built:**

- `MCCutReflow`, `NoStuckWait` (2 314 states): the upgrade race above, in the engine too; fixed in both.
- `MCCutJoin`, `NoGlitch` (65 states), and `MCCutChain`, `NoGlitch` (29 587 states): false alarms of
  the glitch flag, not of the protocol. The first is the obligation-based flag counting the
  re-framing's own re-release (see Implementation); the second, the first value-based flag counting an
  epoch a replacement run serves only through a handover its predecessor had released already with
  its own item. The flag now counts only epochs the publishing run still owes.

### Correctness gate

- `check.py full` passes on `e26de61`: fmt, clippy (default, scaling bench, `--cfg lithia_loom`, each
  sweep lock), rustdoc, the workspace tests (289 passed, 1 ignored: the timing test below), the loom
  models with the fast path and without it (55 each, one new), the tool tests, the spec citations and
  mypy.
- **Loom.** `case_n_a_join_created_under_an_unframed_write` (`crates/test/tests/loom/cases.rs`): a source
  `s` over `a` over `b`, and a node on `s` whose run, on the write `s = 10`, creates a join of `a` and `b`;
  every node below `s` has one parent, so the write goes unframed. It asserts the join ran once, on
  `(11, 12)`. With the link's re-framing removed (kept as mutation `W9`) it fails with the fast path and
  without it: the join runs twice in the write's epoch, `[(11, 12), (11, 12)]`.
- **Edge tests that caught the design:** the two resilience tests named under Implementation.

### Instructions per write

Callgrind, 1 CPU, (110 − 10 iterations) / 100. `BASE` and the branch from `instructions.py`
([`instructions/claude-cloud.json`](instructions/claude-cloud.json)); the parent's binary against the
same branch binary by its `per_iteration`
([`instructions/claude-cloud-parent.json`](instructions/claude-cloud-parent.json)). The branch's two
columns are two counts of one binary.

| case | BASE | parent | branch (vs BASE run) | branch (vs parent run) | vs BASE | vs parent |
|---|---:|---:|---:|---:|---:|---:|
| deep | 802 698 | 612 019 | 568 661 | 568 658 | −29.2% | −7.1% |
| broad | 9 576 677 | 7 594 342 | 7 236 694 | 7 228 846 | −24.4% | −4.8% |
| diamonds | 258 752 | 201 127 | 201 485 | 201 475 | −22.1% | +0.2% |
| tree | 73 372 | 58 839 | 57 629 | 58 036 | −21.5% | −1.4% |
| avoidable | 161 896 | 152 268 | 13 196 | 13 107 | −91.8% | −91.4% |
| create | 50 421 214 | 48 249 336 | 48 622 717 | 48 632 847 | −3.6% | +0.8% |

### Time per write

`ab_time.py`, interleaved, the parent's binary against the branch's with five repeats
([`claude-cloud/ab.json`](claude-cloud/ab.json)) and `BASE`'s with three
([`claude-cloud/ab-base.json`](claude-cloud/ab-base.json)); medians of the repeats' medians, in µs,
with the branch's fastest and slowest sample of the parent comparison; "≈" marks ranges that overlap
(within noise).

| case | CPUs | parent | branch (range) | ratio | BASE | branch | ratio |
|---|---:|---:|---:|---:|---:|---:|---:|
| avoidable | 1 | 21.6 | 3.4 (3.3–5.2) | 0.16 | 22.5 | 3.4 | 0.15 |
| deep | 1 | 78.9 | 73.0 (72.5–77.7) | 0.92 | 95.1 | 72.8 | 0.77 |
| broad | 1 | 817.4 | 774.0 (745.7–1 569.7) | 0.95 ≈ | 967.2 | 776.3 | 0.80 ≈ |
| diamonds | 1 | 26.7 | 26.7 (26.4–40.6) | 1.00 ≈ | 31.6 | 26.6 | 0.84 ≈ |
| tree | 1 | 9.1 | 9.0 (8.9–10.0) | 0.99 ≈ | 10.3 | 9.0 | 0.87 ≈ |
| create | 1 | 6 521.1 | 6 558.3 (6 183.2–7 565.8) | 1.01 ≈ | 6 741.5 | 6 573.0 | 0.98 ≈ |
| avoidable | 2 | 92.6 | 29.3 (19.7–37.7) | 0.32 | 90.0 | 24.6 | 0.27 |
| deep | 2 | 160.0 | 119.3 (108.7–479.1) | 0.75 ≈ | 176.8 | 108.4 | 0.61 |
| broad | 2 | 1 212.1 | 1 189.7 (854.0–1 421.7) | 0.98 ≈ | 1 082.7 | 921.7 | 0.85 ≈ |
| diamonds | 2 | 111.5 | 105.8 (93.1–163.9) | 0.95 ≈ | 107.3 | 95.0 | 0.89 ≈ |
| tree | 2 | 56.5 | 53.1 (11.0–73.4) | 0.94 ≈ | 50.1 | 47.3 | 0.94 ≈ |
| create | 2 | 14 301.3 | 14 691.1 (6 434.5–20 614.9) | 1.03 ≈ | 14 141.2 | 13 210.7 | 0.93 ≈ |

### Constant, not linear

`crates/test/tests/cut_short.rs` (ignored by default; `cargo test -p lithia-test --release --test
cut_short -- --ignored --nocapture`): a source, a reader that keeps its value, and a chain of 100,
1 000 and 10 000 nodes below the reader; writes and `flush`, in rounds of at least 100 ms, the median
of seven rounds. Run on this branch and on a checkout of the parent, each built in its own target
directory, at 1 and 2 CPUs by affinity: [`claude-cloud/scaling.json`](claude-cloud/scaling.json).
(A first run that shared one target directory between the two trees measured the parent's binary
twice: the two workspaces' artifacts have the same names. It was discarded.)

| CPUs | nodes below the reader | parent (µs per write) | branch (µs per write) | parent / branch |
|---:|---:|---:|---:|---:|
| 1 | 100 | 21.4 | 3.3 | 7× |
| 1 | 1 000 | 182.4 | 3.3 | 56× |
| 1 | 10 000 | 2 288.8 | 3.3 | 693× |
| 2 | 100 | 75.1 | 21.5 | 3× |
| 2 | 1 000 | 353.3 | 32.0 | 11× |
| 2 | 10 000 | 2 823.0 | 32.6 | 87× |

At 1 CPU the branch's cost is flat to within 2% from 100 to 10 000 nodes, and the parent's grows by
0.23 µs per node. At 2 CPUs the branch's cost rises from 21.5 µs at 100 nodes to 32.0 µs at 1 000 and
stays there at 10 000: a step, not a slope; the writes' hand-offs between the two workers dominate
there, as in `avoidable` at 2 CPUs.

### Diffs

[`change.diff`](change.diff) is `git diff 876162faeaea -- crates/` (H4's change and this one);
[`change-from-parent.diff`](change-from-parent.diff) is `git diff e756ba1 -- crates/`, this
experiment's own: `graph/header.rs` (the chain root), `graph/sched.rs` (the solo flag, waves, `framed`
on entries and records, the upgrade in `open_entry`), `graph/epoch.rs` (`try_open_token`,
`has_settled`), `protocol/deliver.rs` (the unframed write, re-framing on seeds), `protocol/propagate.rs`
(uncounted releases), `protocol/link.rs` (counted links, clearing, frame on link), `protocol/work.rs`
and `protocol/lifecycle.rs` (the flags carried), `expand/create.rs` (the root at creation), the loom
model and the timing test.

### Against the hypothesis

- **`avoidable`:** −91.4% instructions against the parent (152 268 → 13 107), beyond the predicted
  −80–89% and below `unordered`'s 15 698 at `BASE`, as H4's leaner run carries over; 21.6 → 3.4 µs at
  1 CPU, inside the predicted 3–6 µs, and 92.6 → 29.3 µs at 2 CPUs, where the two hand-offs per write
  stay. Not disproved: far more than 40%.
- **Constant, not linear:** not disproved: at 1 CPU 3.27, 3.26 and 3.30 µs per write over 100, 1 000 and 10 000 nodes below the reader (the parent: 21.4 µs, 182 µs and 2.29 ms); at 2 CPUs 21.5, 32.0 and 32.6 µs, under twice the 100-node cost (the parent: 75 µs to 2.82 ms).
- **`deep` −7.1%, `broad` −4.8%:** at the top of and inside the predicted −3–7% and −2–6%. Time: `deep`
  0.92 at 1 CPU (outside noise), the rest within noise.
- **`tree` −1.4%, `diamonds` +0.2%:** predicted ±1%. `tree` is framed as before (its writes reach
  joins); its count moves by over 1 000 between runs of one binary (settle-loop's README), so −1.4% is
  that noise. Times within noise.
- **`create` +0.8%:** inside the predicted +3%: each link now finds its chain root and takes the root's
  lock once. Times within noise.

## Conclusion

**Verdict: adopt**, the attempt kept (frame on link, with the seed rule), once the extended run has
checked the models listed above for CI. It is sound by every check made here: `check.py full`, the
loom model, eight old models at their counts, six new models with `CutOff` on, and each rule kept
shown needed by a property that fails without it. It takes a write cut short by `equals` from a walk
of the region below to a constant, which is H3's ceiling, without touching joins, whose framing H3
showed pays for itself.

**The Case N rule recommended: frame on link, with frame on seed.** A link under a source with an
unframed write under way, or a seed landing in its region and epoch, frames that write again from the
source before the new or reseeded node can run; the write then stands exactly as if it had been framed,
so everything §7.2 and §11.4 say about framed epochs holds from that moment.

- **Clear the flag only** (attempt 1; the maintainer's option 3) is **unsound**: TLC finds a glitch in 396 states on `MCCutChild`
  and, with the link's re-framing alone removed, in 545 on `MCCutJoin`; the loom model fails too. A
  write already under way has passed the point where the paths to the new node's parents divide.
- **Frame again for joins only** passes the models only because the seed rule catches a single-parent
  node seeded into the wave's epoch; the seed rule is needed in any case (`MCCutKeyed`, 57 259 states).
- **Delay** (attempt 3; option 1) was not built: it would keep a new node out of the epoch and rerun it once the
  epoch settles, but a `flush` inside the creator's body would then return before the node's first run,
  and every node created below it would need the same delay.
- **Frame on link** costs at most today's framing of the write, once per source and epoch, and only
  when a node is created or reseeded under a write still under way; the waves list costs a weak
  reference per unframed write.
- What it rests on: every node of a solo region has one parent and is reachable only through the
  source, so the release cascade alone orders it; joins and `batches = WHOLE` nodes clear their roots'
  flags under the roots' locks, the same lock sections in which writes read the flag and record their
  waves.

**What the spec would need to say:**

- **§7.2, Framing**, after "The whole downstream region of a batch is framed before anything in it is
  released": "except below a source whose region is solo, in which no node has two parents or
  `batches = WHOLE`. An outside batch of writes alone leaves such a source's region unframed: its
  release is uncounted, and the region is ordered by the release cascade alone, since each of its
  nodes has one parent and none can be reached but through the source. A framing walk that meets an
  entry or a run an uncounted release opened frames on below it, and that entry is decided again. A
  node linked under a source whose unframed write is still under way, or a seed landing in its region
  in that epoch, frames the write again from the source first (Case N)."
- **§7.2, Releasing:** "A counted release reaching a child with no entry in that epoch, or owed nothing
  by that parent there, is ignored. An uncounted release opens a child's entry only if it carries a
  change newer than the start of the child's last run, a change a run of the child still owing an
  epoch absorbed, or reaches a child whose resilience sees its parents' failures; otherwise it is
  ignored, so an equal value stops it at once."
- **§11.4 step 2:** "…before it releases any run, except a solo region written by an outside batch of
  writes alone (7.2)."
- **§11.4 step 4:** "…a write's release, which no entry holds, reaches the subscribers its framing
  walked, or, unframed, those it read as it recorded its wave."
- **§11.4 step 7:** "For every epoch a parent has a framed entry in, or still owes a counted release in
  through its in-flight run or a handover, the new node opens an entry that waits on that parent; then
  any unframed write still under way at its parents' sources is framed again (7.2). A node with two
  parents or `batches = WHOLE` ends its parents' sources' cut-off for later writes."
- **§11.4 step 8** and `docs/tla/README.md`: `NoGlitch` judged by values for the cut-off.
- **§13:** the loom model as part of Case N; `MCCut…` in the verification list; the CHANGELOG row.

**For adoption:** the CI models above; `ci.yml`'s TLC matrix should take the six `MCCut…` models with
counts; a kept mutation per rule beyond W9 (the upgrade, the counted link, the resilience opening)
would tie the model's findings to tests.
