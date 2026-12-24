// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! An output declared raw, `r#high`, is the one `emit { high: … }` writes, as a struct's field is; emitted at
//! the top of a source host-node's body, it is never pending, so its type needs no `Default` (spec §3.7).
#![deny(warnings)]

use lithia::{DerivedHandle, SourceHandle, node};

/// A value without `Default`, so an output of it needs an emit the macro sees, or an `init`.
struct Level(u32);

#[lithia::main]
async fn main() {
    let n: SourceHandle<u32> = node!(7);
    let split = node!(|n| (r#high, r#low) { emit { high: *n.get() > 5, r#low: *n.get() } });
    let source = node!((r#high: Level, low: u32) { emit { high: Level(3), low: 1 } });
    lithia::flush().await;
    let high: &DerivedHandle<bool> = &split.r#high;
    let level: &SourceHandle<Level> = &source.r#high;
    assert!(*high.get());
    assert_eq!((*split.low.get(), level.get().0, *source.low.get()), (7, 3, 1));
}
