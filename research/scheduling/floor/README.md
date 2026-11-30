<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# floor

**Unsound, measurement only.**

H3 in [HYPOTHESES.md](../HYPOTHESES.md), from C9 ([code review](../survey/code.md)) and L4
([literature](../survey/literature.md)). Two builds that drop what lithia's ordering costs, each
behind its own `--cfg`, so the project can tell how much of a write's cost any thread-safe engine
pays and how much is lithia's machinery. Neither can be adopted; the default build is unchanged.

## Hypothesis

Phase 1 measured about 8 000 instructions per run whatever the shape, of which the body is about
10, and about 1 600 per node framed and settled unchanged (profile §1). "Per node" below uses the
profile's counts: deep 100, broad 1 000, diamonds 30, tree 8, and avoidable 101 (one run and 100
nodes settled unchanged). BASE, at 1 CPU (profile §1, §4): deep 8 023 instructions and 1.0 µs per
node, broad 9 493 and 1.04 µs, diamonds 8 638 and 1.14 µs, tree 9 300 and 1.4 µs, avoidable 1 602
and 0.22 µs.

### (a) `sweep` (C9): one topological sweep on the writer's thread

It keeps per node what a thread-safe engine needs: the node's scheduling lock taken once, the body
lock, the parents' value cells, the write lock, the comparator and the value cell's swap, a stamp
from the shared clock, and one allocation for the new value. It drops entries, tokens, releases,
`Work`s, tasks and the fast path.

- **Instructions per node:** deep 600–1 500 (−80–93%); broad 600–1 300; diamonds 800–1 600; tree
  1 000–2 000, where the per-write cost of `set` and `flush` spreads over only 8 nodes; avoidable
  200–400 per touched node, the walk and a skip for each unchanged node (−75–88%).
- **Times:** 0.1–0.25 µs per node at 1 CPU, so deep about 10–25 µs per write against about 100.
  At 2 CPUs the same as at 1 CPU, since nothing leaves the writer's thread: deep about 10–25 µs
  against about 185, avoidable a few µs against about 84.
- **Disproved** if deep stays above 3 000 instructions or 0.5 µs per node: then most of a run's
  cost is in what a thread-safe engine pays anyway, not in lithia's machinery.

### (b) `unordered` (L4): today's protocol without framing or release counting

Runs are still tasks on the fast path, with entries, epoch tokens, `Work`s, supersession and
releases. Only the framing walk and the waiting masks go: a release that carries a change newer
than a child's last run opens the child's entry and decides it at once; any other release is
ignored.

- **Instructions per node:** deep −3–10%, broad −2–8%, tree −5–12%: framing's walk goes (about
  440–990 per framed node, profile §3), but its entry, with two epoch counter changes and an `Arc`
  clone, is now opened by the release. Diamonds −3–10%, or higher than BASE where a join runs
  before its second path and again after it; under callgrind the fast path's slice runs out, so
  this can happen at 1 CPU too. Avoidable −80–92%: nothing below the reader that keeps its value
  is framed or settled, so a write costs one run plus its fixed costs, about 15 000–25 000.
- **Times:** deep, broad and tree within noise or a few percent faster. Avoidable at 1 CPU about
  22.7 → 3–7 µs; at 2 CPUs about 84 → 35–50 µs, since the two hand-offs per write stay.
- **Disproved** if deep falls by more than 20%: framing would then cost more than the profile
  attributes to it.

### Decision rule (from H3)

- **H11** (replace framing with a height-ordered frontier and join counters) is judged on
  `unordered`, which removes exactly the ordering H11 replaces and keeps the rest:
  - deep and avoidable both fall by less than 20% in instructions: H11 is not worth its cost;
  - both fall by more than 50%: H11 comes first;
  - one below 20% and the other above 50%, as predicted: H11's gain is confined to cut-offs below
    a reader that keeps its value. It stays *later*, behind the local hypotheses, and a cheaper
    cut-off (C4, or framing that stops at an unchanged node) is weighed against it.
