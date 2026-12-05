<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `emit-once`: an emit allocates once, and only for a value that changed (R1)

Branch `research/rc3-optimizations/emit-once`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

An emit boxes its value in an `Arc<dyn Any>`; landing downcasts it, unwraps it and boxes it again in an
`Arc<T>`, and the output's comparator then finds most emits equal and drops the new box. `cell-outputs`
emits all 32 outputs every run, 31 of them equal: `outputs: emit and land` is 25 241 of its 92 261
instructions, and it allocates 89 times per iteration against `cell`'s 18 ([profile](../survey/profile.md),
finding 3).

Landing the emitted box as it is (`Arc::downcast` gives the `Arc<T>`), and comparing with the output's
value at the emit, so that an equal emit is never boxed or recorded, leaves one allocation per changed
output and a compare per equal one.

- **Moves:** `cell-outputs` −15 to −20 k instructions per iteration, and about 25 allocations instead of
  89; it then costs less than `cell`. Time down by about the same share. `store-outputs` (writes of
  source outputs, which never emit) and the cases without outputs within ±0.5%.
- **Disproved if** `cell-outputs` saves less than 10 k instructions per iteration.

## Design

- `graph/outputs.rs`:
  - The sink a run enters around each poll of a host-node's body holds, besides the emits, the
    host-node itself when it is a derived host-node. `emit` reaches the output's typed cell through it
    and compares the value with the output's current one, on a clone of that and under a closure guard,
    as the land does. An emit its comparator finds equal is dropped there, in the body, unless the
    output's first emit must land whatever `equals` says (rule 5) or the poll already recorded an emit of
    that output, whose land the later emit must be compared with.
  - Every other emit is recorded as before, boxed once. `OutputCell::land` takes the `Arc<T>`, compares
    it under the write lock as now, and lands it as it is; an equal one goes back to be dropped off the
    protocol, as now.
- Why only a derived host-node compares at the emit: its outputs change only by the items of its
  current run. A source output can be written from outside between the emit and the poll's end, where
  the emit commits (rule 4, Case CB), so a source host-node's emits are all recorded and compared at the
  land, as now; they still allocate once.
- `run/future.rs`, `expand/hosts.rs`: the sink is entered with its host-node, or none.

## Guarantees

- Kept: spec §3.7 rule 2 (emits publish at the poll's end as one item; a superseded run's are discarded),
  rule 3 (an equal emit changes nothing), rule 4 (of a write and an emit, the later to commit is kept:
  a source host-node's emits are compared at the land, under the write lock), rule 5 (pending until
  emitted a different value; the first emit of an always-emitted output lands whatever `equals` says),
  §11.4 step 5 (an output's value and its stamp land under the write lock, in the order they do now),
  §10.3 (a displaced value drops off the protocol).
- Changed, not weakened: a derived host-node's comparator runs in its body's poll, outside the write
  lock, rather than under it at the land. A comparator that panics fails the run as a panicking body
  does, before anything publishes; at BASE it failed the run part-way through the land.
- The argument that nothing changes a derived host-node's output between the emit and the land: a write
  needs a `SourceNode` or a `Setter`, which a derived output never has, and the land of any run other
  than the current one is discarded under the write lock (`runs` moved past it when the current run
  started). A test checks a poll that emits an output twice, equal then different and different then
  equal.

## Results

Engine commit `e02a5c7`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc's allocator).

**Gate.** `check.py full` on `e02a5c7`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 354 tests, the 69 loom models with and without the fast path, tools, spec citations, access
names, mypy: all pass. TLC on the outputs models, whose spec this change leaves as it is:
`MCOutputsFail` 2 352 states, depth 27; `MCOutputsFeed` 613 346, 49; `MCOutputsWhole` 45 073, 33; every
count as recorded.

Three edge tests are new (`crates/test/tests/edge/outputs.rs`); each passes at BASE, so they pin what
BASE does:

- `the_later_of_two_emits_of_an_output_in_a_run_is_kept`: an emit different and then one equal to the
  value before the run (the output passes the first and ends at the second, and its reader runs), one
  equal and then one different, one equal twice. It fails if an emit is compared with the output's value
  while an earlier emit of the same poll is recorded (the `recorded` mask taken out).
- `an_output_emitted_its_init_stays_pending`: rule 5, through emits that go unrecorded.
- `an_emit_replaces_a_write_made_before_its_poll_ended`: a source host-node's async block emits a value
  equal to its output's, and a write lands before the poll ends; the emit, committing later, is kept
  (rule 4, Case CB). It fails if source host-nodes compare at the emit too.

Both mutations are candidates for kept mutations when this is adopted.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | emit-once | change |
|---|---:|---:|---:|
| deep | 431 191 | 431 446 | +255 (+0.1%) |
| broad | 4 248 708 | 4 252 295 | +3 587 (+0.1%) |
| diamonds | 155 919 | 156 122 | +202 (+0.1%) |
| tree | 44 944 | 44 957 | +13 (+0.0%) |
| avoidable | 10 064 | 10 048 | −16 (−0.2%) |
| create | 49 793 322 | 49 715 398 | −77 924 (−0.2%) |
| store | 58 418 | 58 446 | +28 (+0.0%) |
| store-all | 558 115 | 558 274 | +159 (+0.0%) |
| store-split | 32 397 | 32 294 | −103 (−0.3%) |
| store-projections | 192 498 | 192 605 | +107 (+0.1%) |
| store-create | 2 302 062 | 2 277 394 | −24 668 (−1.1%) |
| cell | 65 726 | 65 553 | −172 (−0.3%) |
| store-outputs | 62 004 | 62 372 | +368 (+0.6%) |
| **cell-outputs** | **92 349** | **74 049** | **−18 300 (−19.8%)** |

- Attributed with `survey/profile_run.py` and `survey/callgrind_cost.py` on `cell-outputs` (a second
  callgrind run: 92 389 → 73 619): `outputs: emit and land` falls from 25 212 to 7 196 per iteration, and
  the allocator's instructions from 15 684 to 3 733; no other phase moves by more than 200. Of what is
  left, `emit` is 6 277 inclusive for 32 emits, about 196 each, of which the comparison at the emit
  (`OutputCell::unchanged_by`) is 2 432; the land of the one changed output and the host-node's own value
  is `publish_host`'s 1 072.
- `store-outputs` (+0.6%) writes a source output, which this change leaves on its old path but for
  `land` boxing before it compares; the profiling run counted 61 481 against 61 501 (+20), so the +368 is
  callgrind's spread on that case, which is about 1% between runs (BASE's own count was 62 500, 61 838 and
  62 004 in this round's three runs). `store-create` moves by its usual 1%.

**Time** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs):

