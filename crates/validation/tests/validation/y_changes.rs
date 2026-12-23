// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case Y: `changes()` yields the current value first and ends at disposal (spec §3.6).

use lithia::{Changes, SourceHandle, node};

#[lithia::test]
async fn case_y_changes() {
    let n: SourceHandle<u32> = node!(1);
    let mut stream: Changes<u32> = n.changes();
    assert_eq!(*stream.next().await.unwrap(), 1); // the current value first
    n.set(2);
    assert_eq!(*stream.next().await.unwrap(), 2);
    lithia::dispose(&n);
    assert!(stream.next().await.is_none()); // the stream ends with the node (spec §10.5)
}
