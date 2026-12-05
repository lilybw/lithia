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
