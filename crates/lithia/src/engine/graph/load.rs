// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Loads: a value a node awaits, its own or an output's, which a body emitted or `load` brought from outside. The node
//! holds the load of its latest write alone, so a later write drops it (spec §3.6, §3.7).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Waker;

use crate::NodeValue;
use crate::engine::graph::outputs::AnyValue;
use crate::engine::sync::{Mutex, MutexGuard};

/// A value a node awaits, once it is there; none where it turns out to be no value, as `()` is for a node that emits.
pub(crate) type ValueOnceThere = Pin<Box<dyn Future<Output = Option<AnyValue>> + Send>>;

/// What `future` gives, as its load awaits it.
pub(crate) fn once_there<T: NodeValue>(future: impl Future<Output = T> + Send + 'static) -> ValueOnceThere {
    Box::pin(async move { Some(Arc::new(future.await) as AnyValue) })
}

/// Who a load is for: the body whose run emitted it and owns it, or whoever called `load`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadOwner {
    /// A run of the node's body: what stops the run drops the load.
    Body,
    /// Nobody: only a later write to the same node, or the node's end, drops it.
    Outside,
}

/// A load under way, shared by the node that awaits it and the task that polls it.
pub(crate) struct Load {
    /// The output it is for, by its index; none for the node's own value.
    pub(crate) output: Option<u32>,
    pub(crate) owner: LoadOwner,
    waker: Mutex<Option<Waker>>,
}

impl Load {
    pub(crate) fn new(output: Option<u32>, owner: LoadOwner) -> Arc<Load> {
        Arc::new(Load { output, owner, waker: Mutex::new(None) })
    }

    /// Has `waker` woken once the load is dropped.
    pub(crate) fn set_waker(&self, waker: &Waker) {
        let mut slot: MutexGuard<'_, Option<Waker>> = self.waker.lock();
        match slot.as_ref() {
            Some(existing) if existing.will_wake(waker) => {}
            _ => *slot = Some(waker.clone()),
        }
    }

    /// Wakes its task, which ends once it finds the load no longer awaited; called with no lock held.
    pub(crate) fn wake(&self) {
        let waker: Option<Waker> = self.waker.lock().clone();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Loads a step dropped, to wake once it holds no lock.
#[must_use = "a dropped load ends once its task is woken"]
#[derive(Default)]
pub(crate) struct DroppedLoads(smallvec::SmallVec<[Arc<Load>; 1]>);

impl DroppedLoads {
    pub(crate) fn add(&mut self, load: Option<Arc<Load>>) {
        self.0.extend(load);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Wakes the task of each.
    pub(crate) fn wake(self) {
        for load in self.0 {
            load.wake();
        }
    }
}
