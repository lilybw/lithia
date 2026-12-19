// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The `changes()` stream (spec §3.6, §10.5).

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_core::Stream;
use futures_core::stream::FusedStream;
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
    fn value(&self) -> Option<Ref<K>> {
        match self {
            Watched::Node(node) => node
                .upgrade()
                .filter(|node: &TypedNodeRef<K>| !node.header.is_ghost())
                .and_then(|node: TypedNodeRef<K>| node.value.load()),
            Watched::Output(host, cell) => {
                let host: crate::graph::node::NodeRef = host.upgrade()?;
                if host.header().is_ghost() {
                    return None;
                }
                cell.upgrade()?.value.load()
            }
        }
    }
}

impl<K: NodeValue> Changes<K> {
    pub(crate) fn new(place: &Place<K>) -> Changes<K> {
        let header: &Header = place.header();
        // `streamed` is set for a stream of the node's own value only: an output's change wakes its
        // own streams, and its host-node's changes need not take the sender's lock for them.
        let subscribe = |slot: &mut Option<ChangeSender>,
                         streamed: Option<&AtomicBool>|
         -> Option<tokio::sync::watch::Receiver<ChangeSeq>> {
            if header.is_ghost() {
                return None;
            }
            let sender: &ChangeSender = slot.get_or_insert_with(|| tokio::sync::watch::channel(0).0);
            let receiver: tokio::sync::watch::Receiver<ChangeSeq> = sender.subscribe();
            if let Some(streamed) = streamed {
                // Before the stream's first read of the value: see `Header::notify_changes`.
                streamed.store(true, std::sync::atomic::Ordering::SeqCst);
                crate::sync::fence(std::sync::atomic::Ordering::SeqCst);
            }
            Some(receiver)
        };
        let (watched, receiver): (Watched<K>, Option<tokio::sync::watch::Receiver<ChangeSeq>>) = match place {
            Place::Node(node) => {
                let receiver: Option<tokio::sync::watch::Receiver<ChangeSeq>> =
                    subscribe(&mut node.header.changes.lock(), Some(&node.header.streamed));
                (Watched::Node(Arc::downgrade(node)), receiver)
            }
            // An output's stream wakes on the output's changes alone (spec §3.7 rule 1).
            Place::Output(host, cell) => {
                let receiver: Option<tokio::sync::watch::Receiver<ChangeSeq>> =
                    subscribe(&mut cell.changes.lock(), None);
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
                let value: Option<Ref<K>> = this.watched.value();
                if value.is_none() {
                    this.inner = None;
                }
                Poll::Ready(value)
            }
        }
    }
}

/// Ended once it has returned `None`, so `select!` can poll it without `fuse()` (spec §3.6).
impl<K: NodeValue> FusedStream for Changes<K> {
    fn is_terminated(&self) -> bool {
        self.inner.is_none()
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

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use std::sync::atomic::Ordering;

    use crate::SourceNode;
    use crate::expand::hosts::{source_host, source_out};
    use crate::graph::outputs::{Out, OutputDecl, output_decl};
    use crate::options::{Options, Shape, no_implicit};
    use crate::site::{Site, SiteCounter};

    fn here() -> &'static str {
        "changes::tests"
    }

    static HELD: SiteCounter = SiteCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "", "", "", &HELD);

    /// A stream of an output leaves its host-node's flag unset, so the host's own changes take no
    /// sender's lock for it; a stream of the host-node's own value sets it (spec §3.7 rule 1).
    #[test]
    fn a_stream_of_an_output_flags_only_the_output() {
        let out: Out<u32> = Out::new(0);
        let outputs =
            || -> Vec<OutputDecl> { vec![output_decl(out, Some(1), false, Options::new(Shape::new()), no_implicit)] };
        let host: SourceNode<u32> = source_host(&SITE, || 0, Options::new(Shape::new()), no_implicit, outputs);
        let output: SourceNode<u32> = source_out(&host, out);
        let streamed = |node: &SourceNode<u32>| -> bool { node.node.header().streamed.load(Ordering::Acquire) };
        let of_output: super::Changes<u32> = output.changes();
        assert!(!streamed(&host), "a stream of an output flagged its host-node's own streams");
        let of_host: super::Changes<u32> = host.changes();
        assert!(streamed(&host));
        drop((of_output, of_host));
    }
}
