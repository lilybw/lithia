// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BR: a creator decides its children before they run: a keyed child runs only with its captures
//! (spec §7.2, §10.1).

use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_br_creator_order() {
    let input: SourceHandle<u32> = node!(0);
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::new(Mutex::new(Vec::new()));
    let _creator: DerivedHandle<()> = node!(|input| {
        let label: u32 = *input.get();
        node!(|input| seen.lock().unwrap().push((*label, *input.get())), { key: 0u8 });
    });
    lithia::flush().await;
    for value in 1..=3u32 {
        input.set(value);
        lithia::flush().await;
    }
    // Never the old label with the new input, and one run per change.
    assert_eq!(*seen.lock().unwrap(), [(0, 0), (1, 1), (2, 2), (3, 3)]);
}
