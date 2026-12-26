// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where lithia is running on this thread: its frame, the scope it writes in, and the closures that may not
//! write (spec §6.1, §6.2, §11.3).

use std::cell::{Cell, RefCell, RefMut};
use std::marker::PhantomData;
use std::sync::Arc;

use crate::engine::graph::ids::{NodeId, RunId};
use crate::engine::graph::scope::{self, Scope};
use crate::engine::protocol::batch::Batch;
use crate::engine::run::control::RunControl;
use crate::engine::run::load::LoadOrigin;

/// Whom a frame's batch is delivered for.
#[derive(Clone)]
pub(crate) enum BatchTarget {
    /// An outside batch in this scope: a lithia task, or blocking work it started.
    Scope(Arc<Scope>),
    /// A node's run, polled or doing blocking work: child windows while in flight, an outside batch after.
    Run(Arc<RunControl>),
    /// A load: child windows of those it was made in, though the run that made it is over (spec §7.4).
    Load(Arc<LoadOrigin>),
}

/// One batch being collected.
pub(crate) struct Frame {
    pub(crate) target: BatchTarget,
    /// Made at the first record: most frames record nothing, and then build and drop no batch.
    batch: RefCell<Option<Batch>>,
}

impl Frame {
    pub(crate) fn new(target: BatchTarget) -> Frame {
        Frame { target, batch: RefCell::new(None) }
    }

    pub(crate) fn take_batch(&self) -> Batch {
        self.batch.borrow_mut().take().unwrap_or_default()
    }

    /// Takes the batch, if anything was recorded; unlike `take_batch`, builds none otherwise.
    #[inline]
    pub(crate) fn take_recorded(&self) -> Option<Batch> {
        let mut batch: RefMut<'_, Option<Batch>> = self.batch.borrow_mut();
        // Tested first, so a frame that recorded nothing moves no batch out.
        if batch.is_none() {
            return None;
        }
        batch.take()
    }

    /// The batch being collected, made if nothing was recorded yet.
    pub(crate) fn batch_mut(&self) -> RefMut<'_, Batch> {
        RefMut::map(self.batch.borrow_mut(), |batch: &mut Option<Batch>| batch.get_or_insert_with(Batch::default))
    }

    pub(crate) fn scope(&self) -> Arc<Scope> {
        match &self.target {
            BatchTarget::Scope(scope) => scope.clone(),
            BatchTarget::Run(run) => run.scope(),
            BatchTarget::Load(origin) => origin.scope.clone(),
        }
    }
}

/// Where this thread stands: the frame current on it, and how many closures that may not write it is inside. Neither
/// drops, so both outlive every other thread-local; a write or a creation reads them in one lookup (spec §6.1, §6.2).
struct ThreadState {
    frame: Cell<*const Frame>,
    closure_depth: Cell<u32>,
}

/// A copy of where this thread stands, borrowed for one call.
#[derive(Clone, Copy)]
pub(crate) struct ThreadContext<'a> {
    pub(crate) frame: Option<&'a Frame>,
    pub(crate) closure_depth: u32,
}

impl ThreadContext<'_> {
    /// The run this frame belongs to, if it is a run's or that of a load a run emitted.
    pub(crate) fn run(&self) -> Option<&Arc<RunControl>> {
        match self.frame.map(|frame: &Frame| &frame.target) {
            Some(BatchTarget::Run(run)) => Some(run),
            Some(BatchTarget::Load(origin)) => origin.run.as_ref(),
            _ => None,
        }
    }
}

crate::engine::sync::thread_local! {
    static THREAD: ThreadState =
        const { ThreadState { frame: Cell::new(std::ptr::null()), closure_depth: Cell::new(0) } };
}

/// Runs `f` with `frame` current on this thread; the previous frame is current again once `f`
/// returns or unwinds. `let n: u32 = context::entered(&frame, || 1);`
pub(crate) fn entered<R>(frame: &Frame, f: impl FnOnce() -> R) -> R {
    enter(frame, f)
}

/// Runs `f` with no frame current, as between two tasks; the previous frame is current again once
/// `f` returns or unwinds. `let n: u32 = context::unframed(|| 1);`
pub(crate) fn unframed<R>(f: impl FnOnce() -> R) -> R {
    enter(std::ptr::null(), f)
}

#[inline]
fn enter<R>(frame: *const Frame, f: impl FnOnce() -> R) -> R {
    /// Restores the previous frame; private to this call, so it is never leaked or reordered.
    struct Restore {
        previous: *const Frame,
        entered: *const Frame,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = THREAD.try_with(|state: &ThreadState| {
                debug_assert!(std::ptr::eq(state.frame.get(), self.entered), "lithia: frames left out of order");
                state.frame.set(self.previous);
            });
        }
    }
    let previous: *const Frame = THREAD.with(|state: &ThreadState| state.frame.replace(frame));
    let _restore: Restore = Restore { previous, entered: frame };
    f()
}

