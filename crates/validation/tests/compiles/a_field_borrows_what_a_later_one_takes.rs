// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Fields are evaluated and made in the order written, so a later one may take what an earlier one read (spec §3.7).

use lithia::node;

#[tokio::main]
async fn main() {
    let text: String = "a".into();
    let made = node!(w: 1usize, length: |w| text.len() + *w.get(), text: text);
    lithia::flush().await;
    assert_eq!((*made.length.get(), made.text.get().as_str()), (2, "a"));
}
