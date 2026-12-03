<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Survey: what one write costs in the code

Phase 1 (see [PROTOCOL.md](../PROTOCOL.md)): a review of the scheduler's hot path, done read-only at
`BASE` (`876162f`; `crates/` is unchanged on the hub since). Nothing was built, run or profiled for it.
Every count below is read off the code, is approximate, and should be checked with
`instructions.py` and a profile before an experiment relies on it. File references are to `BASE`;
paths are relative to `crates/lithia/src/` unless they say otherwise.

**The case followed.** `deep` in `crates/compare/src/lithia.rs:30-37`: a source and a chain of 100
nodes `node!(|prev| *prev.get() + 1)` over `u64`, with the default options (the implicit `PartialEq`
comparator, `resilience = COMPLETE`, `batches = PARTIAL`). The harness's `run` is the future that
`#[lithia::main]`'s `block_on_main` polls (`crates/compare/src/main.rs:85-86`,
`expand/entry.rs:24-28`), so **the writer runs on the process's main thread, not on a worker**. Each
iteration is `source.set(i); lithia::flush().await; *tail.get()`.

Measured costs this has to explain (from the brief): about 8 000 instructions and 1–2 µs per node a
write reaches; about 1 µs per node below a reader that keeps its value; the chain at 95 µs on one CPU
against 185 µs on two; single-threaded libraries 4–40× faster on small synchronous graphs.
`docs/BENCHMARKS.md:66-83` adds: 1.0 µs per fast-path run on a chain, 3.2 allocations per run,
11 per outside write, and 6.8 µs for a write whose run's value `equals` keeps.

## Findings in short

1. **Every node is handled by two threads per write.** The writer's thread frames the whole
   downstream region (`protocol/deliver.rs:88-92`); a worker then releases and runs every node. Each
   node's hot cache lines (its `Arc` counts, its scheduling lock and `Sched`, its entry buffer) are
   written on one core and then on the other, twice per write once the next write frames again. At
   roughly 5–8 lines and 50–100 ns per transfer, that is 0.5–1.5 µs per node: the size of the gap
   between one CPU (95 µs) and two (185 µs) on the chain. This is an inference from the code, not a
   measurement.
2. **A write pays two thread wake-ups and a spawn before any per-node cost.** The first run is spawned
   from outside the runtime's workers (inject queue, worker unpark), and `flush` parks the writer on
   the scope's `Notify` until the worker's last token close wakes it (`graph/epoch.rs:42-65`).
3. **Each node costs about 80 atomic read-modify-writes and 12 lock acquisitions per write**, spread
   over five protocol steps and the body: six sections under the node's own scheduling lock, six
   other locks (body, write, comparator, three value-cell accesses), about 50 reference-count changes
   and about ten other atomics. At 15–20 cycles each uncontended, the atomics alone are about
   0.4–0.5 µs per node. No single step dominates; the number of steps does.
4. **Three allocations and three frees per node** on the fast path: the run's `RunControl`
   (`run/future.rs:61`), the published value's `Arc` (`graph/node.rs:212`) and a fresh `spawns` vector
   for the one child it readies (`protocol/work.rs:102`, `protocol/propagate.rs:264`).
5. **Some per-node atomics hit lines every node of the epoch shares**: the epoch's `Arc` count (about
   eight changes per node), its `own`/`sub` counters (two per node framed), the run's `Scope` `Arc`
   count (four per run) and the process-wide clock (one per publish). They cost little on a chain and
   contend when two workers run one epoch's nodes, as in fan-outs and diamonds.
6. **Framing has no cut-off.** An equal value stops runs, not work: every node below it was framed
   and is then settled one by one, about two lock sections and 20 atomics per node, which is the 1 µs
   per node below a reader that keeps its value.
7. **No significant debug or diagnostic work runs in release.** The lock-invariant check is
   `debug_assertions` only (`graph/sched.rs:89-96`); what remains is cheap (listed in §1.10).

## 1. The path of one write

Costs are per write in §1.1, §1.2, §1.4 and §1.9, and per node in §1.3 and §1.5–1.8. "RMW" is an
atomic read-modify-write (a `lock`-prefixed instruction on x86); a parking_lot lock and unlock is
two.

### 1.1 `set`: applying the write on the writer's thread

`Node::write` (`handles.rs:154-189`):

- thread-local checks: `assert_not_in_closure`, `suppressed` (`context.rs:222-230, 283-288`), and the
  `ClosureCreations` guard, which looks at thread-locals when dropped (`context.rs:241-254`);
- the node's write lock (`handles.rs:164`); `value.load_full()`, a read lock on the value cell and an
  `Arc` clone (`sync.rs:214-219`);
- `commit` (`graph/node.rs:185-222`): `comparator()` locks the `equals` mutex to copy the comparator
  (`graph/node.rs:86-88`), even though a plain `PartialEq` comparator never changes; then
  `runs.advance` and `clear_pending_failed` (two RMWs), `Arc::new(next)` (an allocation),
  `value.swap` (the cell's write lock), `ids::stamp()` (an RMW on the one process-wide clock,
  `graph/ids.rs:200-202`), the version store and the `streamed` check;
- `displaced.release` drops the old value inline, since `u64` has no drop glue
  (`lifetime/drops.rs:31-37`); a value type with drop glue goes to the drop threads instead
  (`lifetime/drops.rs:138-165`: a box, an RMW on the global `QUEUED` counter, and a post to the pool
  when the gather ends);
- `record_write` (`context.rs:257-260`) pushes `(Weak, id, stamp)` into the current frame's batch.
  `flush` takes the batch (`context.rs:71-73`), so the first push of each batch allocates the
  `writes` vector.

Per write: 4 lock acquisitions (write lock, the cell's read and write locks, the comparator's
mutex), about 17 RMWs, 2 allocations and 1 free.

