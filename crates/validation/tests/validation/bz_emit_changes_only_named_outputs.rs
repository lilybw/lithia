// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BZ: a derived node's `emit` changes only the outputs it names: readers of outputs not emitted do not run, and a
//! reader of two outputs settles on each run whole (spec §3.7).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::{counter, runs};

#[lithia::test]
async fn case_bz_emit_changes_only_the_outputs_it_names() {
    let n: SourceHandle<u32> = node!(1);
    let split = node!(|n| (low, high) {
        let v: u32 = *n.get();
        emit { low: v % 10 };
        if v >= 10 {
            emit { high: v / 10 };
        }
    });
    let (low_runs, high_runs, pair_runs): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) =
        (counter(), counter(), counter());
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let _low: DerivedHandle<u32> = node!(|split.low| {
        low_runs.fetch_add(1, Ordering::SeqCst);
        *split.low.get()
    });
    let _high: DerivedHandle<u32> = node!(|split.high| {
        high_runs.fetch_add(1, Ordering::SeqCst);
        *split.high.get()
    });
    let _pair: DerivedHandle<()> = node!(|split.low, split.high| {
        pair_runs.fetch_add(1, Ordering::SeqCst);
        seen.lock().unwrap().push((*split.low.get(), *split.high.get()));
    });
    lithia::flush().await;
    let all = || -> [u32; 3] { [runs(&low_runs), runs(&high_runs), runs(&pair_runs)] };
    assert_eq!(all(), [1, 1, 1]);
    n.set(2); // low changes; high is not emitted
    lithia::flush().await;
    assert_eq!(all(), [2, 1, 2]);
    n.set(12); // low is emitted equal; high changes
    lithia::flush().await;
    assert_eq!(all(), [2, 2, 3]);
    n.set(35); // both change, in one run
    lithia::flush().await;
    assert_eq!(all(), [3, 3, 4]);
    assert_eq!(*seen.lock().unwrap(), vec![(1, 0), (2, 0), (2, 1), (5, 3)]);
}
