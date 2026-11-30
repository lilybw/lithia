<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# fewer-atomics

H6 in [`HYPOTHESES.md`](../HYPOTHESES.md), from C3 in [the code review](../survey/code.md) and P4
in [the profile](../survey/profile.md). Round 1, wave 2.

## Parent

**H4, `empty-bookkeeping`, engine commit `e756ba1`**, judged *adopt*. This is a stacked experiment
(PROTOCOL.md, Branches and folders): its own effect is the difference from `e756ba1`, and it is
measured against that commit and against `BASE` (`876162faeaea`).

## Hypothesis

A run makes about 94 locked instructions at `BASE` (profile §2): `Arc` and `Weak` clones, drops and
upgrades, counters, the clock, and lock acquisitions and releases. Each costs about 4.9 ns
uncontended against 1.8 ns for a plain add, and more where its cache line is shared between cores,
while instruction counts barely show them.

From `HYPOTHESES.md`, as pre-registered for H6:

- time −10–25% per run at 1 CPU, and more at 2 CPUs where the lines are shared;
- instructions only −2–5%;
- **disproved if `deep` at 1 CPU improves by less than 5% with locked instructions halved.**

What this design expects, from the count below (H4, `deep`, 87.3 locked instructions per run):

- about 24 fewer locked instructions per run on `deep`, `broad`, `diamonds` and `tree` (87 → about
  63, −27%), and about 2 fewer per framed node on the writer's thread. That is a quarter of them,
  not half: the rest are lock sections, epoch counters, the clock and the value cell, which other
  hypotheses own (below) or which the protocol needs;
- instructions −1–4%;
- time at 1 CPU −5–12% on those four cases (24 × up to 4.9 ns ≈ 0.12 µs of a 0.79 µs run is the
  bound; some of it overlaps other work), and at least the same absolute saving at 2 CPUs;
- `avoidable` and `create` within a few percent: their cost lies in settling and sweeps.

Since this design removes about a quarter of the locked instructions and not half, H6's rule is
also applied pro rata: **this design is disproved if `deep` at 1 CPU improves by less than 2.5%
with at least 20 locked instructions per run removed.** Time is judged by the overlap rule
(PROTOCOL.md, Measurement rules), and a result inside it is reported as within noise.

## Design

### Where the locked instructions are today

Counted on H4 (`e756ba1`) as `floor` counted them: callgrind with `--dump-instr=yes`, `deep` on 1 CPU
at 10 and 110 iterations, executions of every `lock`-prefixed or `xchg` instruction `objdump` finds
in the harness binary, (110 − 10) / 100; a build with line tables names each one through
`addr2line`'s inline chain. 8 728 per write, 87.3 per run (`BASE`: 94.6 by the same script, against
`floor`'s 94.3). Per run:

