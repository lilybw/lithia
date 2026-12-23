// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CD: a dependency on an output, `|b.c|`, reruns only when that output changes, and one on `|b|` only when `b`'s
//! own value does; `|b.c as color|` gives the body `color` alone (spec §3.7).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::{counter, runs};

#[lithia::test]
async fn case_cd_a_dependency_on_an_output_reads_that_output_alone() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (parity, whole) {
        emit { parity: *n.get() % 2, whole: *n.get() };
        *n.get() * 10
    });
    let (direct, renamed): (Arc<AtomicU32>, Arc<AtomicU32>) = (counter(), counter());
    let x: DerivedHandle<u32> = node!(|b.parity| {
        direct.fetch_add(1, Ordering::SeqCst);
        *b.parity.get()
    });
    let y: DerivedHandle<u32> = node!(|b.parity as odd| {
        renamed.fetch_add(1, Ordering::SeqCst);
        *odd.get() + 1
    });
    lithia::flush().await;
    assert_eq!((runs(&direct), runs(&renamed)), (1, 1));
    n.set(3); // parity is still 1; whole and b's own value change
    lithia::flush().await;
    assert_eq!((runs(&direct), runs(&renamed)), (1, 1));
    n.set(4); // parity changes
    lithia::flush().await;
    assert_eq!((runs(&direct), runs(&renamed)), (2, 2));
    assert_eq!((*x.get(), *y.get(), *b.node.get()), (0, 1, 40));
    let hundreds = node!(|n| (exact) {
        emit { exact: *n.get() };
        *n.get() / 100
    });
    let whole: Arc<AtomicU32> = counter();
    let _z: DerivedHandle<u32> = node!(|hundreds| {
        whole.fetch_add(1, Ordering::SeqCst);
        *hundreds.node.get()
    });
    lithia::flush().await;
    n.set(5); // only the output changes: a dependency on the node itself does not rerun
    lithia::flush().await;
    assert_eq!((runs(&whole), *hundreds.exact.get()), (1, 5));
    n.set(500);
    lithia::flush().await;
    assert_eq!(runs(&whole), 2);
}
