<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# settle-loop

H8 in [`HYPOTHESES.md`](../HYPOTHESES.md), from P6 in [the profile](../survey/profile.md). Round 1,
wave 2, stacked on H4.

## Parent

H4, [`empty-bookkeeping`](../empty-bookkeeping/README.md), judged *adopt*: engine commit `e756ba1`,
itself from `BASE` `876162faeaea`. This branch starts at `e756ba1`, so its own effect is the
difference from H4, and it is measured against both.

H4's counts on `claude-cloud` (`empty-bookkeeping/instructions/claude-cloud.json`), per write:
`avoidable` 161 820 at `BASE` and **152 362** at H4, 1 509 per touched node (one run, and 100 nodes
framed and settled unchanged).

## Hypothesis

H8, as phase 1 stated it: when a release changed nothing, settling the nodes below it in one direct
loop, with the same protocol steps, cuts `avoidable` by 35–50% in instructions (162 000 → 90 000–105 000
per write), and about the same in time at 1 CPU; other writes cut short by `equals` gain the same per
settled node.

Restated against the parent: `avoidable` falls from 152 362 to **90 000–105 000** instructions per
write (−31% to −41%), and its median time at 1 CPU by a similar share. `deep`, `broad`, `diamonds`
and `tree` settle nothing unchanged and move by less than 1%; `create` by less than 1%.

**Disproved** if `avoidable` stays above 105 000 instructions per write (falls by less than 31% from
the parent).

What the code says before measuring: the settling of `avoidable` already runs in one loop, the
`while` in `drain_deferred` that `after_poll`'s drain enters, not one task step per node. What a
settled node pays there, from H4's own profile of `avoidable` (callgrind, per node of 100):

| part | per node | the loop removes |
|---|---:|---|
| `release_children`: the child's lock section, parent index, entry lookup, wait taken, writer set joined | 204 | no |
| `decide`, less `settle` and `parent_failures` | 102 | no |
| `parent_failures` (the parent list's lock) | 21 | no |
| `settle`: `Entries::remove` 107, `Subscribers::live` about 97, `queue_whole` 31, the rest about 86 | 321 | no |
| `settle`: `Work::release` (the record queued) | 58 | yes |
| `settle`: `Tokens::add` and the `Arc<Epoch>` it drops | 35 | mostly |
| `settle`: the release record's `from` and `epoch` clones | ~20 | yes |
| `drain_deferred`'s loop: the record moved out of its batch, `keep(from)`, the drops of `from`, `epoch`, `writers` | 133 | mostly |
| **settling, in all** | **~890** | **~230–260** |

So my own estimate is lower than H8's: about −23 000 to −26 000 instructions per write, to about
126 000–129 000 (−15% to −17%), with four fewer locked instructions per settled node (two reference
count changes on the node, two on the epoch) of the 19.8 the profile counted. If that holds, H8 is
disproved as stated: the rest of a settled node's cost is its lock section, its entry and its
children list, which are the protocol's steps and stay. Framing (about 520 per node on the writing
thread) is untouched by the loop.

## Design

### Attempt 1: the loop, today's steps

- **`settle`** (`protocol/propagate.rs`) hands back the release it gathers, as a `Settled`: the
  node's live subscribers taken under its lock, the entry's epoch, carry stamp, writer set and
  origin. It no longer queues a `Release` in the step's `Work`. Its token goes into `work.closes` by
  reference (`Tokens::push_ref`, cloning the epoch only when it starts a new entry), so the entry's
  `Arc<Epoch>` moves into the `Settled` instead of being cloned. An entry whose release a run owes
  still hands it to the run, and no `Settled` comes back.
- **`decide`** returns what its `settle` returned, on each of its settling paths (ghost, cut, failed
  parents, unchanged).
