// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Deferred drops: values and bodies never drop inside the scheduling protocol. They drop on the thread
//! that let them go, where it first holds no lithia lock: at the end of its outermost operation or step,
//! or of the `update`, `modify` or `equals` closure that operation ran in (spec §10.3).

use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use tokio::runtime::Handle;

use crate::graph::node::{NodeRef, Parents};
use crate::run::PanicPayload;

crate::sync::thread_local! {
    static RELEASING: Cell<bool> = const { Cell::new(false) };
    static PENDING_PARENTS: RefCell<Vec<NodeRef>> = const { RefCell::new(Vec::new()) };
    static BAG: RefCell<Bag> = const { RefCell::new(Bag { depth: 0, parcels: Vec::new(), dropping: false }) };
}

/// Payload drops gathered and not yet run, on any thread.
#[allow(clippy::disallowed_types)] // counts for test support only
static QUEUED: crate::sync::Padded<std::sync::atomic::AtomicUsize> =
    crate::sync::Padded(std::sync::atomic::AtomicUsize::new(0));

/// Number of payload drops gathered and not yet run.
pub(crate) fn queued() -> usize {
    QUEUED.load(std::sync::atomic::Ordering::SeqCst)
}

/// Drops a node value later, unless dropping it can run no user code.
pub(crate) fn drop_value<K: Send + Sync + 'static>(value: Arc<K>, runtime: Option<&Handle>) {
    if drops_inline::<K>() {
        drop(value);
        return;
    }
    drop_later(value, runtime);
}

/// Drops a value no node holds (discarded by `equals` or a superseded run) like `drop_value`.
pub(crate) fn drop_owned<K: Send + 'static>(value: K, runtime: Option<&Handle>) {
    if drops_inline::<K>() {
        drop(value);
        return;
    }
    drop_later(value, runtime);
}

/// Whether dropping a `K` can run no user code: no drop glue, or a string or byte buffer.
pub(crate) fn drops_inline<K: 'static>() -> bool {
    if !std::mem::needs_drop::<K>() {
        return true;
    }
    let id: TypeId = TypeId::of::<K>();
    [
        TypeId::of::<String>(),
        TypeId::of::<Box<str>>(),
        TypeId::of::<Arc<str>>(),
        TypeId::of::<Vec<u8>>(),
        TypeId::of::<Box<[u8]>>(),
        TypeId::of::<Arc<[u8]>>(),
    ]
    .contains(&id)
}

/// A value or body on its way to be dropped, type-erased.
type Payload = Box<dyn Any + Send>;

/// Deferred drops gathered on this thread, as one parcel per runtime, so a runtime's handle is cloned
/// once per parcel rather than once per payload.
struct Bag {
    depth: u32,
    parcels: Vec<Parcel>,
    /// Gathered drops are running on this thread: what they gather joins the run.
    dropping: bool,
}

/// Payloads of one runtime on their way to be dropped, each under its own `catch_unwind`.
struct Parcel {
    runtime: Option<Handle>,
    payloads: Vec<Payload>,
}

/// Drops `payload` on this thread, in its node's runtime context, once the thread holds no lithia
/// lock: at once outside every gather and closure, otherwise where the last of them ends.
pub(crate) fn drop_later<T: Send + 'static>(payload: T, runtime: Option<&Handle>) {
    QUEUED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut loose: Option<Payload> = Some(Box::new(payload));
    let _ = BAG.try_with(|bag: &RefCell<Bag>| {
        let mut bag: std::cell::RefMut<'_, Bag> = bag.borrow_mut();
        let Some(payload) = loose.take() else {
            return;
        };
        let id: Option<tokio::runtime::Id> = runtime.map(Handle::id);
        match bag.parcels.iter_mut().find(|parcel: &&mut Parcel| parcel.runtime.as_ref().map(Handle::id) == id) {
            Some(parcel) => parcel.payloads.push(payload),
            None => bag.parcels.push(Parcel { runtime: runtime.cloned(), payloads: vec![payload] }),
        }
    });
    match loose {
        // This thread is shutting down: its gathers are gone with it.
        Some(payload) => Parcel { runtime: runtime.cloned(), payloads: vec![payload] }.run(),
        None => run_gathered(),
    }
}

/// Gathers this thread's deferred drops while alive, then runs them; counts on this thread, so it is
/// not `Send`.
pub(crate) struct DropBatch {
    counted: bool,
    _thread: std::marker::PhantomData<*const ()>,
}

