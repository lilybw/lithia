<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Locks

Status: current; it describes the locks of the code as it stands, and a change to them updates it.

Every lock lithia's engine takes, what it guards, and what may be held around it or taken inside it. Spec §11.4
step 1 states the same order in prose; this table is the one to check a change against. It replaces
`locking.md`, the record of the sweep lock that rc.3's counted support removed.

## The order

1. A lease's lock, then the look's lock and scheduling locks. Ending a lease holds its lock while the anchors it counts settle.
2. The look's lock, then scheduling locks, one at a time. It is taken where a scoped or replaced node may end, with no
   scheduling lock or parent list held, and kept until the node has ended or is kept (spec §10.1).
3. A write lock, then the look's lock and scheduling locks. No thread takes a write lock while it holds a scheduling lock, and the
   protocol takes one only around its own node's scheduling lock, where a panicking run fails its node: otherwise
   only writes, publishes, disposal's ghost mark and settling inside an `update`, `modify` or `equals` closure hold
   one.
4. Scheduling locks one at a time, except two cases, where a node takes a lock of a node with a smaller
   `NodeId` inside its own: a creation takes each parent's and its creator's (step 7), and a run start
   takes its creator's (spec §7.2, Creator order). Parents and creators have smaller ids (spec §5.1), so every
   nested pair runs from a larger id to a smaller one.
5. Everything else is a leaf: nothing is locked inside it. The stabilization lock and a parent list take only the
   error's lock inside them, itself a leaf, and so does the slot of awaited loads, but for one case: what the code of a
   load emits elsewhere takes, inside the slot of the node or output it is for, the slot that awaits that load, under
   their node's write lock, so two such emits never meet. The lock of an async source's block takes only leaves and
   such slots, where a write succeeds or an item or a failure lands.

No user code runs under a scheduling lock or a leaf. An `update`, `modify` or `equals` closure runs under its
node's write lock, inside a closure guard that refuses writes; a read closure runs under the value cell's read
side. What any of them lets go of drops once the lock is released (spec §10.3). A stream's waker is woken with
no lock of its node held, the lock of the stream's sender included.

One cycle is open (`docs/known_bugs.md`). A handle cloned or dropped in a read closure may settle its node, which waits for
the look's lock or a scheduling lock under the value cell. The start of an async source's run holds its scheduling lock and
waits for its block's, and an item that lands there holds the block's and waits for the value cell. All three have to meet on
one node.

## The table