- **`release_children`** becomes the loop. It releases its children as today, one child under that
  child's lock at a time. A child that settles hands back its `Settled`; the child's own reference
  (from the subscriber list being released) goes on a first-in-first-out queue local to the call,
  with that `Settled`, as the release's `from`. After the children, the loop carries out the queue
  in the order gathered, level by level, through the same per-child code, until it is empty. No
  `Release` record, no `from` or `epoch` clone, no `Work` queue push and pop, and no
  `drain_deferred` iteration per settled node. The queue holds its first element inline and any
  more in a buffer each thread keeps for reuse, as it keeps a spare release buffer, so a chain
  allocates nothing and a fan-out rarely does.
- **`evaluate`, `abandon`, `retire`**, the other callers of `decide` and `settle`, queue the handed
  back release as a `Release`, as today, with the entry's epoch moved rather than cloned.
- **Unwinding.** A panic inside the loop (only a lithia bug can raise one) leaves `Settled`s in the
  queue; the queue's `Drop` moves them into the step's `Work` as `Release`s, whose own `Drop`
  carries them out, so a panic still cannot leave a scope unsettled.
- **Order.** For a step that gathered one release, as `avoidable`'s run does, the loop releases in
  exactly today's order: `drain_deferred` carried out each level's releases before the next
  level's, in the order gathered. Where a step holds several releases, each one's cascade now ends
  before the next release starts, and in `deliver_into` a written node's cascade runs before the
  batch's creations are evaluated rather than in the final drain. Spawns are still sorted by id
  before dispatch.

Rules: no step added, removed or merged; no new allocation, lock or atomic on any path; every lock
section is the one today's code takes, in the same nesting.

### Attempt 2, if time allows: C4, a cut-off before the framing walk

C4 ([code review](../survey/code.md)) frames nothing below a written node whose downstream has no
diamond, and opens a child's entry when a release with a change reaches it, so an equal value stops
the walk at once. It changes what framing does, so it is a separate attempt: its own hypothesis,
design and guarantees argument go into this README, and are committed, before its code. Its
expectation from `floor`'s `unordered` build, which removed framing everywhere: `avoidable` near
15 000–25 000 per write.

## Guarantees

Attempt 1 is meant to change none.

- **§11.4 step 1** (one scheduling lock at a time; work gathered under a lock, carried out after
  it): the loop takes each child's scheduling lock in a block of its own and releases it before it
  takes the next, exactly as `release_children` and `drain_deferred` did between them. Nothing it
  carries out runs under a lock; diagnostics, spawns, wakes, generations and token closes still go
  through the step's `Work`.
- **§7.2, one obligation per epoch:** `settle` still hands its release to a run that owes the epoch
  (`owed_mut`), and only a release `settle` gathered is carried out. Each settled entry releases
  once, as before.
- **§7.2, settling unchanged:** the release carries the entry's stamp, writer set and origin, as
  the `Release` record did; the writer check, the `Due::CUT` mark and `decide` are the same code.
- **§11.4 step 4** (a release reaches exactly the subscribers its node had when it was gathered,
  under its lock; strong references from weak lists dropped only after every lock is released):
  `settle` still takes the children under the node's lock; the loop drops each reference, or keeps
  it in `work.keep`, outside every lock, as before.
- **§11.4 step 6** (token accounting): every settled entry still adds one token of its epoch to the
  step's `closes`, which the caller closes after the drain, as before; opens still come before
  closes.
- **§7.2, generations:** releases still all happen before the step's released generations are
  dropped and before its spawns.
- **§7.5** (ties in `NodeId` order): spawns are sorted by id before dispatch, as before. The order
  in which one thread carries out the releases it gathered is not a step the spec orders.

**TLA+.** `docs/tla/Scheduling.tla` keeps a process's gathered releases as a set, `rl[p]`, and
`ReleaseStep` carries out any one of them for one child under its lock, deciding it and, through
`Settle`, adding the child's own releases to the same set. The loop is a sequence of those same
`ReleaseStep`s in one particular order, which the model already explores; no action, variable or
constant changes, so every model keeps its count. `tlc.py` is not rerun for attempt 1.

