// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AV: support returns through a handle a body sends out, and passes through a node let go of (spec §10.1).

use lithia::{Accessor, DerivedHandle, SourceHandle, node};
use tokio::sync::mpsc;

/// What Case AV's body sends out.
type Sent = (Accessor<u32>, Accessor<u32>);

/// A write that arrives through the accessor sent out isn't checked: an async block outside any body may still change its
/// node, so support would never let go of `m`. `x` is therefore a memo of `p`, which can change no more once `p` has gone.
#[lithia::test]
async fn case_av_support_returns_through_a_sent_handle() {
    let trigger: SourceHandle<bool> = node!(false);
    let (w1_seen, w2_seen, below_seen): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (node!(0), node!(0), node!(0));
    let (out, mut sent): (mpsc::UnboundedSender<Sent>, mpsc::UnboundedReceiver<Sent>) = mpsc::unbounded_channel();
    let base: usize = lithia::testing::live_nodes().await;
    let p: SourceHandle<u32> = node!(1);
    let x: DerivedHandle<u32> = node!(|p| *p.get());
    node!(|x| w1_seen.set(*x.get()));
    let m: DerivedHandle<u32> = node!(|x| *x.get() * 10);
    node!(|trigger| {
        if *trigger.get() {
            let _ = out.send((x.accessor(), m.accessor())); // reads `x` and `m` only
        }
    }); // its captures keep `x` and `m` alive
    drop(m);
    p.set(2);
    lithia::flush().await;
    assert_eq!(*w1_seen.get(), 2);
    drop((x, p));
    // `x`'s watcher is freed; `m` is let go of, and held, as `x` and `p` are.
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    trigger.set(true);
    let (xa, ma): Sent = sent.recv().await.unwrap();
    node!(|xa| w2_seen.set(*xa.get()));
    let s: SourceHandle<u32> = node!(0);
    node!(|ma, s| below_seen.set(*ma.get() + *s.get()));
    drop(ma);
    lithia::flush().await;
    assert_eq!((*w2_seen.get(), *below_seen.get()), (2, 20));
    assert_eq!(lithia::testing::live_nodes().await, base + 7);
    drop(s); // a fall from `s`: support still reaches the node below `m` through `m`, held again since `xa` anchors `x`
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 7);
    drop(xa);
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
}
