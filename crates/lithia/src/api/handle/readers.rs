// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's state and its error, read as values, as dependencies and as streams (spec §3.4).

use std::fmt;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_core::Stream;
use futures_core::stream::FusedStream;

use crate::api::handle::changes::Changes;
use crate::api::handle::{HandlePart, NodeHandle, Readable};
use crate::engine::graph::ids::NodeId;
use crate::engine::lifetime::handles::{
    HandleAnchoring, anchor_outside, count_dropped_handle, count_new_handle, record_field, take_moved,
};
use crate::engine::lifetime::support::counts::settle_later;
use crate::{DisposedError, Failure, Ref, State};

/// What a reader holds: its node, the output its handle named, and how it counts, as an `Accessor` does (spec §10.1).
struct PartReader {
    handle: NodeHandle,
    count: HandleAnchoring,
    /// Whether it counts towards its node's life yet: one taken outside a capture counts once it is kept (spec §3.4).
    // The reader's own state: two threads keeping one reader at once count it once, whichever does.
    #[allow(clippy::disallowed_types)]
    counted: std::sync::atomic::AtomicBool,
}

impl PartReader {
    /// A reader of `part` of `handle`'s node, counted as a new handle is.
    #[allow(clippy::disallowed_types)]
    fn new(handle: &NodeHandle, part: HandlePart) -> PartReader {
        let handle: NodeHandle = NodeHandle { node: handle.node.clone(), output_index: handle.output_index, part };
        let internal: bool = count_new_handle(&handle, false);
        PartReader { handle, count: HandleAnchoring::new(internal), counted: std::sync::atomic::AtomicBool::new(true) }
    }

    /// A reader of `part` of `handle`'s node that counts once kept, so a read at once counts nothing; in a body's
    /// capture session it is a capture, counted at once.
    #[allow(clippy::disallowed_types)]
    fn lazy(handle: NodeHandle, part: HandlePart) -> PartReader {
        let handle: NodeHandle = NodeHandle { node: handle.node, output_index: handle.output_index, part };
        let counted: bool = crate::expand::capture::active();
        let internal: bool = counted && count_new_handle(&handle, false);
        PartReader {
            handle,
            count: HandleAnchoring::new(internal),
            counted: std::sync::atomic::AtomicBool::new(counted),
        }
    }

    /// Counts the reader as the outside handle it was taken as, if it does not count yet: once it is polled or a
    /// body takes it over.
    fn keep(&self) {
        if !self.counted.swap(true, std::sync::atomic::Ordering::Relaxed) {
            anchor_outside(&self.handle, false);
        }
    }

    /// Whether it anchors its node: a reader reads, so it anchors only a node with a body, as an `Accessor` does.
    fn anchoring(&self) -> bool {
        self.handle.node.has_body()
    }

    /// The id of the node its handle named: an output's own (spec §5.1).
    fn id(&self) -> NodeId {
        match self.handle.output_index {
            Some(index) => self.handle.node.outputs()[index as usize].id(),
            None => self.handle.node.identity().id,
        }
    }
}

impl Clone for PartReader {
    /// Outside a capture this keeps the reader cloned too; a body's capture counts alone (spec §3.4).
    fn clone(&self) -> PartReader {
        let captured: bool = crate::expand::capture::active();
        if !captured {
            self.keep();
        }
        let clone: PartReader = PartReader::new(&self.handle, self.handle.part);
        if captured && !self.counted.load(std::sync::atomic::Ordering::Relaxed) {
            // The capture may be the first to reach the node, which then runs what it declined (spec §7.2).
            settle_later(self.handle.node.clone(), false);
        }
        clone
    }
}

impl Drop for PartReader {
    fn drop(&mut self) {
        if self.counted.load(std::sync::atomic::Ordering::Relaxed) {
            let anchoring: bool = self.anchoring();
            count_dropped_handle(&self.handle, &self.count, anchoring);
        }
    }
}

