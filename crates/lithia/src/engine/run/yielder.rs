// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The yielder a generator body publishes items through (spec §3.6, §8).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};

use crate::NodeValue;
use crate::engine::graph::node::NodeRef;
use crate::engine::run::control::RunControl;
use crate::engine::run::future::typed;

/// Publishes a generator body's items; `yield x` lowers to `yielder.item(x).await` (spec §16).
#[doc(hidden)]
pub struct Yielder<K: NodeValue> {
    /// The run's control, through whose weak reference the items reach the node (spec §10.1).
    pub(super) shared: Arc<RunControl>,
    /// The comparator the run started with, which every item it yields is compared with (spec §10.1).
    pub(super) equals: Option<crate::api::options::Equals<K>>,
    pub(super) item: std::marker::PhantomData<fn(K)>,
}

impl<K: NodeValue> Yielder<K> {
    /// Publishes `value` as the node's latest item, then ends the run's current poll.
    pub fn item(&self, value: K) -> YieldItem<'_, K> {
        YieldItem { yielder: self, value: Some(value) }
    }
}

/// Future of one `yield`: publishes on its first poll and completes on its second.
#[doc(hidden)]
pub struct YieldItem<'a, K: NodeValue> {
    pub(super) yielder: &'a Yielder<K>,
    pub(super) value: Option<K>,
}

impl<K: NodeValue> Unpin for YieldItem<'_, K> {}

impl<K: NodeValue> Future for YieldItem<'_, K> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this: &mut YieldItem<'_, K> = self.get_mut();
        match this.value.take() {
            Some(value) => {
                let node: Option<NodeRef> = this.yielder.shared.node.upgrade();
                match node.as_ref().and_then(|node: &NodeRef| Some((node.header(), typed::<K>(node)?))) {
                    Some((header, typed)) => crate::engine::run::future::publish(
                        header,
                        &typed.value,
                        &this.yielder.shared,
                        value,
                        this.yielder.equals.as_ref(),
                    ),
                    None => crate::engine::lifetime::drops::drop_owned(value, None),
                }
                // Read by the same poll, on the same thread.
                this.yielder.shared.yielded.store(true, Ordering::Relaxed);
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            None => Poll::Ready(()),
        }
    }
}
