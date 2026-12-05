<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `plain-call`: a synchronous body runs as a plain call, not a polled future (O3)

Branch `research/rc3-optimizations/plain-call`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

A synchronous body cannot suspend, yet each of its runs on the fast path is built and driven as a
future: `Open::run_as` calls `AnyNode::run_here`, which builds a `RunFuture` (its control renewed, a
frame, the runtime's key), polls it through `RunFuture::poll_with` (a drop gather, an attempt to open
the fast path, which is open already, `close_later`) and `poll_run` (the run's state machine, a
downcast of the node to its value type, the body cloned out of its slot under `catch_unwind` inside one
frame entry, the body called under `catch_unwind` inside a second, `pause` and `Paused`'s drop), then
takes the ended control back out of the future. The [profile](../survey/profile.md) puts the fast path
and run tasks at 23–33% of every synchronous case's instructions (19% on average across the cases, the
[hotspots](../survey/hotspots.md)), run start at 6% and poll scaffolding at 6% on average: about
1 300–1 700 instructions per run.

Calling a synchronous body directly in the host's loop (start the run, call the body, end the run),
with the future kept for async bodies and generators, removes the future's construction, the second
frame entry and `catch_unwind`, the drop gather and the open attempt per run, the downcast and the state
machine.

- **Moves:** instructions per run on `deep`, `broad`, `diamonds`, `tree` and `store-all`, −20–30%;
  time down with them on one CPU. `create`, `store-create` and the cases dominated by releases or
  framing (`store`, `cell`, `avoidable`) by less, as their runs are a smaller share.
- **Disproved if** `deep` falls by less than 10% per run.
- **Caveat, known before measuring.** Part of the "fast path and run tasks" phase under callgrind is
  tokio's spawning and polling of runner tasks: under valgrind the fast path's 50 µs slice runs out
  after a few runs (PROTOCOL.md, "What instruction counts miss"), so callgrind sees more hand-ons than a
  native run makes. A plain call does not remove those.

## Design

- `AnyNode::run_here` (`graph/node.rs`) runs a node whose body is synchronous (`Header::sync_body`, which
  every run the fast path holds has) through a new `Node::run_plain` (`run/future.rs`); other nodes keep
  `RunFuture`.