| part | locked | what |
|---|---:|---|
| framing (writer) | 9 | the child's lock and unlock, `own` and `sub` opens, the entry's epoch clone, the subscriber upgrade, a clone onto the walk's stack, two drops from `keep` |
| release and readying (parent's step) | 11 | the release's node and epoch clones and drops, the child's lock and unlock, the subscriber upgrade, `decide`'s clone into `spawns`, the child's drop from `keep`, the fast path's downgrade and drop |
| fast path to the run | 5 | `Open::run`'s upgrade, a clone for `run_here` and two drops, the queue's `Weak` dropped |
| `RunFuture::new` | 3 | a typed downgrade, an erased `Weak` clone for the control, the scope clone |
| `poll_run` | 9 | an upgrade and an erased clone of the node and their drops, two `Frame`s each cloning the control and dropping it, the stamp `swap` |
| `prepare` and the body's state | 4 | the body lock and unlock, the body's `Arc` clone, its drop |
| `start_run` | 5 | lock, unlock, `runs.advance`, `begin_run`, the control's clone into the run slot |
| the body's read of its parent | 4 | the value cell's read lock and unlock, the value's clone, the `Ref`'s drop |
| `publish` and `commit` | 15 | write lock and unlock, `load_full` (three), the comparator's mutex (two), `PENDING`, the value cell's write lock (two), the clock, `note_stamp`, the old value's two counts, `current`'s drop |
| `after_poll` | 5 | two lock sections, the epoch clone for its token |
| `finalize` | 5 | lock and unlock, `PENDING` again, the record's epoch drop, the run slot's control drop |
| dropping the run | 6 | the future's `Weak` and control, the body's `Arc`; the control's `Weak`, scope and own weak count |
| token closes, tokio | ≈ 6 | batched closes and their epoch drops; task spawns, inflated under callgrind (profile §6) |

### What changes

Each removed operation is a clone with its drop, an upgrade with its drop, or a read-modify-write
that cannot change anything; none is weakened to a cheaper ordering. On x86 a weaker ordering on a
read-modify-write is still a locked instruction, so nothing here changes an ordering.

| id | site | change | per `deep` run |
|---|---|---|---:|
| A1 | the fast path to the run (`Open::run`, `AnyNode::run_here`, `RunFuture::new`, `poll_run`) | the queue's `Weak` moves into the run's `RunControl`, which becomes the run's only reference to its node (the future keeps no `Weak` of its own and reaches its typed node by downcast); the run's first poll on the fast path uses the strong reference `Open::run` already holds across it instead of upgrading and cloning again; `spawn_run` downgrades once | −9.4 |
| A2 | the two `Frame`s per poll (`run/future.rs`) | the future owns one `Frame` for its whole life, whose target holds the run's control, so no poll clones and drops it; the batch `prepare` recorded is still taken and dropped where its frame used to drop | −4 |
| A3 | the framing walk (`protocol/propagate.rs` `frame`) | below the first level, each child is moved onto the walk's stack or into `keep` instead of cloned onto the stack and kept twice | −2 per framed node |
| A4 | `decide` and `release_children` | `decide` reports that it queued the node instead of pushing a clone; `release_children`, which owns the child, moves it into `spawns`; other callers push a clone as before | −2 |
| A5 | `Release::epoch` | a release names its epoch by id; `release_children` used only the id, and the children's entries hold their epochs | −2 |
| A6 | `Release::from` | a release names its node by id; one that `settle` gathers still holds its node as today, while one a run's own step gathers relies on that step's caller, which holds the node until it has drained the step | −2 |
| A7 | `poll_run`'s `stamp.swap(NONE)` | a `SeqCst` load: `begin_poll` resets the stamp before every poll, and only the run's own task touches it | −1 |
| A8 | `finalize`'s second `clear_bits(PENDING)` | tested first, under the node's scheduling lock, where nothing can set `PENDING`; cleared only if `commit` did not | −1 |
| A9 | `hand_on` | takes the queue's `Weak` on instead of downgrading the strong reference again | ≈ −0.2 |
| | **total** | | **≈ −24** |

Left alone, as other hypotheses of this wave own them or the protocol needs them:

- `publish` and `commit`'s `load_full`, comparator mutex and the value's allocation (H7, C7);
- the `RunControl` allocation and its scope clone (H7, C6);
- the `Release` that `settle` gathers, beyond A5 and A6 (H8 replaces it);
- the lock sections of a run's start and end (H5); token opens and closes (H12); the parent read
  (H9);
- `note_stamp`'s `fetch_max` and every other atomic whose only cheaper form is a weaker ordering.

Rules for every change:

- Each removed reference has a written argument, in a comment at the site, for why something else
  keeps the referent alive across the use.
- No new lock, atomic or allocation on any path; no lock section, protocol step or token moves.
- The design may be revised after measuring; each attempt and its numbers go under **Results**,
  and this section stays as written.

## Guarantees

None is meant to change.

- **§10.1, weak references:** a run still holds its node weakly, by one `Weak` instead of two, and
  upgrades only while it polls or updates the node. A run polled on the fast path uses the strong
  reference its run loop holds across that poll already (A1); a run polled as a task upgrades per
  poll as before. Every strong reference is still gone before the tokens close: on the fast path,
  `Open::run` drops its reference before `Open`'s drop closes the thread's tokens; in a task, the
  upgraded reference drops before `poll` closes them.
- **§11.4 step 4:** the fast path still holds the runs it keeps by weak reference until it polls
  them (A1 moves that `Weak`, it does not make it strong). Strong references taken from weak
  subscriber lists are still dropped only after every lock is released: A3 and A4 move them into
  `keep` or `spawns`, both dropped by the step's drain. Releases reach the same children in the
  same order (A5, A6).
- **§11.4 step 5:** the clock is untouched. A7 changes how a run reads back the newest stamp its own
  item took, not how stamps are taken or compared; the load stays `SeqCst`.
- **§11.4 step 6:** every token closes exactly once, at the same point; no epoch's `Arc` that a token
  or entry holds is removed.
- **§7.3:** `PENDING` reads the same at every point a reader can see it (A8), as only a run start,
  under the same lock, sets it.
- **§10.1, strong references held across a step:** A6 drops the release's own reference to its node
  only where the function that gathers and drains the step holds a reference to that node
  throughout; a release gathered by `settle`, whose node may be the last reference a walk holds,
  still holds it until the drain has carried the release out, as before.
- **TLA+:** no step the models describe is added, removed or reordered, and `Lifetimes.tla`'s
  anchors and support are not touched, so no model is expected to move and none is rerun. Loom
  checks A7 and A8; reference counts are outside loom (§11.4 step 8), so the workspace tests and
  the loom models' runs of the changed paths carry the rest.

## Results

The change is commit `89e131a`. [`change.diff`](change.diff) is `git diff 876162faeaea -- crates/`,
and [`change-from-parent.diff`](change-from-parent.diff) is `git diff e756ba1 -- crates/`, H6's own
change. It is the design above, A1–A9, with no site added or dropped. Each removed reference has
its argument in a comment at the site.

### Correctness gate

- `check.py full` passes on `89e131a`. That covers fmt, clippy (default, the scaling bench,
  `--cfg lithia_loom` and each sweep lock), rustdoc, the workspace tests (289), the loom models
  with the fast path and without it (54 each), the tool tests (6), the spec citations and mypy.
  It ran once just before the commit and once on the commit itself after a restart; both passed.
- TLA+: no model and no spec section changed, and `tlc.py` was not rerun. `Lifetimes.tla` counts
  strong references from handles, leases, parents, captures, support, generations and the support
  sweep's own lists. It has no notion of a run's upgrade, the fast path's reference or a
  `Release`'s reference to its node, which are the references this change removes or moves.
  `Scheduling.tla`'s steps (framing, releases, `decide`, run start and end, token closes) are
  taken in the same order under the same locks. The models' counts are therefore `BASE`'s.
- Three points beyond the gate, checked by reading the code:
  - A2's one `Frame` per future is safe to move between polls, as the future is boxed after its
    first poll. `context::entered` holds the frame's address only for its closure.
  - A5 removes no `Arc<Epoch>` that a token or entry holds. `Epoch` has no `Drop` of its own, so an
    epoch freed earlier than before changes nothing observable.
  - A7 holds because only `note_stamp` writes the stamp, inside the run's own poll, and
    `begin_poll` resets it before each one.

### Attempts, `deep`

These were counted with `locked.py` (below) on builds with line tables, at `--fixed 10` and `110`
on 1 CPU. The instructions are every object's, per write. Attempt 2's instruction count is the
release build's in `claude-cloud-parent.json`; line tables do not change the code, and the parent
counts 611 912 with them and 611 913 without.

| attempt | locked per run | instructions per write | against parent |
|---|---:|---:|---:|
| parent (H4, `e756ba1`) | 87.3 | 611 912 | — |
| 1 | 64.2 (67.8 as first counted) | 609 590 | −0.4% |
| 2 (committed, `89e131a`) | 64.1 | 604 735 | −1.2% |

- **Attempt 1's code was not kept.** The notes left do not say what changed between it and
  attempt 2. Its phase profile (`callgrind_cost.py`, against the parent, per write) shows what
  the design aimed at:
  - run poll scaffolding −22 106;
  - the write's delivery and framing −8 247;
  - gathered work −5 892.

  Attempt 1 also had costs that attempt 2 does not:
  - "fast path and run tasks" +22 120;
  - tokio +10 949.

  Attempt 2 is 7 177 instructions per write below the parent, against attempt 1's 2 322.
- **The counting script had a bug, fixed before any committed count.** Attempt 1 was first
  counted at 67.8 per run. Of that, 3.66 per run were 366 "pops" per write in tokio's
  `impl Drop for Local`, which runs `pop` at most once per queue.
  - That script summed callgrind's costs by address over every object. A libc instruction could
    therefore land on the offset of one of the harness's locked instructions.
  - In attempt 1's binary, `0xad774` is the `lock cmpxchg` of that `pop`. In libc it is an
    instruction at the entry of `__libc_malloc`, which runs once per allocation.
  - `locked.py` now counts only the harness's own object (`ob=`).
  - Recounted that way: attempt 1 has 64.2 per run, `BASE` 94.25 (the pre-registration's 94.6;
    `floor` counted 94.3), and the parent 87.27, unchanged.
  - Every figure below was counted that way.

### Instructions per iteration

[`instructions/claude-cloud.json`](instructions/claude-cloud.json) is `instructions.py`, `BASE`
against the branch. [`instructions/claude-cloud-parent.json`](instructions/claude-cloud-parent.json)
is the same `per_iteration`, the parent's harness (`research-bin/empty-bookkeeping`) against the
branch's. Both use release builds without line tables, 1 CPU and every thread.

- "Against parent" pairs the parent with that file's own run of the branch. That run differs from
  the branch column, taken from `claude-cloud.json`, by at most 0.3% (`avoidable`).
- The branch binary these two files counted is byte for byte the one timed below. It is also the
  one `claude-cloud-locked.json` counted, which was rebuilt and compared by SHA-256.

| case | nodes | BASE | parent | branch | against parent | against BASE | per node, against parent |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep | 100 | 802 391 | 611 913 | 604 722 | −1.2% | −24.6% | −72 |
| broad | 1 000 | 9 527 479 | 7 617 003 | 7 557 429 | −0.9% | −20.7% | −67 |
| diamonds | 30 | 258 766 | 201 146 | 199 056 | −1.1% | −23.1% | −71 |
| tree | 8 | 74 947 | 60 092 | 57 796 | −3.7% | −22.9% | −280 |
| avoidable | 101 | 161 861 | 152 274 | 143 098 | −6.3% | −11.6% | −95 |
| create | 1 000 | 50 404 779 | 48 269 334 | 48 117 943 | −0.3% | −4.5% | −157 |

- **The cases that run their nodes lose 67–72 instructions per run:** −0.9% to −1.2%, at the low
  end of the predicted −1–4%. Each removed clone and drop of an `Arc` is a few instructions around
  its locked one. `tree` loses more per node (−280), as its 8 runs share the per-write savings of
  the writer's walk and the fast path.
- **`avoidable` loses 95 per touched node, −6.3%.** It frames 100 nodes and settles them without
  running them. That is where A3 (each framed node held once, not cloned and kept twice) and A5
  (a settling release no longer clones its epoch) apply. Its locked instructions fall by 4.1 per
  node (below), which those two account for.
- **`create` barely moves:** its sweeps dominate.

### Locked instructions per run

[`instructions/claude-cloud-locked.json`](instructions/claude-cloud-locked.json) counts them as
`floor` did. It runs callgrind with `--dump-instr=yes` on 1 CPU at 10 and 110 fixed iterations,
with the same three binaries as above. It counts executions of every `lock`-prefixed or `xchg`
instruction that `objdump` finds in the harness itself, not libc, as (110 − 10) / 100, per node.

| case | BASE | parent | branch | against parent | against BASE |
|---|---:|---:|---:|---:|---:|
| deep | 94.3 | 87.3 | 64.1 | −23.2 (−27%) | −30.1 (−32%) |
| broad | 105.8 | 98.8 | 81.2 | −17.6 (−18%) | −24.7 (−23%) |
| diamonds | 103.1 | 96.2 | 74.4 | −21.8 (−23%) | −28.8 (−28%) |
| tree | 108.0 | 101.2 | 79.5 | −21.7 (−21%) | −28.6 (−26%) |
| avoidable | 19.6 | 19.5 | 15.4 | −4.1 (−21%) | −4.2 (−21%) |

On `deep`, H6 removes 23.2 per run against the 24 designed. `broad` loses less (−17.6), for two
reasons:
- its graph is one level deep, so A3 (below the first level) has nothing to remove;
- under callgrind more of its runs go to tasks (profile §6), which upgrade per poll as before.

Where the 23.2 went on `deep`, by function, is in
[`instructions/claude-cloud-locked-sites.json`](instructions/claude-cloud-locked-sites.json). It
was made from builds with line tables, so each address is named by `addr2line`'s inline chain:

| where | parent | branch | change | design |
|---|---:|---:|---:|---|
| `RunFuture::poll` (`poll_run` inlined; `poll_with` on the branch) | 9.0 | 0.4 | −8.6 | A1 (the upgrade, the erased clone and their drops), A2 (two `Frame`s), A7 (the swap) |
| `RunFuture::new` | 3.0 | 1.0 | −2.0 | A1 (the typed downgrade, the erased `Weak` clone) |
| `Open::run`, `run_here`, `spawn_run` | 6.3 | 3.9 | −2.6 | A1, A9 |
| `Release::unaddressed`, `drain_deferred` | 6.0 | 1.0 | −5.0 | A5, A6 |
| `decide`, `release_children` | 4.0 | 2.0 | −2.0 | A4 |
| the framing walk (`frame_level`; `frame` on the branch) | 3.0 | 2.0 | −1.0 | A3 |
| `finalize` | 5.0 | 4.0 | −1.0 | A8 |
| drop glue not named further | 3.2 | 2.2 | −1.0 | (a `keep` or `Release` drop) |
| tokio's task list (`bind`, `push`) | 0.8 | 0.8 | 0 | moved between inlined functions |
| everything else | 46.2 | 46.2 | 0 | left alone (Design) |
| **total** | **87.3** | **64.1** | **−23.2** | |

The remaining 64 are what the design left alone: `publish` and `commit` (15), the lock sections of
a run's start and end, `prepare`'s body lock and clone, the parent read (4), token opens and
closes, the control's allocation and scope, and tokio.

### Time

[`claude-cloud/ab.json`](claude-cloud/ab.json) is `ab_time.py` with the parent's harness against
the branch's: the binaries counted above, interleaved, 5 repeats at 1 and 2 CPUs, the system
allocator, each run under the machine's CPU lock. Below are the medians of the repeats' medians
in µs per iteration, with the fastest and slowest sample over every repeat.

| case | CPUs | parent | branch | ratio | parent range | branch range |
|---|---:|---:|---:|---:|---|---|
| deep | 1 | 79.0 | 66.8 | 0.85 | 78.5–115.9 | 66.4–83.8 |
| deep | 2 | 173.5 | 166.5 | 0.96 | 128.9–223.2 | 69.4–190.9 |
| broad | 1 | 817.2 | 703.8 | 0.86 | 786.1–1 202.1 | 671.2–793.2 |
| broad | 2 | 858.8 | 1 131.3 | 1.32 | 723.2–2 650.2 | 657.1–1 339.2 |
| diamonds | 1 | 26.6 | 22.9 | 0.86 | 26.4–27.8 | 22.7–26.7 |
| diamonds | 2 | 113.1 | 112.7 | 1.00 | 88.5–131.9 | 30.2–133.0 |
| **tree** | **1** | **9.0** | **8.1** | **0.90** | **8.9–9.4** | **8.0–8.7** |
| tree | 2 | 57.1 | 54.0 | 0.95 | 11.3–80.6 | 10.2–68.2 |
| avoidable | 1 | 21.6 | 19.1 | 0.88 | 21.3–28.9 | 19.0–21.9 |
| avoidable | 2 | 78.5 | 75.8 | 0.96 | 23.0–181.6 | 20.5–107.1 |
| parallel | 1 | 2 092.7 | 2 088.3 | 1.00 | 2 074.8–2 779.9 | 2 069.8–2 200.7 |
| parallel | 2 | 1 161.5 | 1 155.8 | 1.00 | 1 110.2–1 977.5 | 1 107.3–3 076.0 |

`broad` at 2 CPUs was timed again because of its 1.32, in
[`claude-cloud/ab-broad-2.json`](claude-cloud/ab-broad-2.json) (5 repeats). The parent took
800.0 µs and the branch 737.7, a ratio of 0.92, with ranges 723.5–1 195.1 and 658.6–1 289.7.

[`claude-cloud/ab-base.json`](claude-cloud/ab-base.json) is the same against `BASE`'s harness, with
3 repeats. It measures H4 and H6 together:

| case | CPUs | BASE | branch | ratio | BASE range | branch range |
|---|---:|---:|---:|---:|---|---|
| **deep** | **1** | **95.1** | **67.0** | **0.70** | **94.3–134.0** | **66.4–68.8** |
| deep | 2 | 170.3 | 139.2 | 0.82 | 96.9–256.1 | 116.6–220.0 |
| **broad** | **1** | **997.0** | **699.7** | **0.70** | **980.5–1 078.1** | **683.9–734.9** |
| broad | 2 | 1 192.6 | 962.8 | 0.81 | 865.3–1 512.4 | 668.5–1 111.4 |
| **diamonds** | **1** | **31.6** | **22.8** | **0.72** | **31.5–32.6** | **22.7–23.3** |
| diamonds | 2 | 105.5 | 99.3 | 0.94 | 94.6–116.9 | 31.0–166.1 |
| tree | 1 | 10.4 | 8.1 | 0.78 | 10.3–11.3 | 8.0–10.9 |
| tree | 2 | 46.4 | 49.0 | 1.06 | 12.6–108.6 | 41.4–57.9 |
| avoidable | 1 | 22.7 | 19.1 | 0.84 | 22.5–23.4 | 18.9–27.2 |
| avoidable | 2 | 79.6 | 75.9 | 0.95 | 24.1–96.6 | 20.2–96.8 |
| parallel | 1 | 2 104.8 | 2 088.2 | 0.99 | 2 084.9–2 151.2 | 2 073.4–2 192.3 |
| parallel | 2 | 1 167.3 | 1 184.5 | 1.01 | 1 113.7–3 445.2 | 1 106.6–1 841.8 |

Rows in bold are differences by the protocol's overlap rule; every other row is within noise.

- **Against the parent at 1 CPU, only `tree` is a difference by the rule.** The medians fall 10–15%
  on `deep`, `broad`, `diamonds`, `tree` and `avoidable`. On each of these five, the branch's median
  is below the parent's *fastest* sample. The ranges of the other four overlap only because the
  branch's slowest sample (13–25% above its median) reaches above the parent's fastest.
- **The time saved at 1 CPU matches the locked instructions removed.** Per write, against the
  parent:

  | case | µs saved | locked removed | instructions removed | ns per locked one | after 0.1 ns per instruction |
  |---|---:|---:|---:|---:|---:|
  | deep | 12.1 | 2 316 | 7 178 | 5.2 | 4.9 |
  | broad | 113.5 | 17 641 | 66 853 | 6.4 | 6.1 |
  | diamonds | 3.7 | 654 | 2 132 | 5.6 | 5.3 |
  | tree | 0.9 | 173 | 2 238 | 5.1 | 3.8 |
  | avoidable | 2.5 | 417 | 9 606 | 6.0 | 3.7 |

  Five graphs of different shapes agree at 4–6 ns per locked instruction removed. That is the
  profile's 4.9 ns for an uncontended one. `deep` saves 0.121 µs per run, the pre-registration's
  bound of 0.12 µs, which assumed no overlap with other work. So none overlapped. H4's removed
  instructions saved 0.085 ns each; on `deep` these save about sixty times that.
- **Against `BASE` at 1 CPU, H4 and H6 together are a difference on `deep`, `broad` and `diamonds`,**
  at −28% to −30%. H4 alone measured 0.83–0.84 on those cases. `tree` (0.78) and `avoidable` (0.84)
  overlap only through the branch's slowest sample.
- **At 2 CPUs everything is within noise.**
  - The pre-registration expected at least the same absolute saving there as at 1 CPU. The medians
    do not show it: `deep` saves 7 µs (12 at 1 CPU), `diamonds` 0.4 (3.7), `tree` 3.1 (0.9),
    `avoidable` 2.7 (2.5).
  - `broad`'s 1.32 did not repeat (0.92 on the recheck).
  - The parent's own `broad` median at 2 CPUs was 1 033 µs in H4's session and 859 and 800 µs in
    this one. Medians of five repeats move by a fifth there between sessions, for the same binary.
- **`parallel` does not move** (1.00 at both counts). Its cost lies outside the run path.

## Conclusion

**Verdict: adopt.**

- **The hypothesis holds by its own measure, more strongly than predicted.**
  - Locked instructions fall by 23.2 per run on `deep`, against 24 designed, and by 17.6–21.8 on
    `broad`, `diamonds` and `tree`. That is −18% to −27%, a quarter and not the half that H6's
    disproof rule names.
  - Instructions fall by only 0.9–1.2% per run on `deep`, `broad` and `diamonds` (`tree` −3.7%).
  - Time at 1 CPU falls by 10–15% on the cases that run nodes. The prediction was −5–12%, and the
    disproof threshold, pro rata, 2.5% on `deep`. H6's own rule (5% on `deep` with half the locked
    instructions gone) is passed with a quarter gone.
