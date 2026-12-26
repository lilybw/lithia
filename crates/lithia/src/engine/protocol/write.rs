// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The read and write path of a handle's value: one routine for a node's own value and an output's, every read
//! honouring the `disposed` option (spec §3.7 rule 4, §6.1, §10.5).

use std::sync::Arc;

use tokio::runtime::Handle;

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::handle::changes::Changes;
use crate::api::options::Equals;
use crate::engine::context::{self, ClosureGuard};
use crate::engine::exec::spawn::{RuntimeOrphan, spawn};
use crate::engine::graph::ids::{RunId, Stamp};
use crate::engine::graph::landing::{self, Comparison, Displaced, compare, stamp_version};
use crate::engine::graph::load::{Load, LoadOwner, ValueOnceThere};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::OutputCell;
use crate::engine::graph::place::ValueLocation;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::drops;
use crate::engine::protocol::batch::{self, ClosureCreations};
use crate::engine::run::emit::{EndedOrBegun, Written, ends_with_a_value};
use crate::engine::run::load::{LoadOrigin, first_poll_from_outside};
use crate::engine::sync::MutexGuard;
use crate::{DisposedError, NodeValue, Ref, engine::diag, engine::protocol};

impl<K: NodeValue> ValueLocation<K> {
    /// Current value, honouring the `disposed` option (spec §10.5).
    // Inlined into `get()`; an output's read stays out of line.
    #[inline]
    pub(crate) fn read(&self) -> Result<Ref<K>, DisposedError> {
        match self {
            ValueLocation::Node(node) => {
                ghost_check(node.as_node())?;
                node.value().load().ok_or(DisposedError)
            }
            ValueLocation::Output(host, cell) => read_output(host, cell),
        }
    }

    #[inline]
    #[track_caller]
    pub(crate) fn read_or_panic(&self) -> Ref<K> {
        match self.read() {
            Ok(value) => value,
            Err(DisposedError) => ghost_read_panic(self.as_node()),
        }
    }

