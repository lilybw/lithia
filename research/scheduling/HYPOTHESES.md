<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Candidates for cutting scheduling overhead, from phase 1 (see [PROTOCOL.md](PROTOCOL.md)). Three
reports in [`survey/`](survey) produced them:

- [the profile](survey/profile.md), P1–P12;
- [the code review](survey/code.md), C1–C11;
- [the literature survey](survey/literature.md), L1–L8.

Where they overlap, they are merged here into one hypothesis that cites each source. The source ids
lead to the detail: the evidence, the expected effect and the spec sections at risk. Each entry
carries a proposed decision for the culling in phase 2; the maintainer accepted every proposal on
2026-11-30, as each **Decision** records.

## What phase 1 found

- **A write crosses threads twice.**
  - What happens: the first run is spawned onto a worker, and the last token wakes the writer. With
    two or more workers, tokio also wakes a second worker for nothing.
  - What it costs: on the 2-core container, about 37 µs per write, plus 0.2–0.4 µs per node that
    both threads touch.
  - Why it matters: it is why synchronous work is twice as fast on 1 CPU as on 2 (deep 95 against
    185 µs). Two workers sharing one CPU cost the same as one. (Profile §2, code review finding 1.)
- **A run costs about 8 000 instructions, whatever the graph's shape.** The body is about 10 of them.
  - Nothing dominates. About a fifth goes to bookkeeping on empty collections.
  - A run also makes about 94 locked instructions, 3.7 allocations and 12.5 memory copies, and takes
    about 12 locks.
  - A node settled unchanged costs about 1 600 instructions. (Profile §3–4, code review's per-node
    table.)
- **Framing never stops early.** Below a reader that keeps its value, every node is still framed and
  settled, at about 1 µs each. Sycamore walks the same region in 744 ns in all, so the cost lies in
  lithia's per-node bookkeeping (two locks, an entry and two `Arc` clones), not in the walk itself.
  Solid 2.0 has dropped its framing-like pass for a height-ordered heap. (Literature §2, findings
  1, 2 and 4.)
- **Wide steps go parallel eagerly.** Cheap runs are spread across workers when they are ready.
  `broad` gains nothing from a second worker (1 093 against 1 042 µs) and uses 70% more CPU per node.
  Heartbeat scheduling, Rayon, oneTBB's bypass and Noria all create parallelism lazily instead.
  (Literature §5, profile §4.)
- **`create` is a lifetime cost.** 33 600 of 50 400 instructions per node go to a support sweep for
  each dropped handle. At 2 CPUs, the creating thread and the drop thread also block each other.
  (Profile §5.)
- **`instructions.py` over-counts some spawns.** Under valgrind, the fast path's 50 µs budget runs
  out after about 4 runs, so callgrind sees more task spawns than a native run makes: about +3% on
  `deep` and +11% on `broad`. Judge ideas that cut locked instructions or cross-core traffic by time,
  not by instruction counts.

## Summary

