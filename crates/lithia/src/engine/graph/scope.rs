// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Scopes: the root of a subtree of propagation windows, and the scope of each task or thread lithia did not start
//! (spec §11.3).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use tokio::sync::Notify;
use tokio::sync::futures::Notified;

use crate::engine::graph::ids::{ScopeId, next_scope_id};
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::sync::{AtomicUsize, Mutex};

/// Root of a subtree of propagation windows: a lithia task, or any other task or thread.
pub(crate) struct Scope {
    pub(crate) id: ScopeId,
    /// Root windows with open work, plus deferred functions not yet delivered.
    open: AtomicUsize,
    notify: Notify,
    /// Live nodes created in this scope, which only `lithia::testing` reads.
    #[cfg(feature = "test-util")]
    live: AtomicUsize,
    /// `HoldsNodesForNow` guards of this scope, which only `lithia::testing` reads.
    #[cfg(feature = "test-util")]
    holds_for_now: AtomicUsize,
    /// How often the last of those guards was let go of.
    #[cfg(feature = "test-util")]
    times_none_held: AtomicUsize,
    /// Most recent root window, which `defer` attaches to outside lithia tasks.
    last: Mutex<Weak<PropagationWindow>>,
}

impl Scope {
    pub(crate) fn new() -> Arc<Scope> {
        Arc::new(Scope {
            id: next_scope_id(),
            open: AtomicUsize::new(0),
            notify: Notify::new(),
            #[cfg(feature = "test-util")]
            live: AtomicUsize::new(0),
            #[cfg(feature = "test-util")]
            holds_for_now: AtomicUsize::new(0),
            #[cfg(feature = "test-util")]
            times_none_held: AtomicUsize::new(0),
            last: Mutex::new(Weak::new()),
        })
    }

    pub(crate) fn open_work(&self) {
        self.open.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn close_work(&self) {
        let before: usize = self.open.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before > 0, "lithia: scope {} returned a token it did not hold", self.id);
        if before == 1 {
            self.notify.notify_waiters();
        }
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.open.load(Ordering::SeqCst) == 0
    }

    /// Waits until no propagation window of this scope has open work.
    pub(crate) async fn wait_settled(&self) {
        loop {
            let notified: Notified<'_> = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_settled() {
                return;
            }
            notified.await;
        }
    }

    /// Counts a node created in this scope, for `lithia::testing::live_nodes`; nothing without `test-util`.
    #[inline]
    pub(crate) fn node_created(&self) {
        #[cfg(feature = "test-util")]
        self.live.fetch_add(1, Ordering::SeqCst);
    }

    /// Takes a freed node created in this scope off its count.
    #[cfg(feature = "test-util")]
    pub(crate) fn node_freed(&self) {
        let before: usize = self.live.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before > 0, "lithia: scope {} counted fewer live nodes than it holds", self.id);
    }

    /// The live nodes created in this scope.
    #[cfg(feature = "test-util")]
    pub(crate) fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// How often the engine holds nodes of this scope for a moment, which `live` counts until it lets go of them, and
    /// how many times it has let go of the last.
    #[cfg(feature = "test-util")]
    pub(crate) fn holds_for_now(&self) -> (usize, usize) {
        (self.holds_for_now.load(Ordering::SeqCst), self.times_none_held.load(Ordering::SeqCst))
    }

    pub(crate) fn set_last(&self, window: &Arc<PropagationWindow>) {
        *self.last.lock() = Arc::downgrade(window);
    }

    pub(crate) fn last(&self) -> Option<Arc<PropagationWindow>> {
        self.last.lock().upgrade()
    }
}

/// An open-work token of a scope, returned when dropped; a panic cannot keep the scope from settling.
pub(crate) struct ScopeToken(Arc<Scope>);

impl ScopeToken {
    /// Takes a token from `scope`.
    pub(crate) fn take(scope: Arc<Scope>) -> ScopeToken {
        scope.open_work();
        ScopeToken(scope)
    }

    pub(crate) fn scope(&self) -> &Arc<Scope> {
        &self.0
    }
}

impl Drop for ScopeToken {
    fn drop(&mut self) {
        self.0.close_work();
    }
}

