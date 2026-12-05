// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The `changes()` stream (spec §3.6, §10.5).

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_core::Stream;
use tokio_stream::wrappers::WatchStream;

use crate::graph::node::{ChangeSender, ChangeSeq, Header, TypedNodeRef, WeakNodeRef, WeakTypedNodeRef};
use crate::graph::outputs::OutputCell;
use crate::place::Place;
use crate::sync::AtomicBool;
use crate::{NodeValue, Ref};

/// `Unpin` `Stream<Item = Ref<K>>` of a node's values, current value first; holds the node weakly.
/// `while let Some(v) = changes.next().await { println!("{v}"); }`
pub struct Changes<K: NodeValue> {
    watched: Watched<K>,
    inner: Option<WatchStream<ChangeSeq>>,
}

/// What a stream watches: a node's own value, or an output of a host-node (spec §3.7 rule 1).
enum Watched<K: NodeValue> {
    Node(WeakTypedNodeRef<K>),
    Output(WeakNodeRef, std::sync::Weak<OutputCell<K>>),
}

impl<K: NodeValue> Watched<K> {
    /// The current value, unless the node is gone or a ghost.
    fn value(&self) -> Option<Arc<K>> {
        match self {
            Watched::Node(node) => node
                .upgrade()
                .filter(|node: &TypedNodeRef<K>| !node.header.is_ghost())
                .and_then(|node: TypedNodeRef<K>| node.value.load_full()),
            Watched::Output(host, cell) => {
                let host: crate::graph::node::NodeRef = host.upgrade()?;
                if host.header().is_ghost() {
                    return None;
                }
                cell.upgrade()?.value.load_full()
            }
        }
    }
}

impl<K: NodeValue> Changes<K> {
    pub(crate) fn new(place: &Place<K>) -> Changes<K> {
        let header: &Header = place.header();
        // `streamed` is set before the stream's first read of the value: a change that lands
        // meanwhile is then read, or sees the flag and wakes the stream (`Header::notify_changes`).
        let subscribe = |slot: &mut Option<ChangeSender>,
                         streamed: &AtomicBool|
         -> Option<tokio::sync::watch::Receiver<ChangeSeq>> {
            if header.is_ghost() {
                return None;
            }
            let sender: &ChangeSender = slot.get_or_insert_with(|| tokio::sync::watch::channel(0).0);
            let receiver: tokio::sync::watch::Receiver<ChangeSeq> = sender.subscribe();
            streamed.store(true, std::sync::atomic::Ordering::Release);
            Some(receiver)
        };
        let (watched, receiver): (Watched<K>, Option<tokio::sync::watch::Receiver<ChangeSeq>>) = match place {
            Place::Node(node) => {
                let receiver: Option<tokio::sync::watch::Receiver<ChangeSeq>> =
                    subscribe(&mut node.header.changes.lock(), &node.header.streamed);
                (Watched::Node(Arc::downgrade(node)), receiver)
            }
            // An output's stream wakes on the output's changes alone (spec §3.7 rule 1).
            Place::Output(host, cell) => {
                let receiver: Option<tokio::sync::watch::Receiver<ChangeSeq>> =
                    subscribe(&mut cell.changes.lock(), &cell.streamed);
                (Watched::Output(Arc::downgrade(host), Arc::downgrade(cell)), receiver)
            }
        };
        Changes { watched, inner: receiver.map(WatchStream::new) }
    }

    /// Next value, or `None` once the node is freed or disposed.
    pub async fn next(&mut self) -> Option<Ref<K>> {
        poll_fn(|cx: &mut Context<'_>| Pin::new(&mut *self).poll_next(cx)).await
    }
}

impl<K: NodeValue> Stream for Changes<K> {
    type Item = Ref<K>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this: &mut Changes<K> = self.get_mut();
        let Some(inner) = this.inner.as_mut() else {
            return Poll::Ready(None);
        };
        match Pin::new(inner).poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => {
                this.inner = None;
                Poll::Ready(None)
            }
            Poll::Ready(Some(_)) => {
                let value: Option<Arc<K>> = this.watched.value();
                if value.is_none() {
                    this.inner = None;
                }
                Poll::Ready(value.map(Ref::new))
            }
        }
    }
}

impl<K: NodeValue> Drop for Changes<K> {
    fn drop(&mut self) {
        // The last stream of a memo may leave it unread (spec §12).
        if self.inner.take().is_some() {
            match &self.watched {
                Watched::Node(node) => {
                    if let Some(node) = node.upgrade() {
                        crate::lifetime::support::check_unread(&node.header);
                    }
                }
                Watched::Output(host, _) => {
                    if let Some(host) = host.upgrade() {
                        crate::lifetime::support::check_unread(host.header());
                    }
                }
            }
        }
    }
}

impl<K: NodeValue> std::fmt::Debug for Changes<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Changes").field("ended", &self.inner.is_none()).finish()
    }
}