/// The states, each in an `Arc` a read shares, so a read allocates nothing.
fn state_ref(state: State) -> Ref<State> {
    #[allow(clippy::disallowed_types)]
    static STATES: std::sync::OnceLock<[Arc<State>; 4]> = std::sync::OnceLock::new();
    let states: &[Arc<State>; 4] =
        STATES.get_or_init(|| [State::Ready, State::Pending, State::Failed, State::Ghost].map(Arc::new));
    let index: usize = match state {
        State::Ready => 0,
        State::Pending => 1,
        State::Failed => 2,
        State::Ghost => 3,
    };
    Ref::new(states[index].clone())
}

/// The state of `handle`'s node, as a read gives it.
fn read_state(handle: &NodeHandle) -> Ref<State> {
    state_ref(handle.state())
}

/// The error of `handle`'s node, as a read gives it.
fn read_error(handle: &NodeHandle) -> Ref<Option<Arc<Failure>>> {
    Ref::from(handle.error())
}

macro_rules! reader {
    ($(#[$doc:meta])* $ty:ident, $value:ty, $part:expr, $read:ident) => {
        $(#[$doc])*
        pub struct $ty {
            watch: PartReader,
            stream: Option<Changes<$value>>,
        }

        impl $ty {
            /// A reader of `handle`'s node, which counts as a new handle does once it is kept (spec §3.4).
            pub(crate) fn of(handle: NodeHandle) -> $ty {
                $ty { watch: PartReader::lazy(handle, $part), stream: None }
            }

            /// The stabilized one, current once the node's children are released; an output's is its host-node's
            /// ([spec §3.4], [§3.7] rule 5).
            ///
            /// [spec §3.4]: https://lilybw.com/lithia/spec/#34-state-and-error
            /// [§3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
            pub fn get(&self) -> Ref<$value> {
                $read(&self.watch.handle)
            }

            /// The identity of the node it reads, as its handle's `id()` gives it
            /// ([spec §5.1](https://lilybw.com/lithia/spec/#51-identity-and-site)).
            pub fn id(&self) -> NodeId {
                self.watch.id()
            }

            /// The next one: the current one first, then each change; `None` once the node is disposed.
            pub async fn next(&mut self) -> Option<Ref<$value>> {
                poll_fn(|cx: &mut Context<'_>| Pin::new(&mut *self).poll_next(cx)).await
            }

            /// Clones the reader for a body, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_capture_ro(&self) -> Self {
                crate::expand::capture::read_only(|| self.clone())
            }

            /// Flags the reader a `move` body is about to take as internal.
            #[doc(hidden)]
            pub fn __lithia_move(&self) {
                self.watch.keep();
                take_moved(&self.watch.handle, &self.watch.count, false, self.watch.anchoring());
            }

            /// Like `__lithia_move`, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_move_ro(&self) {
                crate::expand::capture::read_only(|| self.__lithia_move())
            }

            /// A field path whose value is this reader.
            #[doc(hidden)]
            pub fn __lithia_is_handle(&self) -> bool {
                true
            }

            /// Records the reader's node as one a body reaching it by a field path reads.
            #[doc(hidden)]
            pub fn __lithia_field(&self) {
                record_field(&self.watch.handle, false);
            }
        }

        /// Clones the reader as a handle is cloned, a capture in a body's capture session; the stream starts anew.
        impl Clone for $ty {
            fn clone(&self) -> $ty {
                $ty { watch: self.watch.clone(), stream: None }
            }
        }

        impl crate::api::handle::sealed::Sealed for $ty {}

        /// A reader is a dependency that reruns its child only when what it reads changes ([spec §3.4], [§7.6]).
        ///
        /// [spec §3.4]: https://lilybw.com/lithia/spec/#34-state-and-error
        /// [§7.6]: https://lilybw.com/lithia/spec/#76-outputs-and-sub-nodes
        impl Readable for $ty {
            type Value = $value;
            fn get(&self) -> Ref<$value> {
                $read(&self.watch.handle)
            }
            fn try_get(&self) -> Result<Ref<$value>, DisposedError> {
                Ok($read(&self.watch.handle))
            }
            fn changes(&self) -> Changes<$value> {
                Changes::stabilized(&self.watch.handle, $read)
            }
            fn __lithia_node(&self) -> NodeHandle {
                self.watch.handle.clone()
            }
            fn __lithia_move_dep(&self, read_only: bool) {
                if read_only { self.__lithia_move_ro() } else { self.__lithia_move() }
            }
        }

        /// A stream of what it reads, as `changes()` is: current first, then each change, never a repeat.
        impl Stream for $ty {
            type Item = Ref<$value>;

            fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Ref<$value>>> {
                let this: &mut $ty = self.get_mut();
                this.watch.keep();
                let stream: &mut Changes<$value> =
                    this.stream.get_or_insert_with(|| Changes::stabilized(&this.watch.handle, $read));
                Pin::new(stream).poll_next(cx)
            }
        }

        /// Ended once it has returned `None`, so `select!` can poll it without `fuse()`
        /// ([spec §3.6](https://lilybw.com/lithia/spec/#36-bodies-items-and-changes)).
        impl FusedStream for $ty {
            fn is_terminated(&self) -> bool {
                self.stream.as_ref().is_some_and(FusedStream::is_terminated)
            }
        }

        impl crate::api::handle::Identified for $ty {
            fn __lithia_node_id(&self) -> NodeId {
                self.watch.id()
            }
        }
    };
}

reader!(
    /// A node's state, from its `node.state()`: read by `get`, a dependency that reruns its child only when the state
    /// changes, and a stream of its states. `node!(|count.node.state() as state| *state.get() == State::Ready)`
    StateReader,
    State,
    HandlePart::State,
    read_state
);

reader!(
    /// A node's error, its latest failure until its next success, from its `node.error()`: read, depended on and
    /// streamed as a `StateReader` is. `node!(|user.node.error() as error| error.get().is_some())`
    ErrorReader,
    Option<Arc<Failure>>,
    HandlePart::Error,
    read_error
);

impl fmt::Debug for StateReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StateReader").field("id", &self.id()).field("state", &self.watch.handle.state()).finish()
    }
}

