// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BL: every body form sees its captures by reference; a `move` block owns what it moved in (spec §4.2).

use lithia::{DerivedHandle, SourceHandle, node};
use tokio::sync::oneshot;

#[lithia::test]
async fn case_bl_captures_by_reference() {
    let n: SourceHandle<u32> = node!(1);
    let offset: u32 = 10;
    let sync_body: DerivedHandle<u32> = node!(|n| *n.get() + *offset); // `offset` is a `&u32` here
    let async_body: DerivedHandle<u32> = node!(async |n| *n.get() + *offset); // and here
    let (tx, rx): (oneshot::Sender<u32>, oneshot::Receiver<u32>) = oneshot::channel();
    let _block: SourceHandle<()> = node!(async move {
        let _ = tx.send(offset); // runs once, so it owns what it moved in and can consume it
    });
    lithia::testing::settled(&n).await;
    assert_eq!((*sync_body.get(), *async_body.get(), rx.await.unwrap()), (11, 11, 10));
}