| id | hypothesis | sources | expected effect | risk | cost | proposed |
|---|---|---|---|---|---|---|
| H1 | The writer runs what its write readies | P1, C1, C11 | 2 CPUs near 1-CPU times on synchronous cases (−50–80%) | low: which task polls a body | small–medium | **go** |
| H2 | Create parallelism lazily: cheap steps stay on one thread | P7, C5, L2 | diamonds and broad at 2+ CPUs −20–40%; `parallel` unchanged | low: dispatch policy only | small–medium | **go** |
| H3 | Measure the floor: one ordered sweep, no ordering guarantees | L4, C9 | decides whether H11 is worth its cost | unsound, measurement only | small–medium | **go** (measurement) |
| H4 | Skip bookkeeping on empty collections | P2 | −15–20% instructions per run | none intended | small | **go** |
| H5 | One lock section to start a synchronous run, one to end it | P3, C2 | −12–25% per run on top of H4 | medium: §7.3 order of steps | medium–large | **go**, after H4 |
| H6 | Fewer reference-count changes and locked instructions | C3, P4 | −10–25% per run in time, little in instructions | §10.1 lifetimes, orderings | medium | **go** |
| H7 | No allocation per synchronous run, a lighter publish | P8, C6, C7 | −5–10% per node; more on many cores | §7.3 cancel flags | small–medium | **go** |
| H8 | A direct loop for unchanged releases | P6 | avoidable −35–50% instructions | low: same protocol steps | medium | **go** |
| H9 | No writes to lines every run of a write shares | P5 | broad at 2+ CPUs −25–40% | §11.4 step 1, `Ref` | medium–large | *later*: measure on many cores first |
| H10 | Hot and cold halves of the node record | C8 | 2+ CPUs −10–20%, unless H1 removes the migration | none | small–medium | *later*: after H1 |
| H11 | Replace framing: a height-ordered frontier and join counters | L1, L3, C4, P12, L5 | avoidable −80%; deep −25–40% instructions | high: §7.2's framing, Case T, BV, N | large | *later*: after H3 |
| H12 | Batch token changes per thread or per walk | L6, C10 | under 5% at 2 CPUs; more on wide fan-outs at many cores | §11.4 step 6, needs TLA+ | small + TLA+ | *later* |
| H13 | Cheaper support checks for chains built handle by handle | P9 | create −50–65% | §10.1, lifetime models | medium | *later*: a lifetime round |
| H14 | Cached propagation plans for stable regions | L7 | framing cheaper on stable graphs | low | medium | *dropped*: H11 covers it better |
| H15 | Poll-boundary batches in plain tokio tasks | L8 | writes from plain tasks about 3.7× cheaper | behaviour change (§6.2), `tokio_unstable` | small | *later*: an API decision, not overhead |
| H16 | No framing walk below a node whose downstream has no diamond | C4, H3, H8 | avoidable from linear in the region to constant (ceiling −90%); chains −5% | high: §7.2, Case N, §11.4 steps 2, 4, 6, 7 | large | **go** (added 2026-11-30) |
| — | Frame on a worker; spin before parking | P10, P11 | — | — | — | *dropped* (profile): H1 does more; spinning burns a core |

Proposed order:

1. **Wave 1, small and independent:** H3 (the floor, measurement only), H1, H2 and H4. These run in
   parallel: H1 and H2 touch dispatch, H4 touches bookkeeping, and H3 runs on its own.
2. **Wave 2, on what wave 1 shows:** H5, H6, H7 and H8.
3. **Then combinations,** and H11 if H3 shows that ordering is where the cost lies.

## Entries

### H1: The writer runs what its write readies