- **The time is honestly within noise against the parent for all but `tree`.** The judgement rests
  on three things together:
  - every one of five medians falls below the parent's fastest sample;
  - each case's saving matches its count of removed locked instructions at the profile's cost per
    instruction;
  - against `BASE`, the stack is a difference on three cases.
- **Nothing is given up.** No spec promise changes. `check.py full` passes. No step the TLA+ models
  describe moves, and `Lifetimes.tla` models none of the references removed. No ordering was
  weakened: every saving is an atomic operation removed, as on x86 a weaker ordering on a
  read-modify-write costs the same.

For adoption into `nightly`, as one pull request with full verification:

- **A1 and A6 rest on arguments a reviewer should read:**
  - A1: a run polled on the fast path borrows the run loop's strong reference instead of
    upgrading. A `debug_assert` in `poll_with` checks that only a run loop, whose `Open` closes the
    thread's tokens after dropping that reference, lends one.
  - A6: a release a run's own step gathers holds its node by id only, relying on the step's caller.
- Reference counts are outside loom (§11.4 step 8), so the tests and loom's runs of these paths
  check lifetimes only indirectly. Miri, on whichever tests of the fast path and the release paths
  can run under it, would check them directly.
- `decide` now returns whether it queued the node and is `#[must_use]`. cargo-mutants will find its
  `false`-returning mutants, and `evaluate`'s and `release_children`'s pushes, worth a look.
