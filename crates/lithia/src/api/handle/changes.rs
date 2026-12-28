// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The `changes()` stream of a node's values, and of its state or its error (spec §3.4, §3.6, §10.5).

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_core::Stream;
use futures_core::stream::FusedStream;
use tokio_stream::wrappers::WatchStream;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::{HandlePart, NodeHandle};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::node::{ChangeSender, ChangeSeq, NodeRef, TypedNodeRef, WeakNodeRef, WeakTypedNodeRef};
use crate::engine::graph::outputs::OutputCell;
use crate::engine::graph::place::ValueLocation;
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::sync::AtomicBool;
use crate::{NodeValue, Ref};

/// `Unpin` `Stream<Item = Ref<K>>` of a node's values, current value first; holds the node weakly.
/// `while let Some(v) = changes.next().await { println!("{v}"); }`
pub struct Changes<K: NodeValue> {
    watched: Watched<K>,
    inner: Option<WatchStream<ChangeSeq>>,
}

/// What a stream watches: a node's own value, an output of a host-node (spec §3.7 rule 1), or a node's stabilized
/// state or error (spec §3.4).
enum Watched<K: NodeValue> {
    Node(WeakTypedNodeRef<K>),
    Output(WeakNodeRef, std::sync::Weak<OutputCell<K>>),
    Stabilized(StabilizedWatch<K>),
}

/// A node's state or error, watched: read by `read` of the node and the output named, and changed whenever the stamp
/// of `part` moves; the stamp last yielded, if any.
struct StabilizedWatch<K> {
    node: WeakNodeRef,
    output: Option<u32>,
    part: HandlePart,
    read: fn(&NodeHandle) -> Ref<K>,
    last: Option<Stamp>,
}

/// What a wake of a stream finds: a value to return, nothing new for it, or its end.
enum Found<K> {
    Value(Ref<K>),
    Same,
    End,
}

impl<K: NodeValue> Watched<K> {
    /// What the stream yields now: the current value, unless the node is gone or a ghost; for a state or error,
    /// only a change of it, and the ghost's state once.
    fn value(&mut self) -> Found<K> {
        let found: Option<Ref<K>> = match self {
            Watched::Node(node) => node
                .upgrade()
                .filter(|node: &TypedNodeRef<K>| !node.as_node().visible_state().is_ghost())
                .and_then(|node: TypedNodeRef<K>| node.value().load()),
            Watched::Output(host, cell) => (|| -> Option<Ref<K>> {
                let _host: NodeRef = host.upgrade()?;
                let cell: Arc<OutputCell<K>> = cell.upgrade()?;
                if cell.visible_state.is_ghost() { None } else { cell.value.load() }
            })(),
            Watched::Stabilized(stabilized) => return stabilized.value(),
        };
        found.map_or(Found::End, Found::Value)
    }

    /// The node watched, if it lives.
    fn node(&self) -> Option<NodeRef> {
        match self {
            Watched::Node(node) => node.upgrade().map(|node: TypedNodeRef<K>| -> NodeRef { node }),
            Watched::Output(host, _) => host.upgrade(),
            Watched::Stabilized(stabilized) => stabilized.node.upgrade(),
        }
    }
}

impl<K: NodeValue> StabilizedWatch<K> {
    fn value(&mut self) -> Found<K> {
        let Some(node) = self.node.upgrade() else { return Found::End };
        let stamp: SubNode = if self.part == HandlePart::Error { SubNode::ERROR } else { SubNode::STATE };
        let visible: &VisibleState = node.visible_state_of(self.output);
        let now: Stamp = visible.stamps.stamp(stamp);
        if self.last == Some(now) {
            // Its disposal stabilized the state alone; a stream of the error ends with it.
            return if visible.is_ghost() { Found::End } else { Found::Same };
        }
        self.last = Some(now);
        Found::Value((self.read)(&NodeHandle { node, output_index: self.output, part: self.part }))
    }
}