/// Opens a drop gather on this thread; gathers nest, and the outermost one runs the drops.
pub(crate) fn gather() -> DropBatch {
    DropBatch {
        counted: BAG.try_with(|bag: &RefCell<Bag>| bag.borrow_mut().depth += 1).is_ok(),
        _thread: std::marker::PhantomData,
    }
}

impl Drop for DropBatch {
    fn drop(&mut self) {
        if !self.counted {
            return;
        }
        let outermost: bool = BAG
            .try_with(|bag: &RefCell<Bag>| {
                let mut bag: std::cell::RefMut<'_, Bag> = bag.borrow_mut();
                bag.depth -= 1;
                bag.depth == 0
            })
            .unwrap_or(false);
        if outermost {
            run_gathered();
        }
    }
}

/// Runs the drops this thread gathered, unless a gather or a closure is still open, or they are
/// running already; what they gather in turn runs in the same loop, so drops never recurse.
pub(crate) fn run_gathered() {
    if crate::context::in_closure() {
        // The closure's caller holds the node's write lock or its value: its end runs them.
        return;
    }
    let started: bool = BAG
        .try_with(|bag: &RefCell<Bag>| {
            let mut bag: std::cell::RefMut<'_, Bag> = bag.borrow_mut();
            if bag.depth > 0 || bag.dropping || bag.parcels.is_empty() {
                return false;
            }
            bag.dropping = true;
            true
        })
        .unwrap_or(false);
    if !started {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            let _ = BAG.try_with(|bag: &RefCell<Bag>| bag.borrow_mut().dropping = false);
        }
    }
    let _reset: Reset = Reset;
    loop {
        let parcels: Vec<Parcel> =
            BAG.try_with(|bag: &RefCell<Bag>| std::mem::take(&mut bag.borrow_mut().parcels)).unwrap_or_default();
        if parcels.is_empty() {
            break;
        }
        parcels.into_iter().for_each(Parcel::run);
    }
}

impl Parcel {
    fn run(self) {
        // In the runtime's context, so a `Drop` may spawn tasks on it (spec §10.3).
        let _context: Option<tokio::runtime::EnterGuard<'_>> = self.runtime.as_ref().map(Handle::enter);
        for payload in self.payloads {
            // Outside any run's batch: a `Drop` that writes nodes is detached work (spec §7.4).
            crate::context::unframed(|| run_drop(Some(payload)));
            let before: usize = QUEUED.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            debug_assert!(before > 0, "lithia: more deferred drops ran than were gathered");
        }
    }
}

fn run_drop(payload: Option<Payload>) {
    let outcome: Result<(), PanicPayload> = catch_unwind(AssertUnwindSafe(move || drop(payload)));
    if let Err(panic) = outcome {
        crate::diag::drop_panicked(&crate::run::panic_message(&*panic));
    }
}

/// Drops a freed node's parents iteratively, so a long chain cannot overflow the stack.
pub(crate) fn release_parents(parents: Parents) {
    let mut parents: Option<Parents> = Some(parents);
    let queued: bool = PENDING_PARENTS
        .try_with(|pending: &RefCell<Vec<NodeRef>>| pending.borrow_mut().extend(parents.take().into_iter().flatten()))
        .is_ok();
    if !queued {
        drop(parents);
        return;
    }
    if RELEASING.try_with(|flag: &Cell<bool>| flag.replace(true)).unwrap_or(true) {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            let _ = RELEASING.try_with(|flag: &Cell<bool>| flag.set(false));
        }
    }
    let _reset: Reset = Reset;
    loop {
        let next: Option<NodeRef> =
            PENDING_PARENTS.try_with(|pending: &RefCell<Vec<NodeRef>>| pending.borrow_mut().pop()).ok().flatten();
        match next {
            Some(node) => drop(node),
            None => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_types_drop_inline() {
        assert!(drops_inline::<u64>() && drops_inline::<()>() && drops_inline::<(u8, f64)>());
        assert!(drops_inline::<String>() && drops_inline::<Box<str>>() && drops_inline::<Arc<str>>());
        assert!(drops_inline::<Vec<u8>>() && drops_inline::<Box<[u8]>>() && drops_inline::<Arc<[u8]>>());
        assert!(!drops_inline::<Vec<String>>() && !drops_inline::<Option<String>>());
        assert!(!drops_inline::<Arc<dyn Fn() + Send + Sync>>() && !drops_inline::<Box<dyn Any + Send>>());
    }
}