    /// Calls `f` with the current value, borrowed, under a closure guard, so it cannot write.
    #[track_caller]
    pub(crate) fn read_with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
        if ghost_check(self.as_node()).is_err() {
            ghost_read_panic(self.as_node());
        }
        let read: R = {
            let _guard: ClosureGuard = ClosureGuard::enter();
            self.cell().with(|value: Option<&K>| match value {
                Some(value) => f(value),
                None => ghost_read_panic(self.as_node()),
            })
        };
        // What the closure let go of drops once the value is no longer borrowed (spec §10.3).
        drops::run_gathered();
        read
    }

    /// A stream of its values from now on.
    pub(crate) fn changes(&self) -> Changes<K> {
        Changes::new(self)
    }

    /// Applies a write: to a source node, a run whose only item is the new value (spec §6.1); to a
    /// source output, a change of that output alone, which stops nothing (spec §3.7 rule 4).
    #[track_caller]
    pub(crate) fn write(&self, guarded: bool, compute: impl FnOnce(&K) -> K) -> Result<(), DisposedError> {
        if context::begin_write(self.as_node().identity().id, "a lithia write") {
            // A cut writer's rerun: it wrote this node already in the propagation window it was cut in.
            return if self.as_node().visible_state().is_ghost() { Err(DisposedError) } else { Ok(()) };
        }
        let _creations: ClosureCreations = ClosureCreations::new();
        let mut displaced: Displaced<K> = Displaced::default();
        // Its node's comparator, copied: the last copy where a refresh replaces it meanwhile, so it drops below too.
        let equals: Option<Equals<K>>;
        // What the write lands, here until it does: a comparator that panics leaves it to drop with the lock released.
        let mut next: Option<K>;
        let written: Written = {
            let _write: MutexGuard<'_, ()> = self.as_node().scheduling().write_lock.lock();
            if self.as_node().visible_state().is_ghost() {
                return Err(DisposedError);
            }
            let Some(current) = self.cell().load() else {
                return Err(DisposedError);
            };
            next = Some(if guarded {
                let _guard: ClosureGuard = ClosureGuard::enter();
                compute(&current)
            } else {
                compute(&current)
            });
            // Copied after `compute`: an `update` closure may itself make a refresh.
            equals = self.comparator();
            self.land(current, &mut next, equals.as_ref(), &mut displaced)
        };
        if let Some(equals) = equals {
            equals.release(self.as_node().identity().runtime());
        }
        self.let_go(displaced);
        self.announce(&written);
        Ok(())
    }

    /// Awaits `value` from now on, brought from outside: a write at the call, which drops what the node awaited, and
    /// whose value lands as `set` would land it once it is there, in the call if it is there at once (spec §3.3, §3.6).
    #[track_caller]
    pub(crate) fn load(&self, value: ValueOnceThere) -> Result<(), DisposedError> {
        let node: &dyn AnyNode = self.as_node();
        if context::begin_write(node.identity().id, "a lithia write") {
            return if node.visible_state().is_ghost() { Err(DisposedError) } else { Ok(()) };
        }
        let runtime: Option<Handle> = runtime_for_a_load(node);
        let load: Arc<Load> = Load::new(self.output_index());
        // Taken before the write lock, as it takes the scheduling lock of the run that loads it.
        let origin: Arc<LoadOrigin> = LoadOrigin::of_a_load_made_here();
        let mut displaced: Displaced<K> = Displaced::default();
        let state: EndedOrBegun = {
            let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
            if node.visible_state().is_ghost() {
                return Err(DisposedError);
            }
            // A failure it ends at the call, which every child looks at (spec §9.2), or the wait it begins.
            let state: EndedOrBegun = self.ends_with_a_write().max(EndedOrBegun::Wait);
            let await_it = |displaced: &mut Displaced<K>| {
                let visible: &VisibleState = node.visible_state_of(load.output);
                displaced.dropped_loads.append(visible.await_load(load.clone(), LoadOwner::Outside, None));
            };
            match self.block() {
                Some(block) => landing::replace_block(node, block, &mut displaced, await_it),
                None => await_it(&mut displaced),
            }
            state
        };
        self.let_go(displaced);
        let node: NodeRef = self.erased();
        match first_poll_from_outside(&node, load.clone(), value, origin, runtime.as_ref()) {
            Ok(written) => {
                // There at once: one write, as `set` makes it. Nothing is, if its own code wrote the node and dropped it.
                let mut written: Written = written.unwrap_or_default();
                written.state = written.state.max(state);
                self.announce(&written);
            }
            Err(task) => {
                node.visible_state_of(load.output).show_pending_for(&load);
                self.announce(&Written::of_the_state(state));
                spawn(runtime.as_ref(), task, RuntimeOrphan::Drop);
            }
        }
        Ok(())
    }

    /// What of a state a write to it ends: a failure or a wait of its own, and with a block that stops those of its outputs.
    fn ends_with_a_write(&self) -> EndedOrBegun {
        match self {
            ValueLocation::Node(node) if self.block().is_some() => {
                node.as_node().every_visible_state().map(ends_with_a_value).max().unwrap_or_default()
            }
            ValueLocation::Node(node) => ends_with_a_value(node.as_node().visible_state()),
            ValueLocation::Output(_, cell) => ends_with_a_value(&cell.visible_state),
        }
    }

    /// Lands `next`, taken once compared, over `current` in the node's own value unless `equals` finds them equal, or in
    /// the output's cell; what it changed.
    fn land(
        &self,
        current: Ref<K>,
        next: &mut Option<K>,
        equals: Option<&Equals<K>>,
        displaced: &mut Displaced<K>,
    ) -> Written {
        let state: EndedOrBegun = self.ends_with_a_write();
        // Under the write lock, stamped before any reader can see it (spec §11.4 step 5).
        match self {
            ValueLocation::Node(node) => {
                // `current` is the comparator's operand; the comparison lets go of it, so the landing may reuse it.
                let comparison: Option<Comparison> = next.as_ref().map(|value: &K| -> Comparison {
                    compare(node.as_node(), node.value(), Some(current), value, equals)
                });
                // The latest write, equal or not: a success, which drops what the node awaited, and stops the block that
                // fed it (spec §3.4, §3.7 rule 4, §7.3 item 5).
                let succeed = |displaced: &mut Displaced<K>| {
                    displaced.dropped_loads.append(node.as_node().visible_state().value_is_there());
                };
                match self.block() {
                    Some(block) => landing::replace_block(node.as_node(), block, displaced, succeed),
                    None => succeed(displaced),
                }
                let landed: Option<(Stamp, SubNodeSet)> =
                    next.take().zip(comparison).and_then(|(value, comparison): (K, Comparison)| {
                        landing::land(node.as_node(), node.value(), value, comparison, displaced)
                    });
                let (landed, parts): (Option<Stamp>, Option<SubNodeSet>) = landed.unzip();
                Written { landed, parts: parts.unwrap_or_default(), state, next: None }
            }
            ValueLocation::Output(host, cell) => {
                drop(current);
                let stamp = || -> Stamp { stamp_version(host.as_node(), &[SubNode::part_at(cell.index)]) };
                let (landed, previous): (Option<Stamp>, Option<Arc<K>>) = cell.land(next, stamp);
                displaced.previous = previous;
                // Its latest write now, equal or not, so it no longer awaits a load (spec §3.7 rule 4).
                displaced.dropped_loads.append(cell.visible_state.value_is_there());
                Written { landed, state, ..Written::default() }
            }
        }
    }

    /// Lets go of what a write displaced, once the write lock is released, and of what the loads it dropped created.
    fn let_go(&self, displaced: Displaced<K>) {
        let loads_overtaken_by: Option<RunId> = displaced.loads_overtaken_by;
        displaced.release(self.as_node().identity().runtime());
        if let Some(run) = loads_overtaken_by {
            protocol::lifecycle::release_creations_of_ended_run(&self.erased(), run);
        }
    }

    /// Records what a write did, once the write lock is released: it wakes the value's streams, and a write to a node's
    /// own value stops its block, where one to an output stops nothing (spec §3.7 rule 4, §8).
    fn announce(&self, written: &Written) {
        let stamp: Stamp = written.landed.unwrap_or(Stamp::NONE);
        let changed: SubNodesChanged = written.sub_nodes(self.output_index());
        match self {
            ValueLocation::Node(node) => {
                // A plain source node is never framed or seeded, so it never has a run to stop.
                if node.has_body() {
                    protocol::lifecycle::kill_overtaken_run(&self.erased());
                }
                if written.landed.is_some() {
                    node.as_node().visible_state().notify_changes();
                }
            }
            ValueLocation::Output(_, cell) => {
                if written.landed.is_some() {
                    cell.notify();
                }
            }
        }
        if written.landed.is_some() || written.state != EndedOrBegun::Nothing {
            batch::record_write(&self.erased(), stamp, changed);
        }
    }

    #[track_caller]
    pub(crate) fn ghost_write_panic(&self) -> ! {
        panic!("lithia: write to a disposed node ({})", self.as_node().identity().site)
    }
}