/// Held while the engine itself may keep nodes of a scope alive: over a poll of a task of it, and until a stopped body
/// has let go of its captures. `lithia::testing::live_nodes` waits for it; nothing without `test-util`.
pub(crate) struct HoldsNodesForNow(#[cfg(feature = "test-util")] Arc<Scope>);

impl HoldsNodesForNow {
    /// Counts one hold on nodes of `scope`.
    #[inline]
    pub(crate) fn of(#[allow(unused_variables)] scope: &Arc<Scope>) -> HoldsNodesForNow {
        #[cfg(feature = "test-util")]
        scope.holds_for_now.fetch_add(1, Ordering::SeqCst);
        HoldsNodesForNow(
            #[cfg(feature = "test-util")]
            scope.clone(),
        )
    }
}

#[cfg(feature = "test-util")]
impl Drop for HoldsNodesForNow {
    fn drop(&mut self) {
        let before: usize = self.0.holds_for_now.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before > 0, "lithia: scope {} let go of more holds than it took", self.0.id);
        if before == 1 {
            self.0.times_none_held.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// A plain tokio task and the scope its writes go to.
type TaskScope = (tokio::task::Id, Weak<Scope>);
/// The scope of each plain task that wrote, by task id, and the size at which gone ones are pruned next.
struct TaskScopes {
    map: BTreeMap<tokio::task::Id, Weak<Scope>>,
    prune_at: usize,
}
/// The scope this thread's writes go to outside any task.
type ThreadScope = Option<Arc<Scope>>;

crate::engine::sync::thread_local! {
    static THREAD_SCOPE: RefCell<ThreadScope> = const { RefCell::new(None) };
    /// The task whose scope this thread looked up last, so its repeated writes skip `TASK_SCOPES`.
    static LAST_TASK: RefCell<Option<TaskScope>> = const { RefCell::new(None) };
}

/// The scope of a task or thread lithia did not start.
pub(crate) fn foreign_task_scope() -> Arc<Scope> {
    if let Some(id) = tokio::task::try_id() {
        return task_scope(id);
    }
    THREAD_SCOPE
        .try_with(|slot: &RefCell<ThreadScope>| slot.borrow_mut().get_or_insert_with(Scope::new).clone())
        .unwrap_or_else(|_| Scope::new())
}

/// Scopes of tasks lithia did not start, by task id.
#[allow(clippy::disallowed_types)] // loom models run no tokio tasks
static TASK_SCOPES: parking_lot::Mutex<TaskScopes> =
    parking_lot::Mutex::new(TaskScopes { map: BTreeMap::new(), prune_at: 64 });

fn task_scope(id: tokio::task::Id) -> Arc<Scope> {
    // A live cached scope is the one the map holds: an entry is replaced only once its scope is gone.
    let cached: Option<Arc<Scope>> = LAST_TASK
        .try_with(|last: &RefCell<Option<TaskScope>>| {
            last.borrow()
                .as_ref()
                .filter(|(known, _): &&(tokio::task::Id, Weak<Scope>)| *known == id)
                .and_then(|(_, weak): &(tokio::task::Id, Weak<Scope>)| weak.upgrade())
        })
        .ok()
        .flatten();
    if let Some(scope) = cached {
        return scope;
    }
    let scope: Arc<Scope> = {
        let mut scopes: parking_lot::MutexGuard<'_, TaskScopes> = TASK_SCOPES.lock();
        match scopes.map.get(&id).and_then(Weak::upgrade) {
            Some(scope) => scope,
            None => {
                // Pruned when the map has doubled since, so many live tasks prune in amortized O(1).
                if scopes.map.len() >= scopes.prune_at {
                    scopes.map.retain(|_, weak: &mut Weak<Scope>| weak.strong_count() > 0);
                    scopes.prune_at = (scopes.map.len() * 2).max(64);
                }
                // Open propagation windows hold their scope, so a flush finds it while work remains; once the
                // scope is gone there is nothing left to wait for, and a fresh one is equivalent.
                let scope: Arc<Scope> = Scope::new();
                scopes.map.insert(id, Arc::downgrade(&scope));
                scope
            }
        }
    };
    let _ = LAST_TASK.try_with(|last: &RefCell<Option<TaskScope>>| {
        *last.borrow_mut() = Some((id, Arc::downgrade(&scope)));
    });
    scope
}