| case | CPUs | BASE median [fastest–slowest] | emit-once | ratio | allocations |
|---|---:|---|---|---:|---|
| **cell-outputs** | 1 | 12.81 µs [12.73–13.96] | 10.57 µs [10.39–12.12] | **0.83** | 89.0 → 20.0 |
| cell-outputs | 2 | 13.50 µs [13.08–31.78] | 11.01 µs [10.63–17.96] | 0.82 ≈ | 89.1 → 20.1 |
| store-outputs | 1 | 8.95 µs [8.83–12.47] | 8.95 µs [8.85–9.69] | 1.00 ≈ | 17 → 17 |
| cell | 1 | 10.12 µs [10.02–11.14] | 10.06 µs [10.00–11.16] | 0.99 ≈ | 18 → 18 |

`cell-outputs` at one CPU is a difference by the overlap rule, and the instructions move the same way;
at two CPUs one slow BASE sample (31.8 µs) widens its range over the branch's. Its p99 at one CPU falls
from 28.5 to 24.9 µs. Every other case is within noise, with its allocations unchanged.

## Conclusion

**Adopt.** The hypothesis holds: `cell-outputs` saves 18 300 instructions per iteration, in the −15 to −20 k
expected and well past the 10 k that would have disproved it; its allocations fall from 89 to 20 per
iteration, and its time by 17% at one CPU, a difference by the protocol's rule. A derived host-node's
equal emit now costs about 200 instructions, against about 790. HYPOTHESES.md's further expectation, that
`cell-outputs` would then cost less than `cell`, does not hold: 74 049 instructions and 10.6 µs against
65 553 and 10.1 µs. What is left above `cell` is mostly the 32 emits themselves (6 277): a thread-local
borrow, a type check and a clone of the output's value for each compare.

For the maintainer:

- A derived host-node's comparator now runs in its body's poll, outside the write lock; a source
  host-node's still runs at the land, under it. Spec §3.7 does not say where `equals` runs; if it should
  say that it runs in the body for derived host-nodes, the rule 3 text is where.
- An `emit` inside an `equals` comparator, which BASE never supported (the sink is gone by the land),
  now panics with its own message rather than falling through to "works only in the body".
- The argument that no write comes between a derived host-node's emit and its land rests on its outputs
  being `DerivedNode`s, with no `Setter`; a future API that lets a derived output be written (lithion's
  access module, a reflow of an output) would have to send such a node down the source host-node's path.