- **H5–H7** (fewer lock sections, reference counts and allocations per run) are judged on
  `sweep`'s floor, deep at 1 CPU:
  - near 0.2 µs per node (0.3 µs or less): H5–H7 are worth combining, since most of the gap from
    about 1 µs is machinery that is not locks or shared atomics;
  - 0.6 µs or more: the cost is in what a thread-safe engine pays, and structural changes (H1, H2)
    matter more than H5–H7;
  - between: H5–H7 are worth trying one by one, each judged on its own.
- `sweep`'s fall in deep and avoidable is the bound for every change together, ordering and
  machinery alike; it is reported, not used to judge H11.

The verdict is *measurement*.

## Design

Both variants are minimal and set through `RUSTFLAGS`, so the default build and its tests are
untouched:

```
RUSTFLAGS='--cfg lithia_floor="sweep"'
RUSTFLAGS='--cfg lithia_floor="unordered"'
```

The workspace's `unexpected_cfgs` list names `lithia_floor` and its two values (root `Cargo.toml`,
outside `crates/`).

### `sweep`

- **Where:** `deliver_outside_deferred` (`protocol/deliver.rs`) hands an outside batch to
  `protocol/floor.rs` before it opens a root epoch. A batch with anything but writes (creations,
  reflows, reruns, refreshes, defers) goes on through the protocol unchanged, as does one whose
  region holds a node without a synchronous body. The harness's first `flush` delivers its
  creations with the first write, so the protocol runs that one, and the sweep runs every later
  write.
- **Walk:** from the written nodes, through each node's live subscribers (its scheduling lock, as
  `Header::subscribers`), into a map ordered by `NodeId`; a node reached twice is walked once. It
  opens no entry and takes no token.
- **Sweep:** in `NodeId` order, which is topological (spec §7.2), each node runs if one of its
  parents is a written node or changed earlier in the sweep, and is skipped otherwise. A run takes
  the node's scheduling lock once to check it is not a ghost and to set `ran_at`, then calls the
  body without any lock held, under `catch_unwind`, and lands the value through `commit` under the
  write lock, with the comparator. A changed value adds the node to the changed set.
- No epoch, so `flush` finds the scope settled and returns.

### `unordered`

- `frame` (`protocol/propagate.rs`) returns at once, so no delivery or seed walks its region.
- `release_children`:
  - a child with an entry in the epoch (one a seed or a creation opened, or an earlier release in
    the same epoch) takes the release as before, and is decided once nothing it waits on is left
    and it is not yet runnable;
  - a child without one opens an entry, with its epoch token, if the release carries a change
    stamped after the child's last run started, and is decided at once: it runs, or supersedes
    its run in flight (spec §7.3 item 4);
  - any other release is ignored.
- Everything else is today's: entries, tokens and epochs, so `flush` waits as before; runs as
  tasks on the fast path; `after_poll`'s releases, `finalize`, supersession and handover.

## Guarantees

Both are **unsound, measurement only**. The harness checks every case's final value after every
sample; both must still pass those checks for deep, broad, diamonds, tree and avoidable.

### `sweep`

- **Kept:** runs only when a parent changed (§7.2), in `NodeId` order; `equals` (§6.4); the clock
  and stamps (§11.4 step 5); a node's scheduling lock, write lock and value cell; no user code
  under a scheduling lock (§11.4 step 1).
- **Dropped:**
  - §7.1 and §11.4 step 6: no epoch or tokens for a sweep; `flush` returns because the sweep ran
    inline, so the caller's own write is settled, but no other scope's is waited for.
  - §7.2: framing, entries, one obligation per epoch, settling, supersession of a run in flight,
    creator order, generations, the writer check and resilience. Two threads' sweeps can run one
    node at once and publish out of order; a protocol run in flight on a swept node is not
    superseded.
  - §7.3: runs on the writer's thread, not the node's runtime (§11.3); no run id, `Pending` phase
    or cancel flag. A write from a body lands in the caller's pending batch.
  - §7.4: no writer sets and no cuts.
  - §9.1 and §9.2: a panicking body leaves the node unchanged; it neither fails nor fails its
    children.
  - §11.4 steps 2–4: no framing, pipelining, releases or fast path.