- **Idea:** `flush` (and the end of a writing task's poll) runs the synchronous runs its own write
  readies, through the fast path, instead of spawning the first onto a worker and sleeping until the
  last wakes it. A variant hands a whole delivery to one worker. Lift the fast path's 32-run / 50 µs
  budget while the writer waits, so a chain is not handed off midway (C11).
- **Evidence:** the profile measured two hand-offs per write, about 37 µs at 2 CPUs, against
  95 µs for the whole of `deep` on one CPU. Pinning the writer and the worker to one CPU removes the
  penalty.
- **Expected effect:** at 2 CPUs, synchronous cases close to their 1-CPU times. Profile estimates:
  avoidable 84 → about 22 µs, tree 57 → about 10 µs. With P1's budget change, deep 185 → about
  80–95 µs. At 1 CPU, a few µs less per write. `parallel` is unchanged. Disproved if 2-CPU `tree` and
  `avoidable` fall by less than 30%.
- **Guarantees at risk:** none of the results. §11, §11.2, §11.3 and §11.4 step 4 describe which
  tasks may run a body; the writer's thread is `block_on`'s and has no tokio task id. `Scheduling.tla`
  models the fast path's task boundaries.
- **Cost to try:** small to medium: `api::flush`, `TaskFuture::poll`, `exec/fast_path.rs`, and loom
  both ways.
- **Sources:** P1, C1, C11. Literature §5: run-to-completion (Noria's thread domains, Excel's child
  chains).
- **Proposed:** go. **Decision:** *go* (2026-11-30): wave 1, `research/scheduling/writer-runs`.

### H2: Create parallelism lazily: cheap steps stay on one thread

- **Idea:** a step that readies several runs keeps them on the current thread. It promotes work to
  other workers only once the step has run for longer than a heartbeat, or when a node's measured
  body time says it is heavy.
- **Evidence:**
  - `diamonds` spawns about 10 tasks per write at 2 CPUs; `broad` spawns 63.
  - `broad` gains nothing from a second worker but uses 70% more CPU per node.
  - Heartbeat scheduling bounds overhead at 1 + τ/N, with τ ≈ 1.5 µs and N = 30 µs.
- **Expected effect:**
  - At 2 CPUs: diamonds −20–25% alone, about −70% with H1; broad CPU −35–40%.
  - `parallel` and the `width` series stay within noise. If they slow down, the hypothesis fails.
- **Guarantees at risk:** none of the results. §11.4 step 4's packing rule and §11.2 describe the
  policy. Fairness for heavy bodies must stay.
- **Cost to try:** small to medium: `exec/fast_path.rs` and `exec/spawn.rs`, possibly a duration
  field in the header, and loom.
- **Sources:** P7, C5, L2. Literature §5: heartbeat scheduling (PLDI 2018), Rayon `join`, oneTBB's
  bypass.
- **Proposed:** go. **Decision:** *go* (2026-11-30): wave 1, `research/scheduling/lazy-parallel`.

### H3: Measure the floor: one ordered sweep, no ordering guarantees

- **Idea:** two measurement-only builds:
  - an epoch run as one topological sweep on one thread (C9);
  - propagation without the framing and ordering machinery (L4).

  They show how much of today's cost a thread-safe engine must pay anyway, and how much is ordering.
- **Evidence:** framing and release cost about 1 µs per node, while Sycamore walks a whole region in
  under 1 µs.
- **Expected effect:**
  - If deep and avoidable fall by less than 20% in instructions, H11 is not worth its cost; above
    50%, H11 comes first.
  - If the floor is near 0.2 µs per node, H5 to H7 are worth combining.
- **Guarantees at risk:** glitch freedom and pipelining are dropped by design. **Unsound,
  measurement only.**
- **Cost to try:** small to medium; no TLA+ work.
- **Sources:** L4, C9.
- **Proposed:** go, as a measurement. **Decision:** *go* (2026-11-30), as a measurement: wave 1, `research/scheduling/floor`.

### H4: Skip bookkeeping on empty collections

- **Idea:** guard the work done on empty collections: the three `Work` structs per run, and the
  generation and keyed-set handling when a run created nothing.
- **Evidence:** the profile attributes about a fifth of a run's 8 000 instructions to it.
- **Expected effect:** −15–20% instructions per run (8 000 → about 6 500) on deep, broad, diamonds
  and tree; −10–18% in time at 1 CPU. Disproved if deep falls by less than 800 instructions per
  node.
- **Guarantees at risk:** none intended. §10.1 (generations) and §11.4 step 1 (work done after
  unlocking): the order of that work is kept.
- **Cost to try:** small: local guards in `graph/sched.rs`, `expand/keyed.rs`, `protocol/work.rs`,
  `context.rs` and `run/control.rs`.
- **Sources:** P2.
- **Proposed:** go. **Decision:** *go* (2026-11-30): wave 1, `research/scheduling/empty-bookkeeping`.

### H5: One lock section to start a synchronous run, one to end it

- **Idea:** a synchronous run's start and end each become one section under the node's scheduling
  lock, instead of six sections in all and three `Work` structs.
- **Expected effect:** −12–25% instructions per run on top of H4, at every CPU count, on deep, broad,
  diamonds and tree. Disproved if instructions per node fall by less than 10%.
- **Guarantees at risk:**
  - §7.3 items 1–2 (what a run takes over at its start).
  - Creator order and `batches = WHOLE`, decided at a run's start (§7.2).
  - §11.4 step 6 (children's entries open before the run's own close).

  The TLA+ steps get coarser, so the old models' counts should hold.
- **Cost to try:** medium to large: the run lifecycle is the most intricate code in the engine.
- **Sources:** P3, C2.
- **Proposed:** go, after H4. **Decision:** *go* (2026-11-30): wave 2, after H4.

### H6: Fewer reference-count changes and locked instructions

- **Idea:** remove `Arc`/`Weak` clones and drops where a borrow outlives the use, and find which of
  the roughly 94 locked instructions per run can go or become cheaper.
- **Expected effect:** time −10–25% per run at 1 CPU, more at 2+ CPUs where the lines are shared;
  instructions only −2–5%, so judge by timings. Disproved if deep at 1 CPU improves by less than 5%
  with locked instructions halved.
- **Guarantees at risk:** §10.1 (a strong reference is sometimes what keeps a node alive until its
  tokens close), §11.4 step 4 (runs held by weak reference) and step 5 (the clock). The loom models
  check the orderings.
- **Cost to try:** medium: many small sites, each needing an argument for why the referent outlives
  the borrow.
- **Sources:** C3, P4.
- **Proposed:** go. **Decision:** *go* (2026-11-30): wave 2.

### H7: No allocation per synchronous run, and a lighter publish

- **Idea:** recycle a run's `RunControl` and its spawns vector, and publish values more cheaply:
  fewer atomics, and reuse of the old value's allocation when nothing holds it.
- **Expected effect:**
  - 1.2 allocations per run instead of 3.2: −5–10% per node.
  - More with the system allocator and on many cores, where frees cross threads.
- **Guarantees at risk:** §7.3 item 4 (a superseded run's cancel flag must not reach its successor),
  §11.3, §6.4, and §10.3 (values with drop glue still drop off the protocol).
- **Cost to try:** small to medium.
- **Sources:** P8, C6, C7.
- **Proposed:** go. **Decision:** *go* (2026-11-30): wave 2.

### H8: A direct loop for unchanged releases

- **Idea:** when a release changed nothing, settle the nodes below it in one direct loop, with the
  same protocol steps, instead of one task step at a time.
- **Expected effect:** avoidable −35–50% instructions (162 000 → 90 000–105 000 per write), and about
  the same in time at 1 CPU. Other writes cut short by `equals` gain the same per settled node.
- **Guarantees at risk:** low. §7.2 (settling unchanged, one obligation per epoch) and §11.4 step 1
  (one scheduling lock at a time). The steps match today's, so the TLA+ models are unaffected.
- **Cost to try:** medium: `protocol/propagate.rs` and `protocol/work.rs`.
- **Sources:** P6.
- **Proposed:** go. **Decision:** *go* (2026-11-30): wave 2.

### H9: No writes to lines every run of a write shares

- **Idea:** stop every run writing to the cache lines all runs of a write share: the epoch's `Arc`
  and counts, the run's `Scope`, and the global clock. Use a new value cell, and close tokens per
  worker.
- **Expected effect:** broad at 2 CPUs −25–40% in wall time; diamonds −5–10%.
- **Guarantees at risk:** §11.4 step 1 (the value cell's lock), §5.2 and §6.1 (a read sees a
  published value), and `Ref`'s public behaviour.
- **Cost to try:** medium to large.
- **Sources:** P5.
- **Proposed:** later. It matters most at many cores, so measure the shared lines on a big machine
  first. **Decision:** *later* (2026-11-30): measure on many cores first.

### H10: Hot and cold halves of the node record

- **Idea:** move the fields a write touches into one or two cache lines, and box the rare state.
- **Expected effect:** a few % at 1 CPU; at 2 CPUs −10–20%, unless H1 already removes the migration.
- **Guarantees at risk:** none.
- **Cost to try:** small to medium.
- **Sources:** C8.
- **Proposed:** later, after H1. **Decision:** *later* (2026-11-30): after H1.

### H11: Replace framing with a height-ordered frontier and join counters

- **Idea:** give each node a height at creation; a node's parents never change, so heights stay
  valid. A write then queues only its direct readers into a per-epoch frontier ordered by height, and
  a node runs when its height comes up, with no downstream walk (L1).

  Smaller steps in the same direction:
  - lock-free join counters for a node's first epoch (L3);
  - no framing for regions without a diamond (C4);
  - lazy framing below single-parent nodes (P12);
  - ancestor signatures on top of L1 (L5).
- **Evidence:** framing costs about 1 µs per node and never stops early. Solid 2.0 replaced its
  equivalent with a height-ordered heap, and Incremental made the same move after its first version.
- **Expected effect:** avoidable −80% or more; deep, diamonds and tree −25–40% instructions.
- **Guarantees at risk:** high.
  - §7.2: framing, release counting, one obligation per epoch (Case T).
  - `batches = WHOLE` (Case BV).
  - Nodes created under a region mid-propagation (Case N).

  It needs new TLA+ actions behind a constant, with the old models keeping their counts.
- **Cost to try:** large.
- **Sources:** L1, L3, C4, P12, L5. Literature §2 (Incremental, Solid 2.0) and §1 (FrameSweep: lazy
  framing "only shifts" the cost).
- **Proposed:** later: only if H3 shows that ordering is a large part of the cost. **Decision:** *later* (2026-11-30): after H3.

### H12: Batch token changes per thread or per walk

- **Idea:** reserve token opens in chunks during a framing walk (C10), or accumulate token changes
  per thread (L6).
- **Expected effect:** under 5% at 1–2 CPUs; more on wide fan-outs at many cores.
- **Guarantees at risk:** §11.4 step 6. A disposal may close a token mid-walk, which is why batched
  opens were not done before. `flush` must never return early. Needs a TLA+ change.
- **Cost to try:** small, plus TLA+.
- **Sources:** C10, L6.
- **Proposed:** later. **Decision:** *later* (2026-11-30).

### H13: Cheaper support checks for chains built handle by handle

- **Idea:** avoid a support sweep of 64 predecessors for every dropped handle while a chain is
  built.
- **Expected effect:** create −50–65% at 1 CPU; more at 2 CPUs if the drop-thread contention goes
  with it.
- **Guarantees at risk:** §10.1 (support is exact), and the lifetime TLA+ models.
- **Cost to try:** medium.
- **Sources:** P9.
- **Proposed:** later: lifetime work, for its own round. Confirm the drop-thread contention first.
  **Decision:** *later* (2026-11-30): a lifetime round.

### H14: Cached propagation plans for stable regions

- **Sources:** L7.
- **Proposed:** dropped. H11 removes the walk the plans would cache, and the plans add invalidation
  work wherever bodies rebuild their children. **Decision:** *dropped* (2026-11-30): H11 covers it.

### H15: Poll-boundary batches in plain tokio tasks

- **Idea:** writes from plain tokio tasks are batched at poll boundaries, as lithia tasks' writes
  already are.
- **Expected effect:** such writes about 3.7× cheaper. The compare cases do not move.
- **Guarantees at risk:** a behaviour change to §6.2 (batch boundaries). It depends on
  `tokio_unstable`.
- **Sources:** L8.
- **Proposed:** later: an API decision rather than scheduling overhead. **Decision:** *later* (2026-11-30): an API decision.

### H16: No framing walk below a node whose downstream has no diamond

- **Idea:** C4 from the code review. Each node keeps a monotone flag, "no diamond below me", cleared on
  the common ancestors when a node with several parents is linked. A write below such a node frames
  nothing; entries open when a release carrying a change arrives, and a release that changed nothing
  stops the walk at once.
- **Evidence:** H8 left `avoidable` linear in the region below an unchanged reader, about 1 µs per
  node. H3's `unordered` build, without framing anywhere, took `avoidable` to 15 698 instructions per
  write (−90%) and 3.4 µs at 1 CPU: the ceiling for this idea.
- **Expected effect:** writes cut short by `equals` cost a constant instead of a walk of the region
  below; chains, fan-outs and trees about −5%; `diamonds` unchanged.
- **Guarantees at risk:** §7.2's framing, §7.1, §11.4 steps 2, 4, 6 and 7, and Case N: framing is also
  how a node created mid-write learns which epochs its parents still owe, so a join linked under an
  unframed region could run between one parent's change and the other's.
- **Cost to try:** large. New TLA+ actions behind a constant, a loom model of a join linked under an
  unframed region, and §7.2 rewritten on adoption.
- **Sources:** C4, H3 (`floor`), H8 (`settle-loop`).
- **Decision:** *go* (Lily, 2026-11-30): a dedicated experiment, free to try any way of keeping Case N
  sound.