## Design, revised after measuring

The design above is attempt 1. It was measured, then revised three times; each attempt below was
counted with `instructions.py`'s own `per_iteration` against H4's harness binary
(`/home/claude/research-bin/empty-bookkeeping`), callgrind, 1 CPU, per write. The parent's counts
move by a few hundred between runs (allocator state), so each row names the parent count it was
taken beside.

| attempt | what changed | avoidable | deep | diamonds | tree |
|---|---|---:|---:|---:|---:|
| 1 (`9825c5b`) | the pre-registered queue: a `Cascade` with one element inline, a per-thread spare `VecDeque` and a `Drop` that requeues | 152 443 → 143 680 (−5.7%) | 611 750 → 627 570 (+2.6%) | 201 251 → 205 912 (+2.3%) | — |
| 2 | no queue type: the first child a level settles goes on in the loop, any other's release is queued in `Work` as a `Release`; the level in a helper | 152 369 → 143 172 (−6.0%) | 611 911 → 617 530 (+0.9%) | 201 251 → 202 866 (+0.8%) | — |
| 3 | the same, in one function | 152 350 → 139 297 (−8.6%) | 611 944 → 615 717 (+0.6%) | 201 158 → 202 506 (+0.7%) | 58 233 → 58 600 (+0.6%) |
| 4 (committed) | the first level as lean as before; the loop out of line, reached only once a child settles | 152 343 → 138 794 (−8.9%) | 612 041 → 612 720 (+0.1%) | 201 138 → 201 472 (+0.2%) | 58 373 → 59 713 (+2.3%) |

Why each revision, from callgrind profiles of `deep` (where nothing settles) and `avoidable`:

- **Attempt 1** cost every release about 170 instructions of scaffolding, settled or not: building
  the `Cascade`, its `Drop` (which pops twice and tests the buffer), the drop glue of its fields (an
  empty `VecDeque` still drops two empty slices) and `pop()` moving a 112-byte `Option` out even
  when empty. On `avoidable` the moves of `Settled` and `Onward` through `settle`, `decide`, the
  queue and `pop()` cost about 70 per settled node, most of what the missing `Release` record saved.
- **Attempt 2** dropped the queue: the first child a level settles is carried on directly, and a
  second one (a fan-out of settled nodes) has its release queued in `work.releases` as a `Release`,
  with its own reference as `from` and the entry's epoch moved, not cloned, which `drain_deferred`
  carries out as before. `deep` still paid 54 per release: a second function's frame and a 104-byte
  `Option<Onward>` returned by copy.
- **Attempt 3** put the loop in `release_children` itself; the loop's state (the settled node, its
  writer set, the choice of writer set per level) still cost 39 per release in `deep`.
- **Attempt 4** keeps `release_children`'s first level as before, except that a settled child goes
  into one `Option`; only then does `settle_below`, kept out of line, run the loop. The per-child
  step, `release_child`, is inlined into both loops. A release that settles nothing now pays a
  write and two tests more than in the parent: 7 per run on `deep`, 11 on `diamonds`, and about 10
  on `tree`, where the rest of the gap is glibc's allocator (`_int_memalign`,
  `_int_free_merge_chunk`): heap layout differs between the binaries, and `tree`'s count moves by
  over 1 000 between runs of one binary (parent 57 129–58 373, attempt 4 58 353–59 713).

What attempt 4 changes against the pre-registered design:

- **Order.** For a chain, as in `avoidable`, the order is today's. Where one release settles
  several children, the first goes on at once and depth first, and the others are carried out by
  the step's drain afterwards, as all of them were before.
- **Unwinding.** No `Drop` requeues anything. A panic inside the loop (only a lithia bug can raise
  one) loses the release in flight and the one settled child held to continue it, as the parent's
  `drain_deferred` lost the record it was carrying out and the rest of its batch; everything else
  gathered is in the step's `Work`, whose `Drop` carries it out, as before.
