// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CU: an emit is a write by the run of the body it is written in: a closure of the body called in it writes its
//! node, and one carried into another body is refused, changing neither node (spec §3.6).

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_cu_an_emit_writes_the_node_of_the_body_it_is_written_in() {
    let id: SourceHandle<u32> = node!(1);
    let own: DerivedHandle<u32> = node!(|id| {
        let publish = |value: u32| emit { node: value };
        let inner: SourceHandle<u32> = node!({ emit { node: 7 } }); // a body of its own
        publish(*id.get() + *inner.get());
    });
    lithia::testing::settled(&own).await;
    assert_eq!(*own.get(), 8);
    let carried: DerivedHandle<u32> = node!(|id| {
        let publish = |value: u32| emit { node: value };
        let _inner = node!((a: u32) {
            emit { a: 1, node: 2u32 };
            publish(*id.get()); // written in the outer body, called in this one
        });
    });
    lithia::testing::settled(&carried).await;
    assert!(carried.node.state().get() == State::Failed);
    assert_eq!(*carried.get(), 0);
    let error: std::sync::Arc<lithia::Failure> = (*carried.node.error().get()).clone().expect("the run failed");
    assert!(error.message.contains(&format!("written in the body at {}", carried.node.site())), "{}", error.message);
    assert!(error.message.contains("ran inside the body at"), "{}", error.message);
}