### `unordered`

- **Kept:** epochs and their tokens (§7.1, §11.4 step 6), so `flush` waits for everything a write
  causes; runs as tasks and the fast path (§11.4 step 4); supersession and handover (§7.3); the
  clock (§11.4 step 5); creation, seeding and the writer check on the releases that open entries.
- **Dropped:**
  - Glitch freedom (§7, §7.2 Framing, §11.4 step 2; Case B): a join may run before its second
    path reaches it, publish a value mixing old and new inputs, release it, and run again once
    the second path changes. Values mid-propagation may be wrong; the final values are right for
    synchronous graphs, since every change newer than a child's last run makes it run again.
  - One obligation per epoch and counted releases (§7.2, §11.4 step 4: a release reaches exactly
    the children its framing counted).
  - Settling unchanged (§7.2): a release with no newer change does nothing, so `flush` and `defer`
    no longer wait for a joined run's value through an unchanged node (§7.2's join rule), and
    Case T's protection is gone.
  - `batches = WHOLE` (§8) waits only for entries that exist, which framing no longer opens ahead.

## Results

On `claude-cloud` (2 vCPUs, Intel Xeon at 2.7 GHz, Ubuntu 24.04, rustc 1.97.0, tokio 1.54.1, the
system allocator), at commit `135d9f5`. The variant binaries were built from that tree like
`instructions.py`'s `build()`, with `RUSTFLAGS` set; every count and timing held the machine's CPU
lock.