- **Allocation.** None is added: the loop holds one settled child at a time, and other settled
  siblings use the step's release buffer as before.

The guarantees argument above holds unchanged for attempts 2–4: every per-child step is the same
code, each settled node's release reaches the children `settle` took under its lock, and only the
order in which one thread carries out the releases it gathered differs, which `Scheduling.tla`
leaves free.

**TLA+, for attempt 4.** The loop changes when a settled node's release is carried out, never what
it does, and every such moment is one the model already explores:

- `Settle` adds `RelTo(n, e, …)`, one message per child, to the process's set `rl[p]`, and
  `ReleaseStep` takes *any* message of that set, for one child under its lock. The `Settled` the
  loop holds is exactly those messages, kept on the stack instead of in `work.releases`; carrying
  them out first is one choice of `ReleaseStep`'s.
- The new moment that matters most is in `deliver_into`: a written node's cascade now runs inside
  its `release_children`, before the batch's creations, reruns and refreshes are evaluated, rather
  than in the step's final drain. `FrameEnd` puts the delivery's own releases *and* those
  evaluations (messages with `f = 0`) into `rl[p]` together, so this order is explored too.
- Token closes are still counted at `Settle` (`cl[e] + 1`; in the code `work.closes`, now added
  before the owed test rather than after it, in the same lock section) and closed after the drain;
  `DrainEnd` still waits for `rl[p] = {}`, as the step still drains before it closes, dispatches
  spawns or drops generations.
- Nothing is made atomic that was not: other processes' steps can still fall between any two child
  releases, as each takes and drops its own lock.

No action, variable or constant changes and `docs/tla` is untouched, so every model keeps its count
by construction; `tlc.py` was not rerun.

### C4 not tried

The second attempt the brief allowed, C4 (no framing below a node whose downstream has no
diamond; entries opened by releases that carry a change), was not tried:

- **It is not sound as written.** Framing is also what lets a node created mid-propagation open
  entries in the epochs its parents still owe (§11.4 step 7, Case N). Under an unframed region a
  parent that the epoch has not reached yet owes nothing, so a new node joining two such parents
  could run its first run between one parent's change and the other's. A sound C4 needs that
  rule rewritten, new `Scheduling.tla` actions behind a constant with the old models keeping their
  counts, and a loom model of a join linked under an unframed region: the code review's "large".
- **Its gain is already bounded.** H3's `unordered` build, which drops framing everywhere, took
  `avoidable` to 15 698 instructions per write (−90%); C4 on a region without joins can do no
  better. H3 placed the choice between C4 and H11 after the local hypotheses, and this result
  (below) is the evidence for making it.

## Results

All on `claude-cloud` (2 CPUs, shared with four other agents under one CPU lock), the system
allocator, the frozen harness of `BASE`. The attempt kept is attempt 4, `d6eb10b`.

### Gate

- **`check.py full` passed on attempt 4.** The run was the earlier session's, just before it
  committed `d6eb10b`: its logs in `target/check/` date from 22:02–22:08, after the last change to
  `propagate.rs` (17:39), and nothing else in `crates/` differed from the commit. Every step passed:
  fmt, clippy, clippy-scaling, clippy-loom, clippy-locks, doc, test (18 suites, among them
  the two new tests in `edge/propagation.rs`), loom with the fast path (54 passed) and without it
  (54 passed), tools, mypy, spec-refs (269 citations of 46 sections, none unknown).
- **TLA+:** not rerun, as argued under *Design, revised after measuring*: `docs/tla` is untouched and
  the loop's orders are among those `ReleaseStep` already explores.

### Instructions

Per write, callgrind, 1 CPU, `(110 − 10 iterations) / 100`, every thread. Two runs:

- [`instructions/claude-cloud.json`](instructions/claude-cloud.json): `instructions.py`, `BASE`
  against attempt 4 (`instructions-settle-loop`).