- `run_plain` takes the control the run before it left (or makes one) and a frame, as `RunFuture::new`
  does; starts the run with `protocol::start_run`; clones the body out of its slot; enters the frame
  once and, with the fast path paused, calls the body under `catch_unwind`, then publishes its item
  (or a host-node's item and emits) under a second `catch_unwind`, as `poll_run` does; drops the body's
  clone; ends the run with `end_poll` (the one-section `end_first_poll` where it applies); hands its
  tokens to the fast path's list, which closes them when the host's poll ends; and returns the reset
  control for the next run.
- A body slot found empty after the start (a disposed node) ends the run with nothing, as `prepare`'s
  `Done` does. A body found not synchronous (none is, today: a site makes one kind of body, and a keyed
  reclaim replaces a body with one from the same site) falls back to the future, which is given the run
  already started: a new `RunState::Started` makes `poll_run` skip `start_run` and prepare the body.
- The drop gather moves from each run to the host: a run or runner task gathers around its whole poll
  already; `Writer::poll` (a `flush` running its own write's runs) gathers around its loop.
- Unchanged: the queue of weak references, the budget, hand-ons, the first run of a run task (polled as
  a future, since that task exists anyway), async bodies and generators.

## Guarantees

- §7.3 items 1–2 and 4: kept. The run starts and ends through the same protocol calls in the same order
  (`start_run`; the body; delivery and release through `end_poll`), and the item is published by
  `Node::publish` or `publish_host`, which check the cancel flag and the run counter under the write
  lock, so a run superseded while its body runs still publishes nothing. The control is reused only
  through `Arc::get_mut` and `RunControl::reset`, as now.
- §9.1: kept. The body is called under `catch_unwind`, and so is publishing; a panic in either fails the
  node through `after_poll`, and the batch recorded before it is delivered.
- §11.4 step 4: kept. The same three hosts run synchronous runs, in a loop, not by recursion, with no
  lock held while a body runs; the fast path is still paused while the body runs, so the runs the host
  holds wait in the saved fast path, and a run's tokens still close when the host's poll ends, after its
  node's references are gone (§10.1, step 6).
- §11: kept. A body still runs in the host's task with its frame current; it still has no task identity
  of its own, and bodies still never wait on each other outside the graph (the pause).
- §10.3: drops a run defers are queued when the host's poll ends rather than when each run ends; a
  writer's runs, which gathered per run, now gather per poll as a runner's do.
- TLA+: no step the Scheduling spec models changes (a run's start, body, delivery, release and the fast
  path's token closes at the task's poll end stay where they are), so the specs and their counts are
  unchanged.

## Results

Engine commit `89654f6`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc's allocator), both harness binaries built with line
tables (`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`) so the profiles below are of the timed builds.

**Beyond the pre-registered design.** The first build, the design as written, cut `deep` by 9.8% of its
instructions (431 236 → 388 842); its profile showed the scaffolding left around the call, which four
small changes then removed:

- `pause` closes the fast path by clearing its flag, leaving the runs and tokens the host holds where
  they are; `open`, called inside a paused body (a nested host, as a body that blocks on `flush` makes),
  sets them aside and its close puts them back. `pause` and `Paused`'s drop cost 131 instructions a run
  at BASE, moving the whole fast path state out and back, and 37 now.
- `Frame::take_recorded` tests for a batch before taking one, and `end_poll` borrows the poll's batch,
  so a run that recorded nothing moves no 150-byte batch (two `memcpy` calls a run).
- `keep` pushes a single readied run rather than extending the queue from an iterator. Pushing every
  run one by one, as the first version did, grew the queue by doubling: `broad`'s 1 000 runs, which a
  writer's step readies at once, cost eight allocations more per write (85.3 → 93.4 in the first timing
  run, now discarded); several runs are extended as at BASE again.

**Gate.** `check.py full` on `89654f6`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 352 tests (one new: `run::future::tests::a_plain_call_polls_a_body_found_not_synchronous_as_a_future`,
which fails with the fallback to the future removed), the 69 loom models with and without the fast
path, tools, spec citations, access names, mypy: all pass. TLC not run: no step the Scheduling spec
models changed, so its specs and counts are unchanged.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | plain-call | change | per run |
|---|---:|---:|---:|---:|
| **deep** (100 runs) | 431 290 | 364 629 | −66 660 (−15.5%) | 4 313 → 3 646 |
| **broad** (1 000 runs) | 4 248 388 | 3 623 709 | −624 679 (−14.7%) | 4 248 → 3 624 |
| **diamonds** | 155 994 | 136 493 | −19 501 (−12.5%) | |
| **tree** | 44 911 | 39 734 | −5 177 (−11.5%) | |
| avoidable (1 run) | 10 025 | 9 559 | −466 (−4.6%) | |
| create | 49 873 344 | 49 319 967 | −553 377 (−1.1%) | |
| store | 58 791 | 55 957 | −2 834 (−4.8%) | |
| **store-all** (128 runs) | 556 972 | 477 462 | −79 510 (−14.3%) | 4 351 → 3 730 |
| store-split | 32 685 | 30 158 | −2 527 (−7.7%) | |
| store-projections | 192 537 | 169 975 | −22 562 (−11.7%) | |
| store-create | 2 291 721 | 2 202 812 | −88 908 (−3.9%) | |
| cell | 65 726 | 62 269 | −3 457 (−5.3%) | |
| store-outputs | 61 956 | 59 339 | −2 617 (−4.2%) | |
| cell-outputs | 92 114 | 89 048 | −3 066 (−3.3%) | |

Attributed on `deep` (`survey/profile_run.py`, `survey/callgrind_cost.py`, 431 244 → 365 291 per write, on
`a656a8a`, which differs from `89654f6` only in steps that ready several runs),
by function, exclusive, per run: gone are `RunFuture::poll_with` (220), the inlined `end_poll` around
`end_first_poll` that the future's poll carried (300, of which `end_first_poll` itself, now out of line,
is 269), the second frame entry and its `catch_unwind` (82 and 35), `prepare` (37), dropping the run's
state and future (64), `ended_control` (42), the drop gather (56), the open attempt (20), the queue's
generic extend (66) and 90 of `memcpy`'s 197; `pause` and its guard fall from 131 to 37. Added are
`run_plain`, inlined into `run_here` (+132), and its frame entry and `catch_unwind` (73 and 33). The
phase "fast path and run tasks" falls from 141 761 to 63 218 instructions per write, with 35 100 of what
it held now counted as "run end".