- Instructions: [`instructions/claude-cloud.json`](instructions/claude-cloud.json) (the default
  build, by `instructions.py`), [`instructions/claude-cloud-sweep.json`](instructions/claude-cloud-sweep.json)
  and [`instructions/claude-cloud-unordered.json`](instructions/claude-cloud-unordered.json)
  (each variant by `instructions.py`'s own `per_iteration`, against the same BASE binary).
- Times: [`claude-cloud/ab-sweep.json`](claude-cloud/ab-sweep.json) and
  [`claude-cloud/ab-unordered.json`](claude-cloud/ab-unordered.json), from `ab_time.py`, five
  repeats at 1 and 2 CPUs, BASE interleaved in each.
- Locked instructions, run counts, the sweep's split and Sycamore on this machine:
  [`instructions/claude-cloud-detail.json`](instructions/claude-cloud-detail.json).
- `instructions.py` reads `research/scheduling/BASE`, which this branch's older copy of the folder
  lacks; the hub's file was copied in for the run and removed afterwards, uncommitted.

**Correctness.** Both variants pass the harness's checks of every case's final value after every
sample, for deep, broad, diamonds, tree and avoidable, at 1 and 2 CPUs. Both also ran `create` and
`parallel` once each without failing a check. `sweep` hands `create`'s batches to the protocol, since
they hold creations, and runs `parallel`'s 64 heavy bodies one after another on the writer's
thread, so that case loses its parallelism. The default build counts the same as BASE (deep −0.0%,
broad +0.0%, diamonds −0.0%, tree +1.6%, avoidable +0.3%; tree's and avoidable's gaps are
callgrind's variable task spawns, profile §6) and passes `check.py`.

### Instructions per node, 1 CPU

| case | nodes | BASE | sweep | change | unordered | change |
|---|---:|---:|---:|---:|---:|---:|
| deep | 100 | 8 027 | 1 398 | −82.6% | 7 582 | −5.5% |
| broad | 1 000 | 9 563 | 1 636 | −82.9% | 9 209 | −3.7% |
| diamonds | 30 | 8 625 | 1 491 | −82.7% | 16 399 | +90.1% |
| tree | 8 | 9 174 | 1 744 | −81.0% | 8 636 | −5.9% |
| avoidable | 101 | 1 600 | 746 | −53.4% | 155 | −90.3% |

Per write: deep 802 692 → 139 820 (sweep) and 758 179 (unordered); avoidable 161 640 → 75 322 and
15 698.

### Times: µs per write (µs per node)

Median of five repeats' medians; "≈" marks a ratio whose fastest-to-slowest ranges overlap BASE's
(within noise).

| case | CPUs | BASE | sweep | ratio | BASE | unordered | ratio |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep | 1 | 95.0 (0.95) | 23.0 (0.23) | 0.24 | 94.9 (0.95) | 89.7 (0.90) | 0.94 |
| broad | 1 | 982.0 (0.98) | 258.7 (0.26) | 0.26 | 981.1 (0.98) | 933.8 (0.93) | 0.95 ≈ |
| diamonds | 1 | 31.6 (1.05) | 7.3 (0.24) | 0.23 | 31.6 (1.05) | 53.9 (1.80) | 1.71 |
| tree | 1 | 10.4 (1.30) | 2.3 (0.28) | 0.22 | 10.4 (1.30) | 9.9 (1.24) | 0.95 ≈ |
| avoidable | 1 | 22.7 (0.22) | 8.4 (0.08) | 0.37 | 22.8 (0.23) | 3.4 (0.03) | 0.15 |
| deep | 2 | 178.5 (1.79) | 23.1 (0.23) | 0.13 | 181.2 (1.81) | 134.6 (1.35) | 0.74 ≈ |
| broad | 2 | 1 201.5 (1.20) | 261.7 (0.26) | 0.22 | 1 229.2 (1.23) | 1 109.2 (1.11) | 0.90 ≈ |
| diamonds | 2 | 110.9 (3.70) | 7.3 (0.24) | 0.07 | 111.8 (3.73) | 338.6 (11.29) | 3.03 |
| tree | 2 | 54.6 (6.83) | 2.3 (0.29) | 0.04 | 56.9 (7.11) | 48.6 (6.08) | 0.85 ≈ |
| avoidable | 2 | 84.8 (0.84) | 8.5 (0.08) | 0.10 | 84.1 (0.83) | 29.0 (0.29) | 0.34 |

### What the floor is made of

- **Locked instructions** (`lock`-prefixed or `xchg`, in the binary itself, as the profile counted
  them): deep 94.3 per run at BASE (the profile's figure), 31.4 per node in `sweep` and 89.3 in
  `unordered`. Avoidable: 19.6 per touched node at BASE, 6.5 in `sweep`, 1.8 in `unordered`. At the
  profile's 4.9 ns each, `sweep`'s 31 come to up to 0.15 µs of its 0.23 µs per node.
- **`sweep` on deep, inclusive per node:**
  - the run itself, 463: the body's lock and `Arc`, the parent's value cell, the write lock, the
    comparator, the new value's allocation, the cell's swap and the stamp;
  - the walk ahead and its ordered map, about 460: `Header::subscribers` 127 (a lock section and
    weak upgrades), the map's inserts 133, its iteration and drop 120, the check for synchronous
    bodies 56, the children lists 21;
  - the changed set, 109;
  - the rest, about 360: the scheduling-lock section, reference counts on the stack and the map,
    and the map's lookups inlined into the loop.
- **Avoidable in `sweep`** pays about 730 instructions for each node it walks, 458 of them in the
  walk's own functions as above, only to skip the 100 nodes below the reader: the walk ahead, not
  the runs, which here is one run of about 250 that keeps its value.
- **Runs per write in diamonds:** 30 run starts at BASE, 63 in `unordered`, and 16 tasks spawned
  instead of 9 (callgrind, 1 CPU). A join that runs before its second path publishes a mixed
  value; its subscribers run on it, and everything below runs again once the join reruns.
- **Sycamore on this machine** (the same harness, 1 CPU): deep 4.5 µs (776 instructions per
  node), broad 324 µs (6 850), diamonds 1.8 µs (944), tree 0.54 µs (1 229), avoidable 0.75 µs
  (110 per touched node). BASE is 21× Sycamore on deep and 30× on avoidable; `sweep` is 5.1× on
  deep, 4.1× on diamonds, 4.3× on tree, 11× on avoidable, and 0.8× on broad, where Sycamore is
  slow.

### Against the predictions

- `sweep`: deep (1 398), diamonds (1 491) and tree (1 744) fell inside the predicted ranges;
  broad (1 636) came out above its range, and avoidable (746) well above, because the walk ahead
  cost more than predicted. Times were 0.23–0.29 µs per node, the same at 2 CPUs as at 1, as
  predicted. Not disproved: deep is under 3 000 instructions and 0.5 µs per node.
- `unordered`: deep −5.5%, broad −3.7%, tree −5.9% and avoidable −90.3% all fell inside their
  ranges. Diamonds took the predicted alternative, higher than BASE, by more than expected: +90% in
  instructions, 1.7× the time at 1 CPU and 3.0× at 2. Avoidable at 1 CPU took 3.4 µs, as
  predicted; at 2 CPUs it took 29 µs, below the predicted 35–50. Not disproved: deep fell by less
  than 20%.

## Conclusion

**Verdict: measurement.** Neither build can be adopted; they bound what the changes on the table
can save.

- **H11, judged on `unordered`:** deep fell 5.5% and avoidable 90.3%, the split the
  pre-registration predicted. By the rule, H11's gain is confined to cut-offs below a reader that
  keeps its value. Framing and counted releases cost about 5% of a run on chains, fan-outs and
  trees, and about 90% of a write whose change stops early. **H11 stays *later*,** behind the
  local hypotheses. Two findings narrow what it must be:
  - It must keep joins counted. Without ordering, diamonds ran twice the runs per write and took
    3× the time at 2 CPUs, so ordering pays for itself wherever paths rejoin. A frontier without
    join counters would lose there what it gains on cut-offs.
  - Its gain on avoidable comes from not walking unchanged nodes at all, not from walking them
    more cheaply. `sweep`, which walks ahead with no entries, tokens or releases, still paid about
    730 instructions for each node it skipped (−53%, against −90% for `unordered`). A cheaper
    framing walk would not reach H11's −80%. Only a frontier, or a cut-off before the walk (C4,
    where the region has no join), would. C4 is the cheaper of the two to weigh against H11.
- **H5–H7, judged on `sweep`:** the floor on deep at 1 CPU is **0.23 µs per node**, within the
  rule's 0.3 µs, so **H5–H7 are worth combining.** About 76% of a run's time at 1 CPU (0.95 →
  0.23 µs) and 83% of its instructions are lithia's machinery, not what a thread-safe engine has
  to pay. That gap is what H5–H7 aim at: the floor has none of a run's three `Work`s, four of its
  six scheduling-lock sections, two of its three allocations, and 63 of its 94 locked
  instructions. What the floor keeps is mostly its own 31 locked instructions per node, up to two
  thirds of its time, which only fewer locks and reference counts per node (H6's kind of change)
  would cut further.
- **For H1:** `sweep` takes the same time at 2 CPUs as at 1, while BASE nearly doubles. The
  2-CPU penalty comes from splitting a write across threads, the hand-offs and the node lines that
  cross cores, as the profile found, not from the per-node work: done on one thread, that work
  costs nothing more at 2 CPUs.
- **What any thread-safe engine pays:** on chains, joins and trees, about 4–5× Sycamore's time for
  1.4–1.8× its instructions, the difference mostly in locked instructions. BASE pays 18–30×.