- [`instructions/claude-cloud-parent.json`](instructions/claude-cloud-parent.json): the same
  `per_iteration`, imported, on the parent's binary (`/home/claude/research-bin/empty-bookkeeping`),
  attempt 4 and attempt 1 (`9825c5b`, rebuilt as `instructions-settle-loop-attempt-1`), case by
  case in one run, so the three columns were counted beside each other.

| case | BASE | parent (H4) | attempt 1 | attempt 4 | attempt 4, first run | attempt 1 vs parent | attempt 4 vs parent | attempt 4 vs BASE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 802 688 | 612 053 | 627 604 | 612 703 | 612 804 | +2.5% | +0.1% | −23.7% |
| broad | 9 556 122 | 7 620 205 | 7 724 190 | 7 572 501 | 7 604 281 | +1.4% | −0.6% | −20.4% |
| diamonds | 258 748 | 201 174 | 205 503 | 201 067 | 201 077 | +2.2% | −0.1% | −22.3% |
| tree | 73 348 | 58 370 | 59 616 | 56 948 | 58 858 | +2.1% | −2.4% | −19.8% |
| avoidable | 161 884 | 152 363 | 143 611 | **138 783** | 138 808 | −5.7% | **−8.9%** | −14.3% |
| create | 50 412 816 | 48 314 976 | 48 386 202 | 48 286 970 | 48 277 431 | +0.1% | −0.1% | −4.2% |

*BASE* and *attempt 4, first run* are from `claude-cloud.json`; the other columns from
`claude-cloud-parent.json`. "vs BASE" uses the first run, "vs parent" the second. Attempts 2 and 3
were never committed; their counts are only those in the table under *Design, revised after
measuring* (`avoidable` −6.0% and −8.6% against the parent).

- **`avoidable` falls by 13 580 per write against the parent, 136 per settled node** (100 nodes
  below the reader settle unchanged): from 1 509 to 1 374 per touched node. The two runs of
  attempt 4 agree within 25 instructions, and attempt 4's own count in the earlier session was
  138 794. Against `BASE` the two experiments together give −14.3%.
- **The hypothesis is disproved by its own rule:** 138 783 is far above the 105 000 threshold (a fall
  of 8.9% against at least 31%). It also falls short of the pre-registration's own, more modest
  estimate, 126 000–129 000: the loop removed 136 per settled node, not 230–260. The gathered release is
  still moved, as a `Settled` and then with its child, through `settle`, `decide` and the loop,
  which attempt 1's profile put at about 70 per node. Settling now costs about 750 per node (the
  profile's 890 less 136): the child's lock section, its entry, its subscriber list and `decide`,
  the protocol's own steps. Framing, about 520 per node on the writing thread, is untouched.
- **Nothing else moves outside noise.** `deep`, `diamonds` and `create` change by 0.1% or less;
  `deep`'s +650 per write is about 7 per release, the one write and two tests the first level now
  adds. `broad` (−0.6%) carries callgrind's spawn artefact (profile §6), and `tree` moves by about
  1 900 between two runs of one binary (attempt 4: 58 858 and 56 948), so its −2.4% here and +2.3%
  in the earlier session are both noise.
- **Attempt 1, the pre-registered queue,** saved less on `avoidable` (−5.7%) and cost every release
  about 155 instructions elsewhere (`deep` +2.5%, `diamonds` +2.2%, `tree` +2.1%, `broad` +1.4%):
  its scaffolding was paid by every release, settled or not.

### Time

