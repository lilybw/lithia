// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case L: an emit before an await publishes when the poll suspends there, and the output is `Ready` while its run
//! goes on (spec §3.7, §8).

use std::sync::{Arc, Mutex};

use lithia::{SourceHandle, State, node};
use tokio::sync::oneshot;

#[lithia::test]
async fn case_l_emit_before_await() {
    let (tx, rx): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let gate: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(Some(rx)));
    let url: SourceHandle<String> = node!("a".to_string());
    let page = node!(async |url| status {
        emit { status: "loading".to_string() };
        let rx: Option<oneshot::Receiver<()>> = gate.lock().unwrap().take();
        if let Some(rx) = rx {
            rx.await.ok();
        }
        emit { status: format!("done: {}", url.get()) };
    });
    lithia::flush().await; // runs until the body waits on the gate
    assert_eq!(page.status.get().as_str(), "loading"); // the first emit published as the poll suspended
    assert!(page.status.node.state().get() == State::Ready); // Ready, though the run continues
    tx.send(()).unwrap();
    lithia::testing::settled(&page).await;
    assert_eq!(page.status.get().as_str(), "done: a");
}
