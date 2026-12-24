// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AV: support returns through a handle a body sends out, and passes through a node let go of (spec §10.1).

use lithia::{Accessor, DerivedHandle, SourceHandle, node};
use lithia_test::until;
use tokio::sync::mpsc;

/// What Case AV's body sends out.
type Sent = (Accessor<u32>, Accessor<u32>);

#[lithia::test]
async fn case_av_support_returns_through_a_sent_handle() {
    let trigger: SourceHandle<bool> = node!(false);
    let (w1_seen, w2_seen, below_seen): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (node!(0), node!(0), node!(0));
    let (feed, mut fed): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let (out, mut sent): (mpsc::UnboundedSender<Sent>, mpsc::UnboundedReceiver<Sent>) = mpsc::unbounded_channel();
    let base: usize = lithia::testing::live_nodes().await;
    // A feed: the output's handle alone holds its host-node.
    let x: SourceHandle<u32> = node!((value) async move {
        while let Some(value) = fed.recv().await {
            emit { value };
        }
    })
    .value
    .clone();
    node!(|x| w1_seen.set(*x.get()));
    let m: DerivedHandle<u32> = node!(|x| *x.get() * 10);
    node!(|trigger| {
        if *trigger.get() {
            let _ = out.send((x.accessor(), m.accessor())); // reads `x` and `m` only
        }
    }); // its captures keep `x` and `m` alive
    drop(m);
    feed.send(1).unwrap();
    until(|| *w1_seen.get() == 1).await;
    drop(x);
    assert_eq!(lithia::testing::live_nodes().await, base + 3); // `x`'s watcher is freed; `m` is let go of
    trigger.set(true);
    let (xa, ma): (Accessor<u32>, Accessor<u32>) = sent.recv().await.unwrap();
    node!(|xa| w2_seen.set(*xa.get()));
    let s: SourceHandle<u32> = node!(0);
    node!(|ma, s| below_seen.set(*ma.get() + *s.get()));
    drop(ma);
    lithia::flush().await;
    drop(s); // a fall from `s`: support still reaches the node below `m` through `m`, held again since `xa` anchors `x`
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 6);
    feed.send(2).unwrap();
    until(|| *w2_seen.get() == 2 && *below_seen.get() == 20).await;
    assert_eq!(*w1_seen.get(), 1);
    drop(xa);
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
}
