// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CB: a source output is a source node: a write never stops the body, the body's next emit replaces it, the later
//! of the two is kept, and a write after creation replaces the creation run's emits (spec §3.7).

use lithia::{Readable, SourceHandle, node};
use tokio::sync::mpsc;

/// Waits for `node` to hold `want`, through its stream: a body that keeps running never settles.
async fn until(node: &impl Readable<Value = u32>, want: u32) {
    let mut stream: lithia::Changes<u32> = node.changes();
    while let Some(value) = stream.next().await {
        if *value == want {
            return;
        }
    }
}

#[lithia::test]
async fn case_cb_a_write_to_an_output_never_stops_the_body() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let meter = node!((level { init: 0u32 }, peak { init: 0u32 }) async move {
        let mut top: u32 = 0;
        while let Some(v) = rx.recv().await {
            top = top.max(v);
            emit { level: v, peak: top };
        }
    });
    tx.send(4).unwrap();
    until(&meter.level, 4).await;
    until(&meter.peak, 4).await; // each name of an emit is a write of its own
    assert_eq!((*meter.level.get(), *meter.peak.get()), (4, 4));
    meter.level.set(1); // written from outside: the body keeps running
    lithia::flush().await;
    assert_eq!((*meter.level.get(), *meter.peak.get()), (1, 4));
    let level: SourceHandle<u32> = meter.level.clone(); // an output is a source node
    level.update(|v: &u32| v + 1);
    lithia::flush().await;
    assert_eq!(*meter.level.get(), 2);
    tx.send(6).unwrap(); // the body's next emit replaces the written value
    until(&meter.level, 6).await;
    until(&meter.peak, 6).await;
    assert_eq!((*meter.level.get(), *meter.peak.get()), (6, 6));
    let created = node!((x { init: 0u32 }) { emit { x: 1 } });
    created.x.set(5); // the creation run published before node! returned: the write replaces its emit
    lithia::flush().await;
    assert_eq!(*created.x.get(), 5);
}