/// Calls `f` with the current frame, if any.
pub(crate) fn with_frame<R>(f: impl FnOnce(Option<&Frame>) -> R) -> R {
    with_here(|here: ThreadContext<'_>| f(here.frame))
}

/// Calls `f` with where this thread stands, read in one lookup.
#[allow(unsafe_code)]
pub(crate) fn with_here<R>(f: impl FnOnce(ThreadContext<'_>) -> R) -> R {
    let (pointer, closure_depth): (*const Frame, u32) = THREAD
        .try_with(|state: &ThreadState| (state.frame.get(), state.closure_depth.get()))
        .unwrap_or((std::ptr::null(), 0));
    // SAFETY: a non-null pointer was set by `entered`, which outlives its borrow of the frame and
    // restores the previous pointer on return or unwind; its guard is private to it, so it can be
    // neither leaked nor dropped out of order, and the pointer belongs to this thread alone.
    let frame: Option<&Frame> = unsafe { pointer.as_ref() };
    f(ThreadContext { frame, closure_depth })
}

/// The run that creates here: the one being polled, or the one whose blocking work this is.
pub(crate) fn creating_run() -> Option<Arc<RunControl>> {
    with_here(|here: ThreadContext<'_>| here.run().cloned())
}

/// The run that handed over the load whose code runs here, if a load's does.
pub(crate) fn run_of_a_load() -> Option<RunId> {
    with_frame(|frame: Option<&Frame>| match frame.map(|frame: &Frame| &frame.target) {
        Some(BatchTarget::Load(origin)) => origin.run.as_ref().map(|run: &Arc<RunControl>| run.id()),
        _ => None,
    })
}

/// The run that creates here, if any, and the scope a creation joins, read in one lookup (spec §11.3).
pub(crate) fn creation() -> (Option<Arc<RunControl>>, Arc<Scope>) {
    with_here(|here: ThreadContext<'_>| match here.frame {
        Some(frame) => (here.run().cloned(), frame.scope()),
        None => (None, scope::foreign_task_scope()),
    })
}

/// The scope of the current task or thread (spec §11.3).
pub(crate) fn current_scope() -> Arc<Scope> {
    with_frame(|frame: Option<&Frame>| match frame {
        Some(frame) => frame.scope(),
        None => scope::foreign_task_scope(),
    })
}

/// Marks the current thread as running a user closure that may not write (spec §6.1); counts on
/// this thread, so it is not `Send`.
pub(crate) struct ClosureGuard(PhantomData<*const ()>);

impl ClosureGuard {
    #[inline]
    pub(crate) fn enter() -> ClosureGuard {
        THREAD.with(|state: &ThreadState| state.closure_depth.set(state.closure_depth.get() + 1));
        ClosureGuard(PhantomData)
    }
}

impl Drop for ClosureGuard {
    fn drop(&mut self) {
        THREAD.with(|state: &ThreadState| state.closure_depth.set(state.closure_depth.get() - 1));
    }
}

/// How many closures that may not write this thread is inside.
pub(crate) fn closure_depth() -> u32 {
    THREAD.try_with(|state: &ThreadState| state.closure_depth.get()).unwrap_or(0)
}

/// Whether this thread is running an `update`, `modify`, `equals` or read closure.
pub(crate) fn in_closure() -> bool {
    closure_depth() > 0
}

/// Panics if called inside an `update`, `modify` or `equals` closure.
#[track_caller]
pub(crate) fn assert_not_in_closure(operation: &str) {
    refuse_in_closure(closure_depth(), operation);
}

/// Panics if called inside an `update`, `modify` or `equals` closure entered since this thread was inside `outside`.
#[track_caller]
pub(crate) fn assert_no_closure_since(outside: u32, operation: &str) {
    refuse_in_closure(closure_depth() - outside, operation);
}

#[track_caller]
fn refuse_in_closure(depth: u32, operation: &str) {
    if depth > 0 {
        panic!(
            "lithia: {operation} inside an update, modify or equals closure is not allowed; \
             it could deadlock against another thread's write lock"
        );
    }
}

/// Whether the running body's writes to `node` are left alone: a cut writer's rerun (spec §7.4).
pub(crate) fn suppressed(node: NodeId) -> bool {
    with_here(|here: ThreadContext<'_>| here.run().is_some_and(|run: &Arc<RunControl>| run.leaves_alone(node)))
}

/// Starts a write to `node` here: panics inside an `update`, `modify` or `equals` closure, and returns whether the
/// running body's writes to it are left alone, a cut writer's rerun (spec §6.1, §7.4); one lookup for both.
#[track_caller]
pub(crate) fn begin_write(node: NodeId, operation: &str) -> bool {
    // The panic is raised out here, where it is reported at the caller's call site.
    let (depth, suppressed): (u32, bool) = with_here(|here: ThreadContext<'_>| {
        (here.closure_depth, here.run().is_some_and(|run: &Arc<RunControl>| run.leaves_alone(node)))
    });
    refuse_in_closure(depth, operation);
    suppressed
}