The rest of a run is the protocol, which this change leaves as it was: `drain_deferred` (325 a run),
`end_first_poll` (269), `start_run` (248), `release_children` (174), `Node::commit` (167), the entries
`start_run` takes (124). Under callgrind, tokio's own code is 724 instructions per write of `deep`, so
the expiring time slice the protocol warns about plays no part here.

**Time and allocations** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs;
the median over repeats, ≈ where the fastest-to-slowest ranges overlap):

| case | CPUs | BASE µs [fastest–slowest] | branch | ratio | allocations |
|---|---:|---|---|---:|---|
| deep | 1 | 50.3 [49.8–53.0] | 45.9 [45.3–48.9] | 0.91 | 16.4 → 16.3 |
| deep | 2 | 50.6 [50.0–89.6] | 45.9 [45.5–48.4] | 0.91 | 16.3 → 16.3 |
| broad | 1 | 543.5 [527.6–562.0] | 490.4 [477.3–525.1] | 0.90 | 85.4 → 85.4 |
| broad | 2 | 721.8 [598.1–948.1] | 788.3 [688.2–1 190.8] | 1.09 ≈ | 334.4 → 327.5 |
| diamonds | 1 | 18.1 [17.9–18.9] | 16.9 [16.5–18.0] | 0.93 ≈ | 28.6 → 28.6 |
| diamonds | 2 | 18.1 [17.8–18.8] | 16.7 [16.5–18.0] | 0.92 ≈ | 28.6 → 28.6 |
| tree | 1 | 5.3 [5.3–6.5] | 4.9 [4.9–5.1] | 0.93 | 12.1 → 12.1 |
| tree | 2 | 5.3 [5.3–8.4] | 5.0 [4.9–5.4] | 0.94 ≈ | 12.0 → 12.0 |
| avoidable | 1 | 1.2 [1.2–1.6] | 1.2 [1.2–1.3] | 0.97 ≈ | 7.0 → 7.0 |
| avoidable | 2 | 1.2 [1.2–1.3] | 1.2 [1.2–1.5] | 0.97 ≈ | 7.0 → 7.0 |
| create | 1 | 6 546.5 [6 228.6–7 278.0] | 6 470.8 [6 134.7–7 087.8] | 0.99 ≈ | 31568.0 → 30568.3 |
| create | 2 | 14 842.8 [6 416.4–18 439.2] | 15 258.2 [6 064.3–32 601.8] | 1.03 ≈ | 31569.3 → 31570.0 |
| parallel | 1 | 2 053.1 [2 042.1–2 159.9] | 2 047.4 [2 038.8–2 250.9] | 1.00 ≈ | 23.0 → 23.0 |
| parallel | 2 | 1 180.7 [1 135.1–1 523.4] | 1 179.7 [1 158.3–2 450.8] | 1.00 ≈ | 173.0 → 173.0 |
| store | 1 | 8.9 [8.8–11.3] | 8.7 [8.7–12.7] | 0.98 ≈ | 17.0 → 17.0 |
| store | 2 | 8.9 [8.8–9.5] | 8.8 [8.6–13.3] | 0.98 ≈ | 17.0 → 17.0 |
| store-all | 1 | 66.8 [66.3–67.6] | 61.2 [60.7–63.2] | 0.92 | 27.0 → 27.0 |
| store-all | 2 | 151.7 [132.8–183.0] | 137.0 [69.4–182.3] | 0.90 ≈ | 62.4 → 59.9 |
| store-split | 1 | 5.4 [5.4–5.6] | 5.3 [5.2–5.4] | 0.97 ≈ | 11.0 → 11.0 |
| store-split | 2 | 5.5 [5.4–6.6] | 5.3 [5.3–7.1] | 0.97 ≈ | 11.0 → 11.0 |
| store-projections | 1 | 24.9 [24.8–25.7] | 23.4 [23.1–24.8] | 0.94 | 56.7 → 56.7 |
| store-projections | 2 | 26.2 [25.0–38.5] | 24.2 [23.3–28.6] | 0.92 ≈ | 56.7 → 56.7 |
| store-create | 1 | 606.7 [372.3–788.0] | 553.4 [265.9–814.5] | 0.91 ≈ | 2148.0 → 2148.0 |
| store-create | 2 | 1 294.7 [632.9–1 791.8] | 820.4 [556.0–1 926.9] | 0.63 ≈ | 2180.1 → 2182.8 |
| cell | 1 | 10.1 [10.0–11.4] | 9.8 [9.7–11.0] | 0.97 ≈ | 18.0 → 18.0 |
| cell | 2 | 10.5 [10.2–15.7] | 10.5 [10.1–15.7] | 1.00 ≈ | 18.0 → 18.0 |
| store-outputs | 1 | 8.9 [8.8–10.3] | 8.7 [8.7–8.9] | 0.98 ≈ | 17.0 → 17.0 |
| store-outputs | 2 | 9.0 [8.8–9.3] | 8.8 [8.7–9.2] | 0.98 ≈ | 17.0 → 17.0 |
| cell-outputs | 1 | 12.8 [12.7–13.1] | 12.7 [12.6–13.7] | 0.99 ≈ | 89.0 → 89.0 |
| cell-outputs | 2 | 13.5 [12.8–17.0] | 13.4 [12.9–20.5] | 1.00 ≈ | 89.0 → 89.1 |