| Lock | Guards | Taken under | Takes inside | Leaf |
| --- | --- | --- | --- | --- |
| Lease (`lifetime::handles::SharedLease`) | the handles a `move` body took over, and whether the lease ended | nothing | the look's lock and scheduling locks, one at a time, while the anchors it ends settle | no |
| The look's lock (`lifetime::support::look::ONE_LOOK_AT_A_TIME`) | the marks of a look for the handles that hold a scoped or replaced node, one look at a time in the process | a write lock, a lease's lock, or nothing | scheduling locks, one at a time; no user code, and nothing is let go of | no |
| Write lock (`Scheduling::write_lock`) | the order of commits to one node: a write, a publish, a ghost mark, a panicking run's failure | a lease's lock, or nothing | the body and comparator lock or a block's (a source write's comparator, and the block it replaces), the value cell, an output's cell and its comparator; the node's own scheduling lock (a panicking run's failure); the look's lock and settling's scheduling locks inside a closure | no |
| Scheduling lock (`Scheduling::state`) | entries, run slot and served propagation windows, last run's stamp, the deadline of a last emission, what it keeps for the parents it lost, subscribers, generation and holdover, waves | a write lock, a lease's lock, the look's lock, or a larger node's scheduling lock (creation, run start) | a smaller node's scheduling lock (creation, run start), and the leaves below marked so | no |
| Stabilization lock (`StampRecord::stabilized`) | the stabilized state's kind and the stabilized error (flicker suppression) | a scheduling lock, or nothing | the error's lock | no |
| Body and comparator lock (`BodyAndValue::code`, a `BodyAndComparator`; `NoBody::equals`) | a derived node's body and comparator, or a plain source's comparator, which disposal and a keyed refresh replace | nothing; a write lock (a source write's copy of the comparator); or a scheduling lock (a run start) | nothing: a run start copies the body, enters `Pending`, moves the run id and lets go | yes |
| Async source's block (`AsyncBlock::in_place`, a `BlockAndComparator`) | the block in place, which is its code until it starts, what it leaves alone and its lease; the comparator; and the node's run id, which names that block: `BlockAndComparator::replace` alone moves either | nothing (a keyed refresh, disposal, a cut rerun); a write lock (a write, which replaces the block and succeeds, and an item, which finds its run still the node's and lands); or a scheduling lock (a run start, a seed, a panicking run's failure) | where something lands, the value cell, an output's cell, a slot of awaited loads and the error's lock, and no user code: the comparators have run by then | no |
| Value cell (`ArcCell`, or a `WordCell`'s sequence count) | a node's or an output's value and the stamp it takes | a write lock, with the lock of an async source's block where an item lands, or nothing (a read) | nothing: held for a clone, a swap or a store of at most 1 KiB, and the stamp after it; but for a read closure, in which a handle may settle its node | yes, but for a read closure |
| Output's comparator (`OutputComparator::ReleasedWhenFreed`) | an output's comparator that owns data, until its host-node is freed | a write lock (a comparison copies it), or nothing (a source host-node's creation, freeing) | nothing: held for a copy or a take; the comparator runs and drops once it is released | yes |
| Awaited loads (`VisibleState::awaited`, an `AwaitedLoadsSlot`) | the loads a node or an output awaits, whose each is, and the phase bits that go with them: a landing, a write, a run's end and a failure each ask and change both under it | a write lock, a scheduling lock (a failure by parents, a run start), the lock of an async source's block, or nothing (a landing that asks whether it still counts) | the error's lock; for what a load's code emits elsewhere, the slot that awaits that load, under the write lock alone | no |
| Error (`VisibleState::error`) | a node's error and the phase bit that says it holds one | the stabilization lock, a child's parent list, the slot of awaited loads, a scheduling lock, the lock of an async source's block (a write's success, an item's landing or a failure), or nothing | nothing | yes |
| Parent list (`InputEdges::parents`) | the strong references to a node's parents, taken at teardown and as the node becomes a constant | its node's scheduling lock (deciding whether parents fail it or changed since its last run), or nothing | each parent's error | no |
| Stream sender (`VisibleState::changes`, an output's `changes`) | the channel a node's or an output's value streams watch | nothing: a change wakes its streams once its node's write lock is released | nothing: a wake clones the sender under it and sends once it is released, so a waker that makes a stream or writes takes it freely | yes |
| State and error watchers (`StampRecord::watchers`) | the channel the state and error streams watch | nothing: a stabilization wakes them once no scheduling lock is held | nothing: a wake clones the sender under it and sends once it is released | yes |
| Support's self-reference (`Lifetime::support`) | the reference support holds to a node it keeps alive | a scheduling lock (settling), or nothing (creation) | nothing | yes |
| Held by (`CreatedInRun::held_by`) | the creator that holds a created node | the creator's scheduling lock, or nothing | nothing | yes |
| Writers (`Lifetime::writing_nodes`) | the writers that may write a node, and how many of them support it | the writer's scheduling lock, or nothing | nothing | yes |
| Kept inputs (`KeyAndCapturedInputs::captured`) | what a keyed node's body last captured | nothing | nothing | yes |
| Last given (`KeyAndCapturedInputs::last_given`) | what its maker gave a keyed node and its outputs last | nothing | nothing; comparators run after it | yes |
| Propagation window's writes (`PropagationWindow::writes`) | the writers and nodes a propagation window's batches wrote | nothing | nothing | yes |
| Propagation window's hooks (`PropagationWindow::hooks`) | what runs once a propagation window settles | nothing | nothing; hooks run after it | yes |
| Scope's last propagation window (`Scope::last`) | the scope's newest propagation window | nothing | nothing | yes |
| Lineage's creations (`Lineage::created`) | the lineages a run's creations descend into | a scheduling lock (a run's end), or nothing | nothing; keys compare after it | yes |
| Run's creations (`RunControl::creations`) | a run's lineage and its count of creations per site | nothing | nothing: it lets go to take the creator's scheduling lock | yes |
| Run's waker (`RunControl::waker`) | the waker of a parked run | nothing | nothing | yes |
| Deferred functions (`protocol::defer`) | the functions waiting for several propagation windows to settle | nothing | nothing | yes |
| Task scopes (`TASK_SCOPES`) | the scope of each plain task that wrote | nothing | nothing | yes |

Under `--cfg lithia_loom` every lock above is loom's, and the model executor's queue (`exec::model::EXEC`) is
one more leaf, which no engine lock is held around.

## Checking a change

A new lock goes in the table and in spec §11.4 step 1. A lock taken inside another is either a leaf or one of
the nested pairs above; anything else needs the order argued here first. The loom models
(`crates/test/tests/loom/`) take these locks through the shim in `sync.rs`, so a cycle among the locks they
reach shows as a deadlock there.