`ab_time.py`, attempt 4's release build (`target/research/bin/instructions-settle-loop`) against
each other binary, interleaved, the system allocator. Median of the repeats' medians in µs per
iteration, with the fastest and slowest sample over every repeat. (The runs record the commit as
`d6eb10ba6ce9-dirty`: the README was being edited; `crates/` was the commit's.)

Against the parent, from [`claude-cloud/ab.json`](claude-cloud/ab.json), 5 repeats:

| case | CPUs | parent | branch | ratio | parent range | branch range |
|---|---:|---:|---:|---:|---|---|
| avoidable | 1 | 21.7 | **19.1** | **0.88** | 21.4–24.7 | 19.0–28.0 |
| avoidable | 2 | 75.9 | 76.5 | 1.01 | 22.8–107.1 | 39.1–132.3 |
| deep | 1 | 79.2 | 79.4 | 1.00 | 78.4–101.0 | 78.7–111.3 |
| deep | 2 | 157.0 | 176.4 | 1.12 | 114.6–336.3 | 81.3–282.4 |
| broad | 1 | 814.5 | 822.7 | 1.01 | 792.1–1 395.6 | 793.0–1 408.5 |
| broad | 2 | 1 148.0 | 1 131.5 | 0.99 | 809.3–1 333.5 | 955.2–1 344.5 |
| diamonds | 1 | 26.6 | 26.6 | 1.00 | 26.4–36.3 | 26.4–33.2 |
| diamonds | 2 | 113.3 | 107.7 | 0.95 | 33.5–150.2 | 99.2–121.0 |
| tree | 1 | 9.1 | 9.0 | 0.99 | 8.9–16.2 | 8.9–11.5 |
| tree | 2 | 53.9 | 56.1 | 1.04 | 46.2–63.5 | 10.9–71.8 |

Against `BASE`, from [`claude-cloud/ab-base.json`](claude-cloud/ab-base.json), 3 repeats:

| case | CPUs | BASE | branch | ratio | BASE range | branch range |
|---|---:|---:|---:|---:|---|---|
| avoidable | 1 | 22.7 | 19.2 | 0.85 | 22.4–24.2 | 19.0–20.2 |
| avoidable | 2 | 99.1 | 94.2 | 0.95 | 24.9–120.2 | 91.4–115.4 |
| deep | 1 | 95.0 | 79.4 | 0.84 | 94.5–147.0 | 78.7–94.6 |
| deep | 2 | 203.2 | 175.3 | 0.86 | 188.9–424.1 | 173.3–206.3 |
| broad | 1 | 1 016.1 | 854.7 | 0.84 | 995.6–1 779.4 | 819.4–1 748.3 |
| broad | 2 | 1 446.0 | 1 218.3 | 0.84 | 1 384.9–1 802.1 | 1 138.6–1 316.8 |
| diamonds | 1 | 32.4 | 26.7 | 0.83 | 31.5–41.5 | 26.5–34.6 |
| diamonds | 2 | 122.4 | 114.0 | 0.93 | 112.2–163.2 | 90.9–139.0 |
| tree | 1 | 10.4 | 9.0 | 0.87 | 10.3–12.0 | 8.9–9.3 |
| tree | 2 | 61.3 | 58.6 | 0.96 | 58.4–100.7 | 10.9–67.0 |

- **`avoidable` at 1 CPU is 12% faster than the parent**, 2.55 µs per write, 25 ns per settled
  node. By the protocol's rule it is within noise, but only through one slow sample: the branch's
  median (19.1) is below the parent's fastest sample (21.4), and its own fastest-to-median spread
  is 0.13 µs. Against `BASE` (with H4) the ranges do not overlap (22.4–24.2 against 19.0–20.2), and
  the instruction counts move the same way: a difference by the rule.
- **Time fell by more than instructions did** (−12% against −8.9%): 0.19 ns per instruction removed,
  against 0.14 ns per instruction on average in the branch's `avoidable`, and 0.085 for H4's. What
  the loop removed is dearer than average work: per settled node two reference-count changes on the
  node and two on the epoch (locked instructions), and a release record's trip through a vector.
- **Nothing else moves at 1 CPU:** `deep`, `broad`, `diamonds` and `tree` are within 1% of the
  parent, as their instruction counts are.
- **At 2 CPUs nothing can be read:** `avoidable` 1.01, `deep` 1.12, `diamonds` 0.95, with ranges
  from 2 to 4 times wide. `avoidable`'s write at 2 CPUs (76 µs) is dominated by the hand-offs
  between threads, not by settling.

## Conclusion

**Verdict: adopt**, as a small local gain; **H8 as stated is disproved.**

- **The hypothesis fails by its own rule.** `avoidable` fell to 138 783 instructions per write, −8.9%
  against the parent, where at most 105 000 (−31%) was required; −14.3% against `BASE` with H4. The
  pre-registration had already argued from H4's profile that the loop could remove only 230–260 of
  a settled node's ~890 instructions (−15% to −17%); it removed 136. A settled node's cost is its
  protocol steps (lock section, entry, subscriber list, `decide`) and its framing, which a loop
  cannot remove.
- **The change is still worth adopting.** It is local (`protocol/propagate.rs`, a `Settled` type in
  `protocol/work.rs`, `Tokens::push_ref`), keeps every spec promise and every TLA+ action, passed
  `check.py full`, costs no case anything measurable (`deep` +7 instructions per release, under
  0.1%), and makes `avoidable` 12% faster at 1 CPU against the parent, the branch's median below
  the parent's fastest sample. Every write cut short by `equals` gains about 136 instructions and
  25 ns per node it settles.
- **Its gain is bounded and would be subsumed by structural work.** `floor`'s `unordered` build
  took `avoidable` to 15 698 per write: about 123 000 of the remaining 138 783 is ordering, framing
  and per-node settling, which only C4 or H11 can remove. If H11 is adopted later, the settle loop
  has nothing left to walk; until then it is the cheap part of that gain.

For adoption into `nightly`, as part of the one pull request:

- **Merge with H6** (`fewer-atomics`, active on the same parent): attempt 4 already removes the
  `from` and `epoch` clones of a settled node's release, sites H6 may also touch; whichever lands
  second must rebase onto the other's `settle` and `Release`.
- **The inlining attributes carry the result.** `#[inline(always)]` on `release_child` and
  `#[inline(never)]` on `settle_below` are what keep a release that settles nothing at the parent's
  cost (attempts 2 and 3, whose loop state every release paid, cost `deep` 0.6–0.9%). A reviewer
  should keep them, or measure `deep` again if they go.
- **Release order changes, and the spec does not mind:** a settled child's cascade now runs depth
  first, at the point its parent's release settles it, including inside `deliver_into` before the
  batch's creations are evaluated. No section orders the releases one thread gathered; spawns are
  still sorted by id (§7.5). No spec or CHANGELOG change is needed.
- cargo-mutants will likely find the `next.is_none()` guards equivalent when made `false` (every
  settled child then takes the `Release` path, slower but the same); they need exclusions.

C4 was not tried, for the reasons under *C4 not tried*: it is not sound without a rewrite of Case N
and new TLA+ actions, and `floor` already bounds what it can reach.

Surprises:

- **The pre-registered queue made things worse everywhere else.** Attempt 1's `Cascade`, with one
  element inline and a `Drop` that requeued, cost every release about 155–170 instructions (`deep`
  +2.5%) to save a net 88 per settled node: in a system where most releases settle nothing, the loop's
  state must cost nothing until a child settles, which took three revisions to reach.
- **Moving the gathered release was a large part of its cost.** A `Settled` is about 100 bytes;
  handing it back through `settle` and `decide` and on through the loop cost about 70 instructions
  per node in copies in attempt 1's profile, a third of what removing the `Release` record saved.
- **Time fell by more than instructions**, unlike H4: the instructions removed included four
  locked reference-count changes per settled node.
- **`tree`'s count moves by about 1 900 between two runs of one binary** under callgrind (glibc's
  allocator paths), so a single count of `tree` cannot show a change under 3%.