- Outside noise and faster: `deep` at one and two CPUs (−9%), `broad` at one CPU (−10%), `tree`,
  `store-all` and `store-projections` at one CPU (−6 to −8%). Every other case and CPU count is within
  noise, most of them 1–8% faster by the median; none is slower outside noise.
- Allocations are BASE's in every case. `create` at one CPU read 30 568 in this run against 31 568 for
  BASE, a run of the harness that freed its nodes' bodies in fewer parcels; at two CPUs, and in the
  discarded first timing run (31 567.7 → 31 567.3), they are equal.

## Conclusion

**Adopt.** Not disproved: `deep` falls by 15.5% of its instructions per run (4 313 → 3 646), past the 10%
that would have disproved it, and so do `broad` (14.7%), `store-all` (14.3%), `diamonds` (12.5%) and
`tree` (11.5%); time follows on one CPU, 6–10% faster outside noise on five cases and at two CPUs on
`deep`. The effect is below the −20–30% the hypothesis expected: what a synchronous run pays for being a
future was about 670 of its 4 300 instructions, not 1 300–1 700. The profile's phase "fast path and run
tasks" (33% of `deep`) held the run's end too (`end_first_poll` inlined into `end_poll`), and the queue
of weak references, the budget and the run's control stay, as the spec asks.

What it found: a run's cost is now mostly the protocol's own steps, two `Work` drains, the start's and
the end's lock sections and the release (O4's ground, and O11's).

For the maintainer:

- Spec §11.4 step 4 says the runs a paused host holds "wait in the saved fast path and come back when the
  body returns". They now wait where they are, the fast path closed; the behaviour is the same, the
  wording could say "wait in the closed fast path".
- Spec §10.3 says the drops "one run poll" causes are queued when it ends. A run on the fast path is no
  poll of its own now: its drops are queued with its host's poll, as a run in a runner task's were at
  BASE already, since gathers nest; a writer's runs, which each gathered alone, now gather per poll too.