impl fmt::Debug for ErrorReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let error: Option<String> = self.watch.handle.error().map(|failure: Arc<Failure>| failure.to_string());
        f.debug_struct("ErrorReader").field("id", &self.id()).field("error", &error).finish()
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use std::sync::atomic::Ordering;

    use crate::api::handle::{DerivedHandle, Metadata, SourceHandle};
    use crate::api::options::{Options, Policies};
    use crate::api::site::{Site, SupportHeldCounter};
    use crate::engine::graph::node::AnyNode;
    use crate::expand::capture::Captured;
    use crate::expand::create::{derived, node_handle_of, source};
    use crate::expand::options::DefaultComparator;
    use crate::{State, StateReader};

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SupportHeldCounter = SupportHeldCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "node", "", "", &HELD);

    fn anchors(node: &dyn AnyNode) -> usize {
        node.lifetime().anchors.load(Ordering::SeqCst)
    }

    #[test]
    fn a_reader_read_at_once_counts_nothing_and_one_kept_counts_as_an_outside_handle() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        runtime.block_on(async {
            let input: SourceHandle<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            let node: DerivedHandle<u32> = derived(
                &SITE,
                &[node_handle_of(&input)],
                &Captured::default(),
                0,
                || 1,
                Options::new(Policies::new()),
                |_: DefaultComparator<u32>| None,
            );
            crate::api::free::flush().await;
            let before: usize = anchors(node.node.as_node());
            // `node.state().get()` takes no count, and its drop gives none back.
            assert_eq!(node.node.state().get(), State::Ready);
            assert_eq!(node.state().get(), State::Ready);
            assert!(node.node.error().get().is_none());
            assert_eq!(anchors(node.node.as_node()), before, "a reader read at once counted");
            let mut kept: StateReader = node.node.state();
            assert_eq!(anchors(node.node.as_node()), before, "a reader counted before it was kept");
            // Polled, it counts as the outside handle it was taken as, and its drop takes the count back.
            assert_eq!(kept.next().await.as_deref(), Some(&State::Ready));
            assert_eq!(anchors(node.node.as_node()), before + 1, "a polled reader counts");
            let clone: StateReader = node.node.state().clone();
            assert_eq!(anchors(node.node.as_node()), before + 2, "a clone counts at once");
            drop((kept, clone));
            assert_eq!(anchors(node.node.as_node()), before);
        });
    }
}
