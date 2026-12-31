// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field whose value no node holds, and one whose future no task runs (spec §3.7, §12).
use std::rc::Rc;

use lithia::node;

async fn not_send() -> u32 {
    let held: Rc<u32> = Rc::new(1);
    tokio::task::yield_now().await;
    *held
}

fn main() {
    let _value = node!(a: 1u32, x: Rc::new(1u32));
    let _future = node!(a: 1u32, x: not_send());
}