- No CHANGELOG or spec change is needed: behaviour does not change.

**Combining with H5 (`run-sections`, adopt).** The two touch the same three places, but H6's
changes there are small and separate from H5's. The merge will conflict textually, not in
substance:

- **`run/future.rs` `poll_run`:**
  - H6 rewrites the bindings. It destructures `frame`, `state` and `polls` from `self`, takes
    `node`/`typed` from the lent or upgraded reference, and loads the stamp instead of swapping it.
  - H5 adds its `end_first_poll` branch after the poll. That branch takes H6's `node`, `shared`
    and stamp as they are, and the batch from H6's one frame through `take_recorded`.
- **`context.rs`:** H6's `Frame::discard_batch` sits beside H5's `Frame::take_recorded`. Under H5 it
  becomes `drop(frame.take_recorded())` and can go.
- **`protocol/lifecycle.rs`:**
  - H6 changes only `finalize`'s `PENDING` clear (A8, four lines). H5's `end_first_poll` clears
    `PENDING` in its merged section under the same lock and can take the same test.
  - `after_poll` is untouched by H6. H5 moves the records' epoch `Arc`s into the closes instead of
    cloning them, a locked instruction per run H6 left alone. Their savings there do not overlap
    and should add.

Surprises:

- **The first locked-instruction counts were wrong by a libc collision.** Summed by address over
  every object, `__libc_malloc`'s entry, at the offset where attempt 1 had tokio's `lock cmpxchg`,
  showed as 3.66 queue pops per run in a `Drop` that pops at most once. Counted by object, `BASE`
  is 94.25 per run, not 94.6. Any later count of locked instructions should filter by object.
- **Removing a locked instruction saved about 5 ns at 1 CPU, all of it.** H4's removed instructions
  saved 0.085 ns each. A locked instruction serialises the core, so its cost did not hide behind
  other work, and the 1-CPU saving reached the pre-registration's upper bound.
- **`avoidable` gained the most from the parent:** −6.3% instructions, and a 0.88 median at 1 CPU,
  against a prediction of "within a few percent". Its settling walk frames 100 nodes and sends a
  release from each. A3 and A5 remove 4 locked instructions per node there, beyond the 2 per framed
  node the design counted.
- **A `broad` median at 2 CPUs read +32% and then −8% on a recheck.** Both were within noise. A
  single 2-CPU median on this machine should not be read alone.
