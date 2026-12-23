// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case L: yielding before an await publishes the first item, and the node is `Ready` while its run goes on
//! (spec §3.6, §8).

use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, State, node};
use tokio::sync::oneshot;

#[lithia::test]
async fn case_l_yield() {
    let (tx, rx): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let gate: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(Some(rx)));
    let url: SourceHandle<String> = node!("a".to_string());
    let status: DerivedHandle<String> = node!(async |url| {
        yield "loading".to_string();
        let rx: Option<oneshot::Receiver<()>> = gate.lock().unwrap().take();
        if let Some(rx) = rx {
            rx.await.ok();
        }
        yield format!("done: {}", url.get());
    });
    lithia::flush().await; // runs until the body waits on the gate
    assert_eq!(status.get().as_str(), "loading"); // the first yield published
    assert!(status.node.state().get() == State::Ready); // Ready, though the run continues
    tx.send(()).unwrap();
    lithia::testing::settled(&status).await;
    assert_eq!(status.get().as_str(), "done: a");
}