/// The runtime a load brought from outside to `node` runs on: the caller's, or else the node's; panics without either.
#[track_caller]
fn runtime_for_a_load(node: &dyn AnyNode) -> Option<Handle> {
    // Loom models run every task on their own executor.
    if cfg!(lithia_loom) {
        return None;
    }
    let runtime: Option<Handle> = Handle::try_current().ok().or_else(|| node.identity().runtime().cloned());
    assert!(runtime.is_some(), "lithia: `load` needs a tokio runtime, as tokio::spawn does ({})", node.identity().site);
    runtime
}

/// Current value of output `cell` of `host`, honouring the host-node's `disposed` option (spec §10.5).
#[inline(never)]
fn read_output<K: NodeValue>(host: &NodeRef, cell: &OutputCell<K>) -> Result<Ref<K>, DisposedError> {
    ghost_check(host.as_node())?;
    cell.value.load().ok_or(DisposedError)
}

/// Panics for a read of a disposed node under `disposed: FAIL` (spec §10.5).
#[cold]
#[inline(never)]
#[track_caller]
fn ghost_read_panic(node: &dyn AnyNode) -> ! {
    panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", node.identity().site)
}

/// `Err(DisposedError)` where a disposed node's `disposed` option makes reads fail (spec §10.5).
#[inline]
fn ghost_check(node: &dyn AnyNode) -> Result<(), DisposedError> {
    if node.visible_state().is_ghost() {
        if node.identity().shape.ghost_fails() {
            return Err(DisposedError);
        }
        diag::ghost_read(node.identity().site, node.identity().shape.disposed);
    }
    Ok(())
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::SourceHandle;
    use crate::api::options::{Options, Policies};
    use crate::engine::fixtures::SITE;
    use crate::engine::graph::node::{TypedNodeRef, WeakNodeRef, typed};
    use crate::engine::sync::{AtomicUsize, Mutex};
    use crate::expand::hosts::{source_host, source_out};
    use crate::expand::options::DefaultComparator;
    use crate::expand::outputs::{OutputIndex, output_decl};
    use std::sync::Weak;
    use std::sync::atomic::Ordering;

    /// What a comparator's closure or a value owns: dropped, it notes whether its node's write lock is held.
    struct NotesTheLock {
        node: Arc<Mutex<Option<WeakNodeRef>>>,
        dropped: Arc<AtomicUsize>,
        dropped_locked: Arc<AtomicUsize>,
    }

    impl NotesTheLock {
        fn of(node: &Arc<Mutex<Option<WeakNodeRef>>>) -> NotesTheLock {
            let (dropped, dropped_locked): (Arc<AtomicUsize>, Arc<AtomicUsize>) =
                (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            NotesTheLock { node: node.clone(), dropped, dropped_locked }
        }

        /// One more that notes into the same counts.
        fn another(&self) -> NotesTheLock {
            NotesTheLock {
                node: self.node.clone(),
                dropped: self.dropped.clone(),
                dropped_locked: self.dropped_locked.clone(),
            }
        }

        /// How many dropped, and how many of them under the write lock.
        fn noted(&self) -> (usize, usize) {
            (self.dropped.load(Ordering::SeqCst), self.dropped_locked.load(Ordering::SeqCst))
        }
    }

    impl Drop for NotesTheLock {
        fn drop(&mut self) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
            let node: Option<NodeRef> = self.node.lock().as_ref().and_then(Weak::upgrade);
            if node.is_some_and(|node: NodeRef| node.scheduling().write_lock.is_locked()) {
                self.dropped_locked.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    /// A number whose drop is noted.
    struct Noted(u32, #[allow(dead_code)] NotesTheLock);

    /// Another thread's keyed refresh takes a node's comparator while a write compares with it: the write's copy is then
    /// the last, and what its closure owns, whose drop may write the node, drops with the write lock released. So does
    /// the value written, where the comparator panics.
    #[test]
    fn a_comparator_replaced_while_a_write_compares_drops_once_the_write_lock_is_released() {
        for panics in [false, true] {
            let reached: Arc<Mutex<Option<WeakNodeRef>>> = Arc::new(Mutex::new(None));
            let owned: NotesTheLock = NotesTheLock::of(&reached);
            let comparators: NotesTheLock = owned.another();
            let values: NotesTheLock = NotesTheLock::of(&reached);
            let refreshed: Arc<Mutex<Option<WeakNodeRef>>> = reached.clone();
            let compare = move |_: &Noted, _: &Noted| -> bool {
                let _owned: &NotesTheLock = &owned;
                let node: Option<NodeRef> = refreshed.lock().as_ref().and_then(Weak::upgrade);
                let refresh = move || {
                    let node: TypedNodeRef<Noted> = typed(&node.expect("the node")).expect("a node of `Noted`");
                    let next: Equals<Noted> = Equals::shared(|a: &Noted, b: &Noted| a.0 == b.0);
                    node.adopt_equals(Some(next)).expect("the comparator it had").release(None);
                };
                std::thread::spawn(refresh).join().unwrap();
                assert!(!panics, "a comparator that panics");
                false
            };
            let node: SourceHandle<Noted> = crate::expand::create::source(
                &SITE,
                Noted(0, values.another()),
                Options::new(Policies::new()).equals(compare),
                |_: DefaultComparator<Noted>| None,
            );
            *reached.lock() = Some(Arc::downgrade(&node.node.erased()));
            let written: std::thread::Result<()> =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| node.set(Noted(1, values.another()))));
            assert_eq!(written.is_err(), panics);
            assert_eq!(node.get().0, u32::from(!panics));
            assert_eq!(comparators.noted(), (1, 0), "the write let go of the last copy, and not under its lock");
            assert_eq!(values.noted(), (1, 0), "the value replaced or refused dropped, and not under the lock");
        }
    }

    /// A source output's comparator that panics leaves the value written with the write, which drops it once its
    /// host-node's write lock is released.
    #[test]
    fn a_value_whose_outputs_comparator_panics_drops_once_the_write_lock_is_released() {
        let reached: Arc<Mutex<Option<WeakNodeRef>>> = Arc::new(Mutex::new(None));
        let values: NotesTheLock = NotesTheLock::of(&reached);
        let compare = |_: &Noted, _: &Noted| -> bool { panic!("a comparator that panics") };
        let init: Noted = Noted(0, values.another());
        let host: SourceHandle<u32> = source_host(
            &SITE,
            || 0,
            Options::new(Policies::new()),
            |_: DefaultComparator<u32>| None,
            || {
                vec![output_decl(
                    OutputIndex::<Noted>::new(0),
                    Some(init),
                    false,
                    Options::new(Policies::new()).equals(compare),
                    |_: DefaultComparator<Noted>| None,
                )]
            },
        );
        *reached.lock() = Some(Arc::downgrade(&host.node.erased()));
        let output: SourceHandle<Noted> = source_out(&host, OutputIndex::<Noted>::new(0));
        let written: std::thread::Result<()> =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| output.set(Noted(1, values.another()))));
        assert!(written.is_err());
        assert_eq!(output.get().0, 0);
        assert_eq!(values.noted(), (1, 0), "the value refused dropped, and not under the lock");
    }
}
