// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The read and write path of a handle's value: one routine for a node's own value and an output's, every read
//! honouring the `disposed` option (spec §3.7 rule 4, §6.1, §10.5).

use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::changes::Changes;
use crate::api::options::Equals;
use crate::engine::context::{self, ClosureGuard};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::landing::{self, CommitOrigin, Comparison, Displaced, compare, stamp_output, stamp_shown};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::OutputCell;
use crate::engine::graph::place::ValueLocation;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::drops;
use crate::engine::protocol::batch::{self, ClosureCreations};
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
        let mut drops_awaited: bool = false;
        // Its node's comparator, copied: the last copy where a refresh replaces it meanwhile, so it drops below too.
        let equals: Option<Equals<K>>;
        // What the write lands, here until it does: a comparator that panics leaves it to drop with the lock released.
        let mut next: Option<K>;
        let change: Option<(Stamp, SubNodesChanged)> = {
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
            drops_awaited |= matches!(self, ValueLocation::Output(_, cell) if cell.latest.is_awaiting());
            self.land(current, &mut next, equals.as_ref(), &mut displaced)
        };
        if let Some(equals) = equals {
            equals.release(self.as_node().identity().runtime());
        }
        displaced.release(self.as_node().identity().runtime());
        if let Some((stamp, changed)) = change {
            self.announce(stamp, changed);
        }
        if let (true, ValueLocation::Output(host, _)) = (drops_awaited, self) {
            // Its run drops what the output no longer awaits as it is polled next, and goes on (spec §3.7 rule 4).
            protocol::lifecycle::wake_run(host);
        }
        Ok(())
    }

    /// Lands `next`, taken once compared, over `current` in the node's own value unless `equals` finds them equal, or in
    /// the output's cell; the change's stamp and the sub-nodes it changed, if any.
    fn land(
        &self,
        current: Ref<K>,
        next: &mut Option<K>,
        equals: Option<&Equals<K>>,
        displaced: &mut Displaced<K>,
    ) -> Option<(Stamp, SubNodesChanged)> {
        // Under the write lock, stamped before any reader can see it (spec §11.4 step 5).
        match self {
            ValueLocation::Node(node) => {
                // `current` is the comparator's operand; the comparison lets go of it, so the landing may reuse it.
                let comparison: Option<Comparison> = next.as_ref().map(|value: &K| -> Comparison {
                    compare(node.as_node(), node.value(), Some(current), value, equals)
                });
                next.take().zip(comparison).and_then(|(value, comparison): (K, Comparison)| {
                    let origin: CommitOrigin<'_, K> = CommitOrigin::Write(node.async_block());
                    landing::land(node.as_node(), node.value(), value, comparison, origin, displaced)
                })
            }
            ValueLocation::Output(host, cell) => {
                drop(current);
                let sub_node: SubNode = SubNode::part_at(cell.index);
                // Its first change ends the output's own `Pending`, which moves its host-node's state stamp (spec §3.7
                // rule 5); the output changes alone, under its own change stamp.
                let first: bool = cell.shows_with_next();
                // Its latest write now, so it no longer takes what it awaits (spec §3.7 rule 4).
                cell.latest.written();
                let (stamp, previous): (Option<Stamp>, Option<Arc<K>>) =
                    cell.land(next, || -> Stamp { stamp_output(host.as_node(), sub_node, first) });
                displaced.previous = previous;
                let changed: SubNodesChanged = SubNodesChanged::one(sub_node);
                let changed: SubNodesChanged = if first { changed.with(SubNode::STATE) } else { changed };
                match stamp {
                    Some(stamp) => Some((stamp, changed)),
                    // An equal value ends its wait or its failure all the same, which only its state's readers see.
                    None if first => Some((stamp_shown(host.as_node()), SubNodesChanged::one(SubNode::STATE))),
                    None => None,
                }
            }
        }
    }

    /// Records a change that landed, once the write lock is released: it wakes the value's streams, and a write to a
    /// node's own value stops its block, where one to an output stops nothing (spec §3.7 rule 4, §8).
    fn announce(&self, stamp: Stamp, changed: SubNodesChanged) {
        match self {
            ValueLocation::Node(node) => {
                node.as_node().visible_state().notify_changes();
                let erased: NodeRef = node.clone();
                // A plain source node is never framed or seeded, so it never has a run to stop.
                if node.has_body() {
                    protocol::lifecycle::kill_overtaken_run(&erased);
                }
                batch::record_write(&erased, stamp, changed);
            }
            ValueLocation::Output(host, cell) => {
                if changed.contains(SubNode::part_at(cell.index)) {
                    cell.notify();
                }
                if changed.contains(SubNode::STATE) {
                    host.visible_state().stamps.wake();
                }
                batch::record_write(host, stamp, changed);
            }
        }
    }

    #[track_caller]
    pub(crate) fn ghost_write_panic(&self) -> ! {
        panic!("lithia: write to a disposed node ({})", self.as_node().identity().site)
    }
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