### 1.2 `flush` and the root epoch

`flush` (`api.rs:24-42`) takes the pending batch and delivers it as an outside batch
(`protocol/deliver.rs:149-164`):

- `Epoch::root` (`graph/epoch.rs:202-224`): `scope.inc` (an RMW) and an `Arc<Epoch>` allocation of
  about 150 bytes holding a `Notify` and two mutexes; `scope.set_last` takes the scope's mutex and
  swaps a `Weak` (two RMWs on weak counts; the previous epoch's memory is freed here);
- `deliver_into` (`protocol/deliver.rs:47-146`): `upgrade_sorted` allocates the written-node list
  (`:23`), `counted` allocates on its first push (`:73, 91`), and `Work::default()` builds nine empty
  vectors and a `Tokens` (`protocol/work.rs:98-112`);
- the source's subscribers are read under the source's scheduling lock (`graph/header.rs:216-219`).

### 1.3 Framing, on the writer's thread

`frame` (`protocol/propagate.rs:21-29`) walks the region with an explicit stack. For each node N,
reached from its parent N−1, `frame_level` (`protocol/propagate.rs:33-60`):

- takes N's scheduling lock;
- finds N−1's index in `parent_ids`, a binary search over a separate boxed slice
  (`graph/header.rs:211-213`);
- `open_entry` (`graph/sched.rs:242-249`): a binary search of `entries`, the `owes` scan, `children()`
  (a `Weak::upgrade` of N+1, `graph/sched.rs:509-525`), `epoch.open_token()` (**two SeqCst RMWs on the
  epoch's shared `own` and `sub` counters**, `graph/epoch.rs:250-253`), and the insertion of an
  `Entry` of about 120 bytes, which clones the epoch's `Arc` (`graph/sched.rs:248, 388-398`);
- pushes `(N.clone(), [N+1])` on the stack; when popped, N goes into `work.keep` twice, as parent and
  as child (`protocol/propagate.rs:26-27`). Both references drop only when the delivery drains.

Per node: one lock section, two epoch RMWs, five reference-count changes (an upgrade, a clone, two
drops, the epoch clone). `work.keep` grows to two entries per node and reallocates as it doubles.

### 1.4 The first release, and the hand-off to a worker

`release_children` for the source (`protocol/propagate.rs:84-117`) releases node 1, whose `decide`
(`protocol/propagate.rs:176-276`) pushes it into `work.spawns`. `drain_deferred`
(`protocol/work.rs:163-212`) calls `dispatch` (`exec/fast_path.rs:195-201`). The writer's fast path
is closed: only run tasks and runners open it (`run/future.rs:111`, `exec/fast_path.rs:316`). So
`spawn_run` (`graph/node.rs:122-127`) clones the runtime handle (an RMW on a count every worker
changes), builds a `RunFuture` with its `RunControl` (an allocation), and `Handle::spawn` allocates
a task. From a thread that is not a worker, tokio pushes it on the inject queue under a mutex and
unparks a worker with a futex wake. With two workers, the woken worker, once it finds the task while
searching, may wake the other one as well (tokio's last-searcher rule), so both wake per write.

The delivery's guard token closes (`protocol/deliver.rs:150`) and `flush` waits in
`Scope::wait_settled` (`graph/epoch.rs:55-65`): a waiter registered under the `Notify`'s mutex, then
the main thread parks.

### 1.5 Releasing a node and readying its run (worker)

While N−1 ends (§1.7), its step gathers a release for its record and addresses it to its current
children, upgrading N's weak entry (`protocol/lifecycle.rs:132-141`). Its drain then runs
`release_children(N−1, [N])` (`protocol/propagate.rs:84-117`):

- N's scheduling lock; `parent_index`; `entries.get_mut` (a binary search); `waiting.take`;
  `writers.union` (empty for an outside write); the writer check;
- `decide` (`protocol/propagate.rs:176-276`): `is_ghost`, a second and third entry lookup (`:185, 227`),
  `parent_failures`, which returns at once under `COMPLETE` (`:120-125`), the stamp test,
  `take_generation` (`graph/sched.rs:157-168`: an empty vector and two empty `BTreeMap`s taken and
  merged), and `spawns.push(N.clone())`. That push allocates: each step's `Work` starts with empty
  vectors, and only `releases` reuses a thread-local spare (`protocol/work.rs:79-96, 116-121`);
- after unlocking, `work.keep(N)` drops the extra reference (`protocol/work.rs:124-128`); `dispatch`
  finds this thread's fast path open, and `keep` stores `Arc::downgrade(N)` in the thread-local
  `INLINE.next` queue (`exec/fast_path.rs:227-242`); the `spawns` vector and N's reference drop.

Per node: one lock section, five reference-count changes, one allocation and one free.

### 1.6 Starting the run (worker, fast path)

The run loop (`exec/fast_path.rs:87-120`) pops the weak reference, upgrades it, reads the clock every
fourth run (`:99-106`), clones N and calls `run_here` (`graph/node.rs:129-137`):

- `RunFuture::new` (`run/future.rs:49-65`): two weak-count RMWs (the typed and erased `Weak`s),
  `Arc::new(RunControl)` (about 200 bytes with two mutexes and two `OnceLock`s,
  `run/control.rs:20-63`), and **a clone of the node's `Scope` `Arc`**, a count every run of the scope
  shares;
- `poll` (`run/future.rs:105-123`): a drop gather and the fast-path check (thread-locals), then
  `poll_run`: an upgrade and a clone of N (`:135, 139`);
- `start_run` (`protocol/lifecycle.rs:10-115`): N's scheduling lock; `take_where` moves the ready
  entry into a `ServedList` (`graph/sched.rs:313-318`); `ids::now()` loads the clock (`:75`);
  `runs.advance` and `begin_run` (two RMWs; `begin_run` is a CAS loop, `graph/header.rs:173-181`);
  `set_scope` clones **the epoch's `Scope` `Arc`** (`:83`); `rate.count()`, the rerun-rate window
  (`diag.rs:57-72`, a clock read once per 1 024 runs); `RunSlot` takes a `RunControl` clone; then an
  empty `drain_deferred`.

Per node: one lock section, two RMWs, about eleven reference-count changes, one allocation.

### 1.7 The body, publishing, and the end of the run (worker)

- **Frames.** Two `Frame`s, each holding a `RunControl` clone, around `prepare` and the poll
  (`run/future.rs:148, 182`), and two `catch_unwind`s. `prepare` locks N's body to clone the body's
  `Arc` (`run/future.rs:69-72`). `fast_path::pause()` moves the thread's `Inline` state out and back
  (`exec/fast_path.rs:150-174`).
- **The body.** `prev.get()` (`handles.rs:204-206, 114-123`): a phase load, the parent's value read
  lock and an `Arc` clone, then the `Ref` drop: four RMWs.
- **Publishing.** `publish` (`run/future.rs:257-273`) takes N's write lock and calls `load_full`
  (read lock and `Arc` clone) only to pass `&current` to `commit`, then `commit` as in §1.1: the
  `equals` mutex, `clear_bits(PENDING)`, `Arc::new` for the new value, the cell's write lock, the
  clock's `fetch_add`, `note_stamp`'s `fetch_max` (`run/control.rs:167-169`). The old value is
  freed. `poll_run` then swaps the run's stamp out (`run/future.rs:222`).
- **`after_poll`** (`protocol/lifecycle.rs:157-269`) takes N's scheduling lock **twice**: once to
  snapshot the served epochs (`:190-213`; nothing is copied for a first item with no batch), once to
  mark the record released (`:244-263`). The release clones N and the epoch's `Arc`
  (`protocol/work.rs:25-34`), the token entry clones the epoch's `Arc` again (`:257`), and
  `address_releases` upgrades N+1 (§1.5). The drain then releases N+1, all while N's run is still
  in flight.
- **`finalize`** (`protocol/lifecycle.rs:314-378`) takes N's scheduling lock a **fourth time**: it
  takes the run slot, rotates nothing for a top-level node, clears `PENDING` again (an RMW; `commit`
  cleared it already), and adds the served record's tokens. The record holds none any more, but
  `work.closes.add(record.epoch.clone(), 0)` clones the epoch's `Arc` before `add` returns on a count
  of zero (`:356`, `graph/epoch.rs:121-124`): two wasted RMWs.
- **End of the poll.** `poll_run` drops its two strong references, then the tokens go to the
  thread's `INLINE.closes` (`exec/fast_path.rs:178-191`), closed in one step per epoch when the task's
  poll ends (`exec/fast_path.rs:123-140`, `graph/epoch.rs:151-165`). Dropping the `RunFuture` frees
  the `RunControl`: its `Weak`, both `Scope` `Arc`s, and the allocation.

### 1.8 The steps a run takes

Each node's run is three protocol steps of its own (`start_run`, `after_poll`, `finalize`), and its
release is part of its parent's `after_poll` step. Each step builds a `Work` (nine vectors and a
`Tokens`, checked on drop, `protocol/work.rs:98-155`) and runs `drain_deferred`, which walks every
part of the `Work` even when it is empty and bumps `progress` (`protocol/work.rs:163-212`,
`testing/progress.rs:18-23`). The six lock sections fall in five of these steps: framing (the
writer's delivery), the release (the parent's step), the start, `after_poll` (two) and `finalize`.

### 1.9 Settling, and waking the writer

When the task's poll ends, the root epoch's `own` count reaches zero: `on_settled` takes the hooks
mutex, `sub_dec_by` reaches zero and calls `notify_waiters` (tokio's `Notify` takes its waiter mutex
even with no waiter), and `scope.dec` reaches zero (`graph/epoch.rs:261-293, 42-48`): its
`notify_waiters` wakes the main thread with a futex wake. The worker goes idle (tokio's search,
then a park); the main thread is scheduled, returns from `flush` and reads `tail`.

### 1.10 The fast path's budget, and other paths

- **Budget.** A task runs at most 32 runs, or stops past 50 µs (`exec/fast_path.rs:23-34, 99-112`).
  At about 1 µs per run, the chain reaches 32 first. In a chain only one run is ever ready, so
  `hand_on` gives it a task of its own (`exec/fast_path.rs:292-297`): a `spawn_run` with its
  allocations and a scheduling round about every 33 nodes, three per write on `deep`. They land in
  the worker's LIFO slot, so they normally stay on the thread.
- **Equal values.** A run whose value `equals` keeps publishes no stamp; its release carries none, so
  each node below decides `settle` (`protocol/propagate.rs:232-245, 322-346`): one lock section, a
  `Release` with an `Arc` clone of the node and of the epoch, an upgrade of its own child, the token
  push. With framing, that is two lock sections and about 20 RMWs for every node below, and nothing
  stops the walk early.
- **Fan-outs** (`broad`, 1 000 children). The writer frames and releases all 1 000 children under
  their locks, collects 1 000 spawns, sorts them (`protocol/work.rs:198-201`), and `pack` makes
  `ceil(1000 / 16)` = 63 runner tasks (`exec/fast_path.rs:250-278`), all spawned from the main
  thread through the inject queue. Both workers then change the epoch's and the scope's `Arc` counts,
  the epoch's `own`/`sub` and the clock for every child.
- **Diamonds** on two workers. `pack` sizes shares as `len.div_ceil(workers)`
  (`exec/fast_path.rs:251`), so the two branches of each diamond get one run kept and one task of its
  own (`exec/fast_path.rs:259-263`): about ten spawns per write on `diamonds` (both branches of the
  first diamond are spawned from the writer) for bodies that take nanoseconds. On one worker both
  branches stay inline.
- **Debug and diagnostics in release.** Cheap: `progress::bump` loads one padded global per drain and
  token close (`testing/progress.rs:18-23`); `rate.count()` once per run start; two stores to
  `diag.under_way` per run (`run/future.rs:217`, `protocol/lifecycle.rs:368`); the fast path's clock
  read every fourth run. `testing::trace` is touched only for writes without an edge
  (`context.rs:264-280`). Nothing here is worth an experiment.

### 1.11 Data layout

From the field lists (`graph/header.rs:46-130`, `graph/sched.rs:23-63`, `graph/node.rs:74-82`;
estimated sizes, not measured with `size_of`):

- `Sched` is about 400 bytes, about seven cache lines, behind the lock word. The run path touches
  most of it: `entries`, `run`, `handover`, `queued`, `ran_at`, `subscribers`, `generation`, `keyed`,
  `holdover` (`take_generation` on every decide and start), `gated` (`wake_gated` on every start,
  settle and end), `suppress_in`, `whole_deferred` and `rate`.
- `Header` is about 850 bytes around it. The rest of the hot set is scattered: `phase`, `version`
  and `runs` among the identity fields; `write`, `runtime`, `scope`, `sync_body`, `writer` and
  `streamed` elsewhere; `lifetime` (about 140 bytes) and `keyed` are cold on this path. With the
  value cell, `body` and `equals`, a `Node<u64>` is about 950 bytes, about 15 lines, of which a run
  touches roughly 8–12, plus four separate allocations: `parent_ids`, the `entries` buffer, the body
  closure and the value's `Arc`.
- The `Arc` counts share the allocation's first line with whatever fields the compiler places first
  (`Node` and `Header` are `repr(Rust)`), which other threads may read while the node's count changes
  about 20 times per write.

## 2. Costs per node per write, for a node in the chain

An interior node N of `deep`, fast path, after warm-up, `u64` values, default options. Counts are
read from the code as described in §1; reference-count changes include `Weak` upgrades and
downgrades. "Writer" is the main thread, "worker" a tokio worker.

| Step | Thread | Own sched locks | Other locks | Other atomic RMWs | Refcount RMWs | Allocations / frees | Spawns / wakes | Code |
|---|---|---:|---:|---:|---:|---:|---:|---|
| Framing (§1.3) | writer | 1 | 0 | 2 (epoch `own`, `sub`) | 5 | 0 / 0 (growth of `keep`) | 0 | `protocol/propagate.rs:33-60`, `graph/sched.rs:242-249` |
| Release and decide (§1.5) | worker | 1 | 0 | 0 | 5 | 1 / 1 (`spawns`) | 0 | `protocol/propagate.rs:84-117, 176-276`, `exec/fast_path.rs:227-242` |
| Start (§1.6) | worker | 1 | 0 | 2 (`runs`, phase) | 11 | 1 / 0 (`RunControl`) | 0 | `run/future.rs:49-65`, `protocol/lifecycle.rs:10-115` |
| Body and publish (§1.7) | worker | 0 | 6 (body, parent's cell, write, `equals`, own cell ×2) | 4 (phase, clock, `note_stamp`, stamp swap) | 11 | 1 / 1 (value `Arc`) | 0 | `run/future.rs:181-211, 257-273`, `graph/node.rs:185-222` |
| After the poll (§1.7) | worker | 2 | 0 | 0 | 5 | 0 / 0 | 0 | `protocol/lifecycle.rs:157-269` |
| Finalize (§1.7) | worker | 1 | 0 | 1 (phase) | 4 | 0 / 0 | 0 | `protocol/lifecycle.rs:314-378` |
| End of poll, drops (§1.7) | worker | 0 | 0 | ≈0.1 (batched token close) | 9 | 0 / 1 (`RunControl`) | 0 | `run/future.rs:105-123`, `exec/fast_path.rs:123-140` |
| **Total** | | **6** | **6** | **≈10** | **≈50** | **3 / 3** | **≈0.03 spawns** (budget) | |

- **About 84 RMWs per node** (12 locks × 2 + 10 + 50). Of the reference-count changes, about eight
  are on the epoch's `Arc` and four on the `Scope`'s, counts every node of the write shares, and one
  other RMW is on the process-wide clock.
- **Six sections under the node's own scheduling lock**, in five steps, three of them the run's own,
  each with a `Work` and a drain (§1.8).
- **Three allocation and free pairs**, which matches the 3.2 allocations per run in
  `docs/BENCHMARKS.md:83`.
- **On two CPUs**, framing runs on the writer's core and everything else on a worker's, so the lines
  framing writes (N's `Arc` counts, scheduling lock, `Sched`, entry buffer) cross cores twice per
  write.

Per write, beside the nodes (§1.1, §1.2, §1.4, §1.9, §1.10): about 13 allocations, 4 locks for the
write, the root epoch, the source's lock section, one spawn through the inject queue with a worker
unpark, a park and a futex wake of the writer, the epoch's and the scope's `Notify` calls, and on
`deep` three budget spawns.

## 3. Where the time goes, as the code suggests

Ordered by how much of the measured cost each looks able to explain:

1. **Placement across threads** (two CPUs). Every node is framed on one core and run on another, and
   every write wakes a worker and then the writer. That accounts for the two-CPU penalty better than
   anything else on the path (§1.3, §1.4, §1.9). With one CPU both threads share a core, so the
   penalty is two context switches per write rather than per-node line transfers.
2. **The number of steps per node** (one and two CPUs): six lock sections, three `Work`s and drains
   of the run's own, and about 80 RMWs, of which about 50 are reference counts kept for safety
   across steps rather than for anything the step itself needs (§1.5–1.8).
3. **Fixed costs per write**: a spawn, two wake-ups, about 13 allocations. They dominate small
   graphs such as `tree`, where a write reaches eight nodes.
4. **Framing without a cut-off**: the whole region is walked and then settled, even when the first
   reader stops the change (§1.10).
5. **Spreading cheap runs** across workers in fan-outs and diamonds, and the counters the workers
   then share (§1.10).
6. **Allocation and layout**: three allocation pairs and 8–12 cache lines per node.

## 4. Candidate hypotheses

In the format of [HYPOTHESES.md](../HYPOTHESES.md)'s template, with two more fields: the code each
changes, and whether it is a local improvement (the same design with fewer locks, atomics or
allocations) or a structural change (a different hand-off, framing or dispatch scheme). Ranked by
expected effect against cost: C1–C8 are the strong ones; C9–C11 are weaker and marked so. Every
estimate below is from the counts above, not from a measurement.

| Rank | Id | Kind | Name |
|---:|---|---|---|
| 1 | C1 | structural | The writer runs what its write readies |
| 2 | C2 | local | One lock section to start a synchronous run, one to end it |
| 3 | C3 | local | Fewer reference-count changes per node |
| 4 | C4 | structural | No framing where a write's downstream has no diamond |
| 5 | C5 | structural | Cost-aware dispatch: cheap runs stay on one thread |
| 6 | C6 | local | No allocation per synchronous run |
| 7 | C7 | local | A lighter value cell and publish |
| 8 | C8 | local | Hot and cold halves of the node record |
| 9 | C9 | structural, weaker | Measurement only: an epoch run as one topological sweep |
| 10 | C10 | local, weaker | Token opens reserved in chunks during a framing walk |
| 11 | C11 | local, weaker | A fast-path budget that does not spawn when nothing waits |

C2, C3 and C6 overlap in the run's lifecycle and are best tried apart first, then combined. C1 and
C4 are independent of them. The structural changes follow in §5 and the local improvements in §6,
each in rank order.

## 5. Structural changes

### C1: The writer runs what its write readies

- **Kind:** structural (where runs execute).
- **Idea:** `flush` opens the fast path on the writer's thread for the current runtime before it
  delivers, so the runs its delivery readies are kept in `INLINE.next` instead of spawned, runs them
  within the usual budget, hands what is left to a runner, and only then waits for the scope. When
  everything finishes inline, the scope is settled before `wait_settled`, which returns without
  parking. A variant (C1b) does the opposite: the writer hands the whole delivery, framing included,
  to one worker task, so framing and runs share a core and the writer pays one spawn and one wake.
- **Code it changes:** `api.rs:24-42` (`flush` as a future that runs `Open::run`), `exec/fast_path.rs`
  (`open` from a non-run task, `keep`), possibly `run/task.rs:23-38` for the delivery at a task's poll
  end; C1b: `protocol/deliver.rs:149-164`.
- **Where the time goes today:** §1.3, §1.4, §1.9 and finding 1: every node's hot lines cross cores
  twice per write on two CPUs, and every write spawns through the inject queue, unparks a worker,
  parks the writer and wakes it again. The chain's 90 µs gap between one CPU and two is about
  0.9 µs per node, the size of 5–8 line transfers.
- **Expected effect:** on two CPUs, the chain near or below its one-CPU time (185 → about 80–95 µs);
  on one CPU, a few µs less per write (no context switches); small graphs (`tree`, `diamonds`,
  `avoidable`) gain the most relatively, perhaps 2× or more, since fixed costs dominate them. It is
  disproved if the two-CPU chain does not fall to about the one-CPU figure: then the gap is not line
  migration and wake-ups.
- **Guarantees at risk:** §11 ("Bodies: every run is spawned on the tokio runtime where its node was
  created"), §11.2 and §11.3 (which tasks run a synchronous body: the writer's thread is
  `block_on`'s, with no tokio task id), §11.4 step 4 (which tasks keep runs); §10.1 (the writer must
  hold no node reference when tokens close); §6.2 if applied at a task's poll end. Glitch freedom and
  framing are untouched: the delivery frames before releasing as now. A body that blocks would block
  the writer, which waits in `flush` anyway.
- **Cost to try:** medium. `flush` gains a poll loop around the fast path, and the fast path must
  open on a thread that is not a worker; `Scheduling.tla` models the fast path's task boundaries
  (`docs/tla/README.md:24-27`), so its writers gain the step of running what they ready, behind a
  constant so that the old models keep their counts; the loom models need a writer that runs runs.
- **Sources:** the work-first principle of Cilk-5 (Frigo, Leiserson and Randall, PLDI 1998: the
  spawning thread runs the child); tokio's multi-thread scheduler (inject queue, LIFO slot,
  last-searcher wake-up); MV-RP (Drechsler et al., OOPSLA 2018), whose updating thread propagates its
  own turn.
- **Decision:** *open*.

### C4: No framing where a write's downstream has no diamond

- **Kind:** structural (framing scheme).
- **Idea:** framing exists so that a join waits for every path of the region before it runs (§7.2).
  Where no node below a written node can be reached from it by two paths, the release cascade alone
  keeps each node glitch-free, and an entry can open when a release with a change reaches it instead
  of in advance. Each node keeps a monotone flag, "no diamond below me", cleared on the ancestors
  common to two parents' ancestries when a node with several parents is linked (each node is cleared
  at most once). A write to a node with the flag frames nothing; one without it frames as today. A
  release with no change that finds no entry is dropped, so an equal value stops the walk at once.
- **Code it changes:** `protocol/deliver.rs:88-106` (framing per written node),
  `protocol/propagate.rs:84-117` (open on release), `protocol/link.rs:10-46` (clearing the flag, and
  creation mid-propagation), `graph/header.rs` (the flag).
- **Where the time goes today:** §1.3 (one lock section, two epoch RMWs and five refcount RMWs per
  node, on the writer's thread) and §1.10, equal values: two lock sections and about 20 RMWs for
  every node below a reader that keeps its value, the measured 1 µs per node.
- **Expected effect:** `deep`, `broad` and `tree` (every write's region is a path or a star) lose the
  framing pass: perhaps 10–20% per node; `avoidable` and any equal-value cut go from linear in the
  region to constant. `diamonds` is unchanged. Disproved if `avoidable` stays linear or `deep` moves
  by less than 5%.
- **Guarantees at risk:** §7.2 (Framing: "the whole downstream region of a batch is framed before
  anything in it is released"; Releasing: a release to a child with no entry is ignored), §7.1 and
  Case N (a node created mid-propagation under an unframed region could see one parent's release
  before the other's), §11.4 steps 2, 4 ("a write's release reaches the subscribers its framing
  walked"), 6 (opens before closes still holds) and 7. Glitch freedom depends on the flag being
  exact when a join is linked during a write; the flag must be cleared before the link opens entries.
- **Cost to try:** large. New TLA+ actions behind a constant (unframed regions, open on release,
  linking under them), with existing models keeping their counts while it is off; a loom model of a
  join linked under an unframed region; the spec's §7.2 rewritten.
- **Sources:** push-pull invalidation in single-threaded signal libraries (Solid 2.0, Preact signals,
  Leptos' `reactive_graph`), where an equal value stops at once; MV-RP's framing, which this narrows.
- **Decision:** *open*.

### C5: Cost-aware dispatch: cheap runs stay on one thread

- **Kind:** structural (dispatch policy).
- **Idea:** when a step readies several synchronous runs, keep all of them in the current task
  unless the nodes' recent run times say the work is worth spreading; spread with at most one runner
  per worker, pulling from a shared ready queue until it is empty or the budget is spent, instead of
  one runner task per 16 runs. The fast path's loop already reads the clock every fourth run; it can
  keep a per-node moving average, read when packing. A node with no history spreads as today, so
  heavy bodies keep their parallelism from the first write.
- **Code it changes:** `exec/fast_path.rs:195-278` (`dispatch`, `pack`, `Runner`), the clock reads
  at `:99-106`, a field for the average (on the node, outside `Sched`).
- **Where the time goes today:** §1.10: about ten task spawns per write on `diamonds` with two
  workers (one per diamond), 63 runner spawns through the inject queue per write on `broad`, and on both,
  two workers changing the epoch's and the scope's counts and the clock for every node. A spawn costs
  about 4 µs against 1.25 µs on the fast path (spec §11.2).
- **Expected effect:** `diamonds` and `broad` on two CPUs near their one-CPU times; at one CPU,
  `broad` loses most of its 63 spawns. `parallel` must not slow down; if it does, or if `diamonds`
  does not move, the hypothesis fails.
- **Guarantees at risk:** §11.4 step 4 (packing "about one per worker thread and at most 16 runs
  each") and §11.2; tokio fairness for heavy bodies (§11, block_in_place note), which the moving
  average must still protect. No ordering or consistency guarantee depends on where a ready run
  executes.
- **Cost to try:** medium: a shared queue per runtime and a runner count, loom models of runners
  pulling from it, and the run-time estimate.
- **Sources:** work stealing with a shared injector (Chase–Lev deques; tokio's and rayon's
  schedulers); the "grain size" heuristics of task-parallel runtimes (TBB's auto-partitioner).
- **Decision:** *open*.

### C9 (weaker): Measurement only: an epoch run as one topological sweep

- **Kind:** structural (measurement of a floor).
- **Idea:** to bound what any scheme can save, run an epoch whose framed region is synchronous on
  one runtime as a single loop on the delivering thread: collect the framed nodes during the walk,
  then visit them in `NodeId` order (already topological, §7.2), decide each from its parents'
  stamps, run or settle it, with one lock section per node and no `Release` objects, `Work`s,
  `INLINE` queue or per-node tokens. Marked **unsound, measurement only**: it ignores concurrent
  epochs on shared nodes, supersession and writes during propagation.
- **Code it changes:** `protocol/deliver.rs:47-146` behind a cfg or option; nothing else.
- **Where the time goes today:** §2 as a whole: it removes the per-step machinery and keeps the locks
  and the bodies, so it says how much of the 8 000 instructions per node is machinery.
- **Expected effect:** if the floor is far below today's cost (say 0.2 µs per node), C2, C3 and C6
  are worth combining; if it is close, the cost is in locks and atomics that any thread-safe design
  pays, and C1 and C4 matter more.
- **Guarantees at risk:** drops §7.2's pipelining and supersession, §7.4, §11.4 steps 3–4; not
  adoptable as it is.
- **Cost to try:** medium for the measurement alone; large for any sound version.
- **Sources:** height-ordered recomputation in Jane Street's Incremental and in Flapjax and
  Scala.Rx.
- **Decision:** *open*.

## 6. Local improvements

### C2: One lock section to start a synchronous run, one to end it

- **Kind:** local.
- **Idea:** a synchronous run ends in its first poll, yet takes its node's scheduling lock five
  times (§2): once when released, once to start, twice in `after_poll`, once in `finalize`. Two
  changes bring that to two. (a) When `decide` readies a node whose run the current thread will poll
  on the fast path, take over the entries and fill the `RunSlot` in that same section, so the queued
  state, the second lock and `start_run`'s empty drain disappear; the checks `start_run` makes
  (creator order, `batches = WHOLE`, ghosts, failing parents) move with it. (b) For a first poll that
  ended (`Outcome::Ended`) with no batch, do `after_poll`'s two sections and `finalize`'s in one:
  release the records, close the run, and gather one `Work`.
- **Code it changes:** `protocol/lifecycle.rs:10-115, 157-269, 314-378`, `protocol/propagate.rs:257-275`,
  `exec/fast_path.rs:87-120`, `run/future.rs:127-233`.
- **Where the time goes today:** §1.5–1.8: six own lock sections, three `Work`s and drains per run,
  and the reference counts each step takes to keep the node alive across the gap between sections.
- **Expected effect:** three of six lock sections and two of three `Work`s gone, with about ten
  refcount RMWs: perhaps 15–25% fewer instructions per node on `deep` at one and two CPUs, more with
  C3. Disproved if instructions per node fall by under 10%.
- **Guarantees at risk:** §7.3 item 1 (what a run start takes over), §7.2 Creator order and
  `batches = WHOLE` (decided at start today; a run started at its release is "under way" earlier, so
  a creator reached in between can no longer stop it), §11.4 step 1 ("a thread holds at most one
  scheduling lock at a time, except while creating a node or starting a run": starting under the
  release's section keeps to this), §11.4 step 6 (a run opens its children's entries before it closes its own: the
  merged end must release, drain, then close). The Scheduling model's actions stay as they are if
  each merged section is a sequence of modelled steps taken atomically, a refinement; the loom models
  must cover the merged start.
- **Cost to try:** medium to large: the run lifecycle is the most intricate code in the engine, and
  supersession and handovers pass through it.
- **Sources:** MV-RP, whose reevaluation is one locked step per node.
- **Decision:** *open*.

### C3: Fewer reference-count changes per node

- **Kind:** local.
- **Idea:** about 50 of a node's 84 RMWs are `Arc` and `Weak` count changes (§2). Most keep a node or
  an epoch alive between steps that a caller already keeps it alive across. Cut them: pass `&NodeRef`
  and `&Arc<Epoch>` where a caller holds one; in `frame`, keep each node once, not twice
  (`protocol/propagate.rs:26-27`); stop cloning the epoch for a token count of zero
  (`protocol/lifecycle.rs:356`, `graph/epoch.rs:121-124`); let `INLINE.next` hold strong references,
  or the release's own upgrade, rather than downgrading and upgrading again
  (`exec/fast_path.rs:237, 96`); drop the `RunFuture` round trip on the fast path (`run_here` clones,
  downgrades twice, upgrades and clones again, `graph/node.rs:129-137`, `run/future.rs:135-139`);
  give `Frame` a borrowed run target.
- **Code it changes:** `protocol/propagate.rs`, `protocol/lifecycle.rs`, `protocol/work.rs`,
  `exec/fast_path.rs`, `run/future.rs`, `context.rs:61-81`.
- **Where the time goes today:** §1.3–1.7: about 50 refcount RMWs per node, about twelve of them on
  the epoch's and the scope's shared counts, which contend in fan-outs.
- **Expected effect:** 15–25 fewer RMWs per node: perhaps 10–15% per node on `deep` at one CPU, and
  more on `broad` and `diamonds` at two, where the shared counts contend.
- **Guarantees at risk:** §10.1 (a run task drops every strong reference to its node before its
  tokens close; references taken from weak lists drop after every lock is released), §11.4 step 4
  ("holds the runs it keeps by weak reference until it polls them") if `INLINE.next` holds strong
  ones. Reference counts are outside loom (§11.4 step 8), so the stress runs and Miri carry more of
  the checking.
- **Cost to try:** small to medium: mechanical, but every removed clone needs an argument for why the
  referent outlives the borrow.
- **Sources:** none beyond the code.
- **Decision:** *open*.

### C6: No allocation per synchronous run

- **Kind:** local.
- **Idea:** remove two of a node's three allocation pairs. The `RunControl` is allocated per run
  (`run/future.rs:61`) though a synchronous run on the fast path never parks, yields or creates
  through a yielder: reuse a per-node control reset at start, or one per thread for inline runs, and
  have it borrow the scope rather than clone `Scope` `Arc`s twice (`run/control.rs:26-27`,
  `protocol/lifecycle.rs:83`). Give `Work::spawns` a thread-local spare like `releases`
  (`protocol/work.rs:79-121`), or let `decide` hand a single readied node over without a vector.
- **Code it changes:** `run/control.rs`, `run/future.rs:49-65`, `protocol/lifecycle.rs:82-101`,
  `protocol/work.rs:98-121`, `exec/fast_path.rs:195-201`.
- **Where the time goes today:** §1.5 and §1.6: two allocation pairs, and four RMWs per run on the
  `Scope`'s count, which every run of the scope shares. `docs/BENCHMARKS.md:83` counts 3.2
  allocations per run.
- **Expected effect:** 1.2 allocations per run instead of 3.2, and four fewer RMWs on a shared line:
  perhaps 5–10% per node, more with the system allocator than with mimalloc, and more on two CPUs in
  fan-outs.
- **Guarantees at risk:** §7.3 item 4 (a superseded run's cancel flag must not reach its successor; a
  reused control needs a run id check on every flag read), §11.3 (the scope a run's writes belong
  to); the loom models of supersession.
- **Cost to try:** medium for the `RunControl`; small for the spawns vector.
- **Sources:** none beyond the code.
- **Decision:** *open*.

### C7: A lighter value cell and publish

- **Kind:** local.
- **Idea:** three changes, separable. (a) Read the comparator without the `equals` mutex
  (`graph/node.rs:86-88`): keep a plain function pointer apart, or the comparator in an `ArcCell`,
  since only a reclaiming creation replaces it. (b) In `publish` and `write`, compare against the
  value in place (`ArcCell::with`) instead of `load_full`'s clone (`run/future.rs:262`,
  `handles.rs:168`). (c) Reuse the value's allocation: under the cell's write lock, when the cell
  holds the only reference (`Arc::get_mut` succeeds) and the type drops inline, assign the new value
  in place instead of allocating a fresh `Arc` and freeing the old one. A `Ref` a reader still holds
  keeps the count above one, so it never sees the value change. (c) needs (b), whose clone would
  otherwise hold the count at two.
- **Code it changes:** `graph/node.rs:84-97, 185-222`, `run/future.rs:257-273`, `handles.rs:154-189`,
  `sync.rs:193-241`.
- **Where the time goes today:** §1.1 and §1.7: per publish, four lock acquisitions (write lock, the
  cell twice, the comparator's mutex), an `Arc` clone and drop, an allocation and a free; per parent
  read, four RMWs, which this leaves alone.
- **Expected effect:** (a) and (b): about four fewer RMWs per publish, 2–4%. (c): one fewer
  allocation pair per publish when nothing holds the old value, as on a chain read only by its child's
  body, perhaps 3–8% depending on the allocator; nothing for types with drop glue.
- **Guarantees at risk:** §6.4 and §10.1 Keyed nodes (a reclaim replaces the comparator), §10.3 (values
  with drop glue still drop off the protocol, so (c) is only for types that drop inline), §3.3 (a `Ref`
  is left as it is by later writes: kept, since a held `Ref` blocks the reuse), §11.4 step 1 (the value
  cell's lock is taken last). §11's Reads text is unchanged.
- **Cost to try:** small for each part.
- **Sources:** the copy-on-write idiom of `Arc::make_mut`; the spec's own arc-swap measurement (§11).
- **Decision:** *open*.

### C8: Hot and cold halves of the node record

- **Kind:** local.
- **Idea:** order the fields a write touches (`phase`, `version`, `runs`, the scheduling lock with
  `entries`, `run`, `queued`, `ran_at` and `subscribers`, the value cell, `write`, `body`, `equals`)
  into two or three lines at the start of the node, and move rarely used state out of `Sched` and
  `Header` into a box allocated on first use: `handover`, `generation`, `keyed`, `holdover`,
  `root_lineage`, `gated`, `suppress_in`, `rate`, `trace` and most of `Lifetime` and `KeyedState`.
  Guard the empty checks with one flag so `take_generation` and `wake_gated` touch nothing when there
  is nothing. Give the `Arc` count a line apart from fields other threads read.
- **Code it changes:** `graph/sched.rs:23-63, 157-168`, `graph/header.rs:46-130`,
  `graph/node.rs:74-82`, `protocol/work.rs:235-237`.
- **Where the time goes today:** §1.11: about 8–12 lines and four separate allocations touched per
  node, of a record of about 15 lines; on two CPUs, each line framing writes crosses cores twice per
  write.
- **Expected effect:** fewer lines per node: small on one CPU (a few %), perhaps 10–20% on two CPUs
  unless C1 removes the migration first. Disproved if two-CPU times do not move.
- **Guarantees at risk:** none; spec text is unaffected.
- **Cost to try:** small to medium: field moves, `size_of` assertions, and the boxed rare state.
- **Sources:** hot/cold splitting and false-sharing avoidance (e.g. the Linux kernel's
  `____cacheline_aligned` grouping of hot fields).
- **Decision:** *open*.

### C10 (weaker): Token opens reserved in chunks during a framing walk

- **Kind:** local.
- **Idea:** a framing walk opens one token per node with two SeqCst RMWs on the epoch's `own` and `sub`
  (`graph/epoch.rs:250-253`). Reserve them in chunks instead (add 64 at a time, return the unused
  ones when the walk ends), so the count is never below the entries actually open.
- **Code it changes:** `protocol/propagate.rs:21-60`, `graph/sched.rs:242-249`, `graph/epoch.rs`.
- **Where the time goes today:** §1.3: two RMWs per framed node on lines every node of the epoch
  shares.
- **Expected effect:** about two RMWs per node fewer, 1–3%; more on two CPUs in fan-outs where
  workers open entries in one epoch at once. Weaker because the saving is small.
- **Guarantees at risk:** §11.4 step 6 says opens stay one at a time because a disposal may close an
  entry's token while a walk is under way; a reservation keeps the count at or above the true number,
  which is what that rule protects, but the epoch-accounting part of the Scheduling model must say so.
- **Cost to try:** small, plus the TLA+ change.
- **Sources:** timely dataflow's batched progress updates, which the spec cites for its accounting.
- **Decision:** *open*.

### C11 (weaker): A fast-path budget that does not spawn when nothing waits

- **Kind:** local.
- **Idea:** past 32 runs the fast path gives the next run a task of its own (§1.10). When the worker
  has nothing else queued, continue in the same task instead, still bounded by time; spend the
  budget through tokio's cooperative budget so other tasks keep their turn.
- **Code it changes:** `exec/fast_path.rs:23-34, 99-112, 282-301`.
- **Where the time goes today:** three spawns per write on `deep`, about one per 33 nodes.
- **Expected effect:** about 3–6% on `deep`; nothing on short graphs. Weaker because it is small, and
  tokio does not expose whether its local queue is empty.
- **Guarantees at risk:** §11.4 step 4's budget (32 runs, 50 µs) and the fairness it gives other
  tasks on the worker.
- **Cost to try:** small.
- **Sources:** tokio's `coop` budget.
- **Decision:** *open*.

## 7. Not pursued

- **Writer sets** are vectors cloned into every entry, record and release (`graph/sets.rs:8-56`); they
  allocate only when a body writes, so no `crates/compare` case pays them. A shared or inline set
  would help write-heavy graphs, not these benchmarks.
- **The version clock** is one padded `AtomicU64` (`graph/ids.rs:172, 200-207`), one RMW per publish;
  `docs/BENCHMARKS.md:71` finds its contention mild at four writers. Per-thread clocks would change
  §11.4 step 5's argument for no gain visible here.
- **Node creation** (about 15 µs) goes through `expand/create.rs:146-321`, linking and the first run;
  its first run pays the per-run costs above, so C2, C3, C6 and C7 apply to it too. It was not
  followed further.