impl<K: NodeValue> Changes<K> {
    pub(crate) fn new(place: &ValueLocation<K>) -> Changes<K> {
        // `streamed` is set for a stream of the node's own value only: an output's change wakes its
        // own streams, and its host-node's changes need not take the sender's lock for them.
        let subscribe = |slot: &mut Option<ChangeSender>,
                         streamed: Option<&AtomicBool>|
         -> Option<tokio::sync::watch::Receiver<ChangeSeq>> {
            // The value of a constant changes no more.
            let constant: bool = matches!(place, ValueLocation::Node(node) if node.as_node().is_constant());
            if constant || place.visible_state().is_ghost() {
                return None;
            }
            let sender: &ChangeSender = slot.get_or_insert_with(|| tokio::sync::watch::channel(0).0);
            let receiver: tokio::sync::watch::Receiver<ChangeSeq> = sender.subscribe();
            if let Some(streamed) = streamed {
                // Before the stream's first read of the value: see `VisibleState::notify_changes`.
                streamed.store(true, std::sync::atomic::Ordering::SeqCst);
                crate::engine::sync::fence(std::sync::atomic::Ordering::SeqCst);
            }
            Some(receiver)
        };
        let (watched, receiver): (Watched<K>, Option<tokio::sync::watch::Receiver<ChangeSeq>>) = match place {
            ValueLocation::Node(node) => {
                let receiver: Option<tokio::sync::watch::Receiver<ChangeSeq>> = subscribe(
                    &mut node.as_node().visible_state().changes.lock(),
                    Some(&node.as_node().visible_state().streamed),
                );
                (Watched::Node(Arc::downgrade(node)), receiver)
            }
            // An output's stream wakes on the output's changes alone (spec §3.7 rule 1).
            ValueLocation::Output(host, cell) => {
                let receiver: Option<tokio::sync::watch::Receiver<ChangeSeq>> =
                    subscribe(&mut cell.visible_state.changes.lock(), None);
                (Watched::Output(Arc::downgrade(host), Arc::downgrade(cell)), receiver)
            }
        };
        Changes { watched, inner: receiver.map(WatchStream::new) }
    }

    /// A stream of the state or the error of `handle`'s node, as `read` reads it, current first (spec §3.4).
    pub(crate) fn stabilized(handle: &NodeHandle, read: fn(&NodeHandle) -> Ref<K>) -> Changes<K> {
        let receiver: Option<tokio::sync::watch::Receiver<ChangeSeq>> =
            (!handle.visible_state().is_ghost()).then(|| {
                let mut slot: crate::engine::sync::MutexGuard<'_, Option<ChangeSender>> =
                    handle.visible_state().stamps.watchers.lock();
                slot.get_or_insert_with(|| tokio::sync::watch::channel(0).0).subscribe()
            });
        let stabilized: StabilizedWatch<K> = StabilizedWatch {
            node: std::sync::Arc::downgrade(&handle.node),
            output: handle.output_index,
            part: handle.part,
            read,
            last: None,
        };
        Changes { watched: Watched::Stabilized(stabilized), inner: receiver.map(WatchStream::new) }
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
        loop {
            let Some(inner) = this.inner.as_mut() else {
                return Poll::Ready(None);
            };
            match Pin::new(inner).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => {
                    this.inner = None;
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(_)) => match this.watched.value() {
                    Found::Value(value) => return Poll::Ready(Some(value)),
                    // A change of what another stream of its channel watches: it waits for the next.
                    Found::Same => {}
                    Found::End => {
                        this.inner = None;
                        return Poll::Ready(None);
                    }
                },
            }
        }
    }
}

/// Ended once it has returned `None`, so `select!` can poll it without `fuse()`
/// ([spec §3.6](https://lilybw.com/lithia/spec/#36-bodies-items-and-changes)).
impl<K: NodeValue> FusedStream for Changes<K> {
    fn is_terminated(&self) -> bool {
        self.inner.is_none()
    }
}

impl<K: NodeValue> Drop for Changes<K> {
    fn drop(&mut self) {
        // The last stream of a memo may leave it unread (spec §12).
        if self.inner.take().is_some()
            && let Some(node) = self.watched.node()
        {
            crate::engine::lifetime::support::counts::check_unread(&*node);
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

    use crate::SourceHandle;
    use crate::api::options::{Options, Policies};
    use crate::api::site::{Site, SupportHeldCounter};
    use crate::expand::hosts::{source_host, source_out};
    use crate::expand::options::no_implicit;
    use crate::expand::outputs::{OutputDecl, OutputIndex, output_decl};

    fn here() -> &'static str {
        "changes::tests"
    }

    static HELD: SupportHeldCounter = SupportHeldCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "", "", "", &HELD);

    /// A stream of an output leaves its host-node's flag unset, so the host's own changes take no
    /// sender's lock for it; a stream of the host-node's own value sets it (spec §3.7 rule 1).
    #[test]
    fn a_stream_of_an_output_flags_only_the_output() {
        let out: OutputIndex<u32> = OutputIndex::new(0);
        let output: OutputDecl = output_decl(&SITE, out, Some(1), Options::new(Policies::new()), no_implicit);
        let host: SourceHandle<u32> = source_host(&SITE, 0, Options::new(Policies::new()), vec![output]);
        let output: SourceHandle<u32> = source_out(&host, out);
        let streamed =
            |node: &SourceHandle<u32>| -> bool { node.node.as_node().visible_state().streamed.load(Ordering::Acquire) };
        let of_output: super::Changes<u32> = output.changes();
        assert!(!streamed(&host), "a stream of an output flagged its host-node's own streams");
        let of_host: super::Changes<u32> = host.changes();
        assert!(streamed(&host));
        drop((of_output, of_host));
    }
}
