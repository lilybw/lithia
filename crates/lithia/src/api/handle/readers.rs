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
use crate::api::handle::{NodeHandle, Part, Readable};
use crate::engine::graph::header::Kind;
use crate::engine::graph::ids::NodeId;
use crate::engine::lifetime::handles::{HandleCount, drop_ref, new_ref, record_field, take_moved};
use crate::{Failure, Ghosted, Ref, State};

/// What a reader holds: its node, the output its handle named, and how it counts, as an `Accessor` does (spec §10.1).
struct Watch {
    handle: NodeHandle,
    internal: HandleCount,
}

impl Watch {
    /// A reader of `part` of `handle`'s node, counted as a new handle is.
    fn new(handle: &NodeHandle, part: Part) -> Watch {
        let handle: NodeHandle = NodeHandle(handle.0.clone(), handle.1, part);
        let internal: bool = new_ref(&handle, false);
        Watch { handle, internal: HandleCount::new(internal) }
    }

    /// Whether it anchors its node: a reader reads, so it anchors only a node with a body, as an `Accessor` does.
    fn anchoring(&self) -> bool {
        self.handle.0.header().kind != Kind::Source
    }

    /// The id of the node its handle named: an output's own (spec §5.1).
    fn id(&self) -> NodeId {
        match self.handle.1 {
            Some(index) => self.handle.0.header().outputs()[index as usize].id(),
            None => self.handle.0.header().id,
        }
    }
}

impl Clone for Watch {
    fn clone(&self) -> Watch {
        Watch::new(&self.handle, self.handle.2)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let anchoring: bool = self.anchoring();
        drop_ref(&self.handle, &self.internal, anchoring);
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
            watch: Watch,
            stream: Option<Changes<$value>>,
        }

        impl $ty {
            /// A reader of `handle`'s node, counted as a new handle is.
            pub(crate) fn of(handle: &NodeHandle) -> $ty {
                $ty { watch: Watch::new(handle, $part), stream: None }
            }

            /// The one its children were last told, current once they are released; an output's is its host-node's
            /// (spec §3.4, §3.7 rule 5).
            pub fn get(&self) -> Ref<$value> {
                $read(&self.watch.handle)
            }

            /// The identity of the node it reads, as its handle's `id()` gives it (spec §5.1).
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
                take_moved(&self.watch.handle, &self.watch.internal, false, self.watch.anchoring());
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

        /// A reader is a dependency that reruns its child only when what it reads changes (spec §3.4, §7.6).
        impl Readable for $ty {
            type Value = $value;
            fn get(&self) -> Ref<$value> {
                $read(&self.watch.handle)
            }
            fn try_get(&self) -> Result<Ref<$value>, Ghosted> {
                Ok($read(&self.watch.handle))
            }
            fn changes(&self) -> Changes<$value> {
                Changes::told(&self.watch.handle, $read)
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
                let stream: &mut Changes<$value> =
                    this.stream.get_or_insert_with(|| Changes::told(&this.watch.handle, $read));
                Pin::new(stream).poll_next(cx)
            }
        }

        /// Ended once it has returned `None`, so `select!` can poll it without `fuse()` (spec §3.6).
        impl FusedStream for $ty {
            fn is_terminated(&self) -> bool {
                self.stream.as_ref().is_some_and(FusedStream::is_terminated)
            }
        }

        impl crate::expand::keyed::HandleId for $ty {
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
    Part::State,
    read_state
);

reader!(
    /// A node's error, its latest failure until its next success, from its `node.error()`: read, depended on and
    /// streamed as a `StateReader` is. `node!(|user.node.error() as error| error.get().is_some())`
    ErrorReader,
    Option<Arc<Failure>>,
    Part::Error,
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
