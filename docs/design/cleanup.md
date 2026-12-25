<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Architecture clean-up review

Status: a record of the review, against 524fc3c, whose paths and file names are that code's. Every item marked
Done is in the code of 1.0.0-rc.4. Item 5 has changed: deferred drops run on the thread that let the value go,
so the drop threads are gone and only the defer thread remains (`engine/exec/spawn.rs`). Item 8 stands: each
node keeps a runtime handle (`engine/graph/identity.rs`).

A review of how lithia's code divides its work, for duplicate functionality and responsibilities in
the wrong place, on `optimizations/locking` at 524fc3c. The engine is about 10 800 lines in 54 files
and the macro crate about 2 800. Nothing here changes behaviour.

The modules mostly follow the spec's sections, and there are no duplicate subsystems: every lock,
counter and thread has one owner. What follows is smaller: work that sits beside the module it
belongs to, two thread facilities that could be one, and one file that has grown too large.

## Fixed in this pass

- Pruning plain tasks' scopes (`context.rs`). The map from plain tokio tasks to their scopes
  pruned every gone entry on each new task once it held 64. With many live tasks, each new one walked
  the whole map under a process-wide lock. It now prunes when the map has doubled since (524fc3c).
- Handle clones on the fast path (`exec/fast_path.rs`). `spawn_task` took an owned runtime handle
  only to borrow it, so every boxed run task cloned the handle, a count every thread on the runtime
  changes. It borrows now (524fc3c).

## Small enough for now

1. The lock variants. `sweep_lock.rs` builds five locks under `--cfg lithia_sweep_lock`, with a
   `clippy-locks` check step and `lock_bench.py`'s loop over them. Every run so far puts them within
   noise of each other. Keeping `parking_lot` and the lock's statistics, and running `lock_bench.py`
   on it alone, removes the variants, a check step and most of the script. Done in 1.0.0-rc.3: the
   sweep lock went with counted support, and its variants, the check step and the script went with it.
2. Finding nested `node!` calls in the macro. `captures.rs` recognises them by path, and
   `node/yields.rs` twice more, by path and by tokens. One helper would serve all three. Done in
   1.0.0-rc.4: lithia-parsing's `macros` module has the one rule, by path and by tokens, which every reader uses.

## For a clean-up release after 1.0

Each is a move or a split, with no change to what the code does.

1. Freeing lives in the graph module. `Node::drop` (`graph/node.rs`, about 55 lines) collects the
   node's tokens, cancels its run, hands its value, body, comparator, key and inputs to the drop
   threads, and tells support. All of it is lifetime work, while `lifetime/teardown.rs` holds only
   `detach`, the part freeing shares with disposal. Moving the body into `lifetime::teardown::free`
   would leave `graph/node.rs` the record alone, as its description says. Done in 1.0.0-rc.4: `Node`'s
   `Drop` is `engine/lifetime/teardown.rs`'s.
2. Keyed reclaiming is split across two files. `expand/create.rs` holds `refresh`,
   `keep_lineage` and `same_targets`, which only keyed reclaiming uses, beside creation proper.
   They belong in `expand/keyed.rs`, which holds the rest of it. Done in 1.0.0-rc.4, apart from expand/: what the
   graph stores of keyed nodes is `engine/graph/keyed.rs`, the lookup and refresh `engine/protocol/reclaim.rs`.
3. `context.rs` does three jobs. It finds the current frame and scope, guards closures that may
   not write (`ClosureGuard`, `ClosureCreations`), and records a batch's writes, creations, reruns
   and deferred functions (`record_*`). The batch recording belongs beside `protocol/deliver.rs`,
   which consumes the batch, and the closure guards beside the comparators and update closures they
   guard. Done in 1.0.0-rc.4: batch recording is `engine/protocol/batch.rs`; `context.rs` keeps frames and guards.
4. Scopes have no module. `Scope` is defined in `graph/epoch.rs` with epochs and tokens, found in
   `context.rs`, counted in `expand/create.rs` and `lifetime/teardown.rs`, and waited on by
   `testing/settled.rs`. A `graph/scope.rs` would gather the type and its lookup. Done in 1.0.0-rc.4
   (`engine/graph/scope.rs`).
5. Two thread facilities. `exec/spawn.rs` keeps a defer thread, a single-threaded runtime for
   deferred functions fired outside any runtime; `lifetime/drops.rs` keeps the drop threads and their
   watcher. Both are lithia's own threads, started on first use and kept for good. One background
   module could own both, with one place for their names, start-up failures and tests.
6. Two `task.rs` files. `task.rs` holds `lithia::spawn`'s `JoinHandle`; `run/task.rs` holds the
   tasks that root their own scope. Renaming the second `run/scoped.rs` would match what it holds and
   its function `scoped`. Done in 1.0.0-rc.4 otherwise: both are `api/task.rs`.
7. `captures.rs` (1 224 lines). One `impl Captures` block runs from line 123 to 800: the syntax
   visitor for free identifiers, the token-level reading of macros it cannot parse (`select!`, format
   strings), and the field-path rules. Then come the nested-macro helpers and the renaming of `self`.
   It would split into a visitor, macro token scanning and `self` renaming, each with its tests. Done in
   1.0.0-rc.4: `captures/` keeps the visitor, `captures/self_.rs` renames `self`, and the parsers of
   `select!`, `matches!` and tracing's macros sit with the table of known macros in lithia-parsing's `macros`.
8. The runtime handle in every node. Each node keeps a `tokio::runtime::Handle`, whose count every
   thread on the runtime changes. Creation clones it, every spawned run clones it, and payloads take
   a clone per parcel. The clean way out is a per-runtime record that nodes reference without
   touching a shared count. Keeping today's rule, that a node runs on the runtime current where it
   was created even under `Handle::enter`, needs care, because tokio offers no way to read the
   current runtime without cloning its handle.

## Looked at and left

- Inherent methods beside the capability traits. `SourceHandle::get` and the like repeat the trait
  methods so that callers need no `use`; the macro generates both from one definition.
- `drop_value` and `drop_owned` differ only in taking an `Arc<K>` or a `K`, and each is a few lines.
- `Header::status`, `NodeHandle::status` and `lithia::status` were one implementation and two
  delegations. A node's state is now read through its `node` (spec §3.4).
