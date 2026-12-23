// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's state and error as dependencies, written as in Rust, in every body form, renamed or not, and their
//! readers as captures and as a nested node's dependencies (spec §3.4, §4.1, §4.2).
#![deny(warnings)]

use std::sync::Arc;

use lithia::{DerivedHandle, ErrorReader, Failure, SourceHandle, State, StateReader, node};

#[lithia::main]
async fn main() {
    let n: SourceHandle<u32> = node!(1);
    let split = node!(|n| (low, high) { emit { low: *n.get() % 10, high: *n.get() / 10 } });
    // Not renamed, the body reads the path as written; a read of it is dereferenced where a `Ref` cannot stand.
    let ready: DerivedHandle<bool> = node!(|n.node.state()| n.node.state().get() == State::Ready);
    let both: DerivedHandle<bool> = node!(|split.node.state(), split.low.node.error()| {
        split.node.state().get() != State::Failed && split.low.node.error().get().is_none()
    });
    // Renamed, the body reads the reader; `as` may take any dependency's name.
    let failed: DerivedHandle<bool> =
        node!(|split.high.node.error() as error, n| error.get().is_some() && *n.get() > 0);
    let state: DerivedHandle<u8> = node!(|n.node.state() as n| if *n.get() == State::Pending { 1 } else { 0 });
    // Every body form takes them: async, generator and `move`.
    let later: DerivedHandle<bool> = node!(async |n.node.error() as error| error.get().is_none());
    let items: DerivedHandle<u32> = node!(|n.node.state() as state| {
        if *state.get() == State::Ready {
            yield 1;
        }
    });
    let moved: DerivedHandle<bool> = node!(move |n.node.state() as state| *state.get() == State::Ready);
    // A reader is a capture, and a dependency of a node a body creates.
    let reader: StateReader = n.node.state();
    let errors: ErrorReader = n.node.error();
    let nested: DerivedHandle<bool> = node!(|n| {
        let inner: DerivedHandle<bool> = node!(|reader| *reader.get() == State::Ready && errors.get().is_none());
        *n.get() > 0 && *inner.get()
    });
    let failure: Option<Arc<Failure>> = (*split.node.error().get()).clone();
    lithia::flush().await;
    let _ = (ready, both, failed, state, later, items, moved, nested, failure);
}
